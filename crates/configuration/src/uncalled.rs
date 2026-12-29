//! Registrations of extensions that no Rust code calls. TYPO3 calls the PHP class; here it only
//! stays in the configuration.

use std::fmt;

use typo3_core::Package;

use crate::array::{entry, replace_recursive, writable};
use crate::localconf::Localconf;
use crate::operation::{is_computed, join};
use crate::{Array, Error, Key, Value, list, load};

/// A class in the configuration that is never called.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    /// The extension key, or the file in `system/` of the instance.
    pub extension: String,
    /// What the class is registered as, e.g. "hook processDatamapClass (t3lib/class.t3lib_tcemain.php)".
    pub kind: String,
    pub class: String,
    /// Whether registrations of this kind take part in permissions, so that a check may be missing.
    pub is_check: bool,
    /// Table and column, in which a record names the one the extension keeps it together with.
    pub holds: Vec<(String, String)>,
}

/// What nobody can tell from the registration of a hook in the command map.
pub const MAY_HOLD: &str = "it may keep records together: do not copy, move, delete or translate records the extension works with until it has Rust code";

/// The hooks of the DataHandler that can be Rust code.
pub const DATA_HANDLER_HOOKS: [&str; 4] = [
    "processDatamapClass",
    "processCmdmapClass",
    "checkModifyAccessList",
    "clearCachePostProc",
];
const DATA_HANDLER: &str = "t3lib/class.t3lib_tcemain.php";
const FORM_NODE: &str = "FormEngine node";
const FORM_DATA_PROVIDER: &str = "form data provider";

impl Registration {
    /// Whether the class may protect data, as it takes part in copying, moving and deleting.
    pub fn may_hold(&self) -> bool {
        self.is_check && self.kind == hook_kind(DATA_HANDLER, "processCmdmapClass")
    }

    /// Whether the class is a middleware of the frontend, which an extension can bring in Rust.
    pub fn is_frontend_middleware(&self) -> bool {
        self.kind == "middleware (frontend)"
    }

    /// Whether the class is a hook of the DataHandler, which an extension can bring in Rust.
    pub fn is_data_handler_hook(&self) -> bool {
        let mut hooks = DATA_HANDLER_HOOKS.iter();
        hooks.any(|hook| self.kind == hook_kind(DATA_HANDLER, hook))
    }

    /// Whether the class is a hook of the page renderer, which an extension can bring in Rust.
    pub fn is_page_renderer_hook(&self) -> bool {
        let mut hooks = PAGE_RENDERER_HOOKS.iter();
        hooks.any(|hook| self.kind == hook_kind(PAGE_RENDERER, hook))
    }

    /// Whether the entry is the class of a scheduler task.
    pub fn is_scheduler_task(&self) -> bool {
        self.kind == "scheduler task"
    }

    /// Whether the class is a node of FormEngine, which an extension can bring in Rust.
    pub fn is_form_node(&self) -> bool {
        self.kind == FORM_NODE
    }

    /// Whether the class is a form data provider, which an extension can bring in Rust.
    pub fn is_form_data_provider(&self) -> bool {
        self.kind == FORM_DATA_PROVIDER
    }
}

/// The classes `SC_OPTIONS` registers for the hooks of the DataHandler, in this order.
pub fn data_handler_hooks(conf: &Array) -> Vec<(&'static str, Vec<String>)> {
    let area = conf
        .get("SC_OPTIONS")
        .and_then(|areas| areas.get(DATA_HANDLER));
    DATA_HANDLER_HOOKS
        .into_iter()
        .map(|hook| {
            let classes = area
                .and_then(|hooks| hooks.get(hook))
                .and_then(Value::as_array);
            let classes = classes.into_iter().flat_map(Array::values);
            let classes = classes.filter_map(Value::as_str);
            // "Class->method" in a list of functions
            let classes = classes.map(|class| class.split("->").next().unwrap_or_default());
            (hook, classes.map(str::to_string).collect())
        })
        .collect()
}

/// The user functions `SC_OPTIONS` registers for the hook `generateMetaTags`, in this order.
pub fn meta_tag_hooks(conf: &Array) -> Vec<String> {
    user_functions(
        conf,
        "TYPO3\\CMS\\Frontend\\Page\\PageGenerator",
        "generateMetaTags",
    )
}

