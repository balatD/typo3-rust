//! `Resolver`, `ProviderConfigurationLoader` and the variable providers.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use typo3_core::event::Events;
use typo3_expression_language::ExpressionLanguage;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Key, Value};

use crate::Exception;
use crate::functions::{Env, FunctionProvider, functions};
use crate::objects::{Context, Features, PlainObject};
use crate::provider::{ConditionProvider, SiteOfPage};

/// What the providers read from the running instance: globals, `Environment`, the package
/// manager and the `Context` singleton.
pub struct Environment {
    /// `(string)Environment::getContext()`, e.g. "Production/Staging".
    pub application_context: String,
    /// `Typo3Version::getVersion()`.
    pub version: String,
    /// `Typo3Version::getBranch()`.
    pub branch: String,
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']['devIPmask']`, untrimmed.
    pub dev_ip_mask: String,
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']['features']`.
    pub features: Array,
    /// The environment variables as `getenv()` returns them.
    pub env: Array,
    /// The keys of the active packages, in loading order.
    pub packages: Vec<String>,
    pub context: Rc<Context>,
    /// What extensions with Rust code add.
    pub extensions: Vec<ConditionProvider>,
}

/// `Typo3Version::VERSION` and `BRANCH` of the ported release.
const VERSION: &str = "14.3.13";
const BRANCH: &str = "14.3";

impl Environment {
    /// `system` is `$GLOBALS['TYPO3_CONF_VARS']['SYS']`, `packages` are the keys of the active ones.
    pub fn new(
        application_context: &str,
        system: &Array,
        env: &HashMap<String, String>,
        packages: Vec<String>,
        context: Rc<Context>,
    ) -> Self {
        let mut variables: Vec<(&String, &String)> = env.iter().collect();
        variables.sort();
        let setting = |name: &str| system.get(&Key::from(name));
        let dev_ip_mask = setting("devIPmask").and_then(|mask| crate::php::to_string(mask).ok());
        Self {
            application_context: application_context.to_string(),
            version: VERSION.to_string(),
            branch: BRANCH.to_string(),
            dev_ip_mask: String::from_utf8_lossy(&dev_ip_mask.unwrap_or_default()).into_owned(),
            features: match setting("features") {
                Some(Value::Array(features)) => features.clone(),
                _ => Array::new(),
            },
            env: variables
                .into_iter()
                .map(|(key, value)| (key.as_str(), value.as_str()))
                .collect(),
            packages,
            context,
            extensions: Vec::new(),
        }
    }

    /// Adds what the extensions of the instance have. A failure ends the request.
    pub fn with_extensions(mut self, events: &Events, site_of_page: SiteOfPage) -> Self {
        match crate::provider::of_extensions(events, site_of_page) {
            Ok(providers) => self.extensions = providers,
            Err(error) => events.report(error),
        }
        self
    }
}

/// A class implementing `ProviderInterface`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provider {
    Default,
    TypoScriptCondition,
    RoutingCondition,
    FormCondition,
}

/// The providers a package registers, by context.
type ContextProviders = &'static [(&'static str, &'static [Provider])];

/// The `Configuration/ExpressionLanguage.php` files of the core packages.
const PACKAGE_PROVIDERS: &[(&str, ContextProviders)] = &[
    (
        "core",
        &[
            ("typoscript", &[Provider::TypoScriptCondition]),
            ("routing", &[Provider::RoutingCondition]),
        ],
    ),
    (
        "form",
        &[(
            "form",
            &[Provider::TypoScriptCondition, Provider::FormCondition],
        )],
    ),
];

impl Provider {
    /// `getExpressionLanguageProviders()`.
    fn function_providers(self) -> &'static [FunctionProvider] {
        match self {
            Provider::Default => &[FunctionProvider::Default],
            Provider::TypoScriptCondition => &[FunctionProvider::Typo3Condition],
            Provider::RoutingCondition => &[],
            Provider::FormCondition => &[FunctionProvider::FormCondition],
        }
    }

    /// `getExpressionLanguageVariables()`.
    fn variables(self, environment: &Environment) -> Array {
        if self != Provider::Default {
            return Array::new();
        }
        let typo3: Array = [
            ("version", Value::from(environment.version.as_str())),
            ("branch", Value::from(environment.branch.as_str())),
            (
                "devIpMask",
                Value::from(typo3_php::string::trim(environment.dev_ip_mask.as_bytes()).to_vec()),
            ),
        ]
        .into_iter()
        .collect();
        [
            (
                "applicationContext",
                Value::from(environment.application_context.as_str()),
            ),
            ("typo3", Value::object(PlainObject::std_class(typo3))),
            ("date", Value::Object(environment.context.date())),
            (
                "features",
                Value::object(Features::new(environment.features.clone())),
            ),
        ]
        .into_iter()
        .collect()
    }
}

/// `ProviderConfigurationLoader::getExpressionLanguageProviders()[$context]` with the
/// `DefaultProvider` in front, without duplicates.
fn providers(context: &str, packages: &[String]) -> Vec<Provider> {
    let mut providers = vec![Provider::Default];
    for package in packages {
        let configured = PACKAGE_PROVIDERS
            .iter()
            .filter(|(key, _)| key == package)
            .flat_map(|(_, contexts)| contexts.iter())
            .filter(|(name, _)| *name == context)
            .flat_map(|(_, providers)| providers.iter());
        for provider in configured {
            if !providers.contains(provider) {
                providers.push(*provider);
            }
        }
    }
    providers
}

/// `Resolver`: ExpressionLanguage with the functions and variables of a context.
pub struct Resolver {
    language: ExpressionLanguage,
    variables: Array,
}

impl Resolver {
    /// `new Resolver($context, $variables)`.
    pub fn new(context: &str, variables: Array, environment: &Environment) -> Self {
        let env: Env = Arc::new(
            environment
                .env
                .iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        crate::php::to_string(value).unwrap_or_default(),
                    )
                })
                .collect(),
        );
        let mut language = ExpressionLanguage::new();
        let mut general = Array::new();
        for provider in providers(context, &environment.packages) {
            for function_provider in provider.function_providers() {
                for function in functions(*function_provider, &env) {
                    language.add_function(function);
                }
            }
            general = array_replace_recursive(&general, &provider.variables(environment));
        }
        let own = environment.extensions.iter();
        for provider in own.filter(|provider| provider.context == context) {
            for function in &provider.functions {
                language.add_function(function.clone());
            }
            general = array_replace_recursive(&general, &provider.variables);
        }
        Self {
            language,
            variables: array_replace_recursive(&general, &variables),
        }
    }

    /// The variables expressions see.
    pub fn variables(&self) -> &Array {
        &self.variables
    }

    /// `evaluate($expression)`.
    pub fn evaluate(&self, expression: &str) -> Result<Value, Exception> {
        self.language
            .evaluate(expression, &self.variables)
            .map_err(Exception::from)
    }

    /// `evaluate($expression, $contextVariables)`: the context variables replace variables
    /// of the same name.
    pub fn evaluate_with(
        &self,
        expression: &str,
        context_variables: &Array,
    ) -> Result<Value, Exception> {
        let mut variables = self.variables.clone();
        for (key, value) in context_variables.iter() {
            variables.insert(key.clone(), value.clone());
        }
        self.language
            .evaluate(expression, &variables)
            .map_err(Exception::from)
    }
}
