//! Backend modules: `ModuleFactory`, `ModuleRegistry` (ordering, hierarchy, aliases),
//! `ModuleProvider` with the access gates of `admin`, `user` and `systemMaintainer` modules,
//! and `MenuModule`, from the module configurations of the packages
//! (`Configuration/Backend/Modules.php`).

use indexmap::IndexMap;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Key, Value};
use typo3_routing::PathPattern;

use crate::event::BeforeModuleCreationEvent;
use crate::php::{key_string, to_string};

/// `Module`/`ExtbaseModule` as far as the menus and access checks read it.
#[derive(Debug, Clone)]
pub struct Module {
    pub identifier: String,
    pub path: String,
    icon_identifier: String,
    pub title: String,
    pub description: String,
    pub short_description: String,
    /// `getPosition()`: "before"/"after" with a module identifier or "*".
    pub position: Array,
    pub appearance: Array,
    pub access: String,
    pub workspace_access: String,
    /// The configured parent identifier (`getParentIdentifier()`).
    pub parent: String,
    pub standalone: bool,
    pub component: String,
    navigation_component: String,
    pub default_module_data: Array,
    pub aliases: Vec<String>,
    inherit_navigation_component: bool,
    pub show_submodule_overview: bool,
    /// `ExtbaseModule::getExtensionName()`, empty for other modules.
    pub extension_name: String,
    /// `ExtbaseModule::getControllerActions()`.
    pub controller_actions: Array,
    package_name: String,
    /// The routes of a module without `controllerActions`.
    routes: Array,
    /// Options all routes of the module have.
    route_options: Array,
}

/// `ExtbaseModule::sanitizeExtensionName()`: "blog_example" becomes "BlogExample".
fn extension_name(name: &str) -> String {
    name.split(['_', ' '])
        .map(|word| {
            String::from_utf8_lossy(&typo3_php::string::ucfirst(word.as_bytes())).into_owned()
        })
        .collect()
}

/// `ExtbaseModule::sanitizeControllerActions()`.
fn controller_actions(configuration: &Array) -> Array {
    configuration
        .iter()
        .map(|(class, actions)| {
            let class = key_string(class);
            let actions = match actions {
                Value::Array(actions) => actions.clone(),
                actions => {
                    typo3_backend_utility::php::trim_explode(",", &to_string(actions), false)
                        .into_iter()
                        .collect()
                }
            };
            let alias = typo3_extbase::mvc::extension_service::controller_alias(&class);
            let controller: Array = [
                ("actions", Value::Array(actions)),
                ("alias", Value::from(alias)),
                ("className", Value::from(class.as_str())),
            ]
            .into_iter()
            .collect();
            (class, controller)
        })
        .collect()
}

