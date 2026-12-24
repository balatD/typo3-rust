//! The preview of EXT:viewpage (`page_preview`): `ViewModuleController`, a page of the frontend
//! in a frame of selectable size.

use indexmap::IndexMap;
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_page::{Globals, PageInput, PageRepository};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::page_context::{
    BackendSite, Language, LanguageStatus, PageContext, create_with_languages,
};
use crate::php::{key_string, path, to_int, to_string};
use crate::shell::Shell;
use crate::template::{
    Attributes, Breadcrumb, Button, DropDownButton, DropDownItem, DropDownKind, LinkButton,
    ModuleTemplate,
};

const LABELS: &str = "LLL:EXT:viewpage/Resources/Private/Language/locallang.xlf:";

/// `handleRequest()`.
pub(crate) fn handle_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let context = request.page_context.clone().ok_or_else(|| {
        Error::exception(
            "RuntimeException",
            1763630591,
            "Required PageContext not available",
        )
    })?;
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "page_preview")?;
    view.module_id = "typo3-module-viewpage".into();
    view.set_title(
        &shell.sl("viewpage.module:title")?,
        &context.page_title(None),
    );
    if let Some(page) = context
        .page_record
        .as_ref()
        .filter(|page| context.is_accessible() && page.contains_key(&Key::from("uid")))
    {
        view.doc_header.breadcrumb = Breadcrumb::Page(page.clone());
    }
    let empty = |view: ModuleTemplate<'_, '_, '_>| -> Result<Response, Error> {
        let info = shell.sl(&format!("{LABELS}noValidPageSelected"))?;
        view.render_response(Some("Empty"), None, [("info", info)].into_iter().collect())
    };
    if !is_valid_page(&shell, &context)? {
        view.doc_header.automatic_reload_button = false;
        return empty(view);
    }
    let languages = preview_languages(&shell, &context)?;
    let mut language = context.primary_language_id();
    let mut context = (*context).clone();
    if !languages.contains_key(&language) {
        language = 0;
        context = create_with_languages(&shell, context.page_id, &[0])?;
    }
    let settings = context.module_ts_config("web_view");
    let page_type = settings.get(&Key::from("type")).map_or(0, to_int);
    let uri = crate::preview::page_uri_of_type(scope, context.page_id, language, page_type)?;
    if uri.is_empty() {
        return empty(view);
    }
    doc_header(&mut view, &context, &languages, language, &uri)?;
    let data = crate::modules::module_data_of(request);
    let state = |name: &str| match path(&data, &["States", name]) {
        Some(Value::Array(state)) => state.clone(),
        _ => Array::new(),
    };
    let size = |state: &mut Array| {
        for (name, default) in [("width", 320), ("height", 480)] {
            let value = state
                .get(&Key::from(name))
                .filter(|value| !value.is_null())
                .cloned()
                .unwrap_or(Value::Int(default));
            let value =
                typo3_datahandler::php::force_integer_in_range(&value, 300, 2_000_000_000, 0);
            state.insert(name, value);
        }
    };
    let mut current = state("current");
    if current.get(&Key::from("label")).is_none_or(Value::is_null) {
        current.insert("label", shell.sl(&format!("{LABELS}custom"))?);
    }
    size(&mut current);
    let mut custom = state("custom");
    size(&mut custom);
    let parsed = typo3_site::uri::Uri::parse(&uri).unwrap_or_default();
    if !parsed.scheme.is_empty() && !parsed.host.is_empty() {
        let port = parsed.port().map(|port| format!(":{port}"));
        *scope.frame_source.borrow_mut() = Some(format!(
            "{}://{}{}",
            parsed.scheme,
            parsed.host,
            port.unwrap_or_default()
        ));
    }
    let variables: Array = [
        ("current", Value::Array(current)),
        ("custom", Value::Array(custom)),
        ("presetGroups", Value::Array(presets(&shell, &settings)?)),
        ("url", Value::from(uri)),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("Show"), None, variables)
}

/// `isValidPage()`: an accessible page of a type that has a preview.
fn is_valid_page(shell: &Shell<'_, '_>, context: &PageContext) -> Result<bool, Error> {
    let Some(page) = context
        .page_record
        .as_ref()
        .filter(|_| context.is_accessible() && context.page_id != 0)
    else {
        return Ok(false);
    };
    let doktype = page.get(&Key::from("doktype")).map_or(0, to_int);
    let preview = path(&context.page_ts_config, &["TCEMAIN", "preview"]);
    if let Some(Value::Array(preview)) = preview
        && let Some(excluded) = preview
            .get(&Key::from("disableButtonForDokType"))
            .filter(|value| !value.is_null())
    {
        let excluded = typo3_backend_utility::php::int_explode(&to_string(excluded), true);
        return Ok(!excluded.contains(&doktype));
    }
    Ok(crate::context_menu::is_page_type_viewable(
        shell.scope,
        doktype,
    ))
}

