//! `RedirectUpdate`: a page whose slug changes, with the addresses it had.

use std::rc::Rc;

use typo3_authentication::php::{to_int, to_string};
use typo3_extbase::{Error, Extbase, Result};
use typo3_php::Array;
use typo3_php::array::ArrayPath;
use typo3_site::value::Value as SiteValue;
use typo3_site::{Site, SiteLanguage};

use crate::event::SlugRedirectChangeItemCreatedEvent;
use crate::permission::record;

/// Where a source comes from: the classes of `RedirectSourceInterface`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceKind {
    /// `PlainSlugReplacementRedirectSource`: the slug below the base of the language.
    PlainSlug,
    /// `PageTypeSource`: the address of the page with a page type.
    PageType(i64),
    /// Of an extension.
    Other,
}

/// An address for which a redirect is created.
#[derive(Debug, Clone)]
pub struct RedirectSource {
    pub kind: SourceKind,
    /// `*` for all hosts.
    pub host: String,
    pub path: String,
    /// Parameters of the link to the page, e.g. `type`.
    pub target_link_parameters: Array,
}

/// `SlugRedirectChangeItem`.
#[derive(Clone)]
pub struct SlugRedirectChangeItem {
    pub default_language_page_id: i64,
    pub page_id: i64,
    pub site: Rc<Site>,
    pub site_language: SiteLanguage,
    /// The record before the change.
    pub original: Array,
    pub sources: Vec<RedirectSource>,
    /// The record after the change, once it is written.
    pub changed: Option<Array>,
}

/// A setting of the site, with the default of the extension for a site without its set.
pub(crate) fn setting(site: &Site, name: &str, default: i64) -> i64 {
    let value = site.settings.get(&format!("redirects.{name}"));
    value.map_or(default, SiteValue::to_int)
}

pub(crate) fn is_enabled(site: &Site, name: &str) -> bool {
    let value = site.settings.get(&format!("redirects.{name}"));
    value.is_none_or(SiteValue::truthy)
}

/// `SlugRedirectChangeItemFactory::create()`: `None` for a page without site, or if the site neither
/// updates slugs nor creates redirects.
pub(crate) fn create(
    extbase: &Extbase,
    page: i64,
    original: Option<Array>,
) -> Result<Option<SlugRedirectChangeItem>> {
    let original = match original {
        Some(original) => Some(original),
        None => record(extbase, "pages", page, &["*"], true)?,
    };
    let Some(original) = original.filter(|original| !original.is_empty()) else {
        return Ok(None);
    };
    let number = |name: &str| original.at(&[name]).map_or(0, to_int);
    let language = number("sys_language_uid");
    let default_language_page = match language > 0 {
        true => number("l10n_parent"),
        false => page,
    };
    let sites = extbase.services().sites()?;
    let Some(site) = extbase.site_of_page(&sites, default_language_page)? else {
        return Ok(None);
    };
    let site_language = site.language_by_id(language)?.clone();
    if !is_enabled(site, "autoUpdateSlugs") && !is_enabled(site, "autoCreateRedirects") {
        return Ok(None);
    }
    let mut item = SlugRedirectChangeItem {
        default_language_page_id: default_language_page,
        page_id: page,
        site: Rc::new(site.clone()),
        site_language,
        original,
        sources: Vec::new(),
        changed: None,
    };
    if is_viewable(extbase, &item.original) {
        add_plain_slug(&mut item);
        add_page_type_zero(extbase, &mut item)?;
    }
    let events = extbase.services().context().events;
    let event = events.dispatch(|| SlugRedirectChangeItemCreatedEvent {
        slug_redirect_change_item: item.clone(),
    })?;
    Ok(Some(
        event.map_or(item, |event| event.slug_redirect_change_item),
    ))
}

/// `PageDoktypeRegistry::isPageTypeViewable()`.
fn is_viewable(extbase: &Extbase, page: &Array) -> bool {
    let doktype = page.at(&["doktype"]).map_or(0, to_int);
    let tca = extbase.services().tca();
    let types = tca.types("pages");
    let configuration = types.and_then(|types| types.get(&doktype.to_string()));
    configuration
        .and_then(|configuration| configuration.get("isViewable"))
        .filter(|viewable| !viewable.is_null())
        .is_none_or(typo3_core::tca::php_bool)
}

fn host_or_all(host: &str) -> String {
    match host {
        "" | "0" => "*".to_string(),
        host => host.to_string(),
    }
}

/// `AddPlainSlugReplacementSource`.
fn add_plain_slug(item: &mut SlugRedirectChangeItem) {
    let base = &item.site_language.base;
    let slug = item.original.at(&["slug"]).map(to_string);
    let path = base.path.trim_end_matches('/');
    let source = RedirectSource {
        kind: SourceKind::PlainSlug,
        host: host_or_all(&base.host),
        path: format!("{path}{}", slug.unwrap_or_default()),
        target_link_parameters: Array::new(),
    };
    item.sources.insert(0, source);
}

/// `AddPageTypeZeroSource`: the address with route enhancers, instead of the plain slug if both are
/// the same.
fn add_page_type_zero(extbase: &Extbase, item: &mut SlugRedirectChangeItem) -> Result<()> {
    let services = extbase.services();
    let uri = match services.page_uri(&item.site, item.page_id, &item.site_language) {
        Ok(uri) => uri,
        Err(Error::Exception(exception)) if is_no_address(&exception.class) => return Ok(()),
        Err(error) => return Err(error),
    };
    let source = RedirectSource {
        kind: SourceKind::PageType(0),
        host: host_or_all(&uri.host),
        path: uri.path,
        target_link_parameters: Array::new(),
    };
    item.sources.retain(|other| {
        other.kind != SourceKind::PlainSlug
            || other.host != source.host
            || other.path.trim_end_matches('/') != source.path.trim_end_matches('/')
    });
    item.sources.push(source);
    Ok(())
}

/// `catch (\InvalidArgumentException | InvalidRouteArgumentsException)`.
fn is_no_address(class: &str) -> bool {
    [
        "InvalidArgumentException",
        "Symfony\\Component\\Routing\\Exception\\InvalidParameterException",
        "Symfony\\Component\\Routing\\Exception\\MissingMandatoryParametersException",
        "TYPO3\\CMS\\Core\\Routing\\InvalidRouteArgumentsException",
    ]
    .contains(&class)
}
