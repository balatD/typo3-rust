//! The List module (`records`): `RecordListController::mainAction()` with the document header,
//! the page translations, the search box and the clipboard panel; the tables are rendered by
//! [`list::DatabaseRecordList`]. Also the column selector (`ColumnSelectorController`) and the
//! preview links of records (`PreviewUriBuilder::createForRecordPreview()`).

pub(crate) mod list;
pub(crate) mod translation;

use std::rc::Rc;

use typo3_authentication::Permission;
use typo3_backend_utility::php::{get, get_int, get_string, sprintf, trim_explode};
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::messaging::Severity;
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::clipboard::Clipboard;
use crate::page_context::PageContext;
use crate::php::{htmlspecialchars, to_int, to_string};
use crate::shell::Shell;
use crate::template::{
    Attributes, Breadcrumb, Button, DropDownButton, DropDownItem, DropDownKind, GenericButton,
    LinkButton, ModuleTemplate,
};
use crate::view::{fluid_error, value_string};

use list::DatabaseRecordList;

const LIST: &str = "LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:";
const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

fn parameter(request: &BackendRequest, name: &str) -> Option<Value> {
    request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(name)).cloned())
        .or_else(|| request.query.get(&Key::from(name)).cloned())
        .filter(|value| !value.is_null())
}

