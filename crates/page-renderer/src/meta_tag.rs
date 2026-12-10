//! `core/Classes/MetaTag`: the manager registry, `GenericMetaTagManager` and the managers
//! extending `AbstractMetaTagManager` (core's Html5/Edge, seo's OpenGraph/TwitterCard).

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_php::{Array, Key, Value};

use crate::DocType;
use crate::error::{Error, Result};
use crate::ordering::order_by_dependencies;
use crate::util::{htmlspecialchars, isset, key_string, to_string, truthy};

pub const GENERIC: &str = "TYPO3\\CMS\\Core\\MetaTag\\GenericMetaTagManager";
pub const HTML5: &str = "TYPO3\\CMS\\Core\\MetaTag\\Html5MetaTagManager";
pub const EDGE: &str = "TYPO3\\CMS\\Core\\MetaTag\\EdgeMetaTagManager";
pub const OPEN_GRAPH: &str = "TYPO3\\CMS\\Seo\\MetaTag\\OpenGraphMetaTagManager";
pub const TWITTER_CARD: &str = "TYPO3\\CMS\\Seo\\MetaTag\\TwitterCardMetaTagManager";

/// A class extending `AbstractMetaTagManager`: its protected configuration properties.
#[derive(Debug, Clone)]
pub struct ManagerClass {
    pub default_name_attribute: String,
    pub default_content_attribute: String,
    pub sub_property_separator: String,
    /// `$handledProperties`: property => ["nameAttribute", "contentAttribute",
    /// "allowMultipleOccurrences", "allowedSubProperties"].
    pub handled_properties: Array,
}

impl ManagerClass {
    pub fn new(default_name_attribute: &str, handled_properties: Array) -> Self {
        Self {
            default_name_attribute: default_name_attribute.into(),
            default_content_attribute: "content".into(),
            sub_property_separator: ":".into(),
            handled_properties,
        }
    }
}

fn array(pairs: Vec<(&str, Value)>) -> Value {
    Value::Array(pairs.into_iter().collect())
}

fn simple(names: &[&str], http_equiv: &[&str]) -> Vec<(String, Value)> {
    names
        .iter()
        .map(|name| {
            let config = if http_equiv.contains(name) {
                vec![("nameAttribute", "http-equiv".into())]
            } else {
                vec![]
            };
            (name.to_string(), array(config))
        })
        .collect()
}

fn sub_properties(names: &[&str], multiple: &[&str]) -> Value {
    array(
        names
            .iter()
            .map(|name| {
                let config = if multiple.contains(name) {
                    vec![("allowMultipleOccurrences", true.into())]
                } else {
                    vec![]
                };
                (*name, array(config))
            })
            .collect(),
    )
}

/// The managers of core and seo, by class name.
pub fn builtin_classes() -> Vec<(&'static str, ManagerClass)> {
    let html5 = simple(
        &[
            "application-name",
            "author",
            "description",
            "generator",
            "keywords",
            "referrer",
            "content-language",
            "content-type",
            "default-style",
            "refresh",
            "set-cookie",
            "content-security-policy",
            "viewport",
            "robots",
            "expires",
            "cache-control",
            "pragma",
        ],
        &[
            "content-language",
            "content-type",
            "default-style",
            "refresh",
            "set-cookie",
            "content-security-policy",
            "expires",
            "cache-control",
            "pragma",
        ],
    );
    let edge = simple(&["x-ua-compatible"], &["x-ua-compatible"]);
    let mut open_graph = simple(
        &[
            "og:type",
            "og:title",
            "og:description",
            "og:site_name",
            "og:url",
            "og:audio",
            "og:video",
            "og:determiner",
        ],
        &[],
    );
    open_graph.push((
        "og:locale".into(),
        array(vec![(
            "allowedSubProperties",
            sub_properties(&["alternate"], &["alternate"]),
        )]),
    ));
    open_graph.push((
        "og:image".into(),
        array(vec![
            ("allowMultipleOccurrences", true.into()),
            (
                "allowedSubProperties",
                sub_properties(
                    &["url", "secure_url", "type", "width", "height", "alt"],
                    &[],
                ),
            ),
        ]),
    ));
    let with_subs =
        |names: &[&str]| array(vec![("allowedSubProperties", sub_properties(names, &[]))]);
    let twitter = vec![
        ("twitter:card".to_string(), array(vec![])),
        ("twitter:site".to_string(), with_subs(&["id"])),
        ("twitter:creator".to_string(), with_subs(&["id"])),
        ("twitter:description".to_string(), array(vec![])),
        ("twitter:title".to_string(), array(vec![])),
        ("twitter:image".to_string(), with_subs(&["alt"])),
        (
            "twitter:player".to_string(),
            with_subs(&["width", "height", "stream"]),
        ),
        (
            "twitter:app".to_string(),
            with_subs(&[
                "name:iphone",
                "id:iphone",
                "url:iphone",
                "name:ipad",
                "id:ipad",
                "url:ipad",
                "name:googleplay",
                "id:googleplay",
                "url:googleplay",
            ]),
        ),
    ];
    let class = |name: &str, properties: Vec<(String, Value)>| {
        ManagerClass::new(name, properties.into_iter().collect())
    };
    vec![
        (HTML5, class("name", html5)),
        (EDGE, class("name", edge)),
        (OPEN_GRAPH, class("property", open_graph)),
        (TWITTER_CARD, class("name", twitter)),
    ]
}