impl Module {
    /// `BaseModule::createFromConfiguration()` after `ModuleFactory::sanitizeConfiguration()`.
    fn from_configuration(identifier: &str, configuration: &Array) -> Self {
        let get = |name: &str| configuration.get(&Key::from(name));
        let truthy_string = |name: &str| get(name).filter(|v| v.to_bool()).map(to_string);
        let path = match get("path").filter(|v| v.to_bool()) {
            Some(path) => to_string(path),
            None => format!("/module/{}", identifier.replace('_', "/").trim_matches('/')),
        };
        let mut icon_identifier = truthy_string("iconIdentifier").unwrap_or_default();
        if get("icon").is_some_and(Value::to_bool) {
            icon_identifier = format!("module-{identifier}");
        }
        let (title, description, short_description) = match get("labels") {
            Some(Value::Array(labels)) => {
                let label = |name: &str| {
                    labels
                        .get(&Key::from(name))
                        .map(to_string)
                        .unwrap_or_default()
                };
                (
                    label("title"),
                    label("description"),
                    label("shortDescription"),
                )
            }
            Some(labels) => {
                let labels = to_string(labels);
                if labels.starts_with("LLL:") {
                    (
                        format!("{labels}:mlang_tabs_tab"),
                        format!("{labels}:mlang_labels_tabdescr"),
                        format!("{labels}:mlang_labels_tablabel"),
                    )
                } else if !labels.contains(':') && labels.contains('.') {
                    (
                        format!("{labels}:title"),
                        format!("{labels}:description"),
                        format!("{labels}:short_description"),
                    )
                } else {
                    Default::default()
                }
            }
            None => Default::default(),
        };
        let mut position = Array::new();
        if let Some(Value::Array(configured)) = get("position") {
            let has = |word: &str| {
                configured
                    .values()
                    .any(|value| matches!(value, Value::String(s) if s == word.as_bytes()))
            };
            position = if has("top") {
                [("before", "*")].into_iter().collect()
            } else if has("bottom") {
                [("after", "*")].into_iter().collect()
            } else {
                configured.clone()
            };
        }
        let array = |name: &str| match get(name) {
            Some(Value::Array(array)) => array.clone(),
            _ => Array::new(),
        };
        let navigation_component = match get("navigationComponent") {
            Some(value) if !value.is_null() => to_string(value),
            _ => match get("navigationComponentId") {
                Some(value) if !value.is_null() => to_string(value),
                _ => String::new(),
            },
        };
        let is_extbase = matches!(get("controllerActions"), Some(Value::Array(_)));
        let default = |value: &str| {
            if is_extbase {
                value.to_string()
            } else {
                String::new()
            }
        };
        Self {
            identifier: identifier.to_string(),
            path: format!("/{}", path.trim_start_matches('/')),
            icon_identifier,
            title,
            description,
            short_description,
            position,
            appearance: array("appearance"),
            access: truthy_string("access").unwrap_or_else(|| default("admin")),
            workspace_access: truthy_string("workspaces").unwrap_or_default(),
            parent: truthy_string("parent").unwrap_or_else(|| default("content")),
            standalone: get("standalone").is_some_and(Value::to_bool),
            component: truthy_string("component")
                .unwrap_or_else(|| "@typo3/backend/module/iframe".into()),
            navigation_component,
            default_module_data: array("moduleData"),
            aliases: array("aliases").values().map(to_string).collect(),
            inherit_navigation_component: get("inheritNavigationComponentFromMainModule")
                .filter(|value| !value.is_null())
                .is_none_or(Value::to_bool),
            show_submodule_overview: get("showSubmoduleOverview")
                .filter(|value| !value.is_null())
                .is_some_and(Value::to_bool),
            extension_name: get("extensionName")
                .map(|name| extension_name(&to_string(name)))
                .unwrap_or_default(),
            controller_actions: controller_actions(&array("controllerActions")),
            package_name: get("packageName").map(to_string).unwrap_or_default(),
            routes: array("routes"),
            route_options: array("routeOptions"),
        }
    }

    /// `getAppearance()[$name]` as boolean.
    pub fn appearance_flag(&self, name: &str, default: bool) -> bool {
        self.appearance
            .get(&Key::from(name))
            .filter(|value| !value.is_null())
            .map_or(default, Value::to_bool)
    }
}

/// `ModuleRegistry` with the modules in menu order and their hierarchy.
pub struct ModuleRegistry {
    modules: IndexMap<String, Module>,
    /// The identifiers of the registered modules in their flat order.
    order: Vec<String>,
    parents: IndexMap<String, String>,
    sub_modules: IndexMap<String, Vec<String>>,
    aliases: IndexMap<String, String>,
}

impl ModuleRegistry {
    /// The registry of the merged `Modules.php` configurations (package order).
    pub fn new(configurations: &[(String, Array)]) -> Self {
        Self::of_adapted(&adapt_alias_mapping(configurations))
    }

    /// The registry with the listeners of `BeforeModuleCreationEvent`.
    pub(crate) fn with_events(
        configurations: &[(String, Array)],
        events: &typo3_core::Events,
    ) -> Result<Self, crate::Error> {
        let mut configurations = adapt_alias_mapping(configurations);
        for (identifier, configuration) in &mut configurations {
            let event = events.dispatch(|| BeforeModuleCreationEvent {
                identifier: identifier.clone(),
                configuration: configuration.clone(),
            })?;
            if let Some(event) = event {
                *configuration = event.configuration;
            }
        }
        Ok(Self::of_adapted(&configurations))
    }

    fn of_adapted(configurations: &[(String, Array)]) -> Self {
        let mut modules: IndexMap<String, Module> = IndexMap::new();
        for (identifier, configuration) in configurations {
            modules.insert(
                identifier.clone(),
                Module::from_configuration(identifier, configuration),
            );
        }
        let mut registry = Self {
            modules,
            order: Vec::new(),
            parents: IndexMap::new(),
            sub_modules: IndexMap::new(),
            aliases: IndexMap::new(),
        };
        registry.apply_hierarchy();
        for identifier in &registry.order {
            for alias in &registry.modules[identifier].aliases {
                registry.aliases.insert(alias.clone(), identifier.clone());
            }
        }
        registry
    }

