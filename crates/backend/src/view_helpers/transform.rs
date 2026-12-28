//! `f:transform.html` for the texts of the backend.

use std::rc::Rc;

use typo3_fluid::{ViewHelper, ViewHelperRegistry};
use typo3_fluid_typo3::context::{LinkFactory, Request};
use typo3_frontend::TransformHtml;

use crate::Error;
use crate::shell::Shell;

const CLASS: &str = "TYPO3\\CMS\\Fluid\\ViewHelpers\\Transform\\HtmlViewHelper";

/// Links are an error, unless [`Links::register`] follows.
pub(crate) fn register(registry: &ViewHelperRegistry) {
    registry.register(CLASS, || {
        Rc::new(TransformHtml { links: None }) as Rc<dyn ViewHelper>
    });
}

/// Resolves links as `LinkFactory::createUri()` does for a request of the backend.
#[derive(Clone)]
pub(crate) struct Links(pub(crate) Rc<dyn LinkFactory>, Request);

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
            Rc::new(TransformHtml {
                links: Some((links.0.clone(), links.1.clone())),
            }) as Rc<dyn ViewHelper>
        });
    }
}
