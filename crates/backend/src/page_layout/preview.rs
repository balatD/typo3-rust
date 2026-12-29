//! Content previews: `GridColumnItem::getPreview()` with `StandardPreviewRendererResolver`,
//! `StandardContentPreviewRenderer` (header, content by type, footer, wrap),
//! `RecordFieldPreviewProcessor` and `FluidBasedContentPreviewRenderer`.

use typo3_authentication::Permission;
use typo3_backend_utility::php::{
    fixed_lgd_cs, get, get_int, get_string, htmlspecialchars_keep_entities, int_explode, sprintf,
    trim_explode,
};
use typo3_extbase::PreviewRenderer;
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_php::{Array, Key, Value};

use super::Controller;
use super::grid::Item;
use super::record::{Property, Record};
use crate::Error;
use crate::php::{htmlspecialchars, to_int, to_string};
use crate::view::fluid_error;

/// PHP `trim()` with its default characters.
fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `StandardPreviewRendererResolver::resolveRendererFor()`: the renderer of an extension, `None` for the
/// standard one.
fn renderer_of_extension(
    controller: &Controller<'_, '_, '_>,
    record: &Record,
) -> Result<Option<PreviewRenderer>, Error> {
    let utility = controller.shell.utility();
    let schema = utility
        .schema(&record.table)
        .expect("schema of a content record");
    let mut renderer = String::new();
    if schema.supports_sub_schema()
        && let Some(sub) = schema
            .record_type_of(&record.row)
            .and_then(|kind| schema.sub_schema(&kind))
    {
        renderer = get_string(sub.raw_configuration(), "previewRenderer");
    }
    if renderer.is_empty() {
        renderer = schema.ctrl_string("previewRenderer");
    }
    if renderer.is_empty() {
        return Err(Error::exception(
            "RuntimeException",
            1477520356,
            format!("No Preview renderer registered for table {}", record.table),
        ));
    }
    if renderer == "TYPO3\\CMS\\Backend\\Preview\\StandardContentPreviewRenderer" {
        return Ok(None);
    }
    let registry = &controller.shell.scope.instance.extbase().registry;
    match registry.preview_renderer(&renderer) {
        Some(renderer) => Ok(Some(renderer)),
        // The standard one shows at least the header
        None if controller.shell.scope.instance.skips_unsupported_content => Ok(None),
        None => Err(Error::unsupported(format!(
            "the preview renderer {renderer}"
        ))),
    }
}

fn content_of_extension(
    controller: &Controller<'_, '_, '_>,
    item: &Item,
    renderer: &PreviewRenderer,
) -> Result<String, Error> {
    let (shell, record) = (controller.shell, &item.record);
    let label = item.content_type_label(controller)?;
    let preview =
        crate::extbase::with_extbase(shell, |extbase| renderer(extbase, &record.row, &label))?;
    if let Some((title, message)) = preview.error {
        shell.flash_messages.enqueue(
            "core.template.flashMessages",
            FlashMessage {
                message,
                title,
                severity: Severity::Error,
                store_in_session: true,
            },
        );
    }
    link_to_edit_form(controller, &preview.html, record)
}

/// `GridColumnItem::getPreview()`.
pub(crate) fn preview(controller: &Controller<'_, '_, '_>, item: &Item) -> Result<String, Error> {
    let renderer = renderer_of_extension(controller, &item.record)?;
    let header = preview_header(controller, item)?;
    let content = match (fluid_preview(controller, item)?, renderer) {
        (Some(content), _) => content,
        (None, Some(renderer)) => content_of_extension(controller, item, &renderer)?,
        (None, None) => preview_content(controller, item)?,
    };
    if !super::backend_layout::is_ctype_allowed_in_col_pos_by_page(
        controller.shell,
        &item.context.runtime.layouts,
        &item.record_type(),
        item.column.number.unwrap_or(0),
        item.record.pid(),
    )? {
        return Ok(format!(
            "<span class=\"badge badge-warning\">{}</span>",
            sprintf(
                &controller
                    .shell
                    .sl("core.core:labels.typeNotAllowedInColumn")?,
                &[&item.content_type_label(controller)?]
            )
        ));
    }
    let content = left_out(controller, item) + &content;
    Ok(wrap(&header, &content))
}