    /// `applyHierarchy()`.
    fn apply_hierarchy(&mut self) {
        let identifiers: Vec<String> = self.modules.keys().cloned().collect();
        for identifier in &identifiers {
            let children: Vec<String> = identifiers
                .iter()
                .filter(|child| self.modules[*child].parent == *identifier)
                .cloned()
                .collect();
            if children.is_empty() {
                continue;
            }
            let sorted = self.apply_sorting(&children);
            for child in &sorted {
                self.parents.insert(child.clone(), identifier.clone());
            }
            self.sub_modules.insert(identifier.clone(), sorted);
        }
        // promoteSingleSubmodulesToStandalone()
        let mut remaining = identifiers.clone();
        for identifier in &identifiers {
            if self.parents.contains_key(identifier) {
                continue;
            }
            let module = &self.modules[identifier];
            if module.standalone
                || !module.appearance_flag("promotesSingleSubmoduleToStandalone", false)
            {
                continue;
            }
            let children = self
                .sub_modules
                .get(identifier)
                .cloned()
                .unwrap_or_default();
            if children.len() != 1 {
                continue;
            }
            let parent = self.modules[identifier].clone();
            let child = &children[0];
            self.parents.shift_remove(child);
            let navigation = self.navigation_component(child);
            let promoted = self.modules.get_mut(child).expect("sub module");
            promoted.standalone = true;
            promoted.parent = String::new();
            if navigation.is_empty() {
                promoted.navigation_component = parent.navigation_component.clone();
            }
            if promoted.position.is_empty() {
                promoted.position = parent.position.clone();
            }
            promoted.aliases.extend(parent.aliases.iter().cloned());
            remaining.retain(|id| id != identifier);
        }
        let top_level: Vec<String> = remaining
            .into_iter()
            .filter(|id| !self.parents.contains_key(id) || self.modules[id].standalone)
            .collect();
        let sorted = self.apply_sorting(&top_level);
        let mut flat = Vec::new();
        self.flatten(&sorted, &mut flat);
        self.order = flat;
    }

    fn flatten(&self, identifiers: &[String], flat: &mut Vec<String>) {
        for identifier in identifiers {
            // an existing array key keeps its position
            if !flat.contains(identifier) {
                flat.push(identifier.clone());
            }
            if let Some(children) = self.sub_modules.get(identifier) {
                let children = children.clone();
                self.flatten(&children, flat);
            }
        }
    }

    /// `applySorting()` of one level.
    fn apply_sorting(&self, identifiers: &[String]) -> Vec<String> {
        let mut before: IndexMap<&str, Vec<String>> = IndexMap::new();
        let mut after: IndexMap<&str, Vec<String>> = IndexMap::new();
        for identifier in identifiers {
            before.insert(identifier, Vec::new());
            after.insert(identifier, Vec::new());
        }
        let mut high = Vec::new();
        let mut low = Vec::new();
        let position_value = |module: &Module, key: &str| {
            module
                .position
                .get(&Key::from(key))
                .filter(|value| value.to_bool())
                .map(to_string)
        };
        for identifier in identifiers {
            let module = &self.modules[identifier];
            if let Some(target) = position_value(module, "before") {
                if target == "*" {
                    high.push(identifier.clone());
                } else if identifiers.contains(&target) {
                    before
                        .get_mut(target.as_str())
                        .expect("module of this level")
                        .push(identifier.clone());
                    after
                        .get_mut(identifier.as_str())
                        .expect("module of this level")
                        .push(target.clone());
                }
            } else if let Some(target) = position_value(module, "after") {
                if target == "*" {
                    low.push(identifier.clone());
                } else if identifiers.contains(&target) {
                    before
                        .get_mut(identifier.as_str())
                        .expect("module of this level")
                        .push(target.clone());
                    after
                        .get_mut(target.as_str())
                        .expect("module of this level")
                        .push(identifier.clone());
                }
            }
        }
        let mut ordered = Vec::new();
        populate_orderings(&high, &before, &after, &mut ordered);
        populate_orderings(&low, &before, &after, &mut ordered);
        populate_orderings(identifiers, &before, &after, &mut ordered);
        // Moving the low priority modules to the end appends duplicates, which array_flip()
        // leaves at their first position: the order is the one built above.
        ordered.retain(|id| identifiers.contains(id));
        ordered
    }

