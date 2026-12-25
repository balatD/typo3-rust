//! `NewMultiplePagesController` of `typo3/cms-backend` (`pages_new`): creating several pages
//! below a page at once.

use typo3_authentication::user::Permission;
use typo3_backend_utility::php::{get, get_int, get_string};
use typo3_database::{Order, Restriction, Restrictions};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{data_handler_error, set_update_signal, with_data_handler};
use crate::php::{key_string, to_string};
use crate::shell::Shell;
use crate::simple_data_handler::to_array;
use crate::template::{Breadcrumb, Button, ModuleTemplate};

/// `mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "pages_new")?;
    let page_uid = get_int(&request.query, "id");
    let utility = shell.utility();
    let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
    let Some(page) = typo3_backend_utility::record::read_page_access(&utility, page_uid, &clause)?
    else {
        return view.render_response(Some("Dummy/Index"), None, Array::new());
    };
    if get(&page, "uid").is_some() {
        view.doc_header.breadcrumb = Breadcrumb::Page(page.clone());
    }
    let button = view_button(&shell, &view, &page)?;
    view.doc_header.add_button(button, "left", 1);
    let permissions = |row: &Array| -> Result<i64, Error> {
        scope
            .user
            .borrow()
            .as_ref()
            .expect("backend user")
            .calc_perms(&scope.auth(), row)
    };
    let is_admin = shell.is_admin();
    let can_create = is_admin || permissions(&page)? & Permission::PAGE_NEW != 0;
    let title_length = shell
        .uc()
        .get(&Key::from("titleLen"))
        .filter(|length| !length.is_null())
        .cloned()
        .unwrap_or(Value::Int(20));
    let mut variables: Array = [
        ("canCreateNew", Value::Bool(can_create)),
        ("maxTitleLength", title_length),
        ("pageUid", Value::Int(page_uid)),
    ]
    .into_iter()
    .collect();
    if can_create {
        let body = request.body.clone().unwrap_or_default();
        let new_pages = to_array(get(&body, "pages").cloned());
        if !new_pages.is_empty() {
            let created = create_pages(&shell, &body, &new_pages, page_uid)?;
            let parameters: Array = [("id", page_uid), ("created", i64::from(created))]
                .into_iter()
                .collect();
            return Ok(Response::redirect(
                &shell.uri("pages_new", &parameters)?,
                303,
                &[],
            ));
        }
        let created = get(&request.query, "created").filter(|value| !value.is_null());
        if let Some(created) = created {
            variables.insert("pagesCreated", created.to_bool());
            let mut visible = Array::new();
            for page in sub_pages(&shell, page_uid)? {
                if is_admin || permissions(&page)? & Permission::PAGE_SHOW != 0 {
                    visible.push(page);
                }
            }
            variables.insert("visiblePages", visible);
        } else {
            let (types, filtered) = page_types(&shell, page_uid)?;
            variables.insert("pageTypes", types);
            variables.insert("filteredTypes", filtered);
            let mut configuration = Array::new();
            configuration.set_at(&["positionData", "pageUid"], page_uid);
            configuration.set_at(&["positionData", "insertPosition"], "inside");
            variables.insert("wizardConfiguration", configuration);
        }
        variables.insert("hasNewPagesData", created.is_some());
    }
    view.render_response(Some("Page/NewPages"), None, variables)
}

