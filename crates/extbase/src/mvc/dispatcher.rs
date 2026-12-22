//! `Mvc\Dispatcher`. Not ported yet.

use std::rc::Rc;

use super::{Request, Response};
use crate::{Error, Extbase, Result};

pub struct Dispatcher;

impl Dispatcher {
    /// `dispatch()`: calls the controller until its response is no forward.
    pub fn dispatch(extbase: &Rc<Extbase>, request: Request) -> Result<Response> {
        extbase.registry().controller(&request.controller_class)?;
        Err(Error::unsupported("the Extbase dispatcher"))
    }
}
