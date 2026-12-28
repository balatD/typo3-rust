//! `CanonicalGenerator`.

use typo3_frontend::{ArrayValue, ContentObjectRenderer, Error, TypoScriptArray};
use typo3_page::{Field, RootlineUtility};
use typo3_page_renderer::{DocType, util::implode_attributes};
use typo3_php::Array;

use crate::event::{CanonicalGenerationDisabled, ModifyUrlForCanonicalTagEvent};
use crate::link;

fn text<'c>(config: &'c TypoScriptArray, name: &str) -> &'c str {
    match config.get(name) {
        Some(ArrayValue::Value(value)) => value,
        _ => "",
    }
}

fn is_set(value: &str) -> bool {
    !value.is_empty() && value != "0"
}

/// `generate()`.
pub fn generate(renderer: &mut ContentObjectRenderer<'_>) -> Result<(), Error> {
    let services = renderer.services()?;
    let page = services.page.page_record.clone();
    let disabled = if is_set(text(&renderer.request().config, "disableCanonical")) {
        Some(CanonicalGenerationDisabled {
            code: 1706104146,
            message: "Generation of the canonical tag is disabled via TypoScript \"disableCanonical\"",
        })
    } else if page.get("no_index").map_or(0, Field::as_int) == 1 {
        Some(CanonicalGenerationDisabled {
            code: 1706104147,
            message: "Generation of the canonical is disabled due to \"no_index\" being set active in the page properties",
        })
    } else {
        None
    };
    let mut url = String::new();
    if disabled.is_none() {
        url = canonical_link(renderer)?;
        if url.is_empty() {
            url = content_of_another_page(renderer)?;
        }
        if url.is_empty() {
            url = page_itself(renderer)?;
        }
    }
    let request = services
        .server_request
        .clone()
        .ok_or_else(|| Error::Unsupported("the canonical link of a page without request".into()))?;
    let event = services
        .context
        .events
        .dispatch(|| ModifyUrlForCanonicalTagEvent {
            request,
            page,
            url: url.clone(),
            canonical_generation_disabled: disabled,
        })
        .map_err(typo3_frontend::extension::listener_error)?;
    if let Some(event) = event {
        url = event.url;
    }
    if url.is_empty() {
        return Ok(());
    }
    let doc_type = DocType::from_configuration_key(text(&renderer.request().config, "doctype"));
    let mut attributes = Array::new();
    attributes.insert("rel", "canonical");
    attributes.insert("href", url);
    let tag = format!(
        "<link {}{}>\n",
        implode_attributes(&attributes, true, false),
        if doc_type.is_xml_compliant() { "/" } else { "" }
    );
    services.page_renderer.borrow_mut().add_header_data(&tag);
    Ok(())
}

fn absolute(renderer: &mut ContentObjectRenderer<'_>, parameter: String) -> Result<String, Error> {
    renderer.create_url(&link([
        ("parameter", parameter),
        ("forceAbsoluteUrl", "1".into()),
    ]))
}

/// `checkForCanonicalLink()`.
fn canonical_link(renderer: &mut ContentObjectRenderer<'_>) -> Result<String, Error> {
    let services = renderer.services()?;
    let configured = services.page.page_record.get("canonical_link");
    match configured.map(Field::as_string).filter(|link| is_set(link)) {
        Some(link) => absolute(renderer, link),
        None => Ok(String::new()),
    }
}

/// `checkContentFromPid()`.
fn content_of_another_page(renderer: &mut ContentObjectRenderer<'_>) -> Result<String, Error> {
    let page = &renderer.request().page;
    let content_from = page.content_from_pid;
    if page.id == content_from || content_from <= 0 {
        return Ok(String::new());
    }
    let services = renderer.services()?;
    let source = services.page_repository().get_page(content_from, true)?;
    let configured = source.get("canonical_link").map(Field::as_string);
    let target = configured.filter(|link| is_set(link));
    absolute(renderer, target.unwrap_or_else(|| content_from.to_string()))
}

/// `checkDefaultCanonical()`: the page without mount point, with the parameters that select its
/// content.
fn page_itself(renderer: &mut ContentObjectRenderer<'_>) -> Result<String, Error> {
    let services = renderer.services()?;
    let id = renderer.request().page.id;
    let (connection, tca) = (&services.connection, &services.tca);
    let root_line = RootlineUtility::new(
        id,
        "",
        connection,
        tca,
        services.context.clone(),
        services.globals,
    )?
    .get()?;
    let is_root = |page: &typo3_page::Record| page.get("is_siteroot").is_some_and(Field::is_truthy);
    if !root_line.iter().any(is_root) {
        return Ok(String::new());
    }
    let arguments = services.page_arguments.as_ref();
    let page_type = arguments.map_or("0", |arguments| arguments.page_type());
    let mut configuration = link([
        ("parameter", format!("{id},{page_type}")),
        ("forceAbsoluteUrl", "1".into()),
        ("addQueryString", "1".into()),
    ]);
    let excluded = renderer.parameters_without_canonical()?.join(",");
    configuration.insert(
        "addQueryString.".into(),
        ArrayValue::Array(link([("exclude", excluded)])),
    );
    renderer.without_mount_point(|renderer| renderer.create_url(&configuration))
}