    /// The effective navigation component (`getNavigationComponent()`).
    pub fn navigation_component(&self, identifier: &str) -> String {
        let module = &self.modules[identifier];
        if module.inherit_navigation_component
            && let Some(parent) = self.parent(identifier)
        {
            let inherited = self.navigation_component(parent);
            if !inherited.is_empty() {
                return inherited;
            }
            return module.navigation_component.clone();
        }
        module.navigation_component.clone()
    }

    /// `getIconIdentifier()`: the parent's icon for modules without one.
    pub fn icon_identifier(&self, identifier: &str) -> String {
        let module = &self.modules[identifier];
        if module.icon_identifier.is_empty()
            && let Some(parent) = self.parent(identifier)
        {
            return self.icon_identifier(parent);
        }
        module.icon_identifier.clone()
    }

    /// The parent module (`getParentModule()`).
    pub fn parent(&self, identifier: &str) -> Option<&str> {
        self.parents.get(identifier).map(String::as_str)
    }

    /// The sub modules in order (`getSubModules()`), before access filtering.
    pub fn sub_modules(&self, identifier: &str) -> &[String] {
        self.sub_modules
            .get(identifier)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// `hasModule()`: registered under its identifier or an alias.
    pub fn has_module(&self, identifier: &str) -> bool {
        self.order.iter().any(|id| id == identifier) || self.aliases.contains_key(identifier)
    }

    /// `getModule()` with aliases resolved.
    pub fn module(&self, identifier: &str) -> Option<&Module> {
        let identifier = self
            .aliases
            .get(identifier)
            .map(String::as_str)
            .unwrap_or(identifier);
        self.order
            .iter()
            .any(|id| id == identifier)
            .then(|| &self.modules[identifier])
    }

    /// `getModules()`: all modules in their flat order.
    pub fn modules(&self) -> impl Iterator<Item = &Module> {
        self.order
            .iter()
            .map(|identifier| &self.modules[identifier])
    }

    /// `registerRoutesForModules()`: adds the routes of the modules to those of the packages,
    /// identifier => path, methods, defaults and options.
    pub fn add_routes(&self, routes: &mut Array) -> Result<(), crate::Error> {
        for module in self.modules() {
            if self.parent(&module.identifier).is_none() && !module.standalone {
                continue;
            }
            let options = self.default_route_options(module)?;
            let (default, others): (Vec<_>, Vec<_>) = options
                .iter()
                .partition(|(identifier, _)| **identifier == Key::from("_default"));
            for (identifier, options) in default.into_iter().chain(others) {
                let Value::Array(options) = options else {
                    continue;
                };
                let identifier = key_string(identifier);
                let is_default = identifier == "_default";
                let (identifier, path) = if is_default {
                    (module.identifier.clone(), module.path.clone())
                } else {
                    let path = match options.get(&Key::from("path")).filter(|v| v.to_bool()) {
                        Some(path) => to_string(path),
                        None => format!("/{identifier}"),
                    };
                    (format!("{}.{identifier}", module.identifier), path)
                };
                // Upstream does not pass the requirements of the other routes to Symfony
                let requirements = match options.get(&Key::from("requirements")) {
                    Some(Value::Array(requirements)) if is_default => requirements
                        .iter()
                        .map(|(name, regex)| (key_string(name), to_string(regex)))
                        .collect(),
                    _ => Default::default(),
                };
                let utf8 = options.get(&Key::from("utf8")).is_some_and(Value::to_bool);
                let pattern = PathPattern::new(&path, Default::default(), &requirements, utf8)
                    .and_then(|pattern| match is_default {
                        true => Ok(pattern),
                        false => pattern.prefixed(&module.path),
                    })
                    .map_err(|error| {
                        crate::Error::exception(
                            error.class,
                            error.code,
                            format!("the route \"{identifier}\": {}", error.message),
                        )
                    })?;
                let methods: Array = match options.get(&Key::from("methods")) {
                    Some(Value::Array(methods)) => methods
                        .values()
                        .map(|method| Value::from(to_string(method).to_ascii_uppercase()))
                        .collect(),
                    Some(Value::Null) | None => Array::new(),
                    Some(method) => [Value::from(to_string(method).to_ascii_uppercase())]
                        .into_iter()
                        .collect(),
                };
                let mut options = options.clone();
                options.remove(&Key::from("path"));
                options.remove(&Key::from("methods"));
                let mut route: Array = [
                    ("path", Value::from(pattern.path())),
                    ("methods", Value::Array(methods)),
                    (
                        "defaults",
                        Value::Array(crate::routing::site_to_php(pattern.defaults())),
                    ),
                    ("options", Value::Array(options)),
                ]
                .into_iter()
                .collect();
                if !pattern.requirements().is_empty() {
                    let requirements = pattern.requirements().iter();
                    let requirements: Array = requirements
                        .map(|(name, regex)| (name.as_str(), regex.as_str()))
                        .collect();
                    route.insert("requirements", requirements);
                }
                // A route that is replaced moves to the end
                routes.remove(&Key::from(identifier.as_str()));
                routes.insert(identifier, route);
            }
        }
        Ok(())
    }

    /// `getDefaultRouteOptions()`: route identifier => options.
    fn default_route_options(&self, module: &Module) -> Result<Array, crate::Error> {
        let options = |route: &Array, additional: &[(&str, &str)]| {
            let module_options: Array = [
                ("module", module.identifier.as_str()),
                ("packageName", module.package_name.as_str()),
                ("access", module.access.as_str()),
            ]
            .into_iter()
            .chain(additional.iter().copied())
            .collect();
            let options = array_replace_recursive(&module.route_options, route);
            Value::Array(array_replace_recursive(&options, &module_options))
        };
        let mut result = Array::new();
        if !module.controller_actions.is_empty() {
            for controller in module.controller_actions.values() {
                let Value::Array(controller) = controller else {
                    continue;
                };
                let alias = controller
                    .get(&Key::from("alias"))
                    .map(to_string)
                    .unwrap_or_default();
                let Some(Value::Array(actions)) = controller.get(&Key::from("actions")) else {
                    continue;
                };
                for action in actions.values().map(to_string) {
                    let additional = [
                        (
                            "target",
                            "TYPO3\\CMS\\Extbase\\Core\\Bootstrap::handleBackendRequest",
                        ),
                        ("controller", alias.as_str()),
                        ("action", action.as_str()),
                    ];
                    if result.is_empty() {
                        result.insert("_default", options(&Array::new(), &additional));
                    }
                    let path = format!("{alias}/{action}");
                    let route = [("path", path.as_str())].into_iter().collect();
                    result.insert(format!("{alias}_{action}"), options(&route, &additional));
                }
            }
        } else if !module.routes.is_empty() {
            for (identifier, route) in module.routes.iter() {
                if let Value::Array(route) = route {
                    result.insert(identifier.clone(), options(route, &[]));
                }
            }
        } else if module.show_submodule_overview {
            let route = [(
                "target",
                "TYPO3\\CMS\\Backend\\Controller\\SubmoduleOverviewController::handleRequest",
            )]
            .into_iter()
            .collect();
            result.insert("_default", options(&route, &[]));
        } else if let Some(sub_module) = self.sub_modules(&module.identifier).first() {
            result = self.default_route_options(&self.modules[sub_module])?;
        }
        if !result.contains_key(&Key::from("_default")) {
            return Err(crate::Error::exception(
                "TYPO3\\CMS\\Backend\\Exception\\NonRoutableModuleException",
                1674063354,
                format!(
                    "No default route could be resolved for module {}",
                    module.identifier
                ),
            ));
        }
        Ok(result)
    }

    /// `getModuleAliases()`.
    pub fn aliases(&self) -> &IndexMap<String, String> {
        &self.aliases
    }
}

/// `ModuleFactory::adaptAliasMappingFromModuleConfiguration()`.
fn adapt_alias_mapping(configurations: &[(String, Array)]) -> Vec<(String, Array)> {
    let mut aliases: IndexMap<String, String> = IndexMap::new();
    for (identifier, configuration) in configurations {
        if let Some(Value::Array(list)) = configuration.get(&Key::from("aliases")) {
            for alias in list.values() {
                aliases.insert(to_string(alias), identifier.clone());
            }
        }
    }
    configurations
        .iter()
        .map(|(identifier, configuration)| {
            let mut configuration = configuration.clone();
            if let Some(parent) = configuration
                .get(&Key::from("parent"))
                .filter(|v| !v.is_null())
                && let Some(target) = aliases.get(&to_string(parent))
            {
                configuration.insert("parent", target.as_str());
            }
            if let Some(Value::Array(mut position)) =
                configuration.get(&Key::from("position")).cloned()
            {
                for key in ["before", "after"] {
                    if let Some(value) = position.get(&Key::from(key)).filter(|v| !v.is_null())
                        && let Some(target) = aliases.get(&to_string(value))
                    {
                        position.insert(key, target.as_str());
                    }
                }
                configuration.insert("position", position);
            }
            (identifier.clone(), configuration)
        })
        .collect()
}

/// `populateOrderingsForDependencies()`.
fn populate_orderings(
    to_add: &[String],
    before: &IndexMap<&str, Vec<String>>,
    after: &IndexMap<&str, Vec<String>>,
    ordered: &mut Vec<String>,
) {
    let empty = Vec::new();
    for identifier in to_add {
        if ordered.contains(identifier) {
            continue;
        }
        for dependant in before.get(identifier.as_str()).unwrap_or(&empty) {
            if ordered.contains(dependant) {
                continue;
            }
            for second in before.get(dependant.as_str()).unwrap_or(&empty) {
                if ordered.contains(second) {
                    continue;
                }
                ordered.push(second.clone());
            }
            ordered.push(dependant.clone());
        }
        ordered.push(identifier.clone());
        for dependant in after.get(identifier.as_str()).unwrap_or(&empty) {
            if ordered.contains(dependant) {
                continue;
            }
            ordered.push(dependant.clone());
            for second in after.get(dependant.as_str()).unwrap_or(&empty) {
                if ordered.contains(second) {
                    continue;
                }
                ordered.push(second.clone());
            }
        }
    }
}

/// The module configurations of the snapshot (`backend.modules`) as PHP arrays.
pub fn configurations_from_array(modules: &Array) -> Vec<(String, Array)> {
    modules
        .iter()
        .filter_map(|(key, value)| match value {
            Value::Array(configuration) => Some((key_string(key), configuration.clone())),
            _ => None,
        })
        .collect()
}

/// `ModuleProvider`: access checks and the modules of the menus for a user.
pub struct ModuleProvider<'r> {
    pub registry: &'r ModuleRegistry,
    /// Whether the workspaces extension is loaded.
    pub workspaces: bool,
}