const PAGE_RENDERER: &str = "t3lib/class.t3lib_pagerenderer.php";

/// The hooks of the page renderer that can be Rust code.
pub const PAGE_RENDERER_HOOKS: [&str; 2] = ["render-preProcess", "render-postProcess"];

/// The user functions of [`PAGE_RENDERER_HOOKS`].
pub fn page_renderer_hooks(conf: &Array) -> [Vec<String>; 2] {
    PAGE_RENDERER_HOOKS.map(|hook| user_functions(conf, PAGE_RENDERER, hook))
}

fn user_functions(conf: &Array, area: &str, hook: &str) -> Vec<String> {
    let hooks = crate::array::at(conf, &["SC_OPTIONS", area, hook]);
    let hooks = hooks.and_then(Value::as_array).into_iter();
    let functions = hooks.flat_map(Array::values).filter_map(Value::as_str);
    functions.map(str::to_string).collect()
}

fn hook_kind(area: &str, hook: &str) -> String {
    format!("hook {hook} ({area})")
}

impl fmt::Display for Registration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}: {}", self.extension, self.kind, self.class)?;
        if self.is_check {
            f.write_str(": this check does not take place")?;
        }
        if self.may_hold() {
            write!(f, ". Protects data: {MAY_HOLD}")?;
        }
        if !self.holds.is_empty() {
            let mut tables: Vec<&str> = self.holds.iter().map(|(table, _)| &**table).collect();
            tables.dedup();
            let tables = tables.join(", ");
            write!(f, " (refused for records of {tables} that belong together)")?;
        }
        Ok(())
    }
}

/// Classes the core and the system extensions register and whose behaviour is Rust code.
///
/// `SvgHookHandler` cleans uploaded SVG files; the Rust code refuses them.
pub const IMPLEMENTED: [&str; 40] = [
    "TYPO3\\CMS\\Backend\\Hooks\\DataHandlerAuthenticationContext",
    "TYPO3\\CMS\\Backend\\Hooks\\DataHandlerContentElementRestrictionHook",
    "TYPO3\\CMS\\Backend\\LoginProvider\\UsernamePasswordLoginProvider",
    "TYPO3\\CMS\\Core\\Authentication\\AuthenticationService",
    "TYPO3\\CMS\\Core\\Controller\\FileDumpController",
    "TYPO3\\CMS\\Core\\Hooks\\BackendUserPasswordCheck",
    "TYPO3\\CMS\\Core\\Hooks\\CreateSiteConfiguration",
    "TYPO3\\CMS\\Core\\Hooks\\DestroySessionHook",
    "TYPO3\\CMS\\Core\\Hooks\\PagesTsConfigGuard",
    "TYPO3\\CMS\\Core\\Hooks\\UpdateFileIndexEntry",
    "TYPO3\\CMS\\Core\\Resource\\MimeTypeCompatibilityTypeGuesser",
    "TYPO3\\CMS\\Core\\Resource\\Security\\FileMetadataPermissionsAspect",
    "TYPO3\\CMS\\Core\\Resource\\Security\\FilePermissionAspect",
    "TYPO3\\CMS\\Core\\Resource\\Security\\SvgHookHandler",
    "TYPO3\\CMS\\Core\\Hooks\\SystemMaintainerAllowanceCheck",
    "TYPO3\\CMS\\Frontend\\Controller\\ShowImageController",
    "TYPO3\\CMS\\RteCKEditor\\Form\\Resolver\\RichTextNodeResolver",
    "TYPO3\\CMS\\Tstemplate\\Hooks\\DataHandlerClearCachePostProcHook",
    "TYPO3\\CMS\\Core\\Resource\\Driver\\LocalDriver",
    "TYPO3\\CMS\\Form\\Evaluation\\EmailOrFormElementIdentifier",
    "TYPO3\\CMS\\Form\\Hooks\\FormDefinitionDataHandlerHook",
    "TYPO3\\CMS\\Form\\Mvc\\Property\\PropertyMappingConfiguration",
    "TYPO3\\CMS\\Scheduler\\Hooks\\SchedulerTaskPersistenceValidator",
    "TYPO3\\CMS\\Seo\\Canonical\\CanonicalGenerator",
    "TYPO3\\CMS\\Seo\\MetaTag\\MetaTagGenerator",
    "TYPO3\\CMS\\Redirects\\Evaluation\\SourceHost",
    "TYPO3\\CMS\\Redirects\\Hooks\\DispatchNotificationHook",
    "TYPO3\\CMS\\Redirects\\Form\\Element\\QrCodeElement",
    "TYPO3\\CMS\\Redirects\\Form\\Element\\RenderCreationInformation",
    "TYPO3\\CMS\\Redirects\\Form\\Element\\ShortUrlElement",
    "TYPO3\\CMS\\Redirects\\Form\\FieldControl\\ShortUrlGenerator",
    "TYPO3\\CMS\\Redirects\\FormDataProvider\\QrCodeSourceHostDataProvider",
    "TYPO3\\CMS\\Redirects\\FormDataProvider\\ShortUrlDataProvider",
    "TYPO3\\CMS\\Redirects\\FormDataProvider\\ValuePickerItemDataProvider",
    "TYPO3\\CMS\\Redirects\\Hooks\\DataHandlerCacheFlushingHook",
    "TYPO3\\CMS\\Redirects\\Hooks\\DataHandlerPermissionGuardHook",
    "TYPO3\\CMS\\Redirects\\Hooks\\DataHandlerShadowedRedirectHook",
    "TYPO3\\CMS\\Redirects\\Hooks\\DataHandlerSlugUpdateHook",
    "TYPO3\\CMS\\Redirects\\Hooks\\HandleNewQrCodeRecord",
    "TYPO3\\CMS\\Redirects\\Hooks\\HandleNewShortUrlRecord",
];

