//! Records of `BackendUtility`: `getRecord()`, `getRecordWSOL()` (live workspace), `readPageAccess()`,
//! `getRecordPath()`, `getRecordTitle()` with its preparation and cropping,
//! `getRecordIconAltText()`, `titleAttribForPages()`, `isRecordLocked()`, `referenceCount()`,
//! `wrapClickMenuOnIcon()` and `getContextMenuAttributes()`.

use typo3_authentication::user::PageReference;
use typo3_database::{Restriction, Restrictions};
use typo3_php::{Array, Key, Value};

use crate::php::{
    fixed_lgd_cs, get, get_int, get_string, htmlspecialchars, implode_attributes, sprintf,
    strip_tags, to_int, to_string, trim_explode,
};
use crate::{Context, Error, TcaSchema, database_error};

/// `BackendUtility::getRecord()`: `fields` is a comma separated list, `where` an SQL condition
/// without leading `AND`.
pub fn get_record(
    ctx: &Context<'_>,
    table: &str,
    uid: &Value,
    fields: &str,
    where_clause: &str,
    use_delete_clause: bool,
) -> Result<Option<Array>, Error> {
    if ctx.schema(table).is_none() || !crate::php::can_be_interpreted_as_integer(uid) {
        return Ok(None);
    }
    let uid = to_int(uid);
    if !(1..=2147483647).contains(&uid) {
        return Ok(None);
    }
    let mut restrictions = Restrictions::default();
    if use_delete_clause {
        restrictions.add(Restriction::Deleted);
    }
    let mut query = ctx.auth.database.query_builder(restrictions);
    let selected = trim_explode(",", fields, true);
    let selected: Vec<&str> = selected.iter().map(String::as_str).collect();
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    if selected == ["*"] {
        query.select_literal(vec!["*".into()]);
    } else {
        query.select(&selected);
    }
    query.from(table, None).and_where(condition);
    let where_clause = strip_logical_operator_prefix(where_clause);
    if !where_clause.is_empty() {
        query.and_where(where_clause);
    }
    Ok(query
        .fetch_one()
        .map_err(database_error)?
        .map(|row| typo3_authentication::row_to_array(&row)))
}

/// `QueryHelper::stripLogicalOperatorPrefix()`.
pub fn strip_logical_operator_prefix(constraint: &str) -> String {
    let trimmed = constraint.trim();
    for prefix in ["AND ", "OR "] {
        if trimmed.len() >= prefix.len() && trimmed[..prefix.len()].eq_ignore_ascii_case(prefix) {
            return trimmed[prefix.len()..].trim().to_string();
        }
    }
    trimmed.to_string()
}

