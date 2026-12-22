//! `Mvc\Web\Routing\UriBuilder`.

use std::rc::Rc;

use typo3_fluid_typo3::context::ROUTE_NOT_FOUND_EXCEPTION;
use typo3_php::array::ArrayPath;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Value};

use super::Request;
use super::extension_service::{
    plugin_name_by_action, plugin_namespace, target_page_type, target_pid_by_plugin,
};
use crate::configuration::text;
use crate::domain_object::DomainObject;
use crate::persistence::{LazyLoadingProxy, ObjectStorage};
use crate::{Error, Extbase, Result};

/// Builds links to actions. The fields are the options upstream has setters for; a new builder
/// has the values of `reset()`.
#[derive(Clone)]
pub struct UriBuilder {
    extbase: Rc<Extbase>,
    request: Rc<Request>,
    /// Additional query parameters.
    pub arguments: Array,
    pub section: String,
    pub format: String,
    pub language: Option<String>,
    pub create_absolute_uri: bool,
    pub absolute_uri_scheme: Option<String>,
    /// `false`, `true` or "untrusted".
    pub add_query_string: Value,
    pub arguments_to_be_excluded_from_query_string: Vec<String>,
    pub argument_prefix: Option<String>,
    pub link_access_restricted_pages: bool,
    pub target_page_uid: Option<i64>,
    pub target_page_type: i64,
    pub no_cache: bool,
}

/// The arguments of [`UriBuilder::uri_for`]; `None` stands for the current one.
#[derive(Debug, Clone, Default)]
pub struct ActionTarget<'a> {
    pub action: Option<&'a str>,
    pub controller: Option<&'a str>,
    pub extension: Option<&'a str>,
    pub plugin: Option<&'a str>,
    pub arguments: Array,
}

impl UriBuilder {
    pub fn new(extbase: Rc<Extbase>, request: Rc<Request>) -> Self {
        Self {
            extbase,
            request,
            arguments: Array::new(),
            section: String::new(),
            format: String::new(),
            language: None,
            create_absolute_uri: false,
            absolute_uri_scheme: None,
            add_query_string: false.into(),
            arguments_to_be_excluded_from_query_string: Vec::new(),
            argument_prefix: None,
            link_access_restricted_pages: false,
            target_page_uid: None,
            target_page_type: 0,
            no_cache: false,
        }
    }

    /// `reset()`.
    pub fn reset(&mut self) -> &mut Self {
        *self = Self::new(self.extbase.clone(), self.request.clone());
        self
    }

    fn is_frontend(&self) -> bool {
        self.extbase.services().request().is_frontend()
    }

    /// `uriFor()`.
    pub fn uri_for(&mut self, target: &ActionTarget<'_>) -> Result<String> {
        let mut arguments = target.arguments.clone();
        if let Some(action) = target.action {
            arguments.insert("action", action);
        }
        let request = self.request.clone();
        let controller = target.controller.unwrap_or(&request.controller_name);
        arguments.insert("controller", controller);
        let extension = target.extension.unwrap_or(&request.extension_name);
        let is_frontend = self.is_frontend();
        let mut plugin = target.plugin.map(str::to_owned);
        if plugin.is_none() && is_frontend {
            let action = arguments.get(&"action".into()).and_then(Value::as_str);
            plugin = plugin_name_by_action(&self.extbase, extension, controller, action)?;
        }
        let plugin = plugin.unwrap_or_else(|| request.plugin_name.clone());
        if self.target_page_uid.is_none() && is_frontend {
            self.target_page_uid = target_pid_by_plugin(&self.extbase, extension, &plugin)?;
        }
        if !self.format.is_empty() {
            arguments.insert("format", self.format.as_str());
        }
        let prefixed: Array = if let Some(prefix) = &self.argument_prefix {
            [(prefix.as_str(), arguments)].into_iter().collect()
        } else if !is_frontend {
            arguments.insert("route", plugin);
            arguments
        } else {
            let namespace = plugin_namespace(&self.extbase, Some(extension), Some(&plugin))?;
            [(namespace, arguments)].into_iter().collect()
        };
        typo3_page_renderer::util::merge_recursive_with_overrule(&mut self.arguments, &prefixed);
        self.build()
    }