/// `SERVER.skipUnsupportedContent`: says that visitors do not see the element.
fn left_out(controller: &Controller<'_, '_, '_>, item: &Item) -> String {
    let instance = &controller.shell.scope.instance;
    let missing = instance.left_out_controllers(&item.record_type());
    if item.record.table != "tt_content" || missing.is_empty() {
        return String::new();
    }
    let text = format!(
        "Not shown to visitors: {} has no Rust code",
        missing.join(", ")
    );
    format!(
        "<p><span class=\"badge badge-warning\">{}</span></p>",
        htmlspecialchars(&text)
    )
}

/// `wrapPageModulePreview()`.
fn wrap(header: &str, content: &str) -> String {
    let truthy = |text: &str| !text.is_empty() && text != "0";
    let header = if truthy(header) {
        format!("<div class=\"element-preview-header\">{header}</div>")
    } else {
        String::new()
    };
    let content = if truthy(content) {
        format!("<div class=\"element-preview-content\">{content}</div>")
    } else {
        String::new()
    };
    if truthy(&header) || truthy(&content) {
        format!("<div class=\"element-preview\">{header}{content}</div>")
    } else {
        String::new()
    }
}

/// `renderPageModulePreviewHeader()`.
fn preview_header(controller: &Controller<'_, '_, '_>, item: &Item) -> Result<String, Error> {
    let record = &item.record;
    let utility = controller.shell.utility();
    let schema = utility
        .schema(&record.table)
        .expect("schema of a content record");
    let has_full_type = match &record.record_type {
        Some(record_type) => schema.has_sub_schema(record_type),
        None => true,
    };
    if !has_full_type {
        return Ok(String::new());
    }
    let mut out = String::new();
    if let Some(layout) = record.row.get(&Key::from("header_layout"))
        && to_string(layout) == "100"
    {
        let label = controller.shell.sl(
            "LLL:EXT:frontend/Resources/Private/Language/locallang_ttc.xlf:header_layout.I.6",
        )?;
        out.push_str(&format!(
            "<div class=\"element-preview-header-status\">{}</div>",
            htmlspecialchars(&label)
        ));
    }
    if let Some(date) = prepare_field_with_label(controller, record, "date")?
        && !date.is_empty()
        && date != "0"
    {
        out.push_str(&format!(
            "<div class=\"element-preview-header-date\">{} </div>",
            htmlspecialchars(&typo3_backend_utility::php::strip_tags(&date))
        ));
    }
    if schema.has_label() {
        let label_field = schema.label_field().unwrap_or_default();
        if let Some(label) = prepare_text(controller, record, &label_field)? {
            out.push_str(&format!(
                "<div class=\"element-preview-header-header\">{}</div>",
                link_to_edit_form(controller, &label, record)?
            ));
        }
    }
    if let Some(subheader) = prepare_text(controller, record, "subheader")? {
        out.push_str(&format!(
            "<div class=\"element-preview-header-subheader\">{}</div>",
            link_to_edit_form(controller, &subheader, record)?
        ));
    }
    Ok(out)
}

