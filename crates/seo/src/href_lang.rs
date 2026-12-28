//! `HrefLangGenerator`.

use typo3_frontend::event::ModifyHrefLangTagsEvent;
use typo3_frontend::extension::php_string;
use typo3_frontend::{ContentObjectRenderer, Error, Services};
use typo3_page::{Field, Record};
use typo3_php::{Array, Value};
use typo3_site::uri::Uri;

use crate::as_array;

/// `__invoke()`.
pub fn generate(
    renderer: &mut ContentObjectRenderer<'_>,
    event: &mut ModifyHrefLangTagsEvent,
) -> Result<(), Error> {
    let services = renderer.services()?;
    let page = &services.page.page_record;
    if page.get("no_index").map_or(0, Field::as_int) == 1 || !services.page.mount_point.is_empty() {
        return Ok(());
    }
    let menu = renderer.language_menu()?;
    let id = renderer.request().page.id;
    for item in menu.values().filter_map(as_array) {
        let (url, language) = (text(item, "link"), text(item, "hreflang"));
        if url.is_empty() || url == "0" || language.is_empty() || language == "0" {
            continue;
        }
        let language_id = match item.get(&"languageId".into()) {
            Some(Value::Int(id)) => *id,
            _ => 0,
        };
        // A page that is not translated, or that another address stands for, has no tag
        let canonical = match canonical_of(&services, page, id, language_id)? {
            Some(link) => link,
            None => continue,
        };
        if canonical.is_empty() || canonical == "0" {
            event
                .href_langs
                .insert(language, absolute(&services, &url)?);
        }
    }
    let default = menu.values().next().and_then(as_array);
    let default = default.map(|item| text(item, "hreflang"));
    if event.href_langs.len() > 1
        && let Some(url) = default.and_then(|language| event.href_langs.get(&language).cloned())
    {
        event.href_langs.insert("x-default".into(), url);
    }
    Ok(())
}

fn text(item: &Array, name: &str) -> String {
    item.get(&name.into()).map(php_string).unwrap_or_default()
}

/// The `canonical_link` of the page in a language, `None` if it does not exist there.
fn canonical_of(
    services: &Services,
    page: &Record,
    id: i64,
    language_id: i64,
) -> Result<Option<String>, Error> {
    let link = |page: &Record| {
        page.get("canonical_link")
            .map_or_else(String::new, Field::as_string)
    };
    if language_id == 0 {
        return Ok(Some(match page.get("_TRANSLATION_SOURCE") {
            Some(Field::Page(source)) => link(source),
            _ => link(page),
        }));
    }
    let requested = page.get("_REQUESTED_OVERLAY_LANGUAGE");
    if requested.is_some_and(|requested| *requested == Field::Int(language_id)) {
        return Ok(Some(link(page)));
    }
    let site = services.site.as_ref();
    let language = site.and_then(|site| site.language_by_id(language_id).ok());
    let Some(language) = language else {
        return Ok(None);
    };
    let translated = services
        .page_repository_for_language(typo3_routing::language_aspect(language))
        .get_page(id, false)?;
    let is_translated = translated
        .get("_LOCALIZED_UID")
        .is_some_and(|uid| *uid != Field::Null);
    Ok(is_translated.then(|| link(&translated)))
}

/// `getAbsoluteUrl()`.
fn absolute(services: &Services, url: &str) -> Result<String, Error> {
    let uri = Uri::parse(url).map_err(|error| Error::Exception {
        code: error.code.max(0) as u64,
        message: error.message,
    })?;
    if !uri.host.is_empty() {
        return Ok(url.to_string());
    }
    let mut base = services
        .language_or_default()
        .map(|language| language.base)
        .unwrap_or_default();
    base.path = uri.path;
    if !uri.query.is_empty() {
        base.query = uri.query;
    }
    Ok(base.to_string())
}