/// `createPages()`: whether the form had a page with a title.
fn create_pages(
    shell: &Shell<'_, '_>,
    body: &Array,
    new_pages: &Array,
    page: i64,
) -> Result<bool, Error> {
    let checked = |name: &str| get(body, name).is_some_and(|value| !value.is_null());
    let mut pid = Value::Int(page);
    if checked("createInListEnd")
        && let Some(last) = sub_pages(shell, page)?.last()
    {
        pid = Value::Int(-get_int(last, "uid"));
    }
    let mut pages = Array::new();
    for (identifier, data) in new_pages.iter() {
        let Value::Array(data) = data else {
            return Err(Error::unsupported("new pages without title and doktype"));
        };
        let title = get_string(data, "title");
        let trimmed = title.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
        if trimmed.is_empty() || trimmed == "0" {
            continue;
        }
        let record: Array = [
            ("hidden", Value::Int(checked("hidePages").into())),
            ("nav_hide", Value::Int(checked("hidePagesInMenus").into())),
            ("title", Value::from(title)),
            (
                "doktype",
                get(data, "doktype").cloned().unwrap_or(Value::Null),
            ),
            ("pid", pid),
        ]
        .into_iter()
        .collect();
        pages.insert(identifier.clone(), record);
        pid = Value::from(format!("-{}", key_string(identifier)));
    }
    if pages.is_empty() {
        return Ok(false);
    }
    let data_map: Array = [("pages", pages)].into_iter().collect();
    with_data_handler(shell, |data_handler| {
        data_handler
            .start(data_map, Array::new())
            .map_err(data_handler_error)?;
        data_handler.process_datamap().map_err(data_handler_error)
    })?;
    set_update_signal(shell, "updatePageTree", Value::from(""))?;
    Ok(true)
}

/// `createViewButton()` with the preview link of the page.
pub(crate) fn view_button(
    shell: &Shell<'_, '_>,
    view: &ModuleTemplate<'_, '_, '_>,
    page: &Array,
) -> Result<Button, Error> {
    let uri = match crate::record_list::previewable_page(shell, page)? {
        Some((page_id, language)) => crate::preview::page_uri(shell.scope, page_id, language)?,
        None => String::new(),
    };
    let attributes = match uri.is_empty() {
        true => Vec::new(),
        false => crate::record_list::dispatcher_attributes(shell, &uri)?,
    };
    view.view_button(&attributes)
}

/// `getTypeSelectData()` and `filterTypesThatOnlyRequireTitle()`: the page types by the label of
/// their group, and the labels of the types requiring more than a title.
fn page_types(shell: &Shell<'_, '_>, page: i64) -> Result<(Array, Array), Error> {
    let utility = shell.utility();
    let schema = utility
        .schema("pages")
        .ok_or_else(|| Error::unsupported("an instance without TCA of pages"))?;
    let mut groups = Array::new();
    let mut filtered = Array::new();
    let mut group = String::new();
    for item in crate::page_wizard::page_type_items(shell, Value::Int(page))?.values() {
        let Value::Array(item) = item else {
            continue;
        };
        let value = get_string(item, "value");
        if value == "--div--" {
            group = shell.sl(&get_string(item, "label"))?;
            continue;
        }
        let Some(sub_schema) = schema.sub_schema(&value) else {
            return Err(Error::exception(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
                1661617062,
                format!("The sub schema \"{value}\" is not defined for the TCA schema \"pages\"."),
            ));
        };
        let requires_more = crate::page_wizard::required_fields(&sub_schema)
            .iter()
            .any(|field| field != "title");
        if requires_more {
            filtered.insert(
                value.as_str(),
                get(item, "label").map(to_string).unwrap_or_default(),
            );
        } else {
            let mut types = groups.array_at(&[&group]).cloned().unwrap_or_default();
            types.push(item.clone());
            groups.insert(group.as_str(), types);
        }
    }
    Ok((groups, filtered))
}

/// `getSubPagesOfPage()`.
fn sub_pages(shell: &Shell<'_, '_>, page: i64) -> Result<Vec<Array>, Error> {
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = shell.scope.database.query_builder(restrictions);
    let pid = query.create_named_parameter(page);
    let conditions = [
        query.expr().eq("pid", &pid),
        query.expr().eq("sys_language_uid", 0),
    ];
    query.select_literal(vec!["*".into()]).from("pages", None);
    for condition in conditions {
        query.and_where(condition);
    }
    query.order_by("sorting", Order::Asc);
    Ok(query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?
        .iter()
        .map(typo3_authentication::row_to_array)
        .collect())
}