/// `renderPageModulePreviewContent()`.
fn preview_content(controller: &Controller<'_, '_, '_>, item: &Item) -> Result<String, Error> {
    let record = &item.record;
    let shell = controller.shell;
    if record.table != "tt_content" {
        return Ok(String::new());
    }
    let record_type = record.record_type.clone().unwrap_or_default();
    let utility = shell.utility();
    let schema = utility.schema(&record.table).expect("tt_content schema");
    let Some(sub_schema) = schema.sub_schema(&record_type) else {
        let message = sprintf(
            &shell.sl("core.core:labels.noMatchingValue")?,
            &[&record_type],
        );
        return Ok(format!(
            "<span class=\"badge badge-warning\">{}</span>",
            htmlspecialchars(&message)
        ));
    };
    if !super::backend_layout::is_ctype_allowed_in_col_pos_by_page(
        shell,
        &item.context.runtime.layouts,
        &item.record_type(),
        item.column.number.unwrap_or(0),
        record.pid(),
    )? {
        let message = sprintf(
            &shell.sl("core.core:labels.typeNotAllowedInColumn")?,
            &[&record_type],
        );
        return Ok(format!(
            "<span class=\"badge badge-warning\">{}</span>",
            htmlspecialchars(&message)
        ));
    }
    match record_type.as_str() {
        "header" => Ok(String::new()),
        "shortcut" => shortcut_content(controller, item),
        "menu_abstract"
        | "menu_categorized_content"
        | "menu_categorized_pages"
        | "menu_pages"
        | "menu_recently_updated"
        | "menu_related_pages"
        | "menu_section"
        | "menu_section_pages"
        | "menu_sitemap"
        | "menu_sitemap_pages"
        | "menu_subpages" => {
            let row = &record.row;
            if record_type != "menu_sitemap"
                && (get(row, "pages").is_some_and(Value::to_bool)
                    || get(row, "selected_categories").is_some_and(Value::to_bool))
            {
                let content = menu_list(controller, row, &record_type)?;
                return link_to_edit_form(controller, &content, record);
            }
            Ok(String::new())
        }
        "bullets" => {
            let bodytext = match record.get("bodytext") {
                Some(Property::Value(value)) if !value.is_null() => to_string(value),
                Some(Property::Value(_)) | None => String::new(),
                Some(_) => return Err(Error::unsupported("relational bodytext fields")),
            };
            let list = trim_explode("\n", &bodytext, true);
            if !list.is_empty() {
                let bullets_type = match record.get("bullets_type") {
                    Some(Property::Value(value)) => value.clone(),
                    _ => Value::Null,
                };
                let kind = match &bullets_type {
                    Value::Int(i) => Some(*i),
                    Value::String(s) if typo3_php::php::is_numeric(s).is_some() => {
                        Some(to_int(&bullets_type))
                    }
                    Value::Null | Value::Bool(false) => Some(0),
                    _ => None,
                };
                match kind {
                    Some(0) | Some(1) => {
                        let items: Vec<String> = list
                            .iter()
                            .map(|item| format!("<li>{}</li>", htmlspecialchars(item)))
                            .collect();
                        let tag = if kind == Some(0) { "ul" } else { "ol" };
                        return Ok(format!("<{tag}>{}</{tag}>", items.join("\n")));
                    }
                    Some(2) => {
                        let items: Vec<String> = list
                            .iter()
                            .map(|item| {
                                let split = trim_explode_limit("|", item, 2);
                                format!(
                                    "<dt>{}</dt><dd>{}</dd>",
                                    htmlspecialchars(
                                        split.first().map(String::as_str).unwrap_or_default()
                                    ),
                                    htmlspecialchars(
                                        split.get(1).map(String::as_str).unwrap_or_default()
                                    )
                                )
                            })
                            .collect();
                        return Ok(format!("<dl>{}</dl>", items.join("\n")));
                    }
                    _ => {}
                }
            }
            Ok(String::new())
        }
        "html" => {
            let html = prepare_plain_html(record, "bodytext")?.unwrap_or_default();
            link_to_edit_form(controller, &html, record)
        }
        _ => {
            let mut content = prepare_previewable_html(record, "bodytext")?.unwrap_or_default();
            for field in sub_schema.fields_of_type("file") {
                if record.has(&field.name)
                    && matches!(record.get(&field.name), Some(Property::Files))
                {
                    content.push_str(&prepare_files(controller, record, &field.name)?);
                }
            }
            link_to_edit_form(controller, &content, record)
        }
    }
}

/// `GeneralUtility::trimExplode($delimiter, $string, true, $limit)` with a positive limit.
fn trim_explode_limit(delimiter: &str, text: &str, limit: usize) -> Vec<String> {
    let parts: Vec<&str> = text
        .split(delimiter)
        .filter(|part| !php_trim(part).is_empty())
        .collect();
    let mut out: Vec<String> = parts
        .iter()
        .take(limit - 1)
        .map(|part| php_trim(part).to_string())
        .collect();
    if parts.len() >= limit {
        out.push(php_trim(&parts[limit - 1..].join(delimiter)).to_string());
    }
    out
}