/// `RecordListController::mainAction()`.
pub(crate) fn main_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
    module_data: &Array,
) -> Result<Response, Error> {
    let Some(mut page_context) = request.page_context.clone() else {
        return Err(Error::exception(
            "RuntimeException",
            1731415238,
            "PageContext not initialized by middleware.",
        ));
    };
    let shell = Shell::new(scope, request)?;
    let mut module_data = module_data.clone();
    {
        let mut renderer = shell.renderer.borrow_mut();
        renderer.add_inline_language_label_file(
            "EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf",
            "",
            "",
        );
        renderer
            .load_java_script_module("@typo3/backend/element/dispatch-modal-button.js")
            .map_err(crate::page::page_renderer_error)?;
    }
    typo3_backend_utility::record::unlock_records(&shell.utility())?;
    let pointer = parameter(request, "pointer")
        .map(|v| to_int(&v))
        .unwrap_or(0)
        .max(0);
    let table = parameter(request, "table")
        .map(|v| to_string(&v))
        .unwrap_or_default();
    let search_term = parameter(request, "searchTerm")
        .map(|v| to_string(&v))
        .unwrap_or_default()
        .trim()
        .to_string();
    let return_url = parameter(request, "returnUrl")
        .map(|v| to_string(&v))
        .unwrap_or_default();
    if !return_url.is_empty() {
        return Err(Error::unsupported("the return URL of the record list"));
    }
    let cmd = parameter(request, "cmd")
        .map(|v| to_string(&v))
        .unwrap_or_default();
    let mut languages = page_context.selected_language_ids.clone();
    if !languages.contains(&0) {
        languages.insert(0, 0);
        page_context = Rc::new(crate::page_context::create_with_languages(
            &shell,
            page_context.page_id,
            &languages,
        )?);
    }
    module_data.insert(
        "languages",
        Value::Array(languages.iter().map(|id| Value::Int(*id)).collect()),
    );
    let site_languages =
        page_context
            .site
            .available_languages(&shell, false, page_context.page_id)?;
    {
        let ctx = scope.auth();
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        user.push_module_data(&ctx, "records", Value::Array(module_data.clone()), false)?;
    }
    let mod_ts_config = page_context.module_ts_config("web_list");
    let mut allow_clipboard = true;
    match get_string(&mod_ts_config, "enableClipBoard").as_str() {
        "activated" => {
            module_data.insert("clipBoard", true);
            allow_clipboard = false;
        }
        "selectable" => allow_clipboard = true,
        "deactivated" => {
            module_data.insert("clipBoard", false);
            allow_clipboard = false;
        }
        _ => {}
    }
    let mut allow_search = !get(&mod_ts_config, "disableSearchBox").is_some_and(Value::to_bool);
    if !search_term.is_empty() && search_term != "0" {
        allow_search = true;
        module_data.insert("searchBox", true);
    }
    let search_levels = parameter(request, "search_levels")
        .or_else(|| crate::php::path(&mod_ts_config, &["searchLevel", "default"]).cloned())
        .map(|v| to_int(&v))
        .unwrap_or(0);
    let mut list = DatabaseRecordList::new(&shell, page_context.clone());
    list.module_data = module_data.clone();
    list.calc_perms = page_context.page_permissions;
    list.return_url = return_url.clone();
    list.show_clipboard_actions = true;
    list.disable_single_table_view =
        get(&mod_ts_config, "disableSingleTableView").is_some_and(Value::to_bool);
    list.list_only_in_single_table_mode =
        get(&mod_ts_config, "listOnlyInSingleTableView").is_some_and(Value::to_bool);
    list.hide_tables = get_string(&mod_ts_config, "hideTables");
    list.hide_translations = get_string(&mod_ts_config, "hideTranslations");
    list.table_ts_config_over_tca = match mod_ts_config.get(&Key::from("table")) {
        Some(Value::Array(table)) => table.clone(),
        _ => Array::new(),
    };
    list.allowed_new_tables =
        trim_explode(",", &get_string(&mod_ts_config, "allowedNewTables"), true);
    list.denied_new_tables =
        trim_explode(",", &get_string(&mod_ts_config, "deniedNewTables"), true);
    list.page_row = page_context.page_record.clone().unwrap_or_default();
    list.mod_ts_config = mod_ts_config.clone();
    list.set_languages_allowed_for_user(site_languages.clone());
    let orphaned =
        crate::page_context::orphaned_language_ids(&shell, &page_context.language_information)?;
    list.set_orphaned_language_ids(orphaned.clone());
    let click_title_mode = get_string(&mod_ts_config, "clickTitleMode")
        .trim()
        .to_string();
    list.click_title_mode = if click_title_mode.is_empty() {
        "edit".into()
    } else {
        click_title_mode
    };
    if let Some(order) = mod_ts_config.get(&Key::from("tableDisplayOrder")) {
        match order {
            Value::Array(order) => list.set_table_display_order(order)?,
            _ => {
                return Err(Error::engine(
                    "TypeError: setTableDisplayOrder(): Argument #1 ($orderInformation) must be of type array",
                ));
            }
        }
    }
    let show_clipboard = module_data
        .get(&Key::from("clipBoard"))
        .is_some_and(Value::to_bool);
    let clipboard = initialize_clipboard(&shell, request, show_clipboard)?;
    let has_clipboard_elements = clipboard.has_elements();
    list.clip_obj = Some(clipboard);
    let mut view = ModuleTemplate::new(&shell, "records")?;
    let mut table_list_html = String::new();
    if page_context.is_accessible()
        || (page_context.page_id == 0
            && search_levels != 0
            && !search_term.is_empty()
            && search_term != "0")
    {
        if cmd == "delete" && request.server.method == "POST" {
            crate::simple_data_handler::delete_records(
                &shell,
                request,
                list.clip_obj.as_ref().expect("clipboard"),
            )?;
        }
        list.start(
            page_context.page_id,
            &table,
            pointer,
            &search_term,
            search_levels,
            0,
        )?;
        table_list_html = list.generate_list()?;
    }
    for (title, message) in std::mem::take(&mut list.messages) {
        view.add_flash_message(&message, &title, Severity::Warning, true);
    }
    let title = if page_context.page_id == 0 {
        crate::page::sitename(scope)
    } else {
        page_context.page_title(None)
    };
    let mut page_translations_html = String::new();
    if page_context.page_id != 0
        && (search_term.is_empty() || search_term == "0")
        && cmd.is_empty()
        && table.is_empty()
        && show_page_translations(&shell, &mod_ts_config)?
    {
        page_translations_html =
            render_page_translations(&mut list, &page_context, site_languages)?;
    }
    let mut search_box_html = String::new();
    if allow_search
        && module_data
            .get(&Key::from("searchBox"))
            .is_some_and(Value::to_bool)
    {
        search_box_html =
            render_search_box(&shell, &list, &mod_ts_config, &search_term, search_levels)?;
    }
    let mut clipboard_html = String::new();
    if module_data
        .get(&Key::from("clipBoard"))
        .is_some_and(Value::to_bool)
        && (!table_list_html.is_empty() || has_clipboard_elements)
    {
        clipboard_html = format!(
            "<hr class=\"spacer\"><typo3-backend-clipboard-panel return-url=\"{}\" module-url=\"{}\"></typo3-backend-clipboard-panel>",
            htmlspecialchars(&list.list_url(None, None, &[])?),
            htmlspecialchars(&shell.uri("clipboard_process", &Array::new())?)
        );
    }
    let module_title = shell
        .language()
        .translate("title", "backend.modules.list", &Array::new(), None)
        .map_err(crate::controller::localization_error)?
        .unwrap_or_default();
    view.set_title(&module_title, &title);
    if table_list_html.is_empty() {
        let utility = shell.utility();
        let message = match utility
            .schema(&table)
            .filter(|schema| !schema.title().is_empty())
        {
            Some(schema) if !table.is_empty() => sprintf(
                &shell.sl(&format!("{LIST}noRecordsOfTypeOnThisPage"))?,
                &[&shell.sl(&schema.title())?],
            ),
            _ => shell.sl(&format!("{LIST}noRecordsOnThisPage"))?,
        };
        view.add_flash_message(&message, "", Severity::Info, true);
    }
    if !orphaned.is_empty() {
        let message = crate::page_context::orphaned_language_message(
            &shell,
            &page_context.language_information,
            &orphaned,
        )?;
        view.add_flash_message(
            &format!(
                "{message} {}",
                shell.sl("core.mod_web_list:orphanedLanguageWarning.marked")?
            ),
            &shell.sl("backend.layout:orphanedLanguageWarningTitle")?,
            Severity::Warning,
            true,
        );
    }
    // BreadcrumbFactory::forPageArray(): records without uid give the root of the tree
    if let Some(page) = page_context
        .page_record
        .clone()
        .filter(|page| page.get(&Key::from("uid")).is_some())
    {
        view.doc_header.breadcrumb = Breadcrumb::Page(page);
    }
    doc_header_buttons(
        &mut view,
        &list,
        &page_context,
        &table,
        &search_term,
        allow_search,
        allow_clipboard,
        &module_data,
    )?;
    let record_identity = match page_context
        .page_record
        .as_ref()
        .filter(|page| !page.is_empty())
    {
        Some(page) => crate::template::record_identity(&shell, "pages", page, false)?,
        None => String::new(),
    };
    let variables: Array = [
        ("pageId", Value::Int(page_context.page_id)),
        ("pageTitle", Value::from(title)),
        ("recordIdentity", Value::from(record_identity)),
        (
            "isPageEditable",
            Value::Bool(is_page_editable(&shell, &page_context)?),
        ),
        ("additionalContentTop", Value::from("")),
        ("pageTranslationsHtml", Value::from(page_translations_html)),
        ("searchBoxHtml", Value::from(search_box_html)),
        ("tableListHtml", Value::from(table_list_html)),
        ("clipboardHtml", Value::from(clipboard_html)),
        ("additionalContentBottom", Value::from("")),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("RecordList"), None, variables)
}

