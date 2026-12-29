//! The frontend of `typo3/sysext/frontend`: the request pipeline of the frontend
//! [`Application`] (middlewares, `PageInformationFactory`, `RequestHandler`, error pages) on
//! a booted [`Instance`], and the `ContentObjectRenderer` with `stdWrap()`, `getData()` and
//! the content objects that need neither the database nor Fluid.
//!
//! A request is rendered end to end like this:
//!
//! ```no_run
//! # fn render(configuration: typo3_frontend::InstanceConfiguration) -> Result<(), typo3_frontend::Error> {
//! use typo3_frontend::{Application, Instance, RequestGlobals, RequestId, ServerRequest};
//!
//! let instance = Instance::boot(configuration)?;
//! let request = ServerRequest::get("https://example.com/about")?;
//! let request_id = RequestId { short: "0123456789abc".into(), nonce: "nonce".into() };
//! let response = Application::new(&instance).handle(request, RequestGlobals::at(1700000000, request_id))?;
//! println!("{} {:?}\n{}", response.status, response.headers.all(), response.body);
//! # Ok(())
//! # }
//! ```
//!
//! The request attributes and globals the renderer reads are explicit input in
//! [`Request`]; the renderer borrows it mutably, as registers and page parts are shared
//! by all renderers of a request.

mod application;
mod backend_content;
mod backend_typoscript;
mod bridge;
mod conditions;
mod content_object;
mod cropper;
mod data_processing;
mod debug;
mod error_controller;
mod error_handler;
pub mod event;
mod extbase;
pub mod extension;
mod fal;
mod files;
mod flexform;
mod fluid;
mod fluid_template;
mod get_data;
mod hash_contents;
mod html_view_helpers;
pub mod http;
mod image;
mod instance;
mod left_out;
pub use left_out::{ADDRESSED, ELEMENT, LEFT_OUT};
mod menu;
mod middleware;
mod normalized_params;
mod page_cache;
mod page_information;
mod page_layout;
mod page_ts_config;
mod parse_func;
pub mod php;
mod pipeline;
mod record;
mod records;
mod relation;
mod renderer;
mod request;
mod request_handler;
mod resources;
mod routing;
mod services;
mod std_wrap;
mod svg;
mod typolink;
mod utility;
mod value;

pub use application::{Application, RequestGlobals, RequestId};
pub use backend_content::BackendContent;
pub use backend_typoscript::backend_typoscript_setup;
pub use bridge::php_to_site_array;
pub use conditions::{BackendConditions, request_environment};
pub use extbase::ExtbaseSettings;
pub use fal::{FalSettings, configuration as fal_configuration, lock_root_paths};
pub use fluid::Labels;
pub use html_view_helpers::TransformHtml;
pub use http::{Headers, Response, ServerRequest};
pub use instance::{Instance, InstanceConfiguration, config_path};
pub use middleware::without_nonce;
pub use normalized_params::{ProxyConfiguration, cmp_ip, valid_ip};
pub use page_cache::{CacheDataCollector, CacheInstruction, PageCache, PageCacheEntry};
pub use page_ts_config::{backend_page_ts_config, backend_page_ts_config_tree};
pub use renderer::{ContentObjectRenderer, UserObjectType};
pub use request::{
    Context, Locale, NormalizedParams, NotCachedElement, PageInformation, PageParts, Register,
    RegisterStack, Request, Site, SiteLanguage, UserFunction, UserFunctions,
};
pub(crate) use request_handler::page_renderer_error;
pub use resources::extension_url;
pub use services::{PageDetails, RequestServices, Services};
pub use typo3_typoscript::{ArrayValue, TypoScriptArray};
pub use typolink::LinkResult;
pub use value::{Array, Value};

/// A failure upstream reports by throwing, or a limit of this port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// An `\Exception` with its upstream code.
    Exception { code: u64, message: String },
    /// A PHP engine error (`TypeError`, `ValueError`, `DivisionByZeroError`, ...).
    Engine(String),
    /// Upstream behaviour this port does not provide (typolink, parseFunc, images, ...).
    Unsupported(String),
    /// A `StatusException` the exception handler answers with an error page of this status.
    Status {
        status: u16,
        title: String,
        message: String,
        code: i64,
    },
    /// A `PropagateResponseException` of a plugin: the request handler makes the response that
    /// ends the request.
    Propagate,
    /// PHP would produce a byte string that is not valid UTF-8 here.
    NotUtf8,
}

impl Error {
    pub(crate) fn exception(code: u64, message: impl Into<String>) -> Self {
        Error::Exception {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn type_error(message: impl Into<String>) -> Self {
        Error::Engine(message.into())
    }

    pub(crate) fn unsupported(what: impl Into<String>) -> Self {
        Error::Unsupported(what.into())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Exception { code, message } => write!(f, "{message} ({code})"),
            Error::Engine(message) => f.write_str(message),
            Error::Unsupported(what) => write!(f, "not supported by the Rust port: {what}"),
            Error::Status { message, code, .. } => write!(f, "{message} ({code})"),
            Error::Propagate => f.write_str("a response that ends the request"),
            Error::NotUtf8 => f.write_str("result is not valid UTF-8"),
        }
    }
}

impl std::error::Error for Error {}