/// A property of a configured manager with its sub properties.
#[derive(Debug, Clone)]
pub struct Item {
    content: String,
    sub_properties: IndexMap<Key, Vec<Value>>,
}

/// A property of the generic manager.
#[derive(Debug, Clone)]
pub struct GenericItem {
    content: String,
    sub_properties: Array,
}

/// A meta tag manager instance with its properties.
#[derive(Debug, Clone)]
pub enum MetaTagManager {
    /// `GenericMetaTagManager`: property => type => items.
    Generic(IndexMap<String, IndexMap<String, Vec<GenericItem>>>),
    /// A manager extending `AbstractMetaTagManager`: property => items.
    Configured(Rc<ManagerClass>, IndexMap<String, Vec<Item>>),
}

fn config<'a>(handled: &'a Array, property: &str) -> Option<&'a Array> {
    match handled.get(&Key::from(property)) {
        Some(Value::Array(config)) => Some(config),
        _ => None,
    }
}

fn config_value<'a>(handled: &'a Array, property: &str, name: &str) -> Option<&'a Value> {
    config(handled, property)?
        .get(&Key::from(name))
        .filter(|value| !value.is_null())
}

/// `(array)$handledPropertyConfig['allowedSubProperties']` as (key, config) pairs.
fn allowed_sub_properties(config: &Array) -> Vec<(Key, Value)> {
    match config.get(&Key::from("allowedSubProperties")) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(array)) => array.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Some(other) => vec![(Key::Int(0), other.clone())],
    }
}

/// `$propertyKey = is_array($config) ? $allowedSubProperty : $config`.
fn sub_property_key(key: &Key, config: &Value) -> String {
    match config {
        Value::Array(_) => key_string(key),
        other => to_string(other),
    }
}

impl MetaTagManager {
    pub fn generic() -> Self {
        MetaTagManager::Generic(IndexMap::new())
    }

    /// `canHandleProperty()`.
    pub fn can_handle_property(&self, property: &str) -> bool {
        let MetaTagManager::Configured(class, _) = self else {
            return true;
        };
        let handled = &class.handled_properties;
        if isset(handled, &Key::from(property)) {
            return true;
        }
        handled.iter().any(|(handled_property, config)| {
            let Value::Array(config) = config else {
                return false;
            };
            allowed_sub_properties(config)
                .iter()
                .any(|(key, sub_config)| {
                    property
                        == format!(
                            "{}{}{}",
                            key_string(handled_property),
                            class.sub_property_separator,
                            sub_property_key(key, sub_config)
                        )
                })
        })
    }

