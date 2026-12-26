//! `Generic\Storage\Typo3DbBackend`: runs queries and writes rows.

use std::rc::Rc;

use typo3_core::Tca;
use typo3_database::{Connection, Restriction, Restrictions, Row, Value as DbValue};
use typo3_datahandler::php::{array_to_row, from_db, int, string, to_db};
use typo3_page::{Field, LanguageAspect, OverlayType, PageRepository, Record, from_row};
use typo3_php::{Array, Value};

use super::query_parser::{ParsedQuery, named_statement, parse};
use super::{DataMapper, Query, Source, feature};
use crate::domain_object::DomainObject;
use crate::{Error, Extbase, Result};

/// `SqlErrorException` of a failed statement.
fn sql_error(code: i64) -> impl Fn(typo3_database::Error) -> Error {
    move |error| {
        Error::new(
            "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\Storage\\Exception\\SqlErrorException",
            code,
            error.message,
        )
    }
}

fn page_error(error: typo3_page::Error) -> Error {
    Error::new("RuntimeException", error.code as i64, error.message)
}

/// Workspaces are not ported: neither the overlays of queried rows nor writing versions.
pub(super) fn require_live_workspace(extbase: &Extbase) -> Result<()> {
    match extbase.services().context().workspace.id {
        0 => Ok(()),
        id => Err(Error::unsupported(format!(
            "Extbase persistence in the workspace {id}"
        ))),
    }
}

// Reading

/// `convertQueryToDoctrineQueryBuilder()` for [`Query::sql`].
pub(super) fn sql(extbase: &Rc<Extbase>, query: &Query) -> Result<(String, Array)> {
    require_live_workspace(extbase)?;
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let builder = parse(extbase, &connection, &tca, query)?.builder;
    let sql = builder.get_sql().map_err(sql_error(1472074485))?;
    let parameters = builder
        .parameters()
        .iter()
        .map(|(name, value)| (name.trim_start_matches(':'), from_db(value)))
        .collect();
    Ok((sql, parameters))
}

/// `getObjectDataByQuery()`.
pub(super) fn object_data(extbase: &Rc<Extbase>, query: &Query) -> Result<Vec<Array>> {
    require_live_workspace(extbase)?;
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let rows = if let Some(statement) = query.sql_statement() {
        let (sql, parameters) = named_statement(statement);
        connection
            .fetch_all(&sql, &parameters)
            .map_err(sql_error(1472064775))?
    } else {
        let ParsedQuery {
            mut builder,
            distinct,
        } = parse(extbase, &connection, &tca, query)?;
        if distinct {
            let mut select = builder.select_parts().to_vec();
            select[0].insert_str(0, "DISTINCT ");
            builder.select_literal(select);
        }
        if let Some(offset) = query.offset {
            builder.set_first_result(offset);
        }
        if let Some(limit) = query.limit.filter(|limit| *limit > 0) {
            builder.set_max_results(limit);
        }
        builder.fetch_all().map_err(sql_error(1472074485))?
    };
    let rows = overlay(extbase, &connection, &tca, query, rows)?;
    if feature(extbase, "frontend.cache.autoTagging") {
        let table = query.source().object_table();
        for row in &rows {
            let uid = row.get(&"uid".into()).map_or("0".into(), string);
            extbase
                .services()
                .add_cache_tag(&format!("{table}_{uid}"), Some((table, row)))?;
        }
    }
    Ok(rows)
}

/// `getObjectCountByQuery()`.
pub(super) fn object_count(extbase: &Rc<Extbase>, query: &Query) -> Result<usize> {
    if query.sql_statement().is_some() {
        return Ok(object_data(extbase, query)?.len());
    }
    require_live_workspace(extbase)?;
    let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
    let ParsedQuery {
        mut builder,
        distinct,
    } = parse(extbase, &connection, &tca, query)?;
    builder.reset_order_by();
    if distinct {
        let table = match query.source() {
            Source::Selector { table, .. } | Source::Join { table, .. } => table,
        };
        let uid = builder.quote_identifier(&format!("{table}.uid"));
        builder.select_literal(vec![format!("COUNT(DISTINCT {uid})")]);
    } else {
        builder.count("*");
    }
    builder.restrictions.add(Restriction::Workspace {
        workspace_id: 0,
        include_all_versioned_records: false,
    });
    let count = builder
        .fetch_one_value()
        .map_err(sql_error(1472074379))?
        .map_or(0, |value| value.as_int());
    let count = u64::try_from(count).unwrap_or(0);
    let count = count.saturating_sub(query.offset.unwrap_or(0));
    let limit = query.limit.filter(|limit| *limit > 0);
    Ok(limit.map_or(count, |limit| count.min(limit)) as usize)
}