/// `initializeClipboard()` of the controller.
fn initialize_clipboard(
    shell: &Shell<'_, '_>,
    request: &BackendRequest,
    shown: bool,
) -> Result<Clipboard, Error> {
    let mut clipboard = Clipboard::initialize(shell)?;
    let query = match request.query.get(&Key::from("CB")) {
        Some(Value::Array(command)) => command.clone(),
        _ => Array::new(),
    };
    let body = match request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("CB")))
    {
        Some(Value::Array(command)) => command.clone(),
        _ => Array::new(),
    };
    let mut command = typo3_php::standard::array_replace_recursive(&query, &body);
    let cmd = parameter(request, "cmd")
        .map(|v| to_string(&v))
        .unwrap_or_default();
    if cmd == "copyMarked" || cmd == "removeMarked" {
        let copy = cmd == "copyMarked";
        let marked: Array = match request
            .body
            .as_ref()
            .and_then(|body| body.get(&Key::from("CBC")).cloned())
        {
            Some(Value::Array(marked)) => marked,
            None | Some(Value::Null) => Array::new(),
            Some(other) => [other].into_iter().collect(),
        }
        .iter()
        .map(|(key, _)| (key.clone(), Value::Bool(copy)))
        .collect();
        let cmd_table = parameter(request, "cmd_table")
            .map(|v| to_string(&v))
            .unwrap_or_default();
        command.insert(
            "el",
            Value::Array(clipboard.clean_up_cbc(&marked, &cmd_table, false)),
        );
    }
    if !shown {
        command.insert("setP", "normal");
    }
    clipboard.set_cmd(&command)?;
    clipboard.clean_current(shell)?;
    clipboard.end_clipboard(shell)?;
    Ok(clipboard)
}

/// `showPageTranslations()`.
fn show_page_translations(shell: &Shell<'_, '_>, mod_ts_config: &Array) -> Result<bool, Error> {
    let may_select = shell
        .scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(|user| user.check("tables_select", "pages"));
    if !may_select {
        return Ok(false);
    }
    if let Some(hide) = crate::php::path(mod_ts_config, &["table", "pages", "hideTable"]) {
        return Ok(!hide.to_bool());
    }
    let utility = shell.utility();
    let schema = utility.schema("pages").expect("pages schema");
    let hide_tables = get_string(mod_ts_config, "hideTables");
    Ok(!schema.is_hidden_in_ui()
        && hide_tables != "*"
        && !trim_explode(",", &hide_tables, false)
            .iter()
            .any(|table| table == "pages"))
}

/// `renderPageTranslations()`.
fn render_page_translations(
    list: &mut DatabaseRecordList<'_, '_, '_>,
    page_context: &PageContext,
    site_languages: indexmap::IndexMap<i64, crate::page_context::Language>,
) -> Result<String, Error> {
    let saved = (
        list.id,
        list.list_only_in_single_table_mode,
        list.disable_single_table_view,
        list.denied_new_tables.clone(),
        list.hide_translations.clone(),
    );
    list.id = page_context.page_id;
    list.list_only_in_single_table_mode = false;
    list.disable_single_table_view = true;
    list.denied_new_tables = vec!["pages".into()];
    list.hide_translations = String::new();
    list.set_languages_allowed_for_user(site_languages);
    list.show_only_translated_records(true);
    let html = list.get_table("pages");
    list.id = saved.0;
    list.list_only_in_single_table_mode = saved.1;
    list.disable_single_table_view = saved.2;
    list.denied_new_tables = saved.3;
    list.hide_translations = saved.4;
    list.show_only_translated_records(false);
    html
}

/// `renderSearchBox()` with `RecordSearchBoxComponent`.
fn render_search_box(
    shell: &Shell<'_, '_>,
    list: &DatabaseRecordList<'_, '_, '_>,
    mod_ts_config: &Array,
    search_term: &str,
    search_levels: i64,
) -> Result<String, Error> {
    let levels = match crate::php::path(mod_ts_config, &["searchLevel", "items"]) {
        Some(Value::Array(items)) => items.clone(),
        Some(other) if !other.is_null() => [(Key::Int(0), other.clone())].into_iter().collect(),
        _ => Array::new(),
    };
    let form_url = list.list_url(Some(""), None, &["pointer", "searchTerm"])?;
    let view = crate::view::create_backend_view(
        shell,
        shell.renderer.clone(),
        &["typo3/cms-backend".to_string()],
    )?;
    let variables: Array = [
        ("formUrl", Value::from(form_url)),
        ("availableSearchLevels", Value::Array(levels)),
        ("selectedSearchLevel", Value::Int(search_levels)),
        ("searchString", Value::from(search_term)),
    ]
    .into_iter()
    .collect();
    view.assign_multiple(&variables).map_err(fluid_error)?;
    Ok(value_string(
        &view.render(Some("RecordSearchBox")).map_err(fluid_error)?,
    ))
}

/// `editLockPermissions()`.
fn edit_lock_permissions(shell: &Shell<'_, '_>, page_context: &PageContext) -> bool {
    let admin = shell.is_admin();
    admin
        || !page_context
            .page_record
            .as_ref()
            .is_some_and(|page| get(page, "editlock").is_some_and(Value::to_bool))
}

/// `isPageEditable()`.
fn is_page_editable(shell: &Shell<'_, '_>, page_context: &PageContext) -> Result<bool, Error> {
    let utility = shell.utility();
    let schema = utility.schema("pages").expect("pages schema");
    if schema.is_read_only() {
        return Ok(false);
    }
    let user = shell.scope.user.borrow();
    let user = user.as_ref().expect("backend user");
    if user.is_admin() {
        return Ok(true);
    }
    if schema.is_admin_only() {
        return Ok(false);
    }
    Ok(page_context
        .page_record
        .as_ref()
        .is_some_and(|page| !page.is_empty())
        && edit_lock_permissions(shell, page_context)
        && page_context.page_permissions & Permission::PAGE_EDIT == Permission::PAGE_EDIT
        && user.check_language_access(0)
        && user.check("tables_modify", "pages"))
}