    /// `addProperty()`.
    pub fn add_property(
        &mut self,
        property: &str,
        content: &str,
        sub_properties: &Array,
        replace: bool,
        kind: &str,
    ) -> Result<()> {
        let property = property.to_ascii_lowercase();
        match self {
            MetaTagManager::Generic(properties) => {
                let kind = kind.to_ascii_lowercase();
                let kind = if truthy(&kind) {
                    kind
                } else {
                    "name".to_string()
                };
                if replace {
                    remove_generic(properties, &property, &kind);
                }
                properties
                    .entry(property)
                    .or_default()
                    .entry(kind)
                    .or_default()
                    .push(GenericItem {
                        content: content.into(),
                        sub_properties: sub_properties.clone(),
                    });
                Ok(())
            }
            MetaTagManager::Configured(class, properties) => {
                let handled = &class.handled_properties;
                if isset(handled, &Key::from(property.as_str())) {
                    let mut accepted = IndexMap::new();
                    for (key, value) in sub_properties.iter() {
                        let allowed = config(handled, &property)
                            .and_then(|config| {
                                match config.get(&Key::from("allowedSubProperties")) {
                                    Some(Value::Array(allowed)) => Some(isset(allowed, key)),
                                    _ => None,
                                }
                            })
                            .unwrap_or(false);
                        if allowed {
                            let values = match value {
                                Value::Array(values) => values.values().cloned().collect(),
                                other => vec![other.clone()],
                            };
                            accepted.insert(key.clone(), values);
                        }
                    }
                    let item = Item {
                        content: content.into(),
                        sub_properties: accepted,
                    };
                    if properties.get(&property).is_none_or(Vec::is_empty) {
                        properties.entry(property).or_default().push(item);
                    } else if replace {
                        properties.shift_remove(&property);
                        properties.insert(property, vec![item]);
                    } else if config_value(handled, &property, "allowMultipleOccurrences")
                        .is_some_and(Value::to_bool)
                    {
                        properties.entry(property).or_default().push(item);
                    }
                    return Ok(());
                }
                for (handled_property, handled_config) in handled.iter() {
                    let Value::Array(handled_config) = handled_config else {
                        continue;
                    };
                    if !isset(handled_config, &Key::from("allowedSubProperties")) {
                        continue;
                    }
                    let handled_property = key_string(handled_property);
                    for (key, sub_config) in allowed_sub_properties(handled_config) {
                        let property_key = sub_property_key(&key, &sub_config);
                        if property
                            != format!(
                                "{handled_property}{}{property_key}",
                                class.sub_property_separator
                            )
                        {
                            continue;
                        }
                        let Some(item) = properties
                            .get_mut(&handled_property)
                            .and_then(|items| items.last_mut())
                        else {
                            continue;
                        };
                        let property_key = Key::from(property_key);
                        match item.sub_properties.get_mut(&property_key) {
                            None => {
                                item.sub_properties
                                    .insert(property_key, vec![content.into()]);
                            }
                            Some(values) => {
                                if replace {
                                    item.sub_properties.shift_remove(&property_key);
                                    item.sub_properties
                                        .insert(property_key, vec![content.into()]);
                                    return Ok(());
                                }
                                let multiple = match &sub_config {
                                    Value::Array(sub_config) => sub_config
                                        .get(&Key::from("allowMultipleOccurrences"))
                                        .is_some_and(|value| !value.is_null() && value.to_bool()),
                                    _ => false,
                                };
                                if multiple {
                                    values.push(content.into());
                                }
                            }
                        }
                        return Ok(());
                    }
                }
                Err(Error::new(
                    "UnexpectedValueException",
                    1524209729,
                    format!("This MetaTagManager can't handle property \"{property}\""),
                ))
            }
        }
    }

    /// `removeProperty()`.
    pub fn remove_property(&mut self, property: &str, kind: &str) {
        let property = property.to_ascii_lowercase();
        match self {
            MetaTagManager::Generic(properties) => {
                remove_generic(properties, &property, &kind.to_ascii_lowercase())
            }
            MetaTagManager::Configured(_, properties) => {
                properties.shift_remove(&property);
            }
        }
    }

    /// `removeAllProperties()`.
    pub fn remove_all_properties(&mut self) {
        match self {
            MetaTagManager::Generic(properties) => properties.clear(),
            MetaTagManager::Configured(_, properties) => properties.clear(),
        }
    }

    /// `renderAllProperties()`.
    pub fn render_all_properties(&self, doc_type: DocType) -> String {
        let ending_slash = if doc_type.is_xml_compliant() {
            " /"
        } else {
            ""
        };
        let mut tags = Vec::new();
        match self {
            MetaTagManager::Generic(properties) => {
                for (property, kinds) in properties {
                    let mut property_tags = Vec::new();
                    for (kind, items) in kinds {
                        for item in items {
                            property_tags.push(format!(
                                "<meta {}=\"{}\" content=\"{}\"{ending_slash}>",
                                htmlspecialchars(kind),
                                htmlspecialchars(property),
                                htmlspecialchars(&item.content)
                            ));
                            for (sub, value) in item.sub_properties.iter() {
                                property_tags.push(format!(
                                    "<meta {}=\"{}\" content=\"{}\"{ending_slash}>",
                                    htmlspecialchars(kind),
                                    htmlspecialchars(&format!("{property}:{}", key_string(sub))),
                                    htmlspecialchars(&to_string(value))
                                ));
                            }
                        }
                    }
                    tags.push(property_tags.join("\n"));
                }
            }
            MetaTagManager::Configured(class, properties) => {
                for (property, items) in properties {
                    tags.push(render_configured(class, property, items, ending_slash));
                }
            }
        }
        tags.join("\n")
    }
}

