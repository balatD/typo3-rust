//! `f:transform.html`, with `HtmlWorker::transformUri()`, and `f:sanitize.html`.

use std::rc::Rc;

use typo3_fluid::view_helper::{ArgumentDefinition, ArgumentDefinitions};
use typo3_fluid::{Exception, Invocation, Result, ViewHelper};
use typo3_fluid_typo3::context::{LinkFactory, Request};
use typo3_fluid_typo3::php::{value_to_bytes, value_to_string};
use typo3_html_sanitizer::dom::{Document, NodeId};
use typo3_php::{Array, Value};

pub(crate) const TRANSFORM: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Transform\\HtmlViewHelper";
pub(crate) const SANITIZE: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Sanitize\\HtmlViewHelper";

/// The arguments are not those cached for the ViewHelper of the class that is replaced.
fn own_arguments(view_helper: &dyn ViewHelper) -> Result<Rc<ArgumentDefinitions>> {
    let mut definitions = ArgumentDefinitions::default();
    view_helper.initialize_arguments(&mut definitions)?;
    Ok(Rc::new(definitions))
}

fn html_error(error: typo3_html::Error) -> Exception {
    match error {
        typo3_html::Error::Exception {
            class,
            code,
            message,
        } => Exception::new(class, message, code),
        typo3_html::Error::Unsupported(what) => typo3_fluid_typo3::unsupported(what),
    }
}

type Sanitizer = dyn Fn(&str, &str) -> Result<String>;

/// `f:sanitize.html` with the function that sanitizes a text with a build.
pub(crate) struct SanitizeHtml(pub Rc<Sanitizer>);

impl ViewHelper for SanitizeHtml {
    fn class_name(&self) -> &str {
        SANITIZE
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        let description = "preset name or class-like name of sanitization builder";
        let build = ArgumentDefinition::new("build", "string", description).default("default");
        arguments.register(build)?;
        Ok(())
    }

    fn argument_definitions(&self) -> Result<Rc<ArgumentDefinitions>> {
        own_arguments(self)
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let content = value_to_string(&this.render_children()?)?;
        let build = value_to_string(&this.argument("build"))?;
        Ok((self.0)(&content, &build)?.into())
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// `f:transform.html`.
pub struct TransformHtml {
    /// The links of the request; without them a link is an error.
    pub links: Option<(Rc<dyn LinkFactory>, Request)>,
}

/// `HtmlWorker::*_ON_FAILURE`.
#[derive(Clone, Copy)]
enum OnFailure {
    Nothing,
    RemoveTag,
    RemoveAttribute,
    RemoveEnclosure,
}

impl TransformHtml {
    /// `transformUri()`: resolves the links in the attributes a selector such as "a.href" names.
    fn transform(
        &self,
        document: &mut Document,
        mount: NodeId,
        selector: &str,
        on_failure: OnFailure,
    ) -> Result<()> {
        for subject in selector.split(',').map(str::trim) {
            let Some((name, attribute)) = subject
                .split_once('.')
                .filter(|(_, attribute)| !attribute.contains('.'))
            else {
                continue;
            };
            let mut elements = Vec::new();
            find(
                document,
                mount,
                name.as_bytes(),
                attribute.as_bytes(),
                &mut elements,
            );
            for element in elements {
                let uri = document
                    .attributes(element)
                    .iter()
                    .find(|other| other.ns.is_none() && other.name == attribute.as_bytes())
                    .map(|other| String::from_utf8_lossy(&other.value).into_owned())
                    .unwrap_or_default();
                let scheme = typo3_site::uri::parse_url(&uri).and_then(|parts| parts.scheme);
                if scheme.is_none_or(|scheme| scheme.is_empty() || scheme == "0") {
                    continue;
                }
                let Some((links, request)) = &self.links else {
                    return Err(typo3_fluid_typo3::unsupported(
                        "f:transform.html with links",
                    ));
                };
                let configuration: Array = [("parameter", uri.as_str())].into_iter().collect();
                match links.create("", &configuration, request)? {
                    Some(link) => {
                        for (name, value) in link.attributes {
                            if value.is_empty() || value == "0" {
                                continue;
                            }
                            let name = match name.as_str() {
                                "href" => attribute,
                                name => name,
                            };
                            let _ =
                                document.set_attribute(element, name.as_bytes(), value.as_bytes());
                        }
                    }
                    None => fail(document, element, attribute, on_failure),
                }
            }
        }
        Ok(())
    }
}

/// `//name[@attribute]` in document order; an empty name stands for all elements.
fn find(document: &Document, node: NodeId, name: &[u8], attribute: &[u8], found: &mut Vec<NodeId>) {
    for child in document.children(node) {
        if !document.is_element(child) {
            continue;
        }
        let has_name = name.is_empty() || name == b"*" || document.local_name(child) == Some(name);
        if has_name && document.has_attribute(child, attribute) {
            found.push(child);
        }
        find(document, child, name, attribute, found);
    }
}

/// `onTransformUriFailure()`.
fn fail(document: &mut Document, element: NodeId, attribute: &str, on_failure: OnFailure) {
    match on_failure {
        OnFailure::Nothing => {}
        OnFailure::RemoveTag => document.remove_child(element),
        OnFailure::RemoveAttribute => {
            document.remove_attribute(element, attribute.as_bytes());
        }
        OnFailure::RemoveEnclosure => {
            if let Some(parent) = document.parent(element) {
                for child in document.children(element) {
                    let copy = document.clone_node(child);
                    document.insert_before(parent, copy, Some(element));
                }
                document.remove_child(element);
            }
        }
    }
}

impl ViewHelper for TransformHtml {
    fn class_name(&self) -> &str {
        TRANSFORM
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        let description = "comma separated list of node attributes to be considered";
        arguments.register(
            ArgumentDefinition::new("selector", "string", description).default("a.href"),
        )?;
        let description =
            "behavior on failure, either `removeTag`, `removeAttr`, `removeEnclosure` or `null`";
        arguments.register(
            ArgumentDefinition::new("onFailure", "string", description).default("removeEnclosure"),
        )?;
        Ok(())
    }

    fn argument_definitions(&self) -> Result<Rc<ArgumentDefinitions>> {
        own_arguments(self)
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let content = value_to_bytes(&this.render_children()?)?;
        let (mut document, fragment) = typo3_html::html5::parse_fragment(&content)
            .map_err(|error| html_error(error.into()))?;
        let on_failure = match value_to_string(&this.argument("onFailure"))?.as_str() {
            "" | "null" => OnFailure::Nothing,
            "removeTag" => OnFailure::RemoveTag,
            "removeAttr" => OnFailure::RemoveAttribute,
            _ => OnFailure::RemoveEnclosure,
        };
        let selector = value_to_string(&this.argument("selector"))?;
        self.transform(&mut document, fragment, &selector, on_failure)?;
        let html = typo3_html::html5::save_html(&document, fragment);
        Ok(Value::String(html))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