/// `getDocHeaderButtons()`.
#[allow(clippy::too_many_arguments)]
fn doc_header_buttons(
    view: &mut ModuleTemplate<'_, '_, '_>,
    list: &DatabaseRecordList<'_, '_, '_>,
    page_context: &PageContext,
    table: &str,
    search_term: &str,
    allow_search: bool,
    allow_clipboard: bool,
    module_data: &Array,
) -> Result<(), Error> {
    let shell = view.shell;
    let request = shell.request;
    create_language_selector(view, page_context, table, search_term)?;
    if !get(&list.mod_ts_config, "noCreateRecordsLink").is_some_and(Value::to_bool)
        && edit_lock_permissions(shell, page_context)
    {
        if table.is_empty() {
            let parameters: Array = [
                ("id", Value::Int(page_context.page_id)),
                ("returnUrl", Value::from(list.list_url(None, None, &[])?)),
            ]
            .into_iter()
            .collect();
            let button = LinkButton {
                href: shell.uri("db_new", &parameters)?,
                title: shell.sl(&format!("{LIST}newRecordGeneral"))?,
                show_label_text: true,
                icon: Some(view.icon("actions-plus", IconSize::Small)?),
                ..Default::default()
            };
            view.doc_header.add_button(Button::Link(button), "left", 10);
        } else if !list.table.is_empty()
            && let Some(button) = list.action_button_new_record(&list.table)?
        {
            view.doc_header.add_button(button, "left", 1);
        }
    }
    if page_context.is_accessible() && page_context.page_id > 0 {
        let page = page_context.page_record.clone().unwrap_or_default();
        if let Some((page_id, language)) = previewable_page(shell, &page)? {
            let uri = crate::preview::page_uri(shell.scope, page_id, 0)?;
            let attributes = if uri.is_empty() {
                Vec::new()
            } else {
                dispatcher_attributes(shell, &uri)?
            };
            let button = view.view_button(&attributes)?;
            view.doc_header.add_button(button, "left", 15);
            let fallback = crate::preview::page_uri(shell.scope, page_id, language)?;
            if !fallback.is_empty() {
                shell
                    .renderer
                    .borrow_mut()
                    .load_java_script_module("@typo3/backend/element/qrcode-modal-button.js")
                    .map_err(crate::page::page_renderer_error)?;
                let layout = "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:";
                let label = shell.sl(&format!("{layout}showPageQrCode"))?;
                let button = GenericButton {
                    tag: "typo3-qrcode-modal-button".into(),
                    label: label.clone(),
                    title: Some(label),
                    attributes: Attributes::from([
                        ("content", fallback.clone()),
                        (
                            "modal-title",
                            shell.sl(&format!("{layout}showPageQrCode.modalTitle"))?,
                        ),
                        ("show-url", "1".to_string()),
                    ]),
                    disabled: fallback.is_empty(),
                    ..Default::default()
                }
                .with_icon(view.icon("actions-qrcode", IconSize::Small)?);
                view.doc_header
                    .add_button(Button::Generic(button), "left", 15);
            }
        }
        if is_page_editable(shell, page_context)? {
            let mut pages = Array::new();
            pages.insert(Key::Int(page_context.page_id), "edit");
            let parameters: Array = [
                (
                    "edit",
                    Value::Array([("pages", Value::Array(pages))].into_iter().collect()),
                ),
                ("module", Value::from("records")),
                ("returnUrl", Value::from(list.list_url(None, None, &[])?)),
            ]
            .into_iter()
            .collect();
            let button = LinkButton {
                href: shell.uri("record_edit", &parameters)?,
                title: shell.sl(&format!("{LIST}editPage"))?,
                show_label_text: true,
                icon: Some(view.icon("actions-page-open", IconSize::Small)?),
                ..Default::default()
            };
            view.doc_header.add_button(Button::Link(button), "left", 20);
        }
    }
    let permissions = page_context.page_permissions;
    if (permissions & Permission::PAGE_NEW != 0 || permissions & Permission::CONTENT_EDIT != 0)
        && edit_lock_permissions(shell, page_context)
        && list
            .clip_obj
            .as_ref()
            .is_some_and(|clipboard| !clipboard.el_from_table("").is_empty())
    {
        let clipboard = list.clip_obj.as_ref().expect("clipboard");
        let content = clipboard.confirm_msg_text(
            shell,
            "pages",
            page_context.page_record.as_ref(),
            "into",
            crate::clipboard::CountMode::All,
        )?;
        let title = shell.sl(&format!("{LIST}clip_paste"))?;
        let button = LinkButton {
            href: clipboard.paste_url(shell, "", &page_context.page_id.to_string(), true, None)?,
            title: title.clone(),
            classes: "t3js-modal-trigger".into(),
            attributes: Attributes::from([
                ("data-severity", "warning".to_string()),
                ("data-content", content),
                ("data-title", title),
            ]),
            show_label_text: true,
            icon: Some(view.icon("actions-document-paste-into", IconSize::Small)?),
            ..Default::default()
        };
        view.doc_header.add_button(Button::Link(button), "left", 40);
    }
    if page_context.page_id != 0 {
        let button = GenericButton {
            tag: "button".into(),
            label: shell.sl("core.cache:page.label")?,
            classes: "t3js-clear-page-cache".into(),
            attributes: Attributes::from([
                ("type", "button".to_string()),
                ("data-id", page_context.page_id.to_string()),
            ]),
            ..Default::default()
        }
        .with_icon(view.icon("actions-system-cache-clear", IconSize::Small)?);
        view.doc_header
            .add_button(Button::Generic(button), "right", 1);
    }
    if !list.table.is_empty()
        && !list.is_showing_only_translated_records()
        && !get(&list.mod_ts_config, "noExportRecordsLinks").is_some_and(Value::to_bool)
        && shell.scope.instance.packages.is_active("impexp")
    {
        return Err(Error::unsupported("the export button of the record list"));
    }
    let mut items = Vec::new();
    let search_box = module_data
        .get(&Key::from("searchBox"))
        .is_some_and(Value::to_bool);
    let clipboard = module_data
        .get(&Key::from("clipBoard"))
        .is_some_and(Value::to_bool);
    if allow_search {
        let mut parameters = Array::new();
        parameters.insert("searchBox", Value::Int(if search_box { 0 } else { 1 }));
        parameters.insert("searchTerm", "");
        items.push(
            DropDownItem::new(DropDownKind::Toggle)
                .with_active(search_box)
                .with_href(module_uri(
                    shell,
                    page_context,
                    table,
                    search_term,
                    parameters,
                )?)
                .with_label(shell.sl(&format!("{CORE}labels.view.showSearch"))?)
                .with_icon(view.icon("actions-search", IconSize::Medium)?),
        );
    }
    if allow_clipboard {
        let mut parameters = Array::new();
        parameters.insert("clipBoard", Value::Int(if clipboard { 0 } else { 1 }));
        items.push(
            DropDownItem::new(DropDownKind::Toggle)
                .with_active(clipboard)
                .with_href(module_uri(
                    shell,
                    page_context,
                    table,
                    search_term,
                    parameters,
                )?)
                .with_label(shell.sl(&format!("{CORE}labels.view.showClipboard"))?)
                .with_icon(view.icon("actions-clipboard", IconSize::Medium)?),
        );
    }
    if !items.is_empty() {
        let button = DropDownButton {
            label: shell.sl(&format!("{CORE}labels.view"))?,
            show_label_text: true,
            items,
            ..Default::default()
        }
        .with_icon(view.icon("actions-cog", IconSize::Medium)?);
        view.doc_header
            .add_button(Button::DropDown(button), "right", 0);
    }
    let mut arguments: Array = [("id", Value::Int(page_context.page_id))]
        .into_iter()
        .collect();
    for name in [
        "pointer",
        "table",
        "searchTerm",
        "search_levels",
        "sortField",
        "sortRev",
    ] {
        if let Some(value) = request
            .query
            .get(&Key::from(name))
            .filter(|value| value.to_bool())
        {
            arguments.insert(name, value.clone());
        }
    }
    let shortcut_title = shortcut_title(shell, page_context, &arguments)?;
    view.set_shortcut_context("records", &shortcut_title, &arguments)?;
    Ok(())
}