fn remove_generic(
    properties: &mut IndexMap<String, IndexMap<String, Vec<GenericItem>>>,
    property: &str,
    kind: &str,
) {
    if kind.is_empty() || kind == "0" {
        properties.shift_remove(property);
    } else if let Some(kinds) = properties.get_mut(property) {
        kinds.shift_remove(kind);
    }
}

fn render_configured(
    class: &ManagerClass,
    property: &str,
    items: &[Item],
    ending_slash: &str,
) -> String {
    let attribute =
        |name: &str, default: &str| match config_value(&class.handled_properties, property, name) {
            Some(value) if truthy(&to_string(value)) => to_string(value),
            _ => default.to_string(),
        };
    let name_attribute = attribute("nameAttribute", &class.default_name_attribute);
    let content_attribute = attribute("contentAttribute", &class.default_content_attribute);
    let mut tags = Vec::new();
    if !truthy(&name_attribute) || !truthy(&content_attribute) {
        return String::new();
    }
    let tag = |name: &str, content: &str| {
        format!(
            "<meta {}=\"{}\" {}=\"{}\"{ending_slash}>",
            htmlspecialchars(&name_attribute),
            htmlspecialchars(name),
            htmlspecialchars(&content_attribute),
            htmlspecialchars(content)
        )
    };
    for item in items {
        tags.push(tag(property, &item.content));
        for (sub, values) in &item.sub_properties {
            for value in values {
                tags.push(tag(
                    &format!(
                        "{property}{}{}",
                        class.sub_property_separator,
                        key_string(sub)
                    ),
                    &to_string(value),
                ));
            }
        }
    }
    tags.join("\n")
}

#[derive(Debug, Clone)]
struct Registration {
    class: String,
    before: Option<Vec<String>>,
    after: Option<Vec<String>>,
}

/// `MetaTagManagerRegistry`: registered managers ordered by "before"/"after" and their
/// instances, one per class.
#[derive(Debug, Clone)]
pub struct MetaTagManagerRegistry {
    registry: IndexMap<Key, Registration>,
    /// Known classes ("class_exists()"); `None` is the generic manager.
    classes: Vec<(String, Option<Rc<ManagerClass>>)>,
    instances: IndexMap<String, MetaTagManager>,
    managers: Option<Vec<String>>,
}

/// `getState()` of the registry: the manager instances by class.
pub type MetaTagState = IndexMap<String, MetaTagManager>;

impl Default for MetaTagManagerRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl MetaTagManagerRegistry {
    /// A registry with only the generic manager registered and the core and seo manager
    /// classes available.
    pub fn new() -> Self {
        let mut classes = vec![(GENERIC.to_string(), None)];
        classes.extend(
            builtin_classes()
                .into_iter()
                .map(|(name, class)| (name.to_string(), Some(Rc::new(class)))),
        );
        let mut registry = IndexMap::new();
        registry.insert(
            Key::from("generic"),
            Registration {
                class: GENERIC.into(),
                before: None,
                after: None,
            },
        );
        Self {
            registry,
            classes,
            instances: IndexMap::new(),
            managers: None,
        }
    }

    /// The registrations of core's and (if active) seo's `ext_localconf.php`.
    pub fn with_default_managers(seo: bool) -> Self {
        let mut registry = Self::new();
        registry.register_manager("html5", HTML5, &[], &[]);
        registry.register_manager("edge", EDGE, &[], &[]);
        if seo {
            registry.register_manager("opengraph", OPEN_GRAPH, &[], &[]);
            registry.register_manager("twitter", TWITTER_CARD, &[], &[]);
        }
        registry
    }

    /// Makes a manager class of an extension available.
    pub fn add_class(&mut self, name: &str, class: ManagerClass) {
        self.classes.push((name.into(), Some(Rc::new(class))));
    }

