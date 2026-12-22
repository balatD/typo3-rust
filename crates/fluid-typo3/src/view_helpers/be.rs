//! `f:be.*` (`TYPO3\CMS\Fluid\ViewHelpers\Be`).

use typo3_fluid::node::{Node, evaluate};
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, TagBased, ViewHelper};
use typo3_page_renderer::{CssOptions, JsOptions};
use typo3_php::{Array, Value};

use super::link::tag_based;
use super::{arg, arg_default, arg_required, class, services, string};
use crate::Result;
use crate::context::extbase_of;
use crate::icon::IconSize;
use crate::messaging::{SEVERITY_CLASS, Severity};
use crate::php::hsc;

/// `f:be.infobox`.
#[derive(Default)]
pub struct Infobox;

impl ViewHelper for Infobox {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\InfoboxViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "message",
            "string",
            "The message of the info box, if NULL tag content is used",
        )?;
        arg(arguments, "title", "string", "The title of the info box")?;
        arg_default(
            arguments,
            "state",
            "mixed",
            "The state of the box, accepts ContextualFeedbackSeverity enum or integer value",
            Value::object(Severity::Notice),
        )?;
        arg(
            arguments,
            "iconName",
            "string",
            "Identifier of the icon as registered in the Icon Registry. NULL sets default icon",
        )?;
        arg_default(
            arguments,
            "disableIcon",
            "bool",
            "If set to TRUE, the icon is not rendered.",
            false,
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("message")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let title = string(&this.argument("title"))?;
        let message = string(&this.render_children()?)?;
        let state = this.argument("state");
        let severity = match &state {
            Value::Object(object) if object.instance_of(SEVERITY_CLASS) => {
                let value = object.property("value").unwrap_or(Value::Int(0));
                Severity::try_from(crate::php::to_int(&value)).unwrap_or(Severity::Ok)
            }
            other => {
                let value = crate::php::to_int(other);
                Severity::try_from(value).ok_or_else(|| {
                    Exception::new(
                        "ValueError",
                        format!("{value} is not a valid backing value for enum {SEVERITY_CLASS}"),
                        0,
                    )
                })?
            }
        };
        let icon = match this.argument("iconName") {
            Value::Null => severity.icon_identifier().to_string(),
            other => string(&other)?,
        };
        let mut icon_template = String::new();
        if !this.argument("disableIcon").to_bool() {
            icon_template = format!(
                "<div class=\"callout-icon\"><span class=\"icon-emphasized\">{}</span></div>",
                services
                    .icon_factory
                    .get_icon(&icon, IconSize::Small, None, None)?
                    .render(None)?
            );
        }
        let title_template = if title.is_empty() {
            String::new()
        } else {
            format!("<div class=\"callout-title\">{}</div>", hsc(&title))
        };
        Ok(Value::from(format!(
            "<div class=\"callout callout-{}\">{icon_template}<div class=\"callout-content\">{title_template}<div class=\"callout-body\">{message}</div></div></div>",
            hsc(severity.css_class())
        )))
    }
}

/// `UriBuilder::buildUriFromRoute()` with the arguments of `f:be.link`/`f:be.uri`.
fn route_uri(this: &Invocation) -> Result<String> {
    let services = services(this)?;
    let Some(builder) = services.backend_uri_builder.clone() else {
        return Err(crate::unsupported(
            "backend routes without BackendUriBuilder",
        ));
    };
    let route = string(&this.argument("route"))?;
    let parameters = typo3_php::operators::to_array(&this.argument("parameters"));
    let reference = string(&this.argument("referenceType"))?;
    builder.build_uri_from_route(&route, &parameters, &reference)
}

fn route_arguments(arguments: &mut ArgumentDefinitions) -> Result<()> {
    arg_required(arguments, "route", "string", "The name of the route")?;
    arg_default(
        arguments,
        "parameters",
        "array",
        "An array of parameters",
        Array::new(),
    )?;
    arg_default(
        arguments,
        "referenceType",
        "string",
        "The type of reference to be generated (one of the constants)",
        "absolute",
    )
}

/// `f:be.link`.
pub struct Link {
    tag: TagBased,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            tag: TagBased::new("a"),
        }
    }
}

impl ViewHelper for Link {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\LinkViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        route_arguments(arguments)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let uri = route_uri(this)?;
        let content = string(&this.render_children()?)?;
        let mut tag = self.tag.tag();
        tag.add_attribute("href", &Value::from(uri), true)?;
        tag.set_content(Some(content.into_bytes()));
        tag.force_closing_tag(true);
        Ok(Value::String(tag.render()))
    }
}

/// `f:be.uri`.
#[derive(Default)]
pub struct Uri;

impl ViewHelper for Uri {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\UriViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        route_arguments(arguments)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        Ok(Value::from(route_uri(this)?))
    }
}

/// The concatenated results of the ViewHelper child nodes (text nodes are skipped).
fn view_helper_children(this: &Invocation) -> Result<String> {
    let mut options = String::new();
    let context = this.rendering_context();
    if let Some(node) = this.node() {
        for child in node.children() {
            if matches!(&*child, Node::ViewHelper(_)) {
                options.push_str(&string(&evaluate(&child, &context)?)?);
            }
        }
    }
    Ok(options)
}

/// `f:be.menus.actionMenu`.
pub struct ActionMenu {
    tag: TagBased,
}

impl Default for ActionMenu {
    fn default() -> Self {
        Self {
            tag: TagBased::new("select"),
        }
    }
}