/// `RecordFieldPreviewProcessor::prepareFiles()` of the `LazyFileReferenceCollection` of a file
/// field.
fn prepare_files(
    controller: &Controller<'_, '_, '_>,
    record: &Record,
    field: &str,
) -> Result<String, Error> {
    let fal = controller.fal()?;
    let references =
        crate::thumbnails::record_file_references(fal, &record.table, &record.row, field)?;
    let mut thumbnails = Vec::new();
    for reference in references {
        if reference
            .property(&fal.fal, "hidden")
            .map_err(crate::fal::fal_error)?
            .to_bool()
        {
            continue;
        }
        thumbnails.push(crate::thumbnails::preview_thumbnail(
            controller.shell,
            fal,
            &reference,
        )?);
    }
    if thumbnails.is_empty() {
        return Ok(String::new());
    }
    let elements: String = thumbnails
        .iter()
        .map(|thumbnail| {
            format!(
                "<div class=\"preview-thumbnails-element\"><div class=\"preview-thumbnails-element-image\">{thumbnail}</div></div>"
            )
        })
        .collect();
    Ok(format!(
        "<div class=\"preview-thumbnails\">{elements}</div>"
    ))
}

/// The shortcut list of `CType=shortcut`.
fn shortcut_content(controller: &Controller<'_, '_, '_>, item: &Item) -> Result<String, Error> {
    let record = &item.record;
    let Some(Property::Relation(configuration)) = record.get("records") else {
        return Ok(String::new());
    };
    let shell = controller.shell;
    let utility = shell.utility();
    let value = record
        .row
        .get(&Key::from("records"))
        .cloned()
        .unwrap_or(Value::Null);
    let items = typo3_backend_utility::processed_value::relation_items(
        &utility,
        configuration,
        &record.table,
        &Value::Int(record.uid()),
        &value,
    )?;
    let mut content = String::new();
    for relation in items {
        let Some(row) = visible_relation_row(controller, &relation.table, relation.uid)? else {
            continue;
        };
        let schema = utility
            .schema(&relation.table)
            .ok_or_else(|| Error::unsupported("relations to tables without TCA"))?;
        let shortcut = Record::resolve(&schema, &item.context.runtime, &relation.table, &row)?;
        if record.language_id.unwrap_or(0) != 0
            && schema.is_language_aware()
            && record.language_id.unwrap_or(0) != shortcut.language_id.unwrap_or(0)
        {
            return Err(Error::unsupported("translations of shortcut records"));
        }
        let icon = shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record(&relation.table, &row, IconSize::Small)
            .and_then(|icon| icon.render(None))
            .map_err(fluid_error)?;
        let icon = typo3_backend_utility::record::wrap_click_menu_on_icon(
            &utility,
            &icon,
            &relation.table,
            &Value::Int(shortcut.uid()),
            "1",
            None,
        )?;
        let path = typo3_backend_utility::record::get_record_path(
            &utility,
            get_int(&row, "pid"),
            &utility.page_perms_clause(Permission::PAGE_SHOW),
            0,
        )?;
        let title = typo3_backend_utility::record::get_record_title(
            &utility,
            &relation.table,
            &row,
            false,
            true,
        )?;
        let item_content = format!(
            "{} <span class=\"text-variant\">[{}] {}</span>",
            htmlspecialchars(&title),
            shortcut.uid(),
            htmlspecialchars(&path)
        );
        content.push_str(&format!(
            "<li class=\"list-group-item\">{icon} {}</li>",
            link_to_edit_form(controller, &item_content, &shortcut)?
        ));
    }
    Ok(if content.is_empty() {
        String::new()
    } else {
        format!("<ul class=\"list-group\">{content}</ul>")
    })
}

/// `GreedyDatabaseBackend::getRows()` for one record without overlays in the backend context:
/// deleted records are left out.
fn visible_relation_row(
    controller: &Controller<'_, '_, '_>,
    table: &str,
    uid: i64,
) -> Result<Option<Array>, Error> {
    let utility = controller.shell.utility();
    let Some(row) = typo3_backend_utility::record::get_record(
        &utility,
        table,
        &Value::Int(uid),
        "*",
        "",
        true,
    )?
    else {
        return Ok(None);
    };
    let schema = utility
        .schema(table)
        .ok_or_else(|| Error::unsupported("relations to tables without TCA"))?;
    if let Some(field) = schema.user_group_field() {
        let groups = get_string(&row, &field);
        if !groups.is_empty() && groups != "0" {
            return Err(Error::unsupported(
                "frontend group restrictions of related records",
            ));
        }
    }
    if let Some(field) = schema.language_field()
        && get_int(&row, &field) > 0
    {
        return Err(Error::unsupported("language overlays of related records"));
    }
    Ok(Some(row))
}