/// Hooks of the system extensions that could refuse a change, but only add values or react to it.
const WITHOUT_CHECK: [&str; 4] = [
    "TYPO3\\CMS\\Dashboard\\Persistence\\DashboardCreationEnricher",
    "TYPO3\\CMS\\Opendocs\\EventListener\\TrackOpenDocumentsEventListener",
    "TYPO3\\CMS\\SysNote\\Persistence\\NoteCreationEnricher",
    "TYPO3\\CMS\\Webhooks\\Listener\\PageModificationListener",
];

/// The extensions whose middlewares are Rust code.
const IMPLEMENTED_MIDDLEWARES: [&str; 4] = ["core", "backend", "frontend", "redirects"];

/// Hooks in `SC_OPTIONS` that decide about access or may refuse a change.
const CHECKS: [(&str, &str); 9] = [
    ("t3lib/class.t3lib_tcemain.php", "processDatamapClass"),
    ("t3lib/class.t3lib_tcemain.php", "processCmdmapClass"),
    ("t3lib/class.t3lib_tcemain.php", "checkModifyAccessList"),
    (
        "TYPO3\\CMS\\Core\\Utility\\GeneralUtility",
        "moveUploadedFile",
    ),
    (
        "t3lib/class.t3lib_userauthgroup.php",
        "recordEditAccessInternals",
    ),
    ("t3lib/class.t3lib_userauthgroup.php", "getPagePermsClause"),
    ("t3lib/class.t3lib_userauthgroup.php", "calcPerms"),
    ("t3lib/class.t3lib_userauth.php", "postUserLookUp"),
    ("setup", "accessLevelCheck"),
];

