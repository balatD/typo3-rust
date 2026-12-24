//! `Mvc\Dispatcher`.

use std::rc::Rc;

use super::controller::process_request;
use super::{ModuleHost, Request, Response};
use crate::{Error, Extbase, Result};

const MAXIMUM_LOOPS: usize = 100;

pub struct Dispatcher;

impl Dispatcher {
    /// `dispatch()`: calls the controller until its response is no forward.
    pub fn dispatch(
        extbase: &Rc<Extbase>,
        request: Request,
        module_host: Option<&dyn ModuleHost>,
    ) -> Result<Response> {
        let mut request = request;
        for _ in 0..MAXIMUM_LOOPS {
            if request.controller_class.is_empty() {
                return Err(Error::new(
                    "Symfony\\Component\\DependencyInjection\\Exception\\ServiceNotFoundException",
                    0,
                    "You have requested a non-existent service \"\".",
                ));
            }
            let controller = extbase.registry().controller(&request.controller_class)?;
            let response = process_request(extbase, &*controller, &request, module_host)?;
            match &response.forward {
                Some(forward) => request = request.forwarded(forward)?,
                None => {
                    extbase.dispatch(|| crate::event::AfterRequestDispatchedEvent {
                        request,
                        response: response.clone(),
                    })?;
                    return Ok(response);
                }
            }
        }
        Err(Error::new(
            "TYPO3\\CMS\\Extbase\\Mvc\\Exception\\InfiniteLoopException",
            1217839467,
            format!(
                "Could not ultimately dispatch the request after {} iterations. Most probably, an #[TYPO3\\CMS\\Extbase\\Attribute\\IgnoreValidation] attribute is missing on re-displaying a form with validation errors.",
                MAXIMUM_LOOPS + 1
            ),
        ))
    }
}