    /// `build()`.
    pub fn build(&self) -> Result<String> {
        if self.is_frontend() {
            self.build_frontend_uri()
        } else {
            self.build_backend_uri()
        }
    }

    fn adds_query_string(&self) -> bool {
        self.add_query_string.to_bool() && self.add_query_string.as_str() != Some("false")
    }

    /// `buildBackendUri()`.
    fn build_backend_uri(&self) -> Result<String> {
        let request = self.extbase.services().request();
        let mut arguments = Array::new();
        if self.adds_query_string() {
            arguments = request.query_params.clone();
            for excluded in &self.arguments_to_be_excluded_from_query_string {
                let excluded = typo3_php::url::parse_str(excluded.as_bytes());
                arguments = typo3_fluid_typo3::php::array_diff_key_recursive(&arguments, &excluded);
            }
        } else {
            let id = |array: &Array| array.at(&["id"]).filter(|id| !id.is_null()).cloned();
            let body = request.parsed_body.as_ref().and_then(id);
            if let Some(id) = body.or_else(|| id(&request.query_params)) {
                arguments.insert("id", id);
            }
        }
        if let Some(route) = &request.route {
            arguments.insert("route", route.as_str());
        }
        let arguments = array_replace_recursive(&arguments, &self.arguments);
        let mut arguments = identity_arrays(&arguments)?;
        let route = text(arguments.remove(&"route".into()).as_ref());
        arguments.remove(&"token".into());
        let mut route = route.split('.').next().unwrap_or_default().to_owned();
        let part = |name: &str| {
            arguments
                .get(&name.into())
                .filter(|value| !value.is_null())
                .map(|value| text(Some(value)))
        };
        let has_route = !typo3_fluid_typo3::php::php_empty(&route);
        if let (true, Some(controller), Some(action)) =
            (has_route, part("controller"), part("action"))
        {
            route = format!("{route}.{controller}_{action}");
            arguments.remove(&"controller".into());
            arguments.remove(&"action".into());
        }
        let mut uri = String::new();
        if has_route {
            let fluid = self.extbase.services().fluid();
            let builder = fluid
                .services()
                .backend_uri_builder
                .clone()
                .ok_or_else(|| Error::unsupported("backend routes without UriBuilder"))?;
            let reference = if self.create_absolute_uri {
                "url"
            } else {
                "absolute"
            };
            uri = match builder.build_uri_from_route(&route, &arguments, reference) {
                Ok(uri) => uri,
                Err(error) if error.class == ROUTE_NOT_FOUND_EXCEPTION => String::new(),
                Err(error) => return Err(error.into()),
            };
        }
        if !self.section.is_empty() {
            uri = format!("{uri}#{}", self.section);
        }
        Ok(uri)
    }

    /// `buildFrontendUri()`.
    fn build_frontend_uri(&self) -> Result<String> {
        let mut configuration = self.typolink_configuration()?;
        if self.create_absolute_uri {
            configuration.insert("forceAbsoluteUrl", true);
            if let Some(scheme) = &self.absolute_uri_scheme {
                configuration.set_at(&["forceAbsoluteUrl.", "scheme"], scheme.as_str());
            }
        }
        let services = self.extbase.services();
        let links = services
            .fluid()
            .services()
            .link_factory
            .clone()
            .ok_or_else(|| Error::unsupported("links to actions without link factory"))?;
        Ok(links.create_url(&configuration, Some(&services.request()))?)
    }