/// `createModuleUri()`.
fn module_uri(
    shell: &Shell<'_, '_>,
    page_context: &PageContext,
    table: &str,
    search_term: &str,
    parameters: Array,
) -> Result<String, Error> {
    let base: Array = [
        ("id", Value::Int(page_context.page_id)),
        ("table", Value::from(table)),
        ("searchTerm", Value::from(search_term)),
    ]
    .into_iter()
    .collect();
    let merged = typo3_php::standard::array_replace_recursive(&base, &parameters);
    let filtered: Array = merged
        .iter()
        .filter(|(_, value)| !value.is_null() && !to_string(value).trim().is_empty())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    shell.uri("records", &filtered)
}

/// `getShortcutTitle()`.
fn shortcut_title(
    shell: &Shell<'_, '_>,
    page_context: &PageContext,
    arguments: &Array,
) -> Result<String, Error> {
    let mut table_title = String::new();
    if let Some(table) = arguments.get(&Key::from("table")) {
        let table = to_string(table);
        let utility = shell.utility();
        if let Some(schema) = utility.schema(&table) {
            table_title = shell.sl(&schema.title())?;
        }
        table_title = format!(
            ": {}",
            if table_title.is_empty() {
                table
            } else {
                table_title
            }
        );
    }
    let language = shell.language();
    let translate = |id: &str, domain: &str| -> Result<String, Error> {
        Ok(language
            .translate(id, domain, &Array::new(), None)
            .map_err(crate::controller::localization_error)?
            .unwrap_or_default())
    };
    let format = translate("shortcut.title", "backend.messages")?;
    let values = [
        Value::from(translate("title", "backend.modules.list")?),
        Value::from(table_title),
        Value::from(page_context.page_title(None)),
        Value::Int(page_context.page_id),
    ];
    let title = typo3_php::format::sprintf(
        format.as_bytes(),
        &values,
        typo3_php::format::FormatArguments::Variadic,
        &mut typo3_php::Warnings(&mut Vec::new()),
    )
    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    .unwrap_or_default();
    Ok(title.trim().to_string())
}

