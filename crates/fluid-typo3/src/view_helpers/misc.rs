//! `f:cObject`, `f:debug`, `f:debug.render`, `f:flashMessages` and TYPO3's `f:render`.

use std::rc::Rc;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{
    Exception, Invocation, ScopedVariableProvider, StandardVariableProvider, ViewHelper,
    ViewHelperRegistry,
};
use typo3_php::{Array, Key, Value};

use super::render::RECORD_INTERFACE;
use super::{arg, arg_default, arg_required, class, request, services, string};
use crate::Result;
use crate::context::extbase_of;
use crate::messaging::FlashMessageRenderer;

/// `f:cObject`: the path checks of the ViewHelper, rendering by the frontend's content object
/// renderer.
#[derive(Default)]
pub struct CObject;

impl ViewHelper for CObject {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\CObjectViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "data",
            "mixed",
            "the data to be used for rendering the cObject. Can be an object, array or string. If this argument is not set, child nodes will be used",
        )?;
        arg_required(
            arguments,
            "typoscriptObjectPath",
            "string",
            "the TypoScript setup path of the TypoScript object to render",
        )?;
        arg(arguments, "currentValueKey", "string", "currentValueKey")?;
        arg_default(
            arguments,
            "table",
            "string",
            "the table name associated with \"data\" argument. Typically tt_content or one of your custom tables. This argument should be set if rendering a FILES cObject where file references are used, or if the data argument is a database record.",
            "",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("data")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let data = this.render_children()?;
        let path = string(&this.argument("typoscriptObjectPath"))?;
        let Some(request) = request(this) else {
            return Err(super::runtime(
                "Required request not found in RenderingContext",
                1724243608,
            ));
        };
        let mut current = None;
        let data = match data {
            Value::Null => Array::new(),
            Value::Array(data) => data,
            Value::Object(object) if object.instance_of(RECORD_INTERFACE) => {
                let data = match object.call_method("getRawRecord", Vec::new())? {
                    Value::Object(raw) => raw.call_method("toArray", vec![Value::Bool(true)])?,
                    _ => object.call_method("toArray", Vec::new())?,
                };
                match data {
                    Value::Array(data) => data,
                    _ => Array::new(),
                }
            }
            Value::Object(_) => return Err(crate::unsupported("objects as data of f:cObject")),
            Value::String(_) | Value::Int(_) | Value::Float(_) => {
                current = Some(Value::from(string(&data)?));
                [(0, data)].into_iter().collect()
            }
            other => typo3_php::operators::to_array(&other),
        };
        if current.is_none() {
            let key = this.argument("currentValueKey");
            if !key.is_null() {
                current = data
                    .get(&Key::from(string(&key)?.as_str()))
                    .filter(|v| !v.is_null())
                    .cloned();
            }
        }
        let Some(typoscript) = &request.typoscript else {
            return Err(crate::unsupported(
                "f:cObject without frontend TypoScript (Extbase configuration)",
            ));
        };
        let mut segments = crate::php::trim_explode(".", &path, false);
        let last = segments.pop().unwrap_or_default();
        let empty = Array::new();
        let mut setup: &Array = &typoscript.setup;
        for segment in segments {
            match setup.get(&Key::from(format!("{segment}.").as_str())) {
                Some(Value::Array(nested)) => setup = nested,
                Some(_) => setup = &empty,
                None => {
                    return Err(Exception::invalid_argument_value(
                        format!("TypoScript object path \"{path}\" does not exist"),
                        1253191023,
                    ));
                }
            }
        }
        let Some(name) = setup
            .get(&Key::from(last.as_str()))
            .filter(|v| !v.is_null())
        else {
            return Err(Exception::invalid_argument_value(
                format!("No Content Object definition found at TypoScript object path \"{path}\""),
                1540246570,
            ));
        };
        let services = services(this)?;
        let Some(renderer) = services.content_object_renderer.clone() else {
            return Err(crate::unsupported(
                "f:cObject without content object renderer",
            ));
        };
        let conf = match setup.get(&Key::from(format!("{last}.").as_str())) {
            Some(Value::Array(conf)) => conf.clone(),
            _ => Array::new(),
        };
        Ok(Value::from(renderer.c_obj_get_single(
            &request,
            &data,
            &string(&this.argument("table"))?,
            current.as_ref(),
            &string(name)?,
            &conf,
            &path,
        )?))
    }
}

