//! `TemplateRecordsOverviewController`: the pages with TypoScript records or a site.

use indexmap::IndexMap;
use typo3_authentication::user::be_root_line;
use typo3_backend_utility::php::get_int;
use typo3_database::{Order, Restriction, Restrictions};
use typo3_frontend::Response;
use typo3_php::{Array, Value};

use super::{Module, RECORDS_OVERVIEW};
use crate::Error;

/// A page of the tree with its templates.
struct Page {
    row: Array,
    templates: Array,
    pages: IndexMap<i64, Page>,
}

pub(super) fn handle_request(module: &Module<'_, '_, '_>) -> Result<Response, Error> {
    let page = module.page_record(module.page_uid)?;
    if module.page_uid > 0 && page.is_none() {
        return module.redirect_without_page(RECORDS_OVERVIEW);
    }
    let page = page.unwrap_or_default();
    let scope = module.shell.scope;
    let mut pages = IndexMap::new();
    for site in scope.instance.sites().sites.values() {
        if !site.is_typoscript_root() {
            continue;
        }
        let mut template: Array = [
            ("type", Value::from("site")),
            ("pid", Value::Int(site.root_page_id)),
        ]
        .into_iter()
        .collect();
        super::add_site(&mut template, site);
        add_template(module, &mut pages, site.root_page_id, template)?;
    }
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(0);
    let condition = query.expr().gt("pid", &parameter);
    query
        .select(&[
            "uid",
            "pid",
            "title",
            "root",
            "hidden",
            "starttime",
            "endtime",
        ])
        .from("sys_template", None)
        .and_where(condition)
        .order_by("sys_template.pid", Order::Asc)
        .order_by("sys_template.sorting", Order::Asc);
    let rows = query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?;
    for row in &rows {
        let mut template = typo3_authentication::row_to_array(row);
        template.insert("type", "sys_template");
        let pid = get_int(&template, "pid");
        add_template(module, &mut pages, pid, template)?;
    }

    let mut view = module.view(&page, "", module.page_uid != 0)?;
    module.add_preview_button(&mut view, &page)?;
    let label = module.shell.sl("LLL:EXT:tstemplate/Resources/Private/Language/locallang_overview.xlf:typoscriptRecords.title")?;
    module.set_shortcut(&mut view, &page, module.page_uid, &label)?;
    let variables: Array = [("pageTree", page_tree(pages))].into_iter().collect();
    view.render_response(Some("TemplateRecordsOverview"), None, variables)
}

/// `setInPageArray()` with the root line of the page.
fn add_template(
    module: &Module<'_, '_, '_>,
    mut pages: &mut IndexMap<i64, Page>,
    page: i64,
    template: Array,
) -> Result<(), Error> {
    let auth = module.shell.scope.auth();
    let mut root_line = be_root_line(&auth, page, "", &["sorting", "shortcut"])?;
    root_line.reverse();
    if root_line
        .first()
        .is_some_and(|root| get_int(root, "uid") == 0)
    {
        root_line.remove(0);
    }
    let Some(last) = root_line.len().checked_sub(1) else {
        return Ok(());
    };
    for (level, row) in root_line.into_iter().enumerate() {
        let uid = get_int(&row, "uid");
        pages.entry(uid).or_insert_with(|| Page {
            row,
            templates: Array::new(),
            pages: IndexMap::new(),
        });
        pages.sort_by(|_, a, _, b| get_int(&a.row, "sorting").cmp(&get_int(&b.row, "sorting")));
        let page = &mut pages[&uid];
        if level == last {
            page.templates.push(template);
            break;
        }
        pages = &mut page.pages;
    }
    Ok(())
}

fn page_tree(pages: IndexMap<i64, Page>) -> Value {
    let pages = pages.into_iter().map(|(uid, page)| {
        let mut row = page.row;
        if !page.templates.is_empty() {
            row.insert("_templates", page.templates);
        }
        if !page.pages.is_empty() {
            row.insert("_nodes", page_tree(page.pages));
        }
        (uid, row)
    });
    Value::Array(pages.collect())
}