impl ViewHelper for ActionMenu {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\Menus\\ActionMenuViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        arg(
            arguments,
            "defaultController",
            "string",
            "The default controller to be used",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let options = view_helper_children(this)?;
        let services = services(this)?;
        let mut tag = self.tag.tag();
        let attributes: Array = [
            ("data-global-event", Value::from("change")),
            ("data-action-navigate", Value::from("$value")),
        ]
        .into_iter()
        .collect();
        tag.add_attributes(&attributes, true)?;
        tag.set_content(Some(options.into_bytes()));
        services
            .page_renderer
            .borrow_mut()
            .load_java_script_module("@typo3/backend/global-event-handler.js")
            .map_err(crate::resource_error)?;
        Ok(Value::from(format!(
            "<div class=\"docheader-funcmenu\">{}</div>",
            String::from_utf8_lossy(&tag.render())
        )))
    }
}

/// `f:be.menus.actionMenuItemGroup`.
pub struct ActionMenuItemGroup {
    tag: TagBased,
}

impl Default for ActionMenuItemGroup {
    fn default() -> Self {
        Self {
            tag: TagBased::new("optgroup"),
        }
    }
}

impl ViewHelper for ActionMenuItemGroup {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\Menus\\ActionMenuItemGroupViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        arg(arguments, "defaultController", "string", "Unused")?;
        arg_default(
            arguments,
            "label",
            "string",
            "The label of the option group",
            "",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let label = this.argument("label");
        self.tag.tag().add_attribute("label", &label, true)?;
        let options = view_helper_children(this)?;
        let mut tag = self.tag.tag();
        tag.set_content(Some(options.into_bytes()));
        Ok(Value::String(tag.render()))
    }
}

/// `f:be.menus.actionMenuItem`: needs an Extbase request, which is not ported.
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
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\Menus\\ActionMenuItemViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        arg_required(arguments, "label", "string", "label of the option tag")?;
        arg_required(
            arguments,
            "controller",
            "string",
            "controller to be associated with this ActionMenuItem",
        )?;
        arg_required(
            arguments,
            "action",
            "string",
            "the action to be associated with this ActionMenuItem",
        )?;
        arg_default(
            arguments,
            "arguments",
            "array",
            "additional controller arguments to be passed to the action when this ActionMenuItem is selected",
            Array::new(),
        )
    }

    fn render(&self, _this: &Invocation) -> Result<Value> {
        Err(super::runtime(
            "ViewHelper f:be.menus.actionMenuItem needs an extbase Request object to create URIs.",
            1639741792,
        ))
    }
}

/// `f:be.pageRenderer`.
#[derive(Default)]
pub struct PageRenderer;

impl ViewHelper for PageRenderer {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\PageRendererViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_default(
            arguments,
            "pageTitle",
            "string",
            "title tag of the module. Not required by default, as BE modules are shown in a frame",
            "",
        )?;
        arg(
            arguments,
            "includeCssFiles",
            "array",
            "List of custom CSS file to be loaded",
        )?;
        arg(
            arguments,
            "includeJsFiles",
            "array",
            "List of custom JavaScript file to be loaded",
        )?;
        arg(
            arguments,
            "addJsInlineLabels",
            "array",
            "Custom labels to add to JavaScript inline labels",
        )?;
        arg(
            arguments,
            "includeJavaScriptModules",
            "array",
            "List of JavaScript modules to be loaded",
        )?;
        arg(
            arguments,
            "addInlineSettings",
            "array",
            "Adds Javascript Inline Setting",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let mut renderer = services.page_renderer.borrow_mut();
        let title = this.argument("pageTitle");
        if title.to_bool() {
            renderer.set_title(&string(&title)?);
        }
        if let Value::Array(files) = this.argument("includeCssFiles") {
            for file in files.values() {
                renderer
                    .add_css_file(string(file)?, CssOptions::default())
                    .map_err(crate::resource_error)?;
            }
        }
        if let Value::Array(files) = this.argument("includeJsFiles") {
            for file in files.values() {
                renderer
                    .add_js_file(string(file)?, JsOptions::default())
                    .map_err(crate::resource_error)?;
            }
        }
        if let Value::Array(modules) = this.argument("includeJavaScriptModules") {
            for module in modules.values() {
                renderer
                    .load_java_script_module(&string(module)?)
                    .map_err(crate::resource_error)?;
            }
        }
        if let Value::Array(settings) = this.argument("addInlineSettings") {
            renderer
                .add_inline_setting_array(Some(""), &settings)
                .map_err(crate::resource_error)?;
        }
        if let Value::Array(labels) = this.argument("addJsInlineLabels")
            && !labels.is_empty()
        {
            if extbase_of(&this.rendering_context()).is_some() {
                return Err(crate::unsupported(
                    "addJsInlineLabels of f:be.pageRenderer in Extbase views",
                ));
            }
            if services.backend_user.is_none() {
                return Err(Exception::new(
                    "TypeError",
                    "TYPO3\\CMS\\Fluid\\ViewHelpers\\Be\\PageRendererViewHelper::getLanguageService(): Return value must be of type TYPO3\\CMS\\Core\\Localization\\LanguageService, null returned",
                    0,
                ));
            }
            let language = services.backend_language_service();
            let mut translated = Array::new();
            for (key, label) in labels.iter() {
                let label = language
                    .sl(&string(label)?)
                    .map_err(super::translate::localization_error)?;
                translated.insert(key.clone(), Value::from(label));
            }
            renderer.add_inline_language_label_array(&translated);
        }
        Ok(Value::from(""))
    }
}