/// Where the class is in an entry of a registry.
enum Class {
    Key,
    Value,
    /// Below this key of the entry
    At(&'static str),
}

/// Registries besides `SC_OPTIONS`. `*` stands for any key, the last one for the entries.
const REGISTRIES: [(&[&str], Class, &str); 28] = [
    (
        &["SYS", "Objects", "*"],
        Class::At("className"),
        "replacement of a class (XCLASS)",
    ),
    (
        &["SYS", "fal", "defaultFilterCallbacks", "*"],
        Class::At("0"),
        "file filter",
    ),
    (
        &["SYS", "formEngine", "nodeRegistry", "*"],
        Class::At("class"),
        FORM_NODE,
    ),
    (
        &["SYS", "formEngine", "nodeResolver", "*"],
        Class::At("class"),
        "FormEngine node resolver",
    ),
    (
        &["SYS", "formEngine", "formDataGroup", "*", "*"],
        Class::Key,
        FORM_DATA_PROVIDER,
    ),
    (
        &["SYS", "passwordPolicies", "*", "validators", "*"],
        Class::Key,
        "password validator",
    ),
    (
        &["SYS", "passwordPolicies", "*", "generator"],
        Class::At("className"),
        "password generator",
    ),
    (
        &["SYS", "availablePasswordHashAlgorithms", "*"],
        Class::Value,
        "password hash algorithm",
    ),
    (
        &["SYS", "session", "*"],
        Class::At("backend"),
        "session storage",
    ),
    (
        &["SYS", "htmlSanitizer", "*"],
        Class::Value,
        "HTML sanitizer",
    ),
    (&["SYS", "linkHandler", "*"], Class::Value, "link handler"),
    (
        &["SYS", "routing", "enhancers", "*"],
        Class::Value,
        "route enhancer",
    ),
    (
        &["SYS", "routing", "aspects", "*"],
        Class::Value,
        "route aspect",
    ),
    (
        &["SYS", "fal", "registeredDrivers", "*"],
        Class::At("class"),
        "file storage driver",
    ),
    (
        &["SYS", "fal", "registeredCollections", "*"],
        Class::Value,
        "file collection",
    ),
    (
        &["SYS", "fal", "processors", "*"],
        Class::At("className"),
        "file processor",
    ),
    (
        &["SYS", "fal", "processingTaskTypes", "*"],
        Class::Value,
        "file processing task",
    ),
    (
        &["SYS", "fal", "onlineMediaHelpers", "*"],
        Class::Value,
        "online media helper",
    ),
    (
        &["SYS", "fluid", "preProcessors", "*"],
        Class::Value,
        "Fluid preprocessor",
    ),
    (
        &["SYS", "fluid", "expressionNodeTypes", "*"],
        Class::Value,
        "Fluid expression",
    ),
    (
        &["SYS", "yamlLoader", "placeholderProcessors", "*"],
        Class::Key,
        "YAML placeholder",
    ),
    (
        &["EXTCONF", "backend", "loginProviders", "*"],
        Class::At("provider"),
        "login provider",
    ),
    (&["FE", "eID_include", "*"], Class::Value, "eID script"),
    (
        &["FE", "typolinkBuilder", "*"],
        Class::Value,
        "link builder",
    ),
    (&["LANG", "loader", "*"], Class::Value, "loader of labels"),
    (
        &["DB", "globalDriverMiddlewares", "*"],
        Class::At("target"),
        "database middleware",
    ),
    (
        &["DB", "Connections", "*", "driverMiddlewares", "*"],
        Class::At("target"),
        "database middleware",
    ),
    (&["MAIL", "validators", "*"], Class::Value, "mail validator"),
];

/// A class at one place of `TYPO3_CONF_VARS`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Found {
    path: String,
    kind: String,
    class: String,
    is_check: bool,
}

impl Found {
    fn new(path: &[String], kind: &str, class: &str, is_check: bool) -> Option<Self> {
        let class = class.trim_start_matches('\\');
        let class = class.split("->").next().unwrap_or_default();
        let class = class.split("::").next().unwrap_or_default();
        (!class.is_empty()).then(|| Self {
            path: path.join("/"),
            kind: kind.to_string(),
            class: class.to_string(),
            is_check: is_check && !WITHOUT_CHECK.contains(&class),
        })
    }

    fn is_called(&self) -> bool {
        IMPLEMENTED.contains(&self.class.as_str())
    }

    pub(crate) fn registration(&self, extension: &str) -> Registration {
        Registration {
            extension: extension.to_string(),
            kind: self.kind.clone(),
            class: self.class.clone(),
            is_check: self.is_check,
            holds: Vec::new(),
        }
    }
}

/// All classes registered in `TYPO3_CONF_VARS`.
pub(crate) fn find(conf: &Array) -> Vec<Found> {
    let mut found = Vec::new();
    if let Some(Value::Array(areas)) = conf.get("SC_OPTIONS") {
        for (area, hooks) in areas.iter() {
            for (hook, value) in hooks.as_array().into_iter().flat_map(Array::iter) {
                let (area, hook) = (area.to_php_string(), hook.to_php_string());
                find_hooks(&area, &hook, value, &mut found);
            }
        }
    }
    for (pattern, class, kind) in REGISTRIES {
        // A filter decides which files a user sees
        let is_check = pattern.contains(&"defaultFilterCallbacks");
        find_entries(conf, pattern, &mut Vec::new(), &mut |path, value| {
            let name = match class {
                Class::Key => path.last().cloned(),
                Class::Value => value.as_str().map(str::to_string),
                Class::At(key) => value.get(key).and_then(Value::as_str).map(str::to_string),
            };
            found.extend(name.and_then(|name| Found::new(path, kind, &name, is_check)));
        });
    }
    if let Some(log) = conf.get("LOG") {
        find_log_writers(log, &mut vec!["LOG".to_string()], &mut found);
    }
    found
}

