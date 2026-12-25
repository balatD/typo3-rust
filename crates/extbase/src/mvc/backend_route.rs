//! The targets of backend routes (`Configuration/Backend/Routes.yaml`, `AjaxRoutes.yaml` and the
//! routes of modules) that extensions bring.

use std::rc::Rc;

use typo3_authentication::BackendUser;
use typo3_fluid_typo3::Request;
use typo3_php::{Array, Key};

use super::{ModuleHost, ModuleView, Response};
use crate::{Extbase, Result};

/// The target of a route. The server has checked the access options of the route before.
pub type RouteHandler = Rc<dyn Fn(&RouteContext) -> Result<Response>>;

/// The backend request a route target answers.
pub struct RouteContext<'h> {
    pub extbase: &'h Rc<Extbase>,
    pub host: &'h dyn ModuleHost,
    /// `getQueryParams()`, `getParsedBody()`, the identifiers of the route and the module.
    pub request: Request,
    /// `getHeaders()`.
    pub headers: Vec<(String, String)>,
    /// The values of the placeholders in the path (`RouteResult::getArguments()`).
    pub arguments: Array,
}

impl RouteContext<'_> {
    /// `getMethod()`: "GET", "POST", ...
    pub fn method(&self) -> Result<String> {
        Ok(self.extbase.services().http()?.method)
    }

    /// The value of a placeholder in the path, `None` if it was left out.
    pub fn argument(&self, name: &str) -> Option<&str> {
        self.arguments.get(&Key::from(name))?.as_str()
    }

    /// `$GLOBALS['BE_USER']`, an error on a public route without login.
    pub fn user(&self) -> Result<BackendUser> {
        self.extbase.services().backend_user()
    }

    /// `UriBuilder::buildUriFromRoute()`, with the token the route needs.
    pub fn uri(&self, route: &str, parameters: &Array) -> Result<String> {
        self.host.uri(route, parameters)
    }

    /// A module template for [`RouteContext::module_response`].
    pub fn module_view(&self, template: &str) -> ModuleView {
        ModuleView::new(template, None)
    }

    /// `$moduleTemplate->renderResponse()`: rendered as soon as the target has returned.
    pub fn module_response(&self, view: ModuleView) -> Response {
        Response::of_module(view)
    }
}
