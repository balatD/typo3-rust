//! `f:security.*`, `f:be.security.*` and `f:feature`.

use typo3_fluid::view_helper::{ArgumentDefinitions, render_condition};
use typo3_fluid::view_helpers::register_condition_arguments;
use typo3_fluid::{Invocation, ViewHelper};
use typo3_page_renderer::Directive;
use typo3_php::{Key, Value};

use super::{arg, arg_default, arg_required, class, services, string};
use crate::Result;
use crate::php::{compare, to_int};

fn is_numeric(value: &Value) -> bool {
    match value {
        Value::Int(_) | Value::Float(_) => true,
        Value::String(s) => typo3_php::php::is_numeric(s).is_some(),
        _ => false,
    }
}

fn role_argument(arguments: &mut ArgumentDefinitions) -> Result<()> {
    register_condition_arguments(arguments)?;
    arg(
        arguments,
        "role",
        "string",
        "The usergroup (either the usergroup uid or its title).",
    )
}

/// `f:security.ifAuthenticated`.
#[derive(Default)]
pub struct IfAuthenticated;

impl ViewHelper for IfAuthenticated {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Security\\IfAuthenticatedViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        register_condition_arguments(arguments)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let verdict = services(this)?.frontend_user.id > 0;
        render_condition(this, verdict)
    }
}

/// `f:security.ifHasRole`.
#[derive(Default)]
pub struct IfHasRole;

impl ViewHelper for IfHasRole {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Security\\IfHasRoleViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        role_argument(arguments)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let user = &services.frontend_user;
        let role = this.argument("role");
        let verdict = if !user.is_logged_in() {
            false
        } else if is_numeric(&role) {
            user.group_ids.contains(&to_int(&role))
        } else {
            match &role {
                Value::String(role) => user
                    .group_names
                    .iter()
                    .any(|name| name.as_bytes() == role.as_slice()),
                _ => false,
            }
        };
        render_condition(this, verdict)
    }
}

/// `f:be.security.ifAuthenticated`.
#[derive(Default)]
pub struct BeIfAuthenticated;

impl ViewHelper for BeIfAuthenticated {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\Security\\IfAuthenticatedViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        register_condition_arguments(arguments)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let verdict = services.backend_user.as_ref().is_some_and(|user| {
            let uid = user
                .user
                .get(&Key::from("uid"))
                .cloned()
                .unwrap_or(Value::Null);
            compare(&uid, &Value::Int(0)) > 0
        });
        render_condition(this, verdict)
    }
}

/// `f:be.security.ifHasRole`.
#[derive(Default)]
pub struct BeIfHasRole;

impl ViewHelper for BeIfHasRole {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\Security\\IfHasRoleViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        role_argument(arguments)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let role = this.argument("role");
        let verdict = match (&services.backend_user, &role) {
            (None, _) | (_, Value::Null) => false,
            (Some(user), role) if is_numeric(role) => user.user_groups.iter().any(|group| {
                group
                    .get(&Key::from("uid"))
                    .is_some_and(|uid| to_int(uid) == to_int(role))
            }),
            (Some(user), role) => user.user_groups.iter().any(|group| {
                group
                    .get(&Key::from("title"))
                    .is_some_and(|title| typo3_php::compare::identical(title, role))
            }),
        };
        render_condition(this, verdict)
    }
}

/// `f:security.nonce`.
#[derive(Default)]
pub struct Nonce;

impl ViewHelper for Nonce {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Security\\NonceViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "directive",
            "string",
            "Value of the CSP directive",
        )?;
        arg_default(
            arguments,
            "scope",
            "string",
            "`inline` or `static`",
            "inline",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let directive = match this.argument("directive") {
            Value::Null => String::new(),
            other => string(&other)?,
        };
        let directive = match directive.as_str() {
            "script-src-elem" => Some(Directive::ScriptSrcElem),
            "style-src-elem" => Some(Directive::StyleSrcElem),
            // script-src, style-src and the class name fallback are counted as "default".
            _ => None,
        };
        let scope = match this.argument("scope") {
            Value::Null => String::new(),
            other => string(&other)?,
        };
        let mut renderer = services.page_renderer.borrow_mut();
        let Some(mut nonce) = renderer.nonce().cloned() else {
            return Err(crate::unsupported("a request without nonce"));
        };
        let value = match (directive, scope == "static") {
            (Some(directive), true) => nonce.consume_static(directive),
            (Some(directive), false) => nonce.consume_inline(directive),
            (None, _) => nonce.consume(),
        };
        renderer.set_nonce(Some(nonce));
        Ok(Value::from(value))
    }
}

/// `f:feature`.
#[derive(Default)]
pub struct Feature;

impl ViewHelper for Feature {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\FeatureViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        register_condition_arguments(arguments)?;
        arg_required(
            arguments,
            "name",
            "string",
            "name of the feature flag that should be checked",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let name = string(&this.argument("name"))?;
        let verdict = services(this)?.is_feature_enabled(&name);
        render_condition(this, verdict)
    }
}