/// `overlayLanguageAndWorkspace()` in the live workspace.
fn overlay(
    extbase: &Extbase,
    connection: &Connection,
    tca: &Tca,
    query: &Query,
    rows: Vec<Row>,
) -> Result<Vec<Array>> {
    let services = extbase.services();
    let mut context = services.context();
    let settings = &query.settings;
    context.language = settings.language_aspect.clone();
    if settings.ignore_enable_fields {
        // The overlays apply the frontend restrictions of the visibility aspect.
        let ignored = &settings.enable_fields_to_be_ignored;
        let ignores = |name: &str| ignored.is_empty() || ignored.iter().any(|field| field == name);
        if ignores("disabled") {
            context.visibility.include_hidden_pages = true;
            context.visibility.include_hidden_content = true;
        }
        if ignores("starttime") || ignores("endtime") {
            context.visibility.include_scheduled_records = true;
        }
    }
    let pages = PageRepository::new(connection, tca, context, services.globals());
    let table = query.source().object_table();
    if !rows.is_empty() && !tca.has(table) {
        return Err(Error::new(
            "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
            1661540376,
            format!("No TCA schema exists for the name \"{table}\"."),
        ));
    }
    let mut overlaid = Vec::new();
    for row in rows {
        if let Some(row) = overlay_row(&pages, tca, table, from_row(row), query)? {
            overlaid.push(record_to_array(&row));
        }
    }
    Ok(overlaid)
}

fn integer(row: &Record, field: &str) -> i64 {
    row.get(field).map_or(0, Field::as_int)
}

/// `overlayLanguageAndWorkspaceForSingleRecord()`.
fn overlay_row(
    pages: &PageRepository,
    tca: &Tca,
    table: &str,
    mut row: Record,
    query: &Query,
) -> Result<Option<Record>> {
    let aspect = &query.settings.language_aspect;
    let overlays = aspect.overlay_type != OverlayType::Off;
    let fields = tca
        .language_field(table)
        .zip(tca.trans_orig_pointer_field(table));
    let Some((language_field, origin_field)) = fields else {
        return Ok(Some(row));
    };
    let row_language = integer(&row, &language_field);
    let origin = integer(&row, &origin_field);
    let is_translation = row_language > 0 && origin > 0;
    if !overlays {
        // The uid of a translation is the one of the default language.
        if is_translation {
            let uid = Field::Int(integer(&row, "uid"));
            row.insert("_LOCALIZED_UID".into(), uid);
            let origin = row.get(&origin_field).cloned().unwrap_or(Field::Null);
            row.insert("uid".into(), origin);
        }
        return Ok(Some(row));
    }
    let mut language = aspect.content_id();
    if is_translation {
        // Overlay the default record again with the language of the translation.
        let default = pages
            .get_raw_record(table, origin, &["*"])
            .map_err(page_error)?;
        let Some(default) = default else {
            return Ok(None);
        };
        row = default;
        language = row_language;
    }
    if table == "pages" {
        return pages
            .get_language_overlay(table, row, None)
            .map_err(page_error);
    }
    if !query.settings.respect_sys_language && row_language > 0 && !query.has_parent {
        language = row_language;
    }
    if row_language > 0 && integer(&row, &origin_field) > 0 {
        let origin = row.get(&origin_field).cloned().unwrap_or(Field::Null);
        row.insert("uid".into(), origin);
        row.insert(language_field, Field::Int(0));
    }
    let aspect = LanguageAspect {
        content_id: Some(language),
        ..aspect.clone()
    };
    pages
        .get_language_overlay(table, row, Some(&aspect))
        .map_err(page_error)
}

