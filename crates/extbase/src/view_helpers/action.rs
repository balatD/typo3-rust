//! `f:link.action`, `f:uri.action` and `f:be.menus.actionMenuItem`.

use typo3_fluid::error::MISSING_ARGUMENT_EXCEPTION;
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, TagBased, ViewHelper};
use typo3_fluid_typo3::context::{LinkResult, request_of};
use typo3_fluid_typo3::php::{htmlspecialchars, php_empty, to_int, value_to_bytes};
use typo3_fluid_typo3::{Request as ViewRequest, Services};
use typo3_php::array::{ArrayPath, array_merge};
use typo3_php::operators::to_array;
use typo3_php::string::ENT_QUOTES;
use typo3_php::{Array, Value};

use super::{
    ExtbaseView, Result, argument, argument_default, argument_required, optional, runtime, string,
    tag_based,
};
use crate::mvc::{ActionTarget, UriBuilder};

fn link_arguments(arguments: &mut ArgumentDefinitions) -> Result<()> {
    argument(arguments, "action", "string")?;
    argument_default(arguments, "arguments", "array", Array::new())?;
    argument(arguments, "controller", "string")?;
    argument(arguments, "extensionName", "string")?;
    argument(arguments, "pluginName", "string")?;
    argument(arguments, "pageUid", "int")?;
    argument_default(arguments, "pageType", "int", 0)?;
    argument(arguments, "noCache", "bool")?;
    argument(arguments, "language", "string")?;
    argument_default(arguments, "section", "string", "")?;
    argument_default(arguments, "format", "string", "")?;
    argument_default(arguments, "linkAccessRestrictedPages", "bool", false)?;
    argument_default(arguments, "additionalParams", "array", Array::new())?;
    argument_default(arguments, "absolute", "bool", false)?;
    argument_default(arguments, "addQueryString", "string", false)?;
    argument_default(
        arguments,
        "argumentsToBeExcludedFromQueryString",
        "array",
        Array::new(),
    )
}

pub(super) fn strings(value: &Value) -> Result<Vec<String>> {
    to_array(value).values().map(string).collect()
}

/// `createUriWithExtbaseContext()`.
fn extbase_uri(this: &Invocation, view: &ExtbaseView) -> Result<String> {
    let mut builder = UriBuilder::new(view.extbase.clone(), view.request.clone());
    builder.no_cache = this.argument("noCache").to_bool();
    builder.language = optional(this, "language")?;
    builder.section = string(&this.argument("section"))?;
    builder.format = string(&this.argument("format"))?;
    builder.link_access_restricted_pages = this.argument("linkAccessRestrictedPages").to_bool();
    builder.arguments = to_array(&this.argument("additionalParams"));
    builder.create_absolute_uri = this.argument("absolute").to_bool();
    builder.add_query_string = this.argument("addQueryString");
    builder.arguments_to_be_excluded_from_query_string =
        strings(&this.argument("argumentsToBeExcludedFromQueryString"))?;
    let page_uid = to_int(&this.argument("pageUid"));
    builder.target_page_uid = (page_uid > 0).then_some(page_uid);
    builder.target_page_type = to_int(&this.argument("pageType")).max(0);
    let names = [
        optional(this, "action")?,
        optional(this, "controller")?,
        optional(this, "extensionName")?,
        optional(this, "pluginName")?,
    ];
    let [action, controller, extension, plugin] = &names;
    Ok(builder.uri_for(&ActionTarget {
        action: action.as_deref(),
        controller: controller.as_deref(),
        extension: extension.as_deref(),
        plugin: plugin.as_deref(),
        arguments: to_array(&this.argument("arguments")),
    })?)
}

