//! `CategoryMenuUtility` with the frontend `CategoryCollection`.

use indexmap::IndexMap;
use typo3_database::{Order, QueryBuilder};
use typo3_page::{Field, Record};
use typo3_typoscript::TypoScriptArray;

use super::Menu;
use crate::renderer::ContentObjectRenderer;
use crate::services::{Services, database_error, page_error};
use crate::{Error, Value};

/// `CategoryCollection::load($uid, true, $table, $field)` of the frontend: the records of a
/// category, overlaid; `None` when the category is not visible.
pub(crate) fn category_records(
    services: &Services,
    category: i64,
    table: &str,
    field: &str,
) -> Result<Option<Vec<Record>>, Error> {
    let pages = services.page_repository();
    let mut query = QueryBuilder::new(
        &services.connection,
        &services.tca,
        pages.frontend_restrictions(),
    );
    let parameter = query.create_named_parameter(category);
    let condition = query.expr().eq("uid", parameter);
    query
        .select(&["*"])
        .from("sys_category", None)
        .and_where(condition)
        .set_max_results(1);
    if query.fetch_one().map_err(database_error)?.is_none() {
        return Ok(None);
    }
    let mut query = QueryBuilder::new(
        &services.connection,
        &services.tca,
        pages.frontend_restrictions(),
    );
    let expression = query.expr();
    let quote = |identifier: &str| services.connection.quote_identifier(identifier);
    let category_parameter = query.create_named_parameter(category);
    let table_parameter = query.create_named_parameter(table);
    let field = match field {
        "" | "0" => "categories",
        field => field,
    };
    let field_parameter = query.create_named_parameter(field);
    let selected = format!("{table}.*");
    query
        .select(&[selected.as_str()])
        .from("sys_category", None)
        .inner_join(
            "sys_category_record_mm",
            "sys_category_record_mm",
            expression.eq(
                "sys_category_record_mm.uid_local",
                quote("sys_category.uid"),
            ),
        )
        .inner_join(
            table,
            table,
            expression.eq(
                "sys_category_record_mm.uid_foreign",
                quote(&format!("{table}.uid")),
            ),
        )
        .and_where(expression.eq("sys_category.uid", category_parameter))
        .and_where(expression.eq("sys_category_record_mm.tablenames", table_parameter))
        .and_where(expression.eq("sys_category_record_mm.fieldname", field_parameter));
    let language = services.context.language.content_id();
    if services.tca.is_language_aware(table) {
        let language_field = format!(
            "{table}.{}",
            services.tca.language_field(table).unwrap_or_default()
        );
        let mut constraint = format!("{} IN (0, -1)", quote(&language_field));
        if language > 0 {
            let pointer = format!(
                "{table}.{}",
                services
                    .tca
                    .trans_orig_pointer_field(table)
                    .unwrap_or_default()
            );
            constraint = format!(
                "({constraint}) OR (({} = {language}) AND ({} = 0))",
                quote(&language_field),
                quote(&pointer)
            );
        }
        query.and_where(constraint);
    }
    query
        .order_by("sys_category_record_mm.sorting", Order::Asc)
        .order_by("sys_category_record_mm.uid_foreign", Order::Asc);
    let mut records = Vec::new();
    for row in query.fetch_all().map_err(database_error)? {
        let mut row = Some(typo3_page::from_row(row));
        pages
            .version_ol(table, &mut row, false, false)
            .map_err(page_error)?;
        let Some(row) = row else {
            continue;
        };
        if let Some(row) = pages
            .get_language_overlay(table, row, None)
            .map_err(page_error)?
        {
            records.push(row);
        }
    }
    Ok(Some(records))
}

/// `CategoryMenuUtility::collectPages()`.
pub(crate) fn collect_pages(
    renderer: &mut ContentObjectRenderer<'_>,
    services: &Services,
    selected: &str,
    configuration: &TypoScriptArray,
    _menu: &Menu,
) -> Result<Vec<Record>, Error> {
    let relation = renderer
        .std_wrap_value("relation", configuration, Value::from(""))?
        .to_php_string();
    let repository = services.page_repository();
    let mut pages: IndexMap<i64, Record> = IndexMap::new();
    let mut categories: IndexMap<i64, Vec<i64>> = IndexMap::new();
    for category in selected
        .split(',')
        .filter(|item| !typo3_core::php::trim(item).is_empty())
        .map(crate::php::string_to_int)
    {
        let collection = category_records(services, category, "pages", &relation)?;
        let category_uid = if collection.is_some() { category } else { 0 };
        for page in collection.unwrap_or_default() {
            let mut page = Some(page);
            repository
                .version_ol("pages", &mut page, true, false)
                .map_err(page_error)?;
            let Some(page) = page else {
                continue;
            };
            let uid = page.get("uid").map_or(0, Field::as_int);
            let overlaid = repository
                .get_language_overlay("pages", page, None)
                .map_err(page_error)?
                .unwrap_or_default();
            pages.insert(uid, overlaid);
            categories.entry(uid).or_default().push(category_uid);
        }
    }
    for (uid, page) in pages.iter_mut() {
        let list: Vec<String> = categories[uid].iter().map(i64::to_string).collect();
        page.insert("_categories".into(), Field::Text(list.join(",")));
    }
    let sorting = renderer
        .std_wrap_value("sorting", configuration, Value::from(""))?
        .to_php_string();
    let order = renderer
        .std_wrap_value("order", configuration, Value::from(""))?
        .to_php_string();
    let mut pages: Vec<Record> = pages.into_values().collect();
    if Value::from(sorting.as_str()).truthy()
        && pages
            .first()
            .is_some_and(|first| first.contains_key(&sorting))
    {
        let mut order = order;
        if Value::from(order.as_str()).truthy() {
            order = order.to_ascii_lowercase();
            if order != "desc" {
                order = "asc".into();
            }
        }
        let multiplier = if order == "asc" { 1 } else { -1 };
        let key = |page: &Record| page.get(&sorting).map(Field::as_string).unwrap_or_default();
        pages.sort_by(|a, b| {
            let ordering = typo3_routing::php::strnatcasecmp(key(a).as_bytes(), key(b).as_bytes());
            if multiplier < 0 {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }
    Ok(pages)
}
