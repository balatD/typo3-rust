//! `Backend\Template\ModuleTemplate` as actions of backend modules use it.

use std::rc::Rc;

use typo3_php::Array;

use super::{ActionContext, Request, Response};
use crate::{Extbase, Result};

/// `ModuleTemplateFactory::create($request)` with what the action sets.
#[derive(Clone)]
pub struct ModuleView {
    /// The template below the `Templates` directories, e.g. "Blog/List".
    pub template: String,
    pub variables: Array,
    /// `setTitle()` with its context.
    pub title: String,
    pub title_context: String,
    /// `setFlashMessageQueue($this->getFlashMessageQueue())`: the module shows the flash
    /// messages of the controller.
    pub shows_flash_messages: bool,
    pub(super) request: Rc<Request>,
}

/// What a backend module needs of the running backend request, besides the services that outlive
/// it ([`HostServices`](crate::HostServices)).
pub trait ModuleHost {
    /// Renders a module view in the layout of the backend modules.
    fn render(&self, extbase: &Rc<Extbase>, view: &ModuleView) -> Result<Vec<u8>>;

    /// `BackendUtility::getPagesTSconfig()`.
    fn page_ts_config(&self, page: i64) -> Result<Array>;
}

impl ModuleView {
    pub fn request(&self) -> &Rc<Request> {
        &self.request
    }
}

impl ActionContext {
    /// A module template for [`ActionContext::module_response`].
    pub fn module_view(&self, template: &str) -> ModuleView {
        ModuleView {
            template: template.to_owned(),
            variables: Array::new(),
            title: String::new(),
            title_context: String::new(),
            shows_flash_messages: false,
            request: self.request.clone(),
        }
    }

    /// `$moduleTemplate->renderResponse()`: rendered as soon as the action has returned.
    pub fn module_response(&self, view: ModuleView) -> Response {
        Response {
            module: Some(view),
            ..Response::new("text/html; charset=utf-8", Vec::new())
        }
    }
}