/// `createFrontendLinkWithCoreContext()`: outside of Extbase all names have to be given.
fn core_link(
    this: &Invocation,
    request: &ViewRequest,
    content: &str,
) -> Result<Option<LinkResult>> {
    let name = |name: &str| optional(this, name).map(Option::unwrap_or_default);
    let (extension, plugin) = (name("extensionName")?, name("pluginName")?);
    let (controller, action) = (name("controller")?, name("action")?);
    if [&extension, &plugin, &controller, &action]
        .iter()
        .any(|name| name.is_empty())
    {
        return Err(Exception::new(
            MISSING_ARGUMENT_EXCEPTION,
            "ViewHelper f:link.action / f:uri.action needs either all extbase arguments set (\"extensionName\", \"pluginName\", \"controller\", \"action\") or needs a request implementing extbase RequestInterface.",
            1690370264,
        ));
    }
    let part = |name: &str| name.to_ascii_lowercase().replace('_', "");
    let mut plugin_arguments: Array = [("controller", controller), ("action", action)]
        .into_iter()
        .collect();
    for (key, value) in to_array(&this.argument("arguments")).iter() {
        plugin_arguments.insert(key.clone(), value.clone());
    }
    let mut parameters = to_array(&this.argument("additionalParams"));
    parameters.insert(
        format!("tx_{}_{}", part(&extension), part(&plugin)),
        plugin_arguments,
    );
    let mut configuration = Array::new();
    let mut parameter = match to_int(&this.argument("pageUid")) {
        0 => "current".to_owned(),
        page => page.to_string(),
    };
    let page_type = to_int(&this.argument("pageType"));
    if page_type != 0 {
        parameter = format!("{parameter},{page_type}");
    }
    configuration.insert("parameter", parameter);
    if let Some(language) = optional(this, "language")? {
        configuration.insert("language", language);
    }
    if this.argument("noCache").to_bool() {
        configuration.insert("no_cache", 1);
    }
    let section = string(&this.argument("section"))?;
    if !php_empty(&section) {
        configuration.insert("section", section);
    }
    if this.argument("linkAccessRestrictedPages").to_bool() {
        configuration.insert("linkAccessRestrictedPages", 1);
    }
    configuration.insert("queryParameters", parameters);
    if this.argument("absolute").to_bool() {
        configuration.insert("forceAbsoluteUrl", true);
    }
    let add_query_string = this.argument("addQueryString");
    if add_query_string.to_bool() && add_query_string.as_str() != Some("false") {
        configuration.insert("addQueryString", add_query_string);
        let excluded = strings(&this.argument("argumentsToBeExcludedFromQueryString"))?;
        if !excluded.is_empty() {
            configuration.set_at(&["addQueryString.", "exclude"], excluded.join(","));
        }
    }
    let services = Services::of(&this.rendering_context())?;
    let links = services.link_factory.clone().ok_or_else(|| {
        typo3_fluid_typo3::unsupported("typolink (f:link.action) without link factory")
    })?;
    links.create(content, &configuration, request)
}

/// `f:link.action`.
pub struct LinkAction {
    tag: TagBased,
}

impl Default for LinkAction {
    fn default() -> Self {
        Self {
            tag: TagBased::new("a"),
        }
    }
}

impl ViewHelper for LinkAction {
    tag_based!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Link\\ActionViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        link_arguments(arguments)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let content = value_to_bytes(&this.render_children()?)?;
        if let Some(view) = ExtbaseView::of(this) {
            let uri = extbase_uri(this, &view)?;
            if uri.is_empty() {
                return Ok(content.into());
            }
            self.tag
                .tag()
                .add_attribute("href", &uri.as_str().into(), true)?;
        } else {
            let request = frontend_request(this).ok_or_else(|| {
                runtime(
                    "The rendering context of ViewHelper f:link.action is missing a valid request object.",
                    1690365240,
                )
            })?;
            let text = String::from_utf8_lossy(&content).into_owned();
            let Some(link) = core_link(this, &request, &text)? else {
                return Ok(content.into());
            };
            let attributes: Array = link
                .attributes
                .into_iter()
                .filter(|(name, _)| name != "target")
                .collect();
            self.tag.tag().add_attributes(&attributes, true)?;
        }
        let mut tag = self.tag.tag();
        tag.set_content(Some(content));
        tag.force_closing_tag(true);
        Ok(Value::String(tag.render()))
    }
}

