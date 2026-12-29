//! HTML document assembly of the TYPO3 frontend, ported from `typo3/cms-core`:
//! `PageRenderer` with its marker template, `AssetCollector`/`AssetRenderer`, the meta tag
//! managers, page title providers and the system resource URLs these render.
//!
//! The frontend request handler creates a [`PageRenderer`] with the [`SystemResources`] of the
//! instance, fills it (title, meta tags, CSS/JS, header/footer data, body) and renders it with
//! [`PageRenderer::render()`]. Concatenation and compression of assets no longer exist upstream
//! (removed in TYPO3 v14). Backend rendering (`applicationType` BE) is enabled with
//! [`PageRenderer::set_backend()`].

pub mod asset;
pub mod csp;
mod css_path_fixer;
pub mod error;
pub mod javascript;
pub mod meta_tag;
pub mod ordering;
pub mod page_renderer;
pub mod page_title;
pub mod resource;
pub mod util;

pub use asset::{Asset, AssetCollector, AssetRenderer};
pub use csp::{ConsumableNonce, Directive, DirectiveHashCollection};
pub use error::{Error, Result};
pub use javascript::{ImportMap, ImportMaps, JavaScriptModuleInstruction, JavaScriptRenderer};
pub use meta_tag::{MetaTagManager, MetaTagManagerRegistry};
pub use page_renderer::{
    BackendSettings, CssEntry, CssOptions, DocType, FileArgument, InlineEntry, JsEntry, JsOptions,
    LabelLoader, Locale, NoHooks, PageAssets, PageRenderer, PageRendererState, RenderHooks,
    RenderedAssets,
};
pub use page_title::PageTitleProviderManager;
pub use resource::{
    FilesOfRequest, Package, Request, Resource, ResourceDefinition, StoredFile, StoredFiles,
    SystemResources, UriGenerationOptions, UrlConfig,
};