/// `f:debug` (Extbase's `DebuggerUtility::var_dump()`).
#[derive(Default)]
pub struct Debug;

impl ViewHelper for Debug {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\DebugViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "title",
            "string",
            "optional custom title for the debug output",
        )?;
        arg_default(
            arguments,
            "maxDepth",
            "int",
            "Sets the max recursion depth of the dump (defaults to 8). De- or increase the number according to your needs and memory limit.",
            8,
        )?;
        arg_default(
            arguments,
            "plainText",
            "bool",
            "If TRUE, the dump is in plain text, if FALSE the debug output is in HTML format.",
            false,
        )?;
        arg_default(
            arguments,
            "ansiColors",
            "bool",
            "If TRUE, ANSI color codes is added to the plaintext output, if FALSE (default) the plaintext debug output not colored.",
            false,
        )?;
        arg_default(
            arguments,
            "inline",
            "bool",
            "if TRUE, the dump is rendered at the position of the <f:debug> tag. If FALSE (default), the dump is displayed at the top of the page.",
            false,
        )?;
        arg(
            arguments,
            "blacklistedClassNames",
            "array",
            "An array of class names (RegEx) to be filtered. Default is an array of some common class names.",
        )?;
        arg(
            arguments,
            "blacklistedPropertyNames",
            "array",
            "An array of property names and/or array keys (RegEx) to be filtered. Default is an array of some common property names.",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, _this: &Invocation) -> Result<Value> {
        Err(crate::unsupported("Extbase's DebuggerUtility::var_dump()"))
    }
}

/// `f:debug.render` (deprecated): renders like `f:render`, the debug wrapper is not ported.
#[derive(Default)]
pub struct DebugRender;

impl ViewHelper for DebugRender {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Debug\\RenderViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_default(
            arguments,
            "debug",
            "boolean",
            "If true, the admin panel shows debug information if activated,",
            true,
        )?;
        arg(
            arguments,
            "section",
            "string",
            "Section to render - combine with partial to render section in partial",
        )?;
        arg(
            arguments,
            "partial",
            "string",
            "Partial to render, with or without section",
        )?;
        arg_default(
            arguments,
            "arguments",
            "array",
            "Array of variables to be transferred. Use {_all} for all variables",
            Array::new(),
        )?;
        arg_default(
            arguments,
            "optional",
            "boolean",
            "If TRUE, considers the *section* optional. Partial never is.",
            false,
        )?;
        arg(
            arguments,
            "default",
            "mixed",
            "Value (usually string) to be displayed if the section or partial does not exist",
        )?;
        arg(
            arguments,
            "contentAs",
            "string",
            "If used, renders the child content and adds it as a template variable with this name for use in the partial/section",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        if this.argument("debug").to_bool() {
            return Err(crate::unsupported("the debug wrapper of f:debug.render"));
        }
        let section = this.argument("section");
        let partial = this.argument("partial");
        let mut arguments = typo3_php::operators::to_array(&this.argument("arguments"));
        let optional = this.argument("optional").to_bool();
        let tag_content = this.render_children()?;
        let content_as = this.argument("contentAs");
        if !content_as.is_null() {
            arguments.insert(
                Key::from(string(&content_as)?.as_str()),
                tag_content.clone(),
            );
        }
        let view = this
            .rendering_context()
            .view_helper_variable_container()
            .view();
        let mut content = Value::from("");
        if let Some(view) = view {
            if !partial.is_null() {
                let partial = crate::php::value_to_bytes(&partial)?;
                let section = if section.is_null() {
                    None
                } else {
                    Some(crate::php::value_to_bytes(&section)?)
                };
                content = view.render_partial(&partial, section.as_deref(), arguments, optional)?;
            } else if !section.is_null() {
                content = view.render_section(
                    &crate::php::value_to_bytes(&section)?,
                    arguments,
                    optional,
                )?;
            }
        }
        if matches!(&content, Value::String(s) if s.is_empty()) {
            content = match this.argument("default") {
                Value::Null => Value::from(string(&tag_content)?),
                default => default,
            };
        }
        Ok(content)
    }
}