/// `generateListForMenuContentTypes()`.
fn menu_list(
    controller: &Controller<'_, '_, '_>,
    row: &Array,
    content_type: &str,
) -> Result<String, Error> {
    let (table, field) = if content_type.contains("menu_categorized") {
        ("sys_category", "selected_categories")
    } else {
        ("pages", "pages")
    };
    let list = get_string(row, field);
    if php_trim(&list).is_empty() {
        return Ok(String::new());
    }
    let utility = controller.shell.utility();
    let mut content = String::new();
    for uid in int_explode(&list, true) {
        let Some(record) = typo3_backend_utility::record::get_record(
            &utility,
            table,
            &Value::Int(uid),
            "*",
            "",
            true,
        )?
        else {
            continue;
        };
        let title =
            typo3_backend_utility::record::get_record_title(&utility, table, &record, false, true)?;
        let path = typo3_backend_utility::record::get_record_path(
            &utility,
            get_int(&record, "pid"),
            &utility.page_perms_clause(Permission::PAGE_SHOW),
            0,
        )?;
        content.push_str(&format!(
            "<li class=\"list-group-item\">{} <span class=\"text-variant\">[{uid}] {}</span></li>",
            htmlspecialchars(&title),
            htmlspecialchars(&path)
        ));
    }
    Ok(if content.is_empty() {
        String::new()
    } else {
        format!("<ul class=\"list-group\">{content}</ul>")
    })
}

/// `renderPageModulePreviewFooter()`.
pub(crate) fn footer(controller: &Controller<'_, '_, '_>, item: &Item) -> Result<String, Error> {
    renderer_of_extension(controller, &item.record)?;
    let record = &item.record;
    let utility = controller.shell.utility();
    let schema = utility
        .schema(&record.table)
        .expect("schema of a content record");
    let mut info: Vec<Option<String>> = Vec::new();
    for field in [
        schema.start_time_field(),
        schema.end_time_field(),
        schema.user_group_field(),
    ]
    .into_iter()
    .flatten()
    {
        info.push(prepare_field_with_label(controller, record, &field)?);
    }
    if record.table == "tt_content" {
        for field in ["space_before_class", "space_after_class"] {
            if let Some(value) = prepare_field_with_label(controller, record, field)? {
                info.push(Some(value));
            }
        }
    }
    if let Some(field) = schema.description_field()
        && let Some(value) = prepare_field(controller, record, &field)?
    {
        info.push(Some(value));
    }
    let info: Vec<String> = info
        .into_iter()
        .flatten()
        .filter(|value| !value.is_empty() && value != "0")
        .collect();
    Ok(info.join("<br>"))
}

/// The processed value of a field of the raw record, `None` for empty values.
fn processed(
    controller: &Controller<'_, '_, '_>,
    record: &Record,
    field: &str,
) -> Result<Option<String>, Error> {
    let Some(value) = record.row.get(&Key::from_bytes(field.as_bytes())) else {
        return Ok(None);
    };
    if value.is_null() || matches!(value, Value::String(s) if s.is_empty()) {
        return Ok(None);
    }
    let utility = controller.shell.utility();
    let result = typo3_backend_utility::processed_value::get_processed_value(
        &utility,
        &typo3_backend_utility::processed_value::Request {
            table: &record.table,
            column: field,
            value: value.clone(),
            uid: Value::Int(record.uid()),
            pid: record.pid(),
            full_row: Some(&record.row),
            ..Default::default()
        },
    )?
    .unwrap_or_else(|| Value::from(""));
    if matches!(&result, Value::String(s) if s.is_empty()) {
        return Ok(None);
    }
    Ok(Some(to_string(&result)))
}