fn find_hooks(area: &str, hook: &str, value: &Value, found: &mut Vec<Found>) {
    let mut path = vec!["SC_OPTIONS".to_string(), area.to_string(), hook.to_string()];
    let (kind, has_class_as_key) = match (area, hook) {
        // Names of PHP modules
        (_, "requiredPhpModules") => return,
        ("tce", "formevals") => ("evaluation of a field".to_string(), true),
        ("scheduler", "tasks") => ("scheduler task".to_string(), true),
        _ => (hook_kind(area, hook), false),
    };
    let is_check = CHECKS.contains(&(area, hook));
    if has_class_as_key {
        for key in value.as_array().into_iter().flat_map(Array::keys) {
            found.extend(Found::new(&path, &kind, &key.to_php_string(), is_check));
        }
        return;
    }
    fn walk(value: &Value, path: &mut Vec<String>, add: &mut dyn FnMut(&[String], &str)) {
        match value {
            Value::String(class) => add(path, class),
            Value::Array(entries) => {
                for (key, value) in entries.iter() {
                    path.push(key.to_php_string());
                    walk(value, path, add);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    walk(value, &mut path, &mut |path, class| {
        found.extend(Found::new(path, &kind, class, is_check));
    });
}

/// Calls the function for each value whose path matches the pattern.
fn find_entries(
    array: &Array,
    pattern: &[&str],
    path: &mut Vec<String>,
    function: &mut dyn FnMut(&[String], &Value),
) {
    let Some((first, rest)) = pattern.split_first() else {
        return;
    };
    for (key, value) in array.iter() {
        let key = key.to_php_string();
        if *first != "*" && *first != key {
            continue;
        }
        path.push(key);
        match value {
            _ if rest.is_empty() => function(path, value),
            Value::Array(nested) => find_entries(nested, rest, path, function),
            _ => {}
        }
        path.pop();
    }
}

/// `writerConfiguration` and `processorConfiguration` below any namespace: level => class => options.
fn find_log_writers(value: &Value, path: &mut Vec<String>, found: &mut Vec<Found>) {
    for (key, value) in value.as_array().into_iter().flat_map(Array::iter) {
        let key = key.to_php_string();
        path.push(key.clone());
        if ["writerConfiguration", "processorConfiguration"].contains(&key.as_str()) {
            for (level, classes) in value.as_array().into_iter().flat_map(Array::iter) {
                path.push(level.to_php_string());
                for class in classes.as_array().into_iter().flat_map(Array::keys) {
                    found.extend(Found::new(
                        path,
                        "log writer",
                        &class.to_php_string(),
                        false,
                    ));
                }
                path.pop();
            }
        } else {
            find_log_writers(value, path, found);
        }
        path.pop();
    }
}

/// Which extension registered what, recorded while the configuration is computed.
#[derive(Debug, Clone, Default)]
pub struct Origins {
    found: Vec<(Found, Option<String>)>,
}

impl Origins {
    /// Notes the registrations that are new since the last call; without a source they belong to
    /// the default configuration.
    pub(crate) fn update(&mut self, conf: &Array, source: Option<&str>) {
        let previous = std::mem::take(&mut self.found);
        self.found = find(conf)
            .into_iter()
            .map(|found| {
                let known = previous.iter().find(|(known, _)| *known == found);
                let source = match known {
                    Some((_, source)) => source.clone(),
                    None => source.map(str::to_string),
                };
                (found, source)
            })
            .collect();
    }
}

/// The registrations of the extensions no Rust code calls, those that take part in permissions
/// first. System extensions are included with what is missing in Rust.
///
/// Event listeners are not known, as they are only in PHP and `Services.yaml`; `typo3-rust convert`
/// lists them, see [`crate::listeners`]. Neither are the controllers of plugins and modules, which answer with an error.
pub fn registrations(
    packages: &[Package],
    localconf: &Localconf,
) -> Result<Vec<Registration>, Error> {
    let defaults: Vec<&str> = localconf
        .origins
        .found
        .iter()
        .filter(|(_, source)| source.is_none())
        .map(|(found, _)| found.class.as_str())
        .collect();
    let mut result: Vec<Registration> = localconf
        .origins
        .found
        .iter()
        .filter(|(found, _)| !found.is_called() && !defaults.contains(&found.class.as_str()))
        .filter_map(|(found, source)| Some(found.registration(source.as_deref()?)))
        .collect();
    result.extend(services(&localconf.services));
    let mut files = Vec::new();
    for package in packages {
        if let Some(file) = load(package, "Configuration/RequestMiddlewares")? {
            files.push((package.key.as_str(), file));
        }
    }
    result.extend(middlewares(&files));
    if packages.iter().any(|package| package.key == "scheduler") {
        for package in packages {
            for name in list(package, "Configuration/TCA/Overrides")? {
                if let Some(operations) = load(package, &name)? {
                    find_tasks(&package.key, &operations, &mut result);
                }
            }
        }
    }
    result.sort_by_key(|registration| !registration.is_check);
    Ok(result)
}

/// The same for a single extension from its files, whatever their conditions say.
pub fn registrations_of(
    extension: &str,
    localconf: Option<&Value>,
    request_middlewares: Option<&Value>,
    tca_overrides: &[Value],
) -> Vec<Registration> {
    let mut registered = Localconf::default();
    if let Some(operations) = localconf {
        apply_all(operations, &mut registered);
    }
    let mut result: Vec<Registration> = find(&registered.conf)
        .iter()
        .filter(|found| !found.is_called())
        .map(|found| found.registration(extension))
        .collect();
    result.extend(services(&registered.services));
    if let Some(file) = request_middlewares {
        result.extend(middlewares(&[(extension, file.clone())]));
    }
    for operations in tca_overrides {
        find_tasks(extension, operations, &mut result);
    }
    result.sort_by_key(|registration| !registration.is_check);
    result
}

/// Applies the operations that can register something, in all branches.
fn apply_all(operations: &Value, localconf: &mut Localconf) {
    for operation in operations.as_array().into_iter().flat_map(Array::values) {
        for (name, argument) in operation.as_array().into_iter().flat_map(Array::iter) {
            let name = name.to_php_string();
            if name == "operations" || name == "else" {
                apply_all(argument, localconf);
                continue;
            }
            if name == "addService" {
                let get = |name: &str| {
                    argument
                        .get(name)
                        .map_or(String::new(), Value::to_php_string)
                };
                let mut info = Array::new();
                if let Some(Value::Array(given)) = argument.get("info") {
                    info = given.clone();
                }
                info.insert("extKey", get("extKey").into());
                let path = [get("serviceType"), get("serviceKey")].map(Key::from);
                if let Ok(service) = entry(&mut localconf.services, &path) {
                    *service = info.into();
                }
                continue;
            }
            let (Some(Value::Array(path)), Some(value)) =
                (argument.get("path"), argument.get("value"))
            else {
                continue;
            };
            let lists = value.as_array().and_then(|value| value.iter().next());
            let joined = lists.is_some_and(|(name, _)| name.to_php_string() == "$arrayMerge");
            let value = &without_references(value);
            let path: Vec<Key> = path
                .values()
                .map(|key| Key::from(key.to_php_string()))
                .collect();
            // Another branch may have written another type, which is replaced then
            match name.as_str() {
                "append" => {
                    if let Ok(list) = entry(&mut localconf.conf, &path).and_then(writable) {
                        list.push(value.clone());
                    }
                }
                "merge" if path.is_empty() => {
                    if let Value::Array(value) = value {
                        replace_recursive(&mut localconf.conf, value);
                    }
                }
                "set" | "setIfEmpty" | "merge" => {
                    if let Ok(target) = entry(&mut localconf.conf, &path) {
                        match (target, value) {
                            // Entries without a name do not replace those of another statement
                            (Value::Array(target), Value::Array(value)) if joined => {
                                *target = crate::array::merge(target, value);
                            }
                            (Value::Array(target), Value::Array(value)) => {
                                replace_recursive(target, value);
                            }
                            (target, value) => *target = value.clone(),
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// A value without `$get` and `$unfinished`, with both values of an `$if` and all lists of a function.
fn without_references(value: &Value) -> Value {
    let Value::Array(array) = value else {
        return value.clone();
    };
    if array.contains_key("$get") || array.contains_key("$unfinished") {
        return Value::Null;
    }
    if let Some(choice) = array.get("$if") {
        let both = ["then", "else"]
            .into_iter()
            .filter_map(|name| choice.get(name));
        return Value::Array(Array::list(both.map(without_references)));
    }
    if is_computed(array)
        && let Some((name, Value::Array(lists))) = array.iter().next()
    {
        let lists = lists.values().map(without_references);
        let lists: Vec<Array> = lists.filter_map(|list| list.as_array().cloned()).collect();
        return join(&name.to_php_string(), &lists)
            .unwrap_or_default()
            .into();
    }
    let entries = array.iter();
    Value::Array(
        entries
            .map(|(key, value)| (key.clone(), without_references(value)))
            .collect(),
    )
}

/// The types of scheduler tasks an extension adds to the TCA.
fn find_tasks(extension: &str, operations: &Value, result: &mut Vec<Registration>) {
    for operation in operations.as_array().into_iter().flat_map(Array::values) {
        for nested in ["operations", "else"] {
            if let Some(operations) = operation.get(nested) {
                find_tasks(extension, operations, result);
            }
        }
        if let Some(record_type) = operation.get("addRecordType")
            && record_type.get("table").and_then(Value::as_str) == Some("tx_scheduler_task")
            && let Some(item) = record_type.get("item")
            && let Some(class) = item.get("value").and_then(Value::as_str)
            && let Some(found) = Found::new(&[], "scheduler task", class, false)
        {
            result.push(found.registration(extension));
        }
    }
}

fn services(services: &Array) -> Vec<Registration> {
    let mut result = Vec::new();
    for (kind, services) in services.iter() {
        let kind = kind.to_php_string();
        for service in services.as_array().into_iter().flat_map(Array::values) {
            let get = |name: &str| {
                service
                    .get(name)
                    .map_or(String::new(), Value::to_php_string)
            };
            let label = format!("service of type {kind}");
            let found = Found::new(&[], &label, &get("className"), kind == "auth");
            result.extend(
                found
                    .filter(|found| !found.is_called())
                    .map(|found| found.registration(&get("extKey"))),
            );
        }
    }
    result
}

/// The middlewares of extensions; a later file may replace or disable those of an earlier one.
fn middlewares(files: &[(&str, Value)]) -> Vec<Registration> {
    let mut merged = Array::new();
    let mut origins: Vec<(String, &str)> = Vec::new();
    let mut implemented: Vec<String> = Vec::new();
    for (extension, file) in files {
        let Value::Array(stacks) = file else { continue };
        replace_recursive(&mut merged, stacks);
        for (stack, entries) in stacks.iter() {
            for (identifier, middleware) in entries.as_array().into_iter().flat_map(Array::iter) {
                let Some(target) = middleware.get("target").map(Value::to_php_string) else {
                    continue;
                };
                if IMPLEMENTED_MIDDLEWARES.contains(extension) {
                    implemented.push(target);
                }
                let id = format!("{}/{}", stack.to_php_string(), identifier.to_php_string());
                origins.retain(|(known, _)| *known != id);
                origins.push((id, extension));
            }
        }
    }
    let mut result = Vec::new();
    for (stack, entries) in merged.iter() {
        let stack = stack.to_php_string();
        for (identifier, middleware) in entries.as_array().into_iter().flat_map(Array::iter) {
            let id = format!("{stack}/{}", identifier.to_php_string());
            let target = middleware
                .get("target")
                .map_or(String::new(), Value::to_php_string);
            if middleware.get("disabled") == Some(&Value::Bool(true))
                || implemented.contains(&target)
            {
                continue;
            }
            if let Some((_, extension)) = origins.iter().find(|(known, _)| *known == id)
                && let Some(found) =
                    Found::new(&[], &format!("middleware ({stack})"), &target, false)
            {
                result.push(found.registration(extension));
            }
        }
    }
    result
}