    /// `buildTypolinkConfiguration()`.
    fn typolink_configuration(&self) -> Result<Array> {
        let page = self
            .target_page_uid
            .or(self.extbase.services().request().page_id)
            .map(|page| page.to_string())
            .unwrap_or_default();
        let parameter = if self.target_page_type != 0 {
            format!("{page},{}", self.target_page_type)
        } else if !self.format.is_empty() {
            let extension = &self.request.extension_name;
            let page_type = target_page_type(&self.extbase, extension, &self.format)?;
            format!("{page},{page_type}")
        } else {
            page
        };
        let mut configuration = Array::new();
        configuration.insert("parameter", parameter);
        if !self.arguments.is_empty() {
            configuration.insert("queryParameters", identity_arrays(&self.arguments)?);
        }
        if self.adds_query_string() {
            configuration.insert("addQueryString", self.add_query_string.clone());
            let excluded = &self.arguments_to_be_excluded_from_query_string;
            if !excluded.is_empty() {
                configuration.set_at(&["addQueryString.", "exclude"], excluded.join(","));
            }
        }
        if let Some(language) = &self.language {
            configuration.insert("language", language.as_str());
        }
        if self.no_cache {
            configuration.insert("no_cache", 1);
        }
        if !self.section.is_empty() {
            configuration.insert("section", self.section.as_str());
        }
        if self.link_access_restricted_pages {
            configuration.insert("linkAccessRestrictedPages", 1);
        }
        Ok(configuration)
    }
}

/// The values of an `Iterator`, `None` for other values.
fn iterate(value: &Value) -> Result<Option<Array>> {
    if let Some(storage) = ObjectStorage::from_value(value) {
        return Ok(Some(storage.to_vec()?.into_iter().collect()));
    }
    let Value::Object(object) = value else {
        return Ok(None);
    };
    if !object.instance_of("Iterator") {
        return Ok(None);
    }
    Ok(object.iterate().map(|entries| {
        let mut array = Array::new();
        for (key, value) in entries {
            match key {
                Value::Int(key) => array.insert(key, value),
                key => array.insert(text(Some(&key)), value),
            }
        }
        array
    }))
}

/// `convertDomainObjectsToIdentityArrays()`.
fn identity_arrays(arguments: &Array) -> Result<Array> {
    let mut result = Array::new();
    for (key, value) in arguments.iter() {
        let value = LazyLoadingProxy::resolve(value.clone())?;
        let list = match &value {
            Value::Array(list) => Some(list.clone()),
            value => iterate(value)?,
        };
        let converted = if let Some(list) = list {
            identity_arrays(&list)?.into()
        } else if let Some(object) = DomainObject::from_value(&value) {
            match object.uid() {
                Some(uid) => uid.into(),
                None if object
                    .schema()
                    .is_a("TYPO3\\CMS\\Extbase\\DomainObject\\AbstractValueObject") =>
                {
                    transient_object(&object)?.into()
                }
                None => {
                    return Err(Error::new(
                        "TYPO3\\CMS\\Extbase\\Mvc\\Exception\\InvalidArgumentValueException",
                        1260881688,
                        format!(
                            "Could not serialize Domain Object {}. It is neither an Entity with identity properties set, nor a Value Object.",
                            object.schema().class_name()
                        ),
                    ));
                }
            }
        } else if let Value::Object(object) = &value {
            if object.instance_of("UnitEnum") {
                object
                    .property("value")
                    .or_else(|| object.property("name"))
                    .unwrap_or(Value::Null)
            } else {
                object.to_php_string().map_or(value.clone(), Value::String)
            }
        } else {
            value
        };
        result.insert(key.clone(), converted);
    }
    Ok(result)
}

/// `convertTransientObjectToArray()`.
fn transient_object(object: &DomainObject) -> Result<Array> {
    let mut result = Array::new();
    for (key, value) in object.get_properties().iter() {
        let list = match value {
            Value::Array(list) => Some(list.clone()),
            value => iterate(value)?,
        };
        let converted = if let Some(list) = list {
            identity_arrays(&list)?.into()
        } else if let Some(object) = DomainObject::from_value(value) {
            match object.uid() {
                Some(uid) => uid.into(),
                None => transient_object(&object)?.into(),
            }
        } else {
            value.clone()
        };
        result.insert(key.clone(), converted);
    }
    Ok(result)
}
