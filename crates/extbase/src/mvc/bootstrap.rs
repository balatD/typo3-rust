//! `Core\Bootstrap`: the entry points of plugins and backend modules. Not ported yet.

use std::rc::Rc;

use typo3_php::Array;

use super::Response;
use crate::{Error, Extbase, Result};

/// The content object a plugin runs in.
#[derive(Debug, Clone, Default)]
pub struct PluginContent {
    /// The data of the content object renderer, usually a `tt_content` row.
    pub data: Array,
    pub table: String,
    /// Whether it is a cached `USER` object, which may turn into a `USER_INT`.
    pub cached: bool,
}

pub struct Bootstrap;

impl Bootstrap {
    /// `run()` for the frontend. `None` when a cached content object has to be converted to a
    /// `USER_INT` because the action is not cacheable. The host applies status and headers.
    pub fn run(
        extbase: &Rc<Extbase>,
        configuration: &Array,
        content: &PluginContent,
    ) -> Result<Option<Response>> {
        let _ = (extbase, configuration, content);
        Err(Error::unsupported("Extbase plugins"))
    }

    /// `handleBackendRequest()` for a backend module.
    pub fn handle_backend_request(
        extbase: &Rc<Extbase>,
        extension_name: &str,
        module: &str,
    ) -> Result<Response> {
        let _ = extbase;
        Err(Error::unsupported(format!(
            "the Extbase module {module} of {extension_name}"
        )))
    }
}