/// What the access gates read of the user.
pub struct ModuleUser<'u> {
    pub user: &'u typo3_authentication::BackendUser,
    pub is_system_maintainer: bool,
    /// `options.hideModules` of the user TSconfig.
    pub hide_modules: Vec<String>,
    /// `json_decode($user->uc['modulemenu'] ?? '{}', true)`: the collapsed menu groups.
    pub collapsed: Vec<String>,
}

/// `MenuModule`: a module prepared for a menu, with its accessible sub modules.
#[derive(Debug, Clone)]
pub struct MenuModule {
    pub identifier: String,
    pub collapsed: bool,
    pub sub_modules: Vec<MenuModule>,
}

impl<'r> ModuleProvider<'r> {
    /// `accessGranted()`.
    pub fn access_granted(&self, identifier: &str, user: &ModuleUser<'_>) -> bool {
        let Some(module) = self.registry.module(identifier) else {
            return false;
        };
        if self.workspaces {
            let mut workspace_access = module.workspace_access.clone();
            if workspace_access.is_empty()
                && let Some(parent) = self.registry.parent(&module.identifier)
            {
                workspace_access = self.registry.modules[parent].workspace_access.clone();
            }
            let workspace = user.user.workspace;
            if !workspace_access.is_empty() && workspace_access != "*" {
                if (workspace_access == "live" && workspace != 0)
                    || (workspace_access == "offline" && workspace == 0)
                {
                    return false;
                }
            } else if workspace == -99 && workspace_access != "*" {
                return false;
            }
        }
        match module.access.as_str() {
            "" => true,
            "admin" => user.user.is_admin(),
            "systemMaintainer" => user.is_system_maintainer,
            "user" => {
                if user.user.is_admin() || user.user.check("modules", &module.identifier) {
                    return true;
                }
                let alias = self
                    .registry
                    .aliases
                    .iter()
                    .find(|(_, target)| **target == module.identifier)
                    .map(|(alias, _)| alias.clone());
                alias.is_some_and(|alias| user.user.check("modules", &alias))
            }
            _ => false,
        }
    }