/// `createLanguageSelector()` with `buildListUrl()`.
fn create_language_selector(
    view: &mut ModuleTemplate<'_, '_, '_>,
    page_context: &PageContext,
    table: &str,
    search_term: &str,
) -> Result<(), Error> {
    if page_context.language_information.available_languages.len() <= 1 {
        return Ok(());
    }
    let shell = view.shell;
    let request = shell.request;
    let url = |languages: &[i64]| -> Result<String, Error> {
        let mut parameters: Array = [("id", Value::Int(page_context.page_id))]
            .into_iter()
            .collect();
        if !table.is_empty() {
            parameters.insert("table", table);
        }
        if !search_term.is_empty() {
            parameters.insert("searchTerm", search_term);
        }
        let levels = parameter(request, "search_levels")
            .map(|v| to_int(&v))
            .unwrap_or(0);
        if levels > 0 {
            parameters.insert("search_levels", levels);
        }
        let sort_field = parameter(request, "sortField")
            .map(|v| to_string(&v))
            .unwrap_or_default();
        if !sort_field.is_empty() {
            parameters.insert("sortField", sort_field);
        }
        if let Some(sort_rev) = parameter(request, "sortRev") {
            parameters.insert("sortRev", sort_rev);
        }
        parameters.insert(
            "languages",
            Value::Array(languages.iter().map(|id| Value::Int(*id)).collect()),
        );
        shell.uri("records", &parameters)
    };
    let selector = crate::template::language_selector(
        view,
        page_context,
        true,
        &url,
        !page_context
            .language_information
            .existing_translations
            .is_empty(),
    )?;
    view.doc_header.language_selector = Some(selector);
    Ok(())
}

/// `PreviewUriBuilder::create($page)->isPreviewable()`: the page id to preview and its
/// language, `None` for pages without preview.
pub(crate) fn previewable_page(
    shell: &Shell<'_, '_>,
    page: &Array,
) -> Result<Option<(i64, i64)>, Error> {
    if page.is_empty() {
        return Ok(None);
    }
    let parent = get_int(page, "l10n_parent");
    let page_id = if parent > 0 {
        parent
    } else {
        get_int(page, "uid")
    };
    if page_id == 0 || get(page, "doktype").is_none() || get_int(page, "t3ver_state") == 2 {
        return Ok(None);
    }
    if !is_previewable_doktype(shell, page_id, get_int(page, "doktype"))? {
        return Ok(None);
    }
    Ok(Some((page_id, get_int(page, "sys_language_uid"))))
}

/// `PreviewUriBuilder::isPreviewableDoktype()`.
fn is_previewable_doktype(
    shell: &Shell<'_, '_>,
    page_id: i64,
    doktype: i64,
) -> Result<bool, Error> {
    if page_id <= 0 || doktype <= 0 {
        return Ok(false);
    }
    let utility = shell.utility();
    let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page_id)?;
    if let Some(disabled) = crate::php::path(
        &ts_config,
        &["TCEMAIN.", "preview.", "disableButtonForDokType"],
    ) {
        let excluded = typo3_backend_utility::php::int_explode(&to_string(disabled), true);
        return Ok(!excluded.contains(&doktype));
    }
    Ok(crate::context_menu::is_page_type_viewable(
        shell.scope,
        doktype,
    ))
}

/// `buildDispatcherAttributes()` of a preview URL, loading the action dispatcher.
pub(crate) fn dispatcher_attributes(
    shell: &Shell<'_, '_>,
    uri: &str,
) -> Result<Vec<(String, String)>, Error> {
    shell
        .renderer
        .borrow_mut()
        .load_java_script_module("@typo3/backend/action-dispatcher.js")
        .map_err(crate::page::page_renderer_error)?;
    let arguments: Array = [
        Value::from(uri),
        Value::Null,
        Value::from("newTYPO3frontendWindow"),
    ]
    .into_iter()
    .collect();
    Ok(vec![
        (
            "dispatch-action".to_string(),
            "TYPO3.WindowManager.localOpen".to_string(),
        ),
        (
            "dispatch-args".to_string(),
            crate::shell::json(&Value::Array(arguments), 0),
        ),
    ])
}

/// `PreviewUriBuilder::createForRecordPreview($table, $record, $pageId)->buildDispatcherAttributes()`
/// for pages and content elements.
pub(crate) fn record_preview_attributes(
    shell: &Shell<'_, '_>,
    table: &str,
    record: &Array,
    page_id: i64,
) -> Result<Option<Vec<(String, String)>>, Error> {
    match record_preview_uri(shell, table, record, page_id)? {
        Some(uri) => Ok(Some(dispatcher_attributes(shell, &uri)?)),
        None => Ok(None),
    }
}