/// `getPreviewLanguages()`: the languages the page can be shown in.
fn preview_languages(
    shell: &Shell<'_, '_>,
    context: &PageContext,
) -> Result<IndexMap<i64, Language>, Error> {
    let mut languages = IndexMap::new();
    let shared = context.module_ts_config("SHARED");
    let disabled = path(&shared, &["view", "disableLanguageSelector"]);
    if disabled.is_some_and(|value| matches!(value, Value::String(value) if value == b"1")) {
        return Ok(languages);
    }
    let instance = shell.scope.instance;
    let globals = shell.scope.globals.exec_time;
    let flag = |name: &str| path(&instance.frontend, &[name]).is_some_and(Value::to_bool);
    let page_context = crate::extbase::context(shell.scope);
    let repository = PageRepository::new(
        &instance.connection,
        &instance.tca,
        page_context,
        Globals {
            sim_exec_time: globals,
            sim_access_time: shell.scope.globals.access_time(),
            enable_mount_pids: flag("enable_mount_pids"),
            hide_pages_if_not_translated_by_default: flag("hidePagesIfNotTranslatedByDefault"),
        },
    );
    let page_error =
        |error: typo3_page::Error| Error::exception("Exception", error.code as i64, error.message);
    for item in &context.language_information.language_items {
        if item.status == LanguageStatus::Unavailable {
            continue;
        }
        let id = item.language.language_id;
        let aspect = match &context.site {
            BackendSite::Site(site) => match site.language_by_id(id) {
                Ok(language) => typo3_routing::language_aspect(language),
                Err(_) => continue,
            },
            BackendSite::Null => typo3_page::LanguageAspect::new(id),
        };
        let page = repository
            .get_page(context.page_id, false)
            .map_err(page_error)?;
        let overlay = typo3_page::LanguageAspect::new(id);
        let page = repository
            .get_page_overlay(PageInput::Record(page), Some(&overlay))
            .map_err(page_error)?;
        if repository.is_page_suitable_for_language(&page, &aspect) {
            languages.insert(id, item.language.clone());
        }
    }
    Ok(languages)
}

/// `registerDocHeader()`.
fn doc_header(
    view: &mut ModuleTemplate<'_, '_, '_>,
    context: &PageContext,
    languages: &IndexMap<i64, Language>,
    language: i64,
    uri: &str,
) -> Result<(), Error> {
    let shell = view.shell;
    let arguments = |language: i64| {
        let mut arguments = Array::new();
        arguments.insert("id", context.page_id);
        arguments.set_at(&["languages", "0"], language);
        arguments
    };
    if languages.len() > 1 {
        let mut selector = DropDownButton {
            label: shell.sl("core.core:labels.language")?,
            show_active_label_text: true,
            show_label_text: true,
            ..Default::default()
        };
        for (id, entry) in languages {
            let mut item = DropDownItem::new(DropDownKind::Radio)
                .with_label(entry.title.clone())
                .with_href(shell.uri("page_preview", &arguments(*id))?)
                .with_active(*id == language);
            if !entry.flag_identifier.is_empty() {
                item = item.with_icon(view.icon(&entry.flag_identifier, IconSize::Medium)?);
            }
            selector.items.push(item);
        }
        view.doc_header.language_selector = Some(Button::DropDown(selector));
    }
    let open: Array = [
        Value::from(uri),
        Value::Bool(true),
        Value::from("newTYPO3frontendWindow"),
    ]
    .into_iter()
    .collect();
    let button = LinkButton {
        href: uri.to_string(),
        title: shell
            .sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.showPage")?,
        show_label_text: true,
        icon: Some(view.icon("actions-view-page", IconSize::Small)?),
        attributes: Attributes::from([
            (
                "data-dispatch-action",
                "TYPO3.WindowManager.localOpen".to_string(),
            ),
            (
                "data-dispatch-args",
                // escaped here and again by the button
                crate::php::htmlspecialchars(&crate::shell::json_for_html_attribute(
                    &Value::Array(open),
                )),
            ),
        ]),
        ..Default::default()
    };
    view.doc_header.add_button(Button::Link(button), "left", 1);
    let button = view.qr_code_button(uri)?;
    view.doc_header.add_button(button, "left", 1);
    let title = format!(
        "{}: {} [{}]",
        shell.sl("viewpage.module:short_description")?,
        context.page_title(None),
        context.page_id
    );
    view.set_shortcut_context("page_preview", &title, &arguments(language))
}

/// `getPreviewPresets()`: the sizes of page TSconfig by kind of device.
fn presets(shell: &Shell<'_, '_>, settings: &Array) -> Result<Array, Error> {
    let mut groups = Array::new();
    for group in ["desktop", "tablet", "mobile", "unidentified"] {
        groups.insert(group, Array::new());
    }
    let Some(Value::Array(widths)) = settings.get(&Key::from("previewFrameWidths")) else {
        return Ok(groups);
    };
    for (key, configuration) in widths.iter() {
        let key = key_string(key);
        let text = |name: &str| match configuration {
            Value::Array(configuration) => configuration
                .get(&Key::from(name))
                .filter(|value| !value.is_null())
                .map(to_string),
            _ => None,
        };
        let pixels = |name: &str| {
            text(name)
                .filter(|value| !value.contains('%'))
                .map(|value| to_int(&Value::from(value)))
                .filter(|value| *value > 0)
        };
        let number = |value: Option<i64>| value.map_or(Value::Null, Value::Int);
        let from_key = Some(to_int(&Value::from(key.as_str()))).filter(|width| *width > 0);
        let label = match text("label") {
            Some(label) => shell.sl(label.trim())?,
            None => key.clone(),
        };
        let kind = text("type").unwrap_or_else(|| "unknown".into());
        let preset: Array = [
            ("key", Value::from(key.as_str())),
            ("label", Value::from(label)),
            ("type", Value::from(kind.as_str())),
            ("width", number(pixels("width").or(from_key))),
            ("height", number(pixels("height"))),
        ]
        .into_iter()
        .collect();
        let group = if groups.contains_key(&Key::from(kind.as_str())) {
            kind.as_str()
        } else {
            "unidentified"
        };
        groups.set_at(&[group, &key], preset);
    }
    Ok(groups)
}