fn frontend_request(this: &Invocation) -> Option<std::rc::Rc<ViewRequest>> {
    request_of(&this.rendering_context()).filter(|request| request.is_frontend())
}

/// `f:uri.action`.
#[derive(Default)]
pub struct UriAction;

impl ViewHelper for UriAction {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Fluid\\ViewHelpers\\Uri\\ActionViewHelper"
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        link_arguments(arguments)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let content = value_to_bytes(&this.render_children()?)?;
        if let Some(view) = ExtbaseView::of(this) {
            let uri = extbase_uri(this, &view)?;
            return Ok(if uri.is_empty() {
                content.into()
            } else {
                uri.into()
            });
        }
        let request = frontend_request(this).ok_or_else(|| {
            runtime(
                "The rendering context of ViewHelper f:uri.action is missing a valid request object.",
                1690360598,
            )
        })?;
        let text = String::from_utf8_lossy(&content).into_owned();
        Ok(match core_link(this, &request, &text)? {
            Some(link) => link.url.into(),
            None => content.into(),
        })
    }
}

/// `ArrayUtility::flattenPlain()`.
fn flatten_plain(array: &Array, prefix: &str) -> Result<Array> {
    let mut flat = Array::new();
    for (key, value) in array.iter() {
        let key = format!("{prefix}{}", string(&key.to_value())?.replace('.', "\\."));
        let part = match value {
            Value::Array(nested) => flatten_plain(nested, &format!("{key}."))?,
            value => [(key, value.clone())].into_iter().collect(),
        };
        flat = array_merge(&[&flat, &part]);
    }
    Ok(flat)
}

/// `f:be.menus.actionMenuItem`.
pub struct ActionMenuItem {
    tag: TagBased,
}

impl Default for ActionMenuItem {
    fn default() -> Self {
        Self {
            tag: TagBased::new("option"),
        }
    }
}

impl ViewHelper for ActionMenuItem {
    tag_based!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\Menus\\ActionMenuItemViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        argument_required(arguments, "label", "string")?;
        argument_required(arguments, "controller", "string")?;
        argument_required(arguments, "action", "string")?;
        argument_default(arguments, "arguments", "array", Array::new())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let view = ExtbaseView::of(this).ok_or_else(|| {
            runtime(
                "ViewHelper f:be.menus.actionMenuItem needs an extbase Request object to create URIs.",
                1639741792,
            )
        })?;
        let label = value_to_bytes(&this.argument("label"))?;
        let controller = string(&this.argument("controller"))?;
        let action = string(&this.argument("action"))?;
        let arguments = to_array(&this.argument("arguments"));
        let uri =
            UriBuilder::new(view.extbase.clone(), view.request.clone()).uri_for(&ActionTarget {
                action: Some(&action),
                controller: Some(&controller),
                arguments: arguments.clone(),
                ..ActionTarget::default()
            })?;
        let mut tag = self.tag.tag();
        tag.add_attribute("value", &uri.into(), true)?;
        if !tag.has_attribute("selected") {
            let names = |controller: &str, action: &str, arguments: &Array| {
                let names: Array = [("controller", controller), ("action", action)]
                    .into_iter()
                    .collect();
                flatten_plain(&array_merge(&[&names, arguments]), "")
            };
            let request = &view.request;
            let current = names(
                &request.controller_name,
                &request.action_name,
                &request.arguments,
            )?;
            // array_diff_assoc() compares strings
            let is_current = names(&controller, &action, &arguments)?
                .iter()
                .map(|(key, value)| {
                    Ok(match current.get(key) {
                        Some(other) => value_to_bytes(value)? == value_to_bytes(other)?,
                        None => false,
                    })
                })
                .collect::<Result<Vec<bool>>>()?
                .into_iter()
                .all(|same| same);
            if is_current {
                tag.add_attribute("selected", &"selected".into(), true)?;
            }
        }
        tag.set_content(Some(htmlspecialchars(&label, ENT_QUOTES, true)));
        Ok(Value::String(tag.render()))
    }
}