/// `RecordFieldPreviewProcessor::prepareFieldWithLabel()` of the raw record.
fn prepare_field_with_label(
    controller: &Controller<'_, '_, '_>,
    record: &Record,
    field: &str,
) -> Result<Option<String>, Error> {
    let Some(value) = processed(controller, record, field)? else {
        return Ok(None);
    };
    let utility = controller.shell.utility();
    let schema = utility
        .schema(&record.table)
        .expect("schema of a content record");
    let label = match schema.field(field) {
        Some(field) => controller.shell.sl(&field.label)?,
        None => String::new(),
    };
    Ok(Some(format!(
        "{}: {}",
        htmlspecialchars(&label),
        htmlspecialchars(&value)
    )))
}

/// `RecordFieldPreviewProcessor::prepareField()` of the raw record.
fn prepare_field(
    controller: &Controller<'_, '_, '_>,
    record: &Record,
    field: &str,
) -> Result<Option<String>, Error> {
    Ok(processed(controller, record, field)?.map(|value| htmlspecialchars(&value)))
}

/// `RecordFieldPreviewProcessor::prepareText()` of the raw record.
fn prepare_text(
    controller: &Controller<'_, '_, '_>,
    record: &Record,
    field: &str,
) -> Result<Option<String>, Error> {
    let Some(Value::String(input)) = record.row.get(&Key::from_bytes(field.as_bytes())) else {
        return Ok(None);
    };
    if input.is_empty() {
        return Ok(None);
    }
    let utility = controller.shell.utility();
    let schema = utility
        .schema(&record.table)
        .expect("schema of a content record");
    let type_schema = match &record.record_type {
        Some(record_type) => match schema.sub_schema(record_type) {
            Some(sub) => sub,
            None => return Ok(None),
        },
        None => (*schema).clone(),
    };
    let Some(definition) = type_schema.field(field) else {
        return Ok(None);
    };
    let mut input = String::from_utf8_lossy(input).into_owned();
    if !definition.is_type("input") {
        input = typo3_backend_utility::php::strip_tags(&input);
    }
    let input = fixed_lgd_cs(&input, 1500);
    Ok(Some(typo3_backend_utility::php::nl2br(
        &htmlspecialchars_keep_entities(php_trim(&input)),
    )))
}

/// `RecordFieldPreviewProcessor::preparePlainHtml()` of the resolved record.
fn prepare_plain_html(record: &Record, field: &str) -> Result<Option<String>, Error> {
    if !record.has(field) {
        return Ok(None);
    }
    let text = match record.get(field) {
        Some(Property::Value(value)) => to_string(value),
        None => to_string(
            record
                .row
                .get(&Key::from_bytes(field.as_bytes()))
                .unwrap_or(&Value::Null),
        ),
        Some(_) => return Err(Error::unsupported("plain HTML of relational fields")),
    };
    let lines = trim_explode("\n", &text, true);
    if lines.is_empty() {
        return Ok(None);
    }
    let lines: Vec<String> = lines.into_iter().take(100).collect();
    Ok(Some(
        htmlspecialchars(&lines.join("\n")).replace('\n', "<br />"),
    ))
}

/// `RecordFieldPreviewProcessor::preparePreviewableHtml()` of the resolved record.
fn prepare_previewable_html(record: &Record, field: &str) -> Result<Option<String>, Error> {
    if !record.has(field) {
        return Ok(None);
    }
    let value = match record.get(field) {
        Some(Property::Value(value)) => value.clone(),
        None => record
            .row
            .get(&Key::from_bytes(field.as_bytes()))
            .cloned()
            .unwrap_or(Value::Null),
        Some(_) => return Ok(None),
    };
    let Value::String(content) = value else {
        return Ok(None);
    };
    Ok(Some(super::sanitizer::sanitize(&String::from_utf8_lossy(
        &content,
    ))?))
}

