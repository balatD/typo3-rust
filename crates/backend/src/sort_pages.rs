//! `SortSubPagesController` (`pages_sort`): sorts the subpages of a page by a field.

use typo3_authentication::Permission;
use typo3_backend_utility::php::get;
use typo3_database::{Order, Restriction, Restrictions};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{data_handler_error, set_update_signal, with_data_handler};
use crate::php::{to_int, to_string};
use crate::shell::Shell;
use crate::template::{Breadcrumb, ModuleTemplate};

/// `mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "pages_sort")?;
    let parent = request.query.at(&["id"]).map_or(0, to_int);
    let utility = shell.utility();
    let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
    let Some(page) = typo3_backend_utility::record::read_page_access(&utility, parent, &clause)?
    else {
        return view.render_response(Some("Dummy/Index"), None, Array::new());
    };
    if get(&page, "uid").is_some() {
        view.doc_header.breadcrumb = Breadcrumb::Page(page.clone());
    }
    let button = crate::new_multiple_pages::view_button(&shell, &view, &page)?;
    view.doc_header.add_button(button, "left", 1);

    let sorting = request.query.at(&["newSortBy"]).map(to_string);
    match sorting.as_deref() {
        // a page moved into its parent becomes the first one
        Some(field @ ("title" | "subtitle" | "nav_title" | "crdate" | "tstamp")) => {
            let mut pages = sub_pages(&shell, parent, field)?;
            pages.reverse();
            move_pages(&shell, parent, &pages)?;
        }
        Some("reverseCurrentSorting") => {
            move_pages(&shell, parent, &sub_pages(&shell, parent, "sorting")?)?;
        }
        _ => {}
    }

    let is_admin = shell.is_admin();
    let mut has_invisible_page = false;
    let mut visible = Array::new();
    for page in sub_pages(&shell, parent, "sorting")? {
        let permissions = {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            user.calc_perms(&scope.auth(), &page)?
        };
        let is_granted = |permission: i64| is_admin || permissions & permission != 0;
        if !is_granted(Permission::PAGE_SHOW) {
            has_invisible_page = true;
            continue;
        }
        let entry: Array = [
            ("record", Value::Array(page)),
            ("canEdit", Value::Bool(is_granted(Permission::PAGE_EDIT))),
        ]
        .into_iter()
        .collect();
        visible.push(entry);
    }
    let title_length = shell
        .uc()
        .get(&Key::from("titleLen"))
        .filter(|length| !length.is_null())
        .cloned();
    let variables: Array = [
        ("isInWorkspace", Value::Bool(false)),
        ("maxTitleLength", title_length.unwrap_or(Value::Int(20))),
        ("parentPageUid", Value::Int(parent)),
        ("dateFormat", Value::from(scope.sys_string(&["ddmmyy"]))),
        ("timeFormat", Value::from(scope.sys_string(&["hhmm"]))),
        ("subPages", Value::Array(visible)),
        ("hasInvisiblePage", Value::Bool(has_invisible_page)),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("Page/SortSubPages"), None, variables)
}

/// `persistNewSubPageOrder()`: the `DataHandler` checks the permissions.
fn move_pages(shell: &Shell<'_, '_>, parent: i64, pages: &[Array]) -> Result<(), Error> {
    if pages.is_empty() {
        return Ok(());
    }
    let mut commands = Array::new();
    for page in pages {
        let uid = page.at(&["uid"]).map(to_string).unwrap_or_default();
        commands.set_at(&["pages", &uid, "move"], parent);
    }
    with_data_handler(shell, |data_handler| {
        data_handler
            .start(Array::new(), commands)
            .map_err(data_handler_error)?;
        data_handler.process_cmdmap().map_err(data_handler_error)
    })?;
    set_update_signal(shell, "updatePageTree", Value::from(""))
}

/// `getSubPagesOfPage()`.
fn sub_pages(shell: &Shell<'_, '_>, parent: i64, field: &str) -> Result<Vec<Array>, Error> {
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = shell.scope.database.query_builder(restrictions);
    let pid = query.create_named_parameter(parent);
    let expr = query.expr();
    let condition = expr.and(vec![expr.eq("sys_language_uid", 0), expr.eq("pid", &pid)]);
    query
        .select_literal(vec!["*".into()])
        .from("pages", None)
        .and_where(condition)
        .order_by(field, Order::Asc)
        .order_by("uid", Order::Asc);
    let rows = query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?;
    Ok(rows
        .iter()
        .map(typo3_authentication::row_to_array)
        .collect())
}

/// `DummyController::mainAction()` (`dummy`): an empty page.
pub(crate) fn dummy_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "dummy")?;
    view.set_title("Blank", "");
    view.doc_header.enabled = false;
    view.render_response(Some("Dummy/Index"), None, Array::new())
}