/// `PreviewUriBuilder::createForRecordPreview($table, $record, $pageId)->buildUri()` for pages and
/// content elements.
pub(crate) fn record_preview_uri(
    shell: &Shell<'_, '_>,
    table: &str,
    record: &Array,
    page_id: i64,
) -> Result<Option<String>, Error> {
    let utility = shell.utility();
    let uid = get_int(record, "uid");
    // getPreviewPageId()
    let mut root_page_id = if table == "pages" {
        uid
    } else {
        page_id.max(0)
    };
    if table == "pages" && root_page_id != 0 {
        let page = typo3_backend_utility::record::get_record(
            &utility,
            "pages",
            &Value::Int(root_page_id),
            "is_siteroot,l10n_parent",
            "",
            true,
        )?
        .unwrap_or_default();
        if get(&page, "is_siteroot").is_some_and(Value::to_bool)
            && get(&page, "l10n_parent").is_some_and(Value::to_bool)
        {
            root_page_id = get_int(&page, "l10n_parent");
        }
    }
    let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, root_page_id)?;
    if crate::php::path(&ts_config, &["TCEMAIN.", "preview.", &format!("{table}.")]).is_some() {
        return Err(Error::unsupported(
            "record previews configured by TCEMAIN.preview",
        ));
    }
    if table != "pages" && table != "tt_content" {
        // isPreviewable(): other records need that configuration
        return Ok(None);
    }
    let root_line =
        typo3_authentication::user::be_root_line(&shell.scope.auth(), root_page_id, "", &[])?;
    let current = root_line.first().cloned().unwrap_or_default();
    let preview_page_id = if get_int(&current, "t3ver_state") != 2
        && is_previewable_doktype(
            shell,
            get_int(&current, "uid"),
            get_int(&current, "doktype"),
        )? {
        root_page_id
    } else {
        root_line
            .iter()
            .find(|page| get(page, "is_siteroot").is_some_and(Value::to_bool))
            .map(|page| get_int(page, "uid"))
            .unwrap_or(root_page_id)
    };
    // create(): the page record of the preview page
    let page = if preview_page_id > 0 {
        typo3_backend_utility::record::get_record(
            &utility,
            "pages",
            &Value::Int(preview_page_id),
            "*",
            "",
            true,
        )?
        .unwrap_or_default()
    } else {
        Array::new()
    };
    let mut target = preview_page_id;
    if !page.is_empty() {
        let parent = get_int(&page, "l10n_parent");
        target = if parent > 0 {
            parent
        } else {
            get_int(&page, "uid")
        };
    }
    let mut language = get_int(&page, "sys_language_uid");
    // getPreviewUrlParameters()
    let schema = utility.schema(table).expect("table schema");
    if let Some(language_field) = schema.language_field()
        && get(record, &language_field).is_some_and(Value::to_bool)
    {
        let record_language = get_int(record, &language_field);
        if record_language > 0 {
            language = record_language;
        }
    }
    // isPreviewable()
    if target == 0
        || get(&page, "doktype").is_none()
        || get_int(&page, "t3ver_state") == 2
        || !is_previewable_doktype(shell, target, get_int(&page, "doktype"))?
    {
        return Ok(None);
    }
    let section = if table == "tt_content" {
        format!("#c{uid}")
    } else {
        String::new()
    };
    let uri = crate::preview::page_uri_with_section(shell.scope, target, language, &section)?;
    if uri.is_empty() {
        return Ok(None);
    }
    Ok(Some(uri))
}

/// `BackendLayoutView::isCTypeAllowedInColPosByPage()`.
pub(crate) fn is_content_type_allowed_in_column(
    shell: &Shell<'_, '_>,
    content_type: &str,
    column: i64,
    page_id: i64,
) -> Result<bool, Error> {
    crate::page_layout::backend_layout::is_ctype_allowed_in_col_pos_by_page(
        shell,
        &crate::page_layout::backend_layout::BackendLayoutCache::default(),
        content_type,
        column,
        page_id,
    )
}

/// `ColumnSelectorController::updateVisibleColumnsAction()`.
pub(crate) fn update_visible_columns_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let table = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("table")))
        .map(to_string)
        .unwrap_or_default();
    let selected = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("selectedColumns")))
        .cloned()
        .unwrap_or(Value::Array(Array::new()));
    let data = if table.is_empty() || !matches!(selected, Value::Array(_)) {
        let shell = Shell::new(scope, request)?;
        [
            ("success", Value::Bool(false)),
            (
                "message",
                Value::from(htmlspecialchars(&shell.sl(
                    "LLL:EXT:backend/Resources/Private/Language/locallang_column_selector.xlf:updateColumnView.nothingUpdated",
                )?)),
            ),
        ]
        .into_iter()
        .collect::<Array>()
    } else {
        let ctx = scope.auth();
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        let mut display_fields = match user.module_data(&ctx, "list/displayFields", "") {
            Some(Value::Array(fields)) => fields,
            _ => Array::new(),
        };
        display_fields.insert(table.as_str(), selected);
        user.push_module_data(
            &ctx,
            "list/displayFields",
            Value::Array(display_fields),
            false,
        )?;
        [("success", Value::Bool(true))]
            .into_iter()
            .collect::<Array>()
    };
    let mut response = Response::new(200);
    response.headers.add(
        "Content-Type",
        vec!["application/json; charset=utf-8".into()],
    );
    response.body = crate::shell::json(&Value::Array(data), 0);
    Ok(response)
}

const PSEUDO_FIELDS: [&str; 2] = ["_PATH_", "_REF_"];

/// `ColumnSelectorController::showColumnsSelectorAction()`.
pub(crate) fn show_columns_selector_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let table = request
        .query
        .get(&Key::from("table"))
        .map(to_string)
        .unwrap_or_default();
    if table.is_empty() {
        return Err(Error::exception(
            "RuntimeException",
            1625169125,
            "No table was given for selecting columns",
        ));
    }
    let page_id = request.query.get(&Key::from("id")).map(to_int).unwrap_or(0);
    let shell = Shell::new(scope, request)?;
    let columns = selector_columns(&shell, &table, page_id)?;
    let view = shell.view()?;
    let variables: Array = [
        ("table", Value::from(table.as_str())),
        ("columns", Value::Array(columns)),
    ]
    .into_iter()
    .collect();
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let html = value_string(&view.render(Some("ColumnSelector")).map_err(fluid_error)?);
    let mut response = Response::new(200);
    response
        .headers
        .set("Content-Type", vec!["text/html; charset=utf-8".into()]);
    response.body = html;
    Ok(response)
}

