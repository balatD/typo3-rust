//! `f:transform.html` for the texts of the backend, with `HtmlWorker::transformUri()`.

use std::rc::Rc;

use typo3_fluid::view_helper::{ArgumentDefinition, ArgumentDefinitions};
use typo3_fluid::{Invocation, ViewHelper, ViewHelperRegistry};
use typo3_fluid_typo3::context::{LinkFactory, Request};
use typo3_html_sanitizer::dom::{Document, NodeId};
use typo3_php::{Array, Value};

use crate::Error;
use crate::php::to_string;
use crate::shell::Shell;

const CLASS: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Transform\\HtmlViewHelper";

/// Links are an error, unless [`Links::register`] follows.
pub(crate) fn register(registry: &ViewHelperRegistry) {
    registry.register(CLASS, || {
        Rc::new(Html { links: None }) as Rc<dyn ViewHelper>
    });
}

/// Resolves links as `LinkFactory::createUri()` does for a request of the backend.
#[derive(Clone)]
pub(crate) struct Links(Rc<dyn LinkFactory>, Request);

pub(crate) fn links(shell: &Shell<'_, '_>) -> Result<Links, Error> {
    let content = typo3_frontend::BackendContent::new(
        shell.scope.instance,
        crate::extbase::context(shell.scope),
        &shell.request.normalized_params,
        None,
        crate::fal::view_files_without_user(shell),
    )
    .map_err(crate::extbase::frontend_error)?;
    let request = crate::view::fluid_request(shell.request);
    Ok(Links(content.links(), request))
}

impl Links {
    pub(crate) fn register(&self, registry: &ViewHelperRegistry) {
        let links = self.clone();
        registry.register(CLASS, move || {
            Rc::new(Html {
                links: Some(links.clone()),
            }) as Rc<dyn ViewHelper>
        });
    }
}

struct Html {
    links: Option<Links>,
}

/// `HtmlWorker::*_ON_FAILURE`.
#[derive(Clone, Copy)]
enum OnFailure {
    Nothing,
    RemoveTag,
    RemoveAttribute,
    RemoveEnclosure,
}

impl Html {
    /// `transformUri()`: resolves the links in the attributes a selector such as "a.href" names.
    fn transform(
        &self,
        document: &mut Document,
        mount: NodeId,
        selector: &str,
        on_failure: OnFailure,
    ) -> typo3_fluid::Result<()> {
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
                let Some(Links(links, request)) = &self.links else {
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

impl ViewHelper for Html {
    fn class_name(&self) -> &str {
        CLASS
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> typo3_fluid::Result<()> {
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

    fn argument_definitions(&self) -> typo3_fluid::Result<Rc<ArgumentDefinitions>> {
        super::image::own_arguments(self)
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> typo3_fluid::Result<Value> {
        let content = to_string(&this.render_children()?);
        let (mut document, fragment) = typo3_html::html5::parse_fragment(content.as_bytes())
            .map_err(|error| super::sanitize::fluid_error(error.into()))?;
        let on_failure = match to_string(&this.argument("onFailure")).as_str() {
            "" | "null" => OnFailure::Nothing,
            "removeTag" => OnFailure::RemoveTag,
            "removeAttr" => OnFailure::RemoveAttribute,
            _ => OnFailure::RemoveEnclosure,
        };
        let selector = to_string(&this.argument("selector"));
        self.transform(&mut document, fragment, &selector, on_failure)?;
        let html = typo3_html::html5::save_html(&document, fragment);
        Ok(Value::from(String::from_utf8_lossy(&html).into_owned()))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