/// `f:flashMessages`.
#[derive(Default)]
pub struct FlashMessages;

impl ViewHelper for FlashMessages {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\FlashMessagesViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "queueIdentifier",
            "string",
            "Flash-message queue to use",
        )?;
        arg(
            arguments,
            "as",
            "string",
            "The name of the current flashMessage variable for rendering inside",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let mut queue = this.argument("queueIdentifier");
        if let Some(extbase) = extbase_of(&this.rendering_context())
            && queue.is_null()
        {
            queue = Value::from(extbase.flash_message_queue.as_str());
        }
        if queue.is_null() {
            return Err(super::runtime(
                "ViewHelper f:flashMessages needs an extbase Request object to resolve the Queue identifier magically. When not in extbase context, set attribute \"queueIdentifier\".",
                1639821269,
            ));
        }
        let services = services(this)?;
        let messages = services
            .flash_messages
            .get_all_messages_and_flush(&string(&queue)?)?;
        if messages.is_empty() {
            return Ok(Value::from(""));
        }
        let as_name = this.argument("as");
        if as_name.is_null() {
            let request = request(this);
            let renderer =
                FlashMessageRenderer::resolve(services.configuration.is_cli, request.as_deref());
            return Ok(Value::from(
                renderer.render(&messages, &services.icon_factory)?,
            ));
        }
        let list: Array = messages.into_iter().map(Value::object).collect();
        let variables: Array = [(Key::from(string(&as_name)?.as_str()), Value::Array(list))]
            .into_iter()
            .collect();
        let context = this.rendering_context();
        let global = context.variable_provider();
        let scoped = Rc::new(ScopedVariableProvider::new(
            global.clone(),
            StandardVariableProvider::from_array(variables),
        ));
        context.set_variable_provider(scoped);
        let content = this.render_children();
        context.set_variable_provider(global);
        Ok(Value::from(string(&content?)?))
    }
}

thread_local! {
    static STANDALONE: Rc<ViewHelperRegistry> = ViewHelperRegistry::standalone();
}

const STANDALONE_RENDER: &str = "TYPO3Fluid\\Fluid\\ViewHelpers\\RenderViewHelper";

/// TYPO3's `f:render`: the standalone ViewHelper with the `debug` argument.
pub struct Render {
    inner: Rc<dyn ViewHelper>,
}

impl Default for Render {
    fn default() -> Self {
        Self {
            inner: STANDALONE.with(|registry| {
                registry
                    .create(STANDALONE_RENDER)
                    .expect("the standalone registry has f:render")
            }),
        }
    }
}

impl ViewHelper for Render {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\RenderViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        self.inner.initialize_arguments(arguments)?;
        arg_default(
            arguments,
            "debug",
            "boolean",
            "If true, the admin panel shows debug information if activated,",
            true,
        )
    }

    fn escape_output(&self) -> bool {
        self.inner.escape_output()
    }

    fn escape_children(&self) -> Option<bool> {
        self.inner.escape_children()
    }

    fn content_argument_name(&self) -> Option<&str> {
        self.inner.content_argument_name()
    }

    fn initialize(&self, this: &Invocation) -> Result<()> {
        self.inner.initialize(this)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        self.inner.render(this)
    }
}