/// `ColumnSelectorController::getColumns()`.
fn selector_columns(shell: &Shell<'_, '_>, table: &str, page_id: i64) -> Result<Array, Error> {
    let utility = shell.utility();
    let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page_id)?;
    let display_fields: Vec<String> = {
        let user = shell.scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        match user.module_data(&shell.scope.auth(), "list/displayFields", "") {
            Some(Value::Array(fields)) => match fields.get(&Key::from(table)) {
                Some(Value::Array(fields)) => fields.values().map(to_string).collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    };
    let list = DatabaseRecordList::new(shell, Rc::new(empty_page_context()));
    let fields = if table == "_FILE" {
        file_fields(&list)?
    } else {
        let mut fields = list.allowed_fields_for_table(table)?;
        fields.extend(PSEUDO_FIELDS.iter().map(|field| field.to_string()));
        fields
    };
    let schema = utility.schema(table);
    let mut excluded: Vec<String> = Vec::new();
    if let Some(schema) = &schema
        && table != "_FILE"
    {
        if let Some(delete) = schema.soft_delete_field() {
            excluded.push(delete);
        }
        if schema.is_language_aware() {
            if let Some(source) = schema.translation_source_field() {
                excluded.push(source);
            }
            let diff = schema.ctrl_string("transOrigDiffSourceField");
            if schema.has_field(&diff) {
                excluded.push(diff);
            }
        }
    }
    let mut columns: Vec<Array> = Vec::new();
    let mut special: Vec<Array> = Vec::new();
    let mut disabled: Vec<Array> = Vec::new();
    for field in fields {
        // _FILE: the field names have the table of the field as prefix
        let (concrete_table, field) = match field.split_once('|') {
            Some((concrete_table, field)) if table == "_FILE" => {
                (concrete_table.to_string(), field.to_string())
            }
            _ => (table.to_string(), field),
        };
        if excluded.contains(&field) {
            continue;
        }
        let field_config = match crate::php::path(
            &ts_config,
            &[
                "TCEFORM.",
                &format!("{concrete_table}."),
                &format!("{field}."),
            ],
        ) {
            Some(Value::Array(config)) => config.clone(),
            _ => Array::new(),
        };
        if field_config
            .get(&Key::from("disabled"))
            .is_some_and(Value::to_bool)
        {
            continue;
        }
        let Some(schema) = &utility.schema(&concrete_table) else {
            return Err(Error::exception(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
                1661540376,
                format!("No TCA schema exists for the name \"{concrete_table}\"."),
            ));
        };
        let label_field = schema.label_field();
        let is_disabled = label_field.as_deref() == Some(field.as_str());
        let label = schema
            .field(&field)
            .map(|definition| definition.label.clone())
            .filter(|label| !label.is_empty() && label != "0");
        let fallback = field_config
            .get(&Key::from("label"))
            .map(to_string)
            .or(label)
            .unwrap_or_else(|| format!("{CORE}labels.{field}"));
        let input = field_config
            .get(&Key::from("label."))
            .cloned()
            .unwrap_or(Value::Array(Array::new()));
        let label = shell
            .language()
            .translate_label(&input, &fallback)
            .map_err(crate::controller::localization_error)?;
        let configuration: Array = [
            ("name", Value::from(field.as_str())),
            (
                "selected",
                Value::Bool(is_disabled || display_fields.contains(&field)),
            ),
            ("disabled", Value::Bool(is_disabled)),
            (
                "pseudo",
                Value::Bool(PSEUDO_FIELDS.contains(&field.as_str())),
            ),
            ("label", Value::from(label.as_str())),
        ]
        .into_iter()
        .collect();
        if is_disabled {
            disabled.push(configuration);
        } else if label.is_empty() || label == "0" {
            special.push(configuration);
        } else {
            columns.push(configuration);
        }
    }
    columns.sort_by(|a, b| {
        let a = a.get(&Key::from("label")).cloned().unwrap_or(Value::Null);
        let b = b.get(&Key::from("label")).cloned().unwrap_or(Value::Null);
        typo3_php::compare::compare(&a, &b, &mut typo3_php::Warnings(&mut Vec::new())).cmp(&0)
    });
    Ok(disabled
        .into_iter()
        .chain(columns)
        .chain(special)
        .map(Value::Array)
        .collect())
}

/// `ColumnSelectorController::getFileFields()`: the fields of `sys_file` and of
/// `sys_file_metadata` with their table as prefix.
fn file_fields(list: &DatabaseRecordList<'_, '_, '_>) -> Result<Vec<String>, Error> {
    const EXCLUDE: [&str; 10] = [
        "pid",
        "identifier",
        "name",
        "metadata",
        "file",
        "sys_language_uid",
        "l10n_parent",
        "t3ver_state",
        "t3ver_wsid",
        "t3ver_oid",
    ];
    let mut file_fields: Vec<String> = list
        .allowed_fields_for_table("sys_file")?
        .into_iter()
        .filter(|field| !EXCLUDE.contains(&field.as_str()))
        .collect();
    for field in ["crdate", "tstamp"] {
        if !file_fields.iter().any(|existing| existing == field) {
            file_fields.push(field.to_string());
        }
    }
    let metadata_fields: Vec<String> = list
        .allowed_fields_for_table("sys_file_metadata")?
        .into_iter()
        .filter(|field| !EXCLUDE.contains(&field.as_str()) && !file_fields.contains(field))
        .collect();
    Ok(file_fields
        .into_iter()
        .map(|field| format!("sys_file|{field}"))
        .chain(
            metadata_fields
                .into_iter()
                .map(|field| format!("sys_file_metadata|{field}")),
        )
        .collect())
}

/// `BackendUtility::getAllowedFieldsForTable($table)` with the user's access.
pub(crate) fn allowed_fields_for_table(
    shell: &Shell<'_, '_>,
    table: &str,
) -> Result<Vec<String>, Error> {
    DatabaseRecordList::new(shell, Rc::new(empty_page_context())).allowed_fields_for_table(table)
}

/// A page context without page, for helpers that need none.
fn empty_page_context() -> PageContext {
    PageContext {
        page_id: 0,
        page_record: None,
        site: crate::page_context::BackendSite::Null,
        page_ts_config: Array::new(),
        selected_language_ids: vec![0],
        language_information: crate::page_context::PageLanguageInformation {
            page_id: 0,
            available_languages: indexmap::IndexMap::new(),
            existing_translations: indexmap::IndexMap::new(),
            language_items: Vec::new(),
        },
        page_permissions: 0,
    }
}