/// `RecordFieldPreviewProcessor::linkToEditForm()`.
pub(crate) fn link_to_edit_form(
    controller: &Controller<'_, '_, '_>,
    text: &str,
    record: &Record,
) -> Result<String, Error> {
    if text.is_empty() {
        return Ok(String::new());
    }
    let shell = controller.shell;
    let scope = shell.scope;
    let may_modify = scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(|user| user.check("tables_modify", &record.table));
    if !may_modify {
        return Ok(text.to_string());
    }
    let utility = shell.utility();
    if !typo3_backend_utility::access::check_record_edit_access(
        &utility,
        &record.table,
        &record.row,
        false,
        false,
    )?
    .is_allowed
    {
        return Ok(text.to_string());
    }
    let page = typo3_backend_utility::record::get_record(
        &utility,
        "pages",
        &Value::Int(record.pid()),
        "*",
        "",
        true,
    )?
    .unwrap_or_default();
    let permissions = {
        let user = scope.user.borrow();
        user.as_ref()
            .expect("backend user")
            .calc_perms(&scope.auth(), &page)?
    };
    if permissions & Permission::CONTENT_EDIT != Permission::CONTENT_EDIT {
        return Ok(text.to_string());
    }
    let return_url = format!(
        "{}#element-{}-{}",
        shell.request.normalized_params.request_uri,
        record.table,
        record.uid()
    );
    let parameters = edit_parameters(&record.table, record.uid(), None, &return_url);
    Ok(format!(
        "<typo3-backend-contextual-record-edit-trigger url=\"{}\" edit-url=\"{}\" context=\"{}\" title=\"{}\">{text}</typo3-backend-contextual-record-edit-trigger>",
        htmlspecialchars(&shell.uri("record_edit_contextual", &parameters)?),
        htmlspecialchars(&shell.uri("record_edit", &parameters)?),
        htmlspecialchars(&record.table),
        htmlspecialchars(
            &shell.sl("LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:edit")?
        )
    ))
}

/// The parameters of `record_edit` for one record: `edit[table][uid]=edit`, optionally `module`,
/// and `returnUrl`.
pub(crate) fn edit_parameters(
    table: &str,
    uid: i64,
    module: Option<&str>,
    return_url: &str,
) -> Array {
    let mut records = Array::new();
    records.insert(Key::Int(uid), "edit");
    let mut tables = Array::new();
    tables.insert(table, Value::Array(records));
    let mut parameters = Array::new();
    parameters.insert("edit", Value::Array(tables));
    if let Some(module) = module {
        parameters.insert("module", module);
    }
    parameters.insert("returnUrl", return_url);
    parameters
}

/// `FluidBasedContentPreviewRenderer`: the Fluid template of `mod.web_layout.<table>.preview.<type>`.
fn fluid_preview(
    controller: &Controller<'_, '_, '_>,
    item: &Item,
) -> Result<Option<String>, Error> {
    let shell = controller.shell;
    let utility = shell.utility();
    let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, item.record.pid())?;
    let file = crate::php::path(
        &ts_config,
        &[
            "mod.",
            "web_layout.",
            &format!("{}.", item.record.table),
            "preview.",
            &item.record_type(),
        ],
    )
    .map(to_string)
    .unwrap_or_default();
    if file.is_empty() {
        return Ok(None);
    }
    let instance = shell.scope.instance;
    let path =
        typo3_core::path::get_file_abs_file_name(&instance.environment, &instance.packages, &file);
    if path.is_empty() {
        return Ok(None);
    }
    let (content, files) = controller.content()?;
    let view = crate::view::create_content_view(shell, content.links())?;
    let files = typo3_fluid_typo3::resource::Files(files.clone());
    view.rendering_context()
        .set_attribute(std::rc::Rc::new(files));
    let record = content
        .record(&item.record.table, item.record.row.clone())
        .map_err(crate::extbase::frontend_error)?;
    view.rendering_context()
        .template_paths()
        .set_template_path_and_filename(&instance.environment.real_path(&path).to_string_lossy());
    view.assign("record", record).map_err(fluid_error)?;
    match view.render(None) {
        Ok(content) => Ok(Some(crate::view::value_string(&content))),
        Err(error) if typo3_fluid_typo3::is_unsupported(&error) => {
            Err(Error::unsupported(error.message))
        }
        Err(_) => {
            if utility.shall_display_debug_information() {
                return Err(Error::unsupported(
                    "the error template of Fluid based previews",
                ));
            }
            Ok(None)
        }
    }
}