fn record_to_array(record: &Record) -> Array {
    record
        .iter()
        .map(|(name, field)| {
            let value = match field {
                Field::Null => Value::Null,
                Field::Bool(value) => (*value).into(),
                Field::Int(value) => (*value).into(),
                Field::Float(value) => (*value).into(),
                Field::Text(value) => value.as_str().into(),
                Field::Array(record) => record_to_array(record).into(),
                Field::Page(record) => record_to_array(record).into(),
            };
            (name.as_str(), value)
        })
        .collect()
}

/// `getUidOfAlreadyPersistedValueObject()`.
pub(super) fn uid_of_value_object(
    extbase: &Rc<Extbase>,
    object: &DomainObject,
) -> Result<Option<i64>> {
    let services = extbase.services();
    let (connection, tca) = (services.connection(), services.tca());
    let class = object.schema().class_name();
    let data_map = extbase.persistence_manager().data_map(extbase, class)?;
    let restrictions = if services.request().is_frontend() {
        PageRepository::new(&connection, &tca, services.context(), services.globals())
            .frontend_restrictions()
    } else {
        Restrictions::default_container(services.globals().sim_access_time)
    };
    let mut query = typo3_database::QueryBuilder::new(&connection, &tca, restrictions);
    query.select(&["uid"]).from(&data_map.table_name, None);
    let mapper = DataMapper::new(extbase, None);
    for property in object.schema().domain_object_properties() {
        let name = property.name();
        let Some(column) = data_map.column_map(name) else {
            continue;
        };
        if ["uid", "pid", "isClone"].contains(&name) {
            continue;
        }
        let value = object.get_property(name);
        let condition = if value.is_null() {
            query.expr().is_null(&column.column_name)
        } else {
            let value = string(&mapper.plain_value(&value, Some(column))?);
            let parameter = query.create_named_parameter(value);
            query.expr().eq(&column.column_name, parameter)
        };
        query.and_where(condition);
    }
    let uid = query.fetch_one_value().map_err(sql_error(1470231748))?;
    Ok(uid.map(|uid| uid.as_int()).filter(|uid| *uid > 0))
}

// Writing

/// `addRow()`: the uid of the row, 0 in relation tables.
pub(super) fn add_row(
    extbase: &Extbase,
    table: &str,
    mut row: Array,
    is_relation: bool,
) -> Result<i64> {
    row.remove(&"uid".into());
    let connection = extbase.services().connection();
    connection
        .insert_typed(table, &array_to_row(&row))
        .map_err(sql_error(1470230766))?;
    if is_relation {
        return Ok(0);
    }
    let uid = connection.last_insert_id()?;
    extbase.persistence_manager().record_changed(table, uid);
    Ok(uid)
}

fn uid_row(uid: i64) -> Row {
    [("uid".to_owned(), DbValue::Int(uid))]
        .into_iter()
        .collect()
}

/// `updateRow()`.
pub(super) fn update_row(extbase: &Extbase, table: &str, uid: i64, row: &Array) -> Result<()> {
    extbase
        .services()
        .connection()
        .update(table, &array_to_row(row), &uid_row(uid))
        .map_err(sql_error(1470230767))?;
    extbase.persistence_manager().record_changed(table, uid);
    Ok(())
}

/// `updateRelationTableRow()`.
pub(super) fn update_relation_row(extbase: &Extbase, table: &str, mut row: Array) -> Result<()> {
    let mut identifiers = Row::new();
    for name in ["uid_local", "uid_foreign"] {
        let uid = row.remove(&name.into()).map_or(0, |uid| int(&uid));
        identifiers.insert(name.into(), uid.into());
    }
    for name in ["tablenames", "fieldname"] {
        if row.get(&name.into()).is_some_and(Value::to_bool)
            && let Some(value) = row.remove(&name.into())
        {
            identifiers.insert(name.into(), to_db(&value));
        }
    }
    extbase
        .services()
        .connection()
        .update(table, &array_to_row(&row), &identifiers)
        .map_err(sql_error(1470230768))?;
    Ok(())
}

/// `removeRow()`.
pub(super) fn remove_row(extbase: &Extbase, table: &str, identifiers: &Array) -> Result<()> {
    extbase
        .services()
        .connection()
        .delete(table, &array_to_row(identifiers))
        .map_err(sql_error(1470230769))?;
    if let Some(uid) = identifiers.get(&"uid".into()) {
        extbase
            .persistence_manager()
            .record_changed(table, int(uid));
    }
    Ok(())
}