/// `BackendUtility::getRecordWSOL()` in the live workspace.
pub fn get_record_wsol(
    ctx: &Context<'_>,
    table: &str,
    uid: i64,
    fields: &str,
) -> Result<Option<Array>, Error> {
    let selected = trim_explode(",", fields, true);
    if selected == ["*"] {
        return get_record(ctx, table, &Value::Int(uid), "*", "", true);
    }
    let mut internal = selected.clone();
    for field in ["uid", "pid"] {
        if !internal.iter().any(|existing| existing == field) {
            internal.push(field.to_string());
        }
    }
    let row = get_record(ctx, table, &Value::Int(uid), &internal.join(","), "", true)?;
    Ok(row.map(|row| {
        row.iter()
            .filter(|(key, _)| {
                let name = key_name(key);
                selected.contains(&name) || name.starts_with('_')
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }))
}

fn key_name(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// `BackendUtility::readPageAccess($id, $permsClause)`: the page record with `_thePath` and
/// `_thePathFull` when the user may see it, `['_thePath' => '/']` for the root of admins.
pub fn read_page_access(
    ctx: &Context<'_>,
    id: i64,
    perms_clause: &str,
) -> Result<Option<Array>, Error> {
    if id == 0 {
        if ctx.is_admin() {
            return Ok(Some([("_thePath", "/")].into_iter().collect()));
        }
        return Ok(None);
    }
    let Some(mut page) = get_record(ctx, "pages", &Value::Int(id), "*", perms_clause, true)? else {
        return Ok(None);
    };
    if !get(&page, "uid").is_some_and(Value::to_bool) {
        return Ok(None);
    }
    let in_web_mount = {
        let user = ctx.user.borrow();
        let Some(user) = user.as_ref() else {
            return Ok(None);
        };
        user.is_in_web_mount(&ctx.auth, PageReference::Row(&page))?
            .is_some()
    };
    if !in_web_mount {
        return Ok(None);
    }
    let (path, full_path) =
        get_record_path_full(ctx, get_int(&page, "uid"), perms_clause, 15, 1000)?;
    page.insert("_thePath", path);
    page.insert("_thePathFull", full_path);
    Ok(Some(page))
}

/// The fields of a record by its type (`RecordTypeResolver` incl. types of a foreign record in
/// the live workspace): the sub schema of the record type, or the schema of the table.
pub fn schema_for_record(ctx: &Context<'_>, table: &str, row: &Array) -> Result<TcaSchema, Error> {
    let Some(schema) = ctx.schema(table) else {
        return Err(Error::engine(format!(
            "No TCA schema exists for the name \"{table}\"."
        )));
    };
    if !schema.supports_sub_schema() || !schema.type_is_foreign_pointer() {
        return Ok(schema.for_record(row));
    }
    let kind = schema.ctrl_string("type");
    let (pointer, foreign_field) = kind.split_once(':').unwrap_or((&kind, ""));
    let foreign_table = schema
        .field(pointer)
        .and_then(|field| {
            field
                .config("foreign_table")
                .or_else(|| field.config("allowed"))
                .map(to_string)
        })
        .and_then(|tables| trim_explode(",", &tables, true).into_iter().next())
        .unwrap_or_default();
    let record_type = match get(row, pointer) {
        Some(uid) => get_record(ctx, &foreign_table, uid, foreign_field, "", true)?
            .and_then(|record| get(&record, foreign_field).map(to_string)),
        None => None,
    };
    Ok(record_type
        .and_then(|record_type| schema.sub_schema(&record_type))
        .unwrap_or_else(|| (*schema).clone()))
}

/// `BackendUtility::getRecordPath($uid, $clause, $titleLimit)`.
pub fn get_record_path(
    ctx: &Context<'_>,
    uid: i64,
    clause: &str,
    title_limit: i64,
) -> Result<String, Error> {
    Ok(get_record_path_full(ctx, uid, clause, title_limit, 0)?.0)
}

/// `BackendUtility::getRecordPath($uid, $clause, $titleLimit, $fullTitleLimit)`: the path and
/// the full path.
pub fn get_record_path_full(
    ctx: &Context<'_>,
    uid: i64,
    clause: &str,
    title_limit: i64,
    full_title_limit: i64,
) -> Result<(String, String), Error> {
    let title_limit = if title_limit == 0 { 1000 } else { title_limit };
    let mut output = "/".to_string();
    let mut full_output = "/".to_string();
    let clause = strip_logical_operator_prefix(clause);
    for record in typo3_authentication::user::be_root_line(&ctx.auth, uid, &clause, &[])? {
        if matches!(get(&record, "uid"), Some(Value::Int(0))) {
            continue;
        }
        let title = strip_tags(&get_string(&record, "title"));
        output = format!("/{}{output}", fixed_lgd_cs(&title, title_limit));
        if full_title_limit != 0 {
            full_output = format!("/{}{full_output}", fixed_lgd_cs(&title, full_title_limit));
        }
    }
    Ok((output, full_output))
}

/// `BackendUtility::getRecordTitle($table, $row, $prep, $forceResult)`.
pub fn get_record_title(
    ctx: &Context<'_>,
    table: &str,
    row: &Array,
    prep: bool,
    force_result: bool,
) -> Result<String, Error> {
    resolve_record_title(ctx, table, row, prep, force_result, &mut Vec::new())
}

pub(crate) fn resolve_record_title(
    ctx: &Context<'_>,
    table: &str,
    row: &Array,
    prep: bool,
    force_result: bool,
    resolving: &mut Vec<String>,
) -> Result<String, Error> {
    let Some(main) = ctx.schema(table) else {
        return Ok(String::new());
    };
    let mut schema = (*main).clone();
    if main.supports_sub_schema()
        && let Some(record_type) = main.record_type_of(row)
        && let Some(sub) = main.sub_schema(&record_type)
    {
        schema = sub;
    }
    let has_label = schema.has_label() || main.has_label();
    let label_schema = if schema.has_label() { &schema } else { &main };
    let mut title = String::new();
    if let Some(function) = label_schema.label_generator().filter(|_| has_label) {
        let label = ctx.hooks.record_label.as_ref();
        let label = label
            .map(|label| label(&function, table, row))
            .transpose()?;
        title = label
            .flatten()
            .ok_or_else(|| Error::unsupported(format!("label_userFunc of {table}")))?;
    } else if has_label {
        let label = label_schema.label_field().unwrap_or_default();
        let value = match get(row, &label) {
            Some(Value::Array(_)) | None => String::new(),
            Some(value) => to_string(value),
        };
        title = crate::processed_value::resolve_processed_value(
            ctx,
            &crate::processed_value::Request {
                table,
                column: &label,
                value: Value::from(value),
                uid: get(row, "uid").cloned().unwrap_or(Value::Null),
                pid: 0,
                full_row: Some(row),
                ..Default::default()
            },
            resolving,
        )?
        .map(|value| to_string(&value))
        .unwrap_or_default();
        let additional = label_schema.label_additional_fields();
        let force = label_schema.label_always_renders_additional_fields();
        if !additional.is_empty() && (force || title.is_empty()) {
            let mut alternatives = Vec::new();
            if !title.is_empty() && title != "0" {
                alternatives.push(title.clone());
            }
            for field in &additional {
                let alternative = match get(row, field) {
                    Some(Value::Array(_)) => String::new(),
                    other => strip_tags(&other.map(to_string).unwrap_or_default())
                        .trim()
                        .to_string(),
                };
                if !alternative.is_empty() {
                    let resolved = crate::processed_value::resolve_processed_value(
                        ctx,
                        &crate::processed_value::Request {
                            table,
                            column: field,
                            value: Value::from(alternative),
                            uid: Value::Int(get_int(row, "uid")),
                            pid: 0,
                            full_row: Some(row),
                            ..Default::default()
                        },
                        resolving,
                    )?;
                    if let Some(resolved) = resolved.filter(Value::to_bool) {
                        alternatives.push(to_string(&resolved));
                        if !force {
                            break;
                        }
                    }
                }
            }
            if title.is_empty() || force {
                title = alternatives.join(", ");
            }
        }
    }
    if prep || force_result {
        if prep {
            title = get_record_title_prep(ctx, &title, 0);
        }
        if title.trim().is_empty() {
            title = no_record_title(ctx, prep)?;
        }
    }
    Ok(title)
}

/// `BackendUtility::getRecordTitlePrep()`.
pub fn get_record_title_prep(ctx: &Context<'_>, title: &str, title_length: i64) -> String {
    let original = htmlspecialchars(title);
    let cropped = htmlspecialchars(&crop_to_title_length(ctx, title, title_length.max(0)));
    if original != cropped {
        return format!("<span title=\"{original}\">{cropped}</span>");
    }
    cropped
}

/// `BackendUtility::cropToTitleLength($title, $maxLength)`: 0 takes `uc['titleLen']`.
pub fn crop_to_title_length(ctx: &Context<'_>, title: &str, max_length: i64) -> String {
    let max_length = if max_length == 0 {
        ctx.uc("titleLen").map(|value| to_int(&value)).unwrap_or(50)
    } else {
        max_length.abs()
    };
    fixed_lgd_cs(title, max_length)
}

/// `BackendUtility::getNoRecordTitle()`.
pub fn no_record_title(ctx: &Context<'_>, prep: bool) -> Result<String, Error> {
    let title = format!(
        "[{}]",
        htmlspecialchars(
            &ctx.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.no_title")?
        )
    );
    Ok(if prep {
        format!("<em>{title}</em>")
    } else {
        title
    })
}

/// `BackendUtility::getContextMenuAttributes()` as attribute list.
pub fn context_menu_attributes(
    ctx: &Context<'_>,
    table: &str,
    uid: &Value,
    context: &str,
    trigger: &str,
    row: Option<&Array>,
) -> Result<Vec<(String, String)>, Error> {
    let mut attributes = vec![
        ("data-contextmenu-trigger".to_string(), trigger.to_string()),
        ("data-contextmenu-table".to_string(), table.to_string()),
        ("data-contextmenu-uid".to_string(), to_string(uid)),
        ("data-contextmenu-context".to_string(), context.to_string()),
    ];
    let label = match row.filter(|row| !row.is_empty()) {
        Some(row) => sprintf(
            &ctx.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.contextMenu.open.recordLabel")?,
            &[&get_record_title(ctx, table, row, false, true)?],
        ),
        None => ctx.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.contextMenu.open")?,
    };
    attributes.push(("aria-label".to_string(), label));
    Ok(attributes)
}

/// `BackendUtility::wrapClickMenuOnIcon()`.
pub fn wrap_click_menu_on_icon(
    ctx: &Context<'_>,
    content: &str,
    table: &str,
    uid: &Value,
    context: &str,
    row: Option<&Array>,
) -> Result<String, Error> {
    let attributes = context_menu_attributes(ctx, table, uid, context, "click", row)?;
    Ok(format!(
        "<button type=\"button\" class=\"btn btn-link\" {}>{content}</button>",
        implode_attributes(&attributes)
    ))
}

/// `BackendUtility::daysUntil()`.
pub fn days_until(ctx: &Context<'_>, timestamp: i64) -> i64 {
    let delta = (timestamp - ctx.auth.exec_time) as f64;
    (delta / 86400.0).ceil() as i64
}

/// `BackendUtility::getRecordIconAltText($row, $table, $escapeResult)`.
pub fn get_record_icon_alt_text(
    ctx: &Context<'_>,
    row: &Array,
    table: &str,
    escape: bool,
) -> Result<String, Error> {
    let text = if table == "pages" {
        title_attrib_for_pages(ctx, row, "", false)?
    } else {
        let mut parts = vec![format!(
            "id={}",
            get(row, "uid").map(to_string).unwrap_or_else(|| "0".into())
        )];
        if let Some(schema) = ctx.schema(table) {
            if let Some(description) = schema.description_field() {
                let description = get_string(row, &description).trim().to_string();
                if !description.is_empty() {
                    parts.push(description);
                }
            }
            let title = get_record_title(ctx, table, row, false, true)?;
            if !title.is_empty() && title != "0" {
                parts.push(title);
            }
            if schema.supports_sub_schema() {
                if schema.type_is_foreign_pointer() {
                    return Err(Error::unsupported("record types from foreign records"));
                }
                let field = schema.type_field().unwrap_or_default();
                let type_value = match get(row, &field) {
                    Some(Value::Array(values)) => values.values().next().map(to_string),
                    other => other.map(to_string),
                };
                if let Some(type_value) =
                    type_value.filter(|value| !value.is_empty() && value != "0")
                {
                    let record_type = crate::processed_value::get_processed_value(
                        ctx,
                        &crate::processed_value::Request {
                            table,
                            column: &field,
                            value: Value::from(type_value),
                            full_row: Some(row),
                            ..Default::default()
                        },
                    )?;
                    if let Some(record_type) = record_type.filter(Value::to_bool) {
                        parts.push(to_string(&record_type));
                    }
                }
            }
            if schema.is_workspace_aware() && get_int(row, "t3ver_state") != 0 {
                return Err(Error::unsupported("workspace versions in record titles"));
            }
            if let Some(field) = schema.disabled_field()
                && get(row, &field).is_some_and(Value::to_bool)
            {
                parts.push(ctx.sl(
                    "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.hidden",
                )?);
            }
            if let Some(field) = schema.start_time_field() {
                let start = get_int(row, &field);
                if start > ctx.auth.exec_time {
                    parts.push(format!(
                        "{}: {} ({} {})",
                        ctx.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.starttime")?,
                        crate::date::date(ctx, start),
                        days_until(ctx, start),
                        ctx.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.days")?
                    ));
                }
            }
            if let Some(field) = schema.end_time_field() {
                let end = get(row, &field);
                if end.is_some_and(Value::to_bool) {
                    let end = to_int(end.unwrap_or(&Value::Null));
                    parts.push(format!(
                        "{}: {} ({} {})",
                        ctx.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.endtime")?,
                        crate::date::date(ctx, end),
                        days_until(ctx, end),
                        ctx.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.days")?
                    ));
                }
            }
        }
        parts.join(" - ")
    };
    Ok(if escape {
        htmlspecialchars(&text)
    } else {
        text
    })
}

/// `BackendUtility::titleAttribForPages($row, $permsClause, false, $preferNavTitle)`.
pub fn title_attrib_for_pages(
    ctx: &Context<'_>,
    row: &Array,
    perms_clause: &str,
    prefer_nav_title: bool,
) -> Result<String, Error> {
    let Some(schema) = ctx.schema("pages") else {
        return Ok(String::new());
    };
    let Some(uid) = get(row, "uid") else {
        return Ok(String::new());
    };
    let label = |field: &str| -> Result<String, Error> {
        ctx.sl(&schema
            .field(field)
            .map(|field| field.label.clone())
            .unwrap_or_default())
    };
    let nav_title = get_string(row, "nav_title");
    let title = if prefer_nav_title && !nav_title.trim().is_empty() {
        nav_title
    } else {
        get_string(row, "title")
    };
    let mut parts = vec![format!("id={}", to_string(uid)), title];
    if matches!(uid, Value::Int(0)) {
        return Ok(parts.join(" - "));
    }
    if get_int(row, "t3ver_state") != 0 {
        return Err(Error::unsupported("workspace versions in page titles"));
    }
    let target = |page: i64| -> Result<String, Error> {
        if !perms_clause.is_empty() {
            return get_record_path(ctx, page, perms_clause, 20);
        }
        let title = get_record_wsol(ctx, "pages", page, "title")?
            .map(|record| get_string(&record, "title"))
            .unwrap_or_default();
        Ok(format!("{title} (id={page})"))
    };
    let doktype = get_int(row, "doktype");
    if doktype == 3 {
        parts.push(format!("{} {}", label("url")?, get_string(row, "url")));
    } else if doktype == 4 {
        let mut text = target(get_int(row, "shortcut"))?;
        if get_int(row, "shortcut_mode") != 0 {
            let mode = crate::processed_value::label_for_field_value(
                ctx,
                "pages",
                "shortcut_mode",
                &get_string(row, "shortcut_mode"),
                row,
                &Array::new(),
            )?;
            text.push_str(&format!(", {} {}", label("shortcut_mode")?, ctx.sl(&mode)?));
        }
        parts.push(format!("{} {text}", label("shortcut")?));
    } else if doktype == 7 {
        let mount = get_int(row, "mount_pid");
        if mount > 0 {
            parts.push(format!("{} {}", label("mount_pid")?, target(mount)?));
            if get(row, "mount_pid_ol").is_some_and(Value::to_bool) {
                parts.push(label("mount_pid_ol")?);
            }
        } else {
            parts.push(ctx.sl(
                "LLL:EXT:frontend/Resources/Private/Language/locallang_tca.xlf:no_mount_pid",
            )?);
        }
    }
    if get(row, "nav_hide").is_some_and(Value::to_bool) {
        parts.push(
            ctx.sl("LLL:EXT:core/Resources/Private/Language/locallang_tca.xlf:pages.nav_hide")?,
        );
    }
    if get(row, "hidden").is_some_and(Value::to_bool) {
        parts.push(
            ctx.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.hidden")?,
        );
    }
    for field in ["starttime", "endtime"] {
        let value = get_int(row, field);
        if value != 0 {
            parts.push(format!(
                "{} {}",
                label(field)?,
                crate::date::date_time_age(ctx, value, -1, "date")?
            ));
        }
    }
    let groups = get_string(row, "fe_group");
    if !groups.is_empty() && groups != "0" {
        let mut labels = Vec::new();
        for group in crate::php::int_explode(&groups, false) {
            if group < 0 {
                let item = crate::processed_value::label_for_field_value(
                    ctx,
                    "pages",
                    "fe_group",
                    &group.to_string(),
                    row,
                    &Array::new(),
                )?;
                labels.push(ctx.sl(&item)?);
            } else if let Some(record) = get_record_wsol(ctx, "fe_groups", group, "title")? {
                labels.push(get_string(&record, "title"));
            }
        }
        parts.push(format!("{} {}", label("fe_group")?, labels.join(", ")));
    }
    Ok(parts.join(" - "))
}

/// `BackendUtility::isRecordLocked()`: the lock message of a record another user edits.
pub fn is_record_locked(ctx: &Context<'_>, table: &str, uid: i64) -> Result<Option<String>, Error> {
    let user_id = ctx
        .with_user(|user| user.user_id().unwrap_or(0))
        .unwrap_or(0);
    let rows = ctx
        .auth
        .database
        .connection
        .fetch_all(
            "SELECT * FROM sys_lockedrecords WHERE (sys_lockedrecords.userid <> :user) AND (sys_lockedrecords.tstamp > :time)",
            &[
                (":user".into(), typo3_database::Value::Int(user_id)),
                (":time".into(), typo3_database::Value::Int(ctx.auth.exec_time - 2 * 3600)),
            ],
        )
        .map_err(database_error)?;
    let core = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.";
    let mut locked: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
    for row in rows {
        let column = |name: &str| {
            row.get(name)
                .cloned()
                .unwrap_or(typo3_database::Value::Null)
        };
        let (user_type, user_name) = if column("userid").as_int() != 0 {
            let user_name = match get_record(
                ctx,
                "be_users",
                &Value::Int(column("userid").as_int()),
                "*",
                "",
                true,
            )? {
                Some(user) if get(&user, "realName").is_some_and(Value::to_bool) => format!(
                    "{} [{}]",
                    get_string(&user, "realName"),
                    get_string(&user, "username")
                ),
                Some(user) => get_string(&user, "username"),
                None => String::new(),
            };
            ("beUser", user_name)
        } else if column("feuserid").as_int() != 0 {
            let Some(user) = get_record(
                ctx,
                "fe_users",
                &Value::Int(column("feuserid").as_int()),
                "*",
                "",
                true,
            )?
            else {
                return Err(Error::unsupported(
                    "a record lock of a deleted frontend user",
                ));
            };
            (
                "feUser",
                get_record_title(ctx, "fe_users", &user, false, false)?,
            )
        } else {
            ("user", column("username").as_string())
        };
        let user_type = ctx.sl(&format!("{core}{user_type}"))?;
        let user_name = if user_name.is_empty() || user_name == "0" {
            ctx.sl(&format!("{core}unknownUser"))?
        } else {
            user_name
        };
        let age = crate::date::calc_age(
            ctx,
            ctx.auth.exec_time - column("tstamp").as_int(),
            &ctx.sl(&format!("{core}minutesHoursDaysYears"))?,
        );
        let record_table = column("record_table").as_string();
        locked.insert(
            format!("{record_table}:{}", column("record_uid").as_string()),
            sprintf(
                &ctx.sl(&format!("{core}lockedRecordUser"))?,
                &[&user_type, &user_name, &age],
            ),
        );
        let record_pid = column("record_pid").as_int();
        if record_pid != 0 && !locked.contains_key(&format!("{record_table}:{record_pid}")) {
            locked.insert(
                format!("pages:{record_pid}"),
                sprintf(
                    &ctx.sl(&format!("{core}lockedRecordUser_content"))?,
                    &[&user_type, &user_name, &age],
                ),
            );
        }
    }
    Ok(locked.swap_remove(&format!("{table}:{uid}")))
}

/// `BackendUtility::referenceCount($table, $ref)`: the number of references to a record.
pub fn reference_count(ctx: &Context<'_>, table: &str, uid: i64) -> Result<i64, Error> {
    let mut sql = "SELECT COUNT(*) AS count FROM sys_refindex WHERE (ref_table = :table) AND (ref_uid = :uid)".to_string();
    if table == "sys_file" {
        sql.push_str(" AND (tablename <> 'sys_file_metadata')");
    }
    Ok(ctx
        .auth
        .database
        .connection
        .fetch_all(
            &sql,
            &[
                (":table".into(), typo3_database::Value::Text(table.into())),
                (":uid".into(), typo3_database::Value::Int(uid)),
            ],
        )
        .map_err(database_error)?
        .first()
        .and_then(|row| row.get("count"))
        .map(typo3_database::Value::as_int)
        .unwrap_or(0))
}

/// `BackendUtility::lockRecords()` without arguments: removes the locks of the user.
pub fn unlock_records(ctx: &Context<'_>) -> Result<(), Error> {
    let Some(user_id) = ctx.with_user(|user| user.user_id()).flatten() else {
        return Ok(());
    };
    ctx.auth.database.execute(
        "DELETE FROM sys_lockedrecords WHERE userid = :userid",
        &[("userid", typo3_database::Value::Int(user_id))],
    )
}

/// `LocalizationRepository::getRecordTranslations($table, $record)` in the live workspace: the
/// translations of a record on its page by language.
pub fn record_translations(
    ctx: &Context<'_>,
    table: &str,
    record: &Array,
) -> Result<indexmap::IndexMap<i64, Array>, Error> {
    let mut translations = indexmap::IndexMap::new();
    let Some(schema) = ctx.schema(table) else {
        return Ok(translations);
    };
    let (Some(language_field), Some(pointer_field)) = (
        schema.language_field(),
        schema.translation_origin_pointer_field(),
    ) else {
        return Ok(translations);
    };
    let uid = get_int(record, "uid");
    if uid == 0 {
        return Ok(translations);
    }
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    restrictions.add(Restriction::Workspace {
        workspace_id: 0,
        include_all_versioned_records: false,
    });
    let mut query = ctx.auth.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(uid);
    let expression = query.expr();
    let constraint = match schema.translation_source_field() {
        Some(source) => {
            let zero = query.create_named_parameter(0);
            expression.or(vec![
                expression.eq(&source, &parameter),
                expression.and(vec![
                    expression.eq(&source, &zero),
                    expression.eq(&pointer_field, &parameter),
                ]),
            ])
        }
        None => expression.eq(&pointer_field, &parameter),
    };
    let language = query.create_named_parameter(0);
    let language = query.expr().gt(&language_field, &language);
    query
        .select_literal(vec!["*".into()])
        .from(table, None)
        .and_where(constraint)
        .and_where(language);
    if let Some(pid) = get(record, "pid") {
        let parameter = query.create_named_parameter(to_int(pid));
        let condition = query.expr().eq("pid", &parameter);
        query.and_where(condition);
    }
    for row in query.fetch_all().map_err(database_error)? {
        let row = typo3_authentication::row_to_array(&row);
        if get_int(&row, "t3ver_state") == 2 {
            continue;
        }
        translations.insert(get_int(&row, &language_field), row);
    }
    Ok(translations)
}
