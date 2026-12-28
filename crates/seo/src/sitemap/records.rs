//! `RecordsXmlSitemapDataProvider`.

use typo3_database::{Order, QueryBuilder, Restriction, Restrictions};
use typo3_frontend::extension::{
    key_string, php_int, php_string, quote_database_identifiers, record_to_php,
    strip_logical_operator_prefix,
};
use typo3_frontend::{ContentObjectRenderer, Error};
use typo3_php::array::ArrayPath;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Value};

use super::{Sitemap, SitemapProvider, exception};
use crate::{as_array, link};

const ALL_LANGUAGES: i64 = -1;

pub(crate) struct Records;

impl SitemapProvider for Records {
    /// `generateItems()`. Records for other user groups are left out, which the original does not do.
    fn items(
        &self,
        sitemap: &Sitemap<'_>,
        renderer: &mut ContentObjectRenderer<'_>,
    ) -> Result<Vec<Array>, Error> {
        let services = renderer.services()?;
        let config = sitemap.config;
        let text = |name: &str| config.at(&[name]).map(php_string);
        let filled = |name: &str| text(name).filter(|value| !value.is_empty() && value != "0");
        let (connection, tca) = (&services.connection, &services.tca);
        let table = text("table").unwrap_or_default();
        let Some(columns) = tca.columns(&table) else {
            let message = format!("No configuration found for sitemap {}", sitemap.name);
            return Err(exception(1535576053, message));
        };
        let column = |name: &str| filled(name).filter(|field| columns.contains_key(field));
        let (frequency, priority) = (column("changeFreqField"), column("priorityField"));
        let last_modified = text("lastModifiedField").unwrap_or_else(|| "tstamp".into());

        let context = &services.context;
        let mut restrictions = Restrictions::default_container(services.globals.sim_access_time);
        restrictions.add(Restriction::Workspace {
            workspace_id: context.workspace.id,
            include_all_versioned_records: false,
        });
        restrictions.add(Restriction::FrontendGroup {
            group_ids: context.frontend_user.group_ids.clone(),
        });
        let mut query = QueryBuilder::new(connection, tca, restrictions);
        query.select(&["*"]).from(&table, None);
        if let Some(field) = tca
            .language_field(&table)
            .filter(|_| tca.is_language_aware(&table))
        {
            let languages = [ALL_LANGUAGES, context.language.id];
            let languages = query.create_named_parameter_array(languages);
            query.and_where(query.expr().in_list(&field, &languages));
        }
        if let Some(pages) = filled("pid") {
            let pages: Vec<i64> = pages.split(',').map(|id| php_int(&id.into())).collect();
            let depth = config.at(&["recursive"]).map_or(0, php_int);
            let pages = services
                .page_repository()
                .get_page_ids_recursive(&pages, depth)?;
            let pages = query.create_named_parameter_array(pages.into_values());
            query.and_where(query.expr().in_list("pid", &pages));
        }
        if let Some(additional) = filled("additionalWhere") {
            let additional = strip_logical_operator_prefix(&additional);
            query.and_where(quote_database_identifiers(connection, &additional));
        }
        let sorting = text("sortField").unwrap_or_else(|| "sorting".into());
        query.order_by(&sorting, Order::Asc);

        let rows = query.fetch_all()?.into_iter().map(typo3_page::from_row);
        let items = rows.map(|row| {
            let data = record_to_php(&row);
            let value = |field: &str| data.at(&[field]).cloned().unwrap_or(Value::Null);
            let mut item = Array::new();
            item.insert("lastMod", php_int(&value(&last_modified)));
            if let Some(field) = &frequency {
                item.insert("changefreq", value(field));
            }
            let priority = priority.as_ref().map(|field| value(field));
            item.insert("priority", priority.unwrap_or(Value::Float(0.5)));
            item.insert("data", data);
            item
        });
        Ok(items.collect())
    }

    fn define_url(
        &self,
        sitemap: &Sitemap<'_>,
        mut item: Array,
        renderer: &mut ContentObjectRenderer<'_>,
    ) -> Result<Array, Error> {
        let url = sitemap.config.array_at(&["url"]);
        let option = |name: &str| url.and_then(|url| url.at(&[name]));
        let page = match option("pageId") {
            Some(page) => php_string(page),
            None => renderer.request().page.id.to_string(),
        };
        let mut parameters = Array::new();
        let map = option("fieldToParameterMap").and_then(as_array);
        for (field, parameter) in map.into_iter().flat_map(Array::iter) {
            let value = item.at(&["data", &key_string(field)]);
            let value = value.map(php_string).unwrap_or_default();
            let pair = format!("{}={}", php_string(parameter), urlencode(&value));
            let nested = typo3_php::url::parse_str(pair.as_bytes());
            parameters = array_replace_recursive(&parameters, &nested);
        }
        if let Some(additional) = option("additionalGetParameters").and_then(as_array) {
            parameters = array_replace_recursive(&parameters, additional);
        }
        let configuration = link([("parameter", page), ("forceAbsoluteUrl", "1".into())]);
        let url = renderer.create_url_with(&configuration, Some(&parameters), None)?;
        item.insert("loc", url);
        Ok(item)
    }
}

fn urlencode(value: &str) -> String {
    String::from_utf8_lossy(&typo3_php::url::urlencode(value.as_bytes())).into_owned()
}