    fn class(&self, name: &str) -> Option<&Option<Rc<ManagerClass>>> {
        self.classes
            .iter()
            .find(|(class, _)| class.eq_ignore_ascii_case(name))
            .map(|(_, class)| class)
    }

    /// `registerManager()`; an empty "before" means before "generic".
    pub fn register_manager(&mut self, name: &str, class: &str, before: &[&str], after: &[&str]) {
        let before = if before.is_empty() {
            vec!["generic".to_string()]
        } else {
            before.iter().map(|s| s.to_string()).collect()
        };
        self.registry.insert(
            Key::from(name),
            Registration {
                class: class.into(),
                before: Some(before),
                after: Some(after.iter().map(|s| s.to_string()).collect()),
            },
        );
        self.managers = None;
    }

    /// `removeAllManagers()`.
    pub fn remove_all_managers(&mut self) {
        self.registry.clear();
        self.managers = None;
    }

    /// `getAllManagers()`: the names and classes of the ordered managers.
    pub fn all_managers(&mut self) -> Result<Vec<(Key, String)>> {
        let items: Array = self
            .registry
            .iter()
            .map(|(name, registration)| {
                let mut item: Vec<(&str, Value)> =
                    vec![("module", registration.class.clone().into())];
                for (relation, ids) in [
                    ("before", &registration.before),
                    ("after", &registration.after),
                ] {
                    if let Some(ids) = ids {
                        item.push((
                            relation,
                            Value::Array(ids.iter().map(|id| Value::from(id.as_str())).collect()),
                        ));
                    }
                }
                (name.clone(), array(item))
            })
            .collect();
        let ordered = order_by_dependencies(&items)?;
        let mut managers = Vec::new();
        let mut classes = Vec::new();
        for name in ordered {
            let class = self.registry[&name].class.clone();
            let Some(definition) = self.class(&class).cloned() else {
                continue;
            };
            self.instances
                .entry(class.clone())
                .or_insert_with(|| match definition {
                    None => MetaTagManager::generic(),
                    Some(definition) => MetaTagManager::Configured(definition, IndexMap::new()),
                });
            managers.push((name, class.clone()));
            classes.push(class);
        }
        self.managers = Some(classes);
        Ok(managers)
    }

    fn manager_classes(&mut self) -> Result<Vec<String>> {
        if let Some(managers) = &self.managers {
            return Ok(managers.clone());
        }
        self.all_managers()?;
        Ok(self.managers.clone().unwrap_or_default())
    }

    /// Runs `f` on `getManagerForProperty($property)`; without a manager that handles the
    /// property, on a throwaway generic manager like upstream.
    pub fn with_manager_for_property<R>(
        &mut self,
        property: &str,
        f: impl FnOnce(&mut MetaTagManager) -> R,
    ) -> Result<R> {
        let property = property.to_ascii_lowercase();
        for class in self.manager_classes()? {
            let manager = self
                .instances
                .get_mut(&class)
                .expect("instances exist for managers");
            if manager.can_handle_property(&property) {
                return Ok(f(manager));
            }
        }
        Ok(f(&mut MetaTagManager::generic()))
    }

    /// The class `getManagerForProperty()` returns.
    pub fn manager_class_for_property(&mut self, property: &str) -> Result<String> {
        let property = property.to_ascii_lowercase();
        for class in self.manager_classes()? {
            if self.instances[&class].can_handle_property(&property) {
                return Ok(self.class_name(&class));
            }
        }
        Ok(GENERIC.into())
    }

    /// The canonical class name (`get_class()`) of a registered class name.
    fn class_name(&self, name: &str) -> String {
        self.classes
            .iter()
            .find(|(class, _)| class.eq_ignore_ascii_case(name))
            .map_or_else(|| name.to_string(), |(class, _)| class.clone())
    }

    /// `PageRenderer::renderMetaTagsFromAPI()`.
    pub fn render(&mut self, doc_type: DocType) -> Result<Vec<String>> {
        let mut tags = Vec::new();
        for class in self.manager_classes()? {
            let rendered = self.instances[&class].render_all_properties(doc_type);
            if !rendered.is_empty() && rendered != "0" {
                tags.push(rendered);
            }
        }
        Ok(tags)
    }

    /// `getState()`.
    pub fn state(&self) -> MetaTagState {
        self.instances.clone()
    }

    /// `updateState()`.
    pub fn update_state(&mut self, state: MetaTagState) {
        self.instances = state;
        self.managers = None;
    }
}
