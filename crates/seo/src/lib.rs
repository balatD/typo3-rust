//! `typo3/cms-seo`: meta tags of pages, canonical links, hreflang tags and XML sitemaps. Templates,
//! TypoScript, the site set, labels and the TCA come from the files of the extension; the managers
//! of the meta tags and the provider of `seo_title` belong to `typo3-page-renderer`.

mod canonical;
pub mod event;
mod href_lang;
mod meta_tag;
pub mod sitemap;

use std::rc::Rc;

use typo3_extbase::Extension;
use typo3_frontend::extension::FrontendExtension;
use typo3_frontend::{ArrayValue, TypoScriptArray, UserFunctions};
use typo3_php::{Array, Value};

pub use sitemap::SitemapExtension;

/// The parts of the extension that Extbase and the frontend find by their type.
pub fn extension() -> Extension {
    Extension::new("seo")
        .href_lang_generator(href_lang::generate)
        .sitemap_provider(sitemap::PAGES, sitemap::pages::Pages)
        .sitemap_provider(sitemap::RECORDS, sitemap::records::Records)
}

/// The functions `ext_localconf.php` and the TypoScript name.
pub fn register_user_functions(functions: &mut UserFunctions) {
    functions.register(
        "TYPO3\\CMS\\Seo\\MetaTag\\MetaTagGenerator->generate",
        Rc::new(|renderer, content, _| meta_tag::generate(renderer).map(|()| content)),
    );
    functions.register(
        "TYPO3\\CMS\\Seo\\Canonical\\CanonicalGenerator->generate",
        Rc::new(|renderer, content, _| canonical::generate(renderer).map(|()| content)),
    );
    functions.register(
        "TYPO3\\CMS\\Seo\\XmlSitemap\\XmlSitemapRenderer->render",
        Rc::new(|renderer, _, configuration| {
            sitemap::render(renderer, configuration).map(Into::into)
        }),
    );
}

fn as_array(value: &Value) -> Option<&Array> {
    match value {
        Value::Array(array) => Some(array),
        _ => None,
    }
}

/// A configuration of typolink.
fn link<const N: usize>(options: [(&str, String); N]) -> TypoScriptArray {
    let options = options.into_iter();
    options
        .map(|(name, value)| (name.to_string(), ArrayValue::Value(value)))
        .collect()
}