    /// The accessible sub modules of a module, recursively (`filterInaccessibleSubModules()`).
    pub(crate) fn accessible_sub_modules(
        &self,
        identifier: &str,
        user: &ModuleUser<'_>,
    ) -> Vec<String> {
        self.registry
            .sub_modules(identifier)
            .iter()
            .filter(|child| self.access_granted(child, user))
            .cloned()
            .collect()
    }

    /// `getModules($user)` grouped: the accessible main modules.
    pub fn modules(&self, user: &ModuleUser<'_>) -> Vec<&'r Module> {
        self.registry
            .modules()
            .filter(|module| self.registry.parent(&module.identifier).is_none())
            .filter(|module| self.access_granted(&module.identifier, user))
            .collect()
    }

    /// `getModules($user, true, false)`: all accessible modules, flat.
    pub fn flat_modules(&self, user: &ModuleUser<'_>) -> Vec<&'r Module> {
        self.registry
            .modules()
            .filter(|module| self.access_granted(&module.identifier, user))
            .collect()
    }

    /// `getModulesForModuleMenu()`.
    pub fn modules_for_module_menu(&self, user: &ModuleUser<'_>) -> Vec<MenuModule> {
        let mut items = Vec::new();
        for module in self.modules(user) {
            let identifier = &module.identifier;
            if user.hide_modules.contains(identifier)
                || !module.appearance_flag("renderInModuleMenu", true)
            {
                continue;
            }
            let mut item = MenuModule {
                identifier: identifier.clone(),
                collapsed: user.collapsed.contains(identifier),
                sub_modules: Vec::new(),
            };
            if module.standalone {
                items.push(item);
                continue;
            }
            self.build_menu_module(&mut item, user, true);
            if !item.sub_modules.is_empty() {
                items.push(item);
            }
        }
        items
    }

    /// `getModuleForMenu()`.
    pub fn module_for_menu(&self, identifier: &str, user: &ModuleUser<'_>) -> Option<MenuModule> {
        if !self.access_granted(identifier, user)
            || user.hide_modules.iter().any(|id| id == identifier)
        {
            return None;
        }
        let module = self.registry.module(identifier)?;
        let mut item = MenuModule {
            identifier: module.identifier.clone(),
            collapsed: false,
            sub_modules: Vec::new(),
        };
        if module.standalone {
            return Some(item);
        }
        self.build_menu_module(&mut item, user, false);
        (!item.sub_modules.is_empty()).then_some(item)
    }

    /// `buildMenuModuleRecursively()`.
    fn build_menu_module(&self, item: &mut MenuModule, user: &ModuleUser<'_>, check_render: bool) {
        for child in self.accessible_sub_modules(&item.identifier, user) {
            let module = &self.registry.modules[&child];
            if user.hide_modules.contains(&child)
                || (check_render && !module.appearance_flag("renderInModuleMenu", true))
            {
                continue;
            }
            if module.appearance_flag("dependsOnSubmodules", false)
                && !self.has_accessible_sub_modules(&child, user, check_render)
            {
                continue;
            }
            let mut sub = MenuModule {
                identifier: child.clone(),
                collapsed: user.collapsed.contains(&child),
                sub_modules: Vec::new(),
            };
            if !self.accessible_sub_modules(&child, user).is_empty() {
                self.build_menu_module(&mut sub, user, check_render);
            }
            item.sub_modules.push(sub);
        }
    }

    /// `hasAccessibleSubModules()`.
    fn has_accessible_sub_modules(
        &self,
        identifier: &str,
        user: &ModuleUser<'_>,
        check_render: bool,
    ) -> bool {
        for child in self.accessible_sub_modules(identifier, user) {
            let module = &self.registry.modules[&child];
            if user.hide_modules.contains(&child)
                || (check_render && !module.appearance_flag("renderInModuleMenu", true))
                || !self.access_granted(&child, user)
            {
                continue;
            }
            if !module.appearance_flag("dependsOnSubmodules", false) {
                return true;
            }
            if self.has_accessible_sub_modules(&child, user, check_render) {
                return true;
            }
        }
        false
    }

    /// `getFirstAccessibleModule()`.
    pub fn first_accessible_module(&self, user: &ModuleUser<'_>) -> Option<&'r Module> {
        self.registry.modules().find(|module| {
            self.access_granted(&module.identifier, user)
                && (module.standalone || self.registry.parent(&module.identifier).is_some())
        })
    }
}
