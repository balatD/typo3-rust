//! `PagesXmlSitemapDataProvider`.

use indexmap::IndexMap;
use typo3_database::{Order, QueryBuilder, Restriction, Restrictions};
use typo3_frontend::extension::{
    php_float, php_int, php_string, quote_database_identifiers, record_from_php, record_to_php,
    strip_logical_operator_prefix,
};
use typo3_frontend::{ContentObjectRenderer, Error, Services};
use typo3_page::{Field, PageInput, Record};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use super::{Sitemap, SitemapProvider};
use crate::link;

pub(crate) struct Pages;

impl SitemapProvider for Pages {
    fn items(
        &self,
        sitemap: &Sitemap<'_>,
        renderer: &mut ContentObjectRenderer<'_>,
    ) -> Result<Vec<Array>, Error> {
        let services = renderer.services()?;
        let repository = services.page_repository();
        let pages = pages(&services, sitemap.config)?;
        let pages = (0..)
            .zip(pages.into_iter().map(PageInput::Record))
            .collect();
        let pages: IndexMap<i64, Record> = repository.get_pages_overlay(pages, None)?;
        let language = &services.context.language;
        let shown = pages
            .into_values()
            .filter(|page| repository.is_page_suitable_for_language(page, language));
        Ok(shown.map(|page| item(&page)).collect())
    }

    fn define_url(
        &self,
        _: &Sitemap<'_>,
        mut item: Array,
        renderer: &mut ContentObjectRenderer<'_>,
    ) -> Result<Array, Error> {
        let mut page = record_from_php(&item);
        if let Some(Field::Array(source)) = page.get("_TRANSLATION_SOURCE").cloned() {
            page.insert("_TRANSLATION_SOURCE".into(), Field::Page(source.into()));
        }
        let uid = page.get("uid").map_or(0, Field::as_int);
        let configuration = link([
            ("parameter", uid.to_string()),
            ("forceAbsoluteUrl", "1".into()),
        ]);
        let url = renderer.create_url_with(&configuration, None, Some(&page))?;
        item.insert("loc", url);
        Ok(item)
    }
}

fn item(page: &Record) -> Array {
    let field = |name: &str| page.get(name).cloned().unwrap_or(Field::Null);
    let changed = field("SYS_LASTCHANGED").as_int();
    let last_modified = match changed {
        0 => field("tstamp").as_int(),
        changed => changed,
    };
    let mut item = record_to_php(page);
    for (name, value) in [
        ("lastMod", Value::Int(last_modified)),
        ("changefreq", field("sitemap_changefreq").as_string().into()),
        (
            "priority",
            php_float(&field("sitemap_priority").as_string().into()).into(),
        ),
    ] {
        if item.get(&name.into()).is_none() {
            item.insert(name, value);
        }
    }
    item
}

/// `getPages()`: the visible pages below the root page in the default language.
fn pages(services: &Services, config: &Array) -> Result<Vec<Record>, Error> {
    let filled = |name: &str| config.at(&[name]).filter(|value| value.to_bool());
    let integers = |list: &str| -> Vec<i64> {
        let list = typo3_core::php::trim_explode(",", list, true).into_iter();
        list.map(|id| php_int(&id.into())).collect()
    };
    let root = match filled("rootPage") {
        Some(root) => php_int(root),
        None => services.site.as_ref().map_or(0, |site| site.root_page_id),
    };
    let excluded = config.at(&["excludePagesRecursive"]);
    let excluded = integers(&excluded.map(php_string).unwrap_or_default());
    let below = services
        .page_repository()
        .get_descendant_page_ids_recursive(root, 99, 0, &excluded, false)?;
    let ids = std::iter::once(root).chain(below);

    let connection = &services.connection;
    let mut restrictions = Restrictions::default_container(services.globals.sim_access_time);
    // The original does not check the group of the root page
    restrictions.add(Restriction::FrontendGroup {
        group_ids: services.context.frontend_user.group_ids.clone(),
    });
    let mut query = QueryBuilder::new(connection, &services.tca, restrictions);
    let ids = query.create_named_parameter_array(ids);
    let is_listed = query.expr().in_list("uid", &ids);
    query
        .select(&["*"])
        .from("pages", None)
        .and_where(is_listed);
    if let Some(additional) = filled("additionalWhere") {
        let additional = strip_logical_operator_prefix(&php_string(additional));
        query.and_where(quote_database_identifiers(connection, &additional));
    }
    if let Some(doktypes) = filled("excludedDoktypes") {
        let doktypes = php_string(doktypes);
        let doktypes = doktypes.split(',').map(|id| php_int(&id.into()));
        let doktypes = query.create_named_parameter_array(doktypes);
        query.and_where(query.expr().not_in_list("doktype", &doktypes));
    }
    query.order_by("uid", Order::Asc);
    let rows = query.fetch_all()?;
    Ok(rows.into_iter().map(typo3_page::from_row).collect())
}
