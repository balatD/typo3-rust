//! `PermissionController` of EXT:beuser (`permissions_pages` and `user_access_permissions`): the
//! owners, groups and permission bits of pages.

use typo3_authentication::user::PageReference;
use typo3_backend_utility::php::{get, get_int, get_string, int_explode};
use typo3_backend_utility::record::{
    get_record, get_record_icon_alt_text, get_record_title, read_page_access,
};
use typo3_database::{Order, Restriction, Restrictions};
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{data_handler_error, with_data_handler};
use crate::page_position_map::FIELDS;
use crate::php::{htmlspecialchars, to_int, to_string};
use crate::shell::Shell;
use crate::simple_data_handler::{parameter, sanitize_local_url, to_array};
use crate::template::{
    Breadcrumb, Button, DropDownButton, DropDownItem, DropDownKind, InputButton, LinkButton,
    ModuleTemplate,
};
use crate::view::{fluid_error, value_string};

const ROUTE: &str = "permissions_pages";
const DEPTH_IN_SESSION: &str = "tx_Beuser_depth";
const DEPTH_LEVELS: [i64; 5] = [1, 2, 3, 4, 10];
const RECURSIVE_LEVELS: i64 = 10;
const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

fn label(shell: &Shell<'_, '_>, key: &str) -> Result<String, Error> {
    shell.sl(&format!(
        "LLL:EXT:beuser/Resources/Private/Language/locallang_mod_permission.xlf:{key}"
    ))
}

/// `PageTreeView` below a page: the entries of `$tree` and the ids by their remaining depth.
#[derive(Default)]
struct PageTree {
    entries: Vec<Value>,
    ids: Vec<(i64, i64)>,
}

impl PageTree {
    /// `getTree()`. Upstream compares the position of a page with `Result::rowCount()` to find
    /// the last one of a level.
    fn collect(
        &mut self,
        shell: &Shell<'_, '_>,
        parent: i64,
        depth: i64,
        depth_data: &str,
    ) -> Result<(), Error> {
        let scope = shell.scope;
        let mut query = scope
            .database
            .query_builder(crate::record_list::translation::live_restrictions(shell));
        let pid = query.create_named_parameter(parent);
        let expr = query.expr();
        query
            .select(&FIELDS)
            .from("pages", None)
            .and_where(expr.eq("pid", pid))
            .and_where(expr.eq("sys_language_uid", 0))
            .order_by("sorting", Order::Asc);
        let rows = query
            .fetch_all()
            .map_err(typo3_backend_utility::database_error)?;
        // `$res->rowCount()`: the servers count the rows of a result, SQLite answers 0, so
        // that no page is known as the last one there.
        let count = match shell.scope.instance.connection.platform() {
            typo3_database::Platform::Sqlite => 0,
            _ => rows.len(),
        };
        let mut shown = 0;
        for row in rows {
            let row = typo3_authentication::row_to_array(&row);
            let is_mounted = {
                let user = scope.user.borrow();
                let user = user.as_ref().expect("backend user");
                user.is_in_web_mount(&scope.auth(), PageReference::Row(&row))?
                    .is_some()
            };
            if !is_mounted {
                continue;
            }
            shown += 1;
            let is_last = shown == count;
            let uid = get_int(&row, "uid");
            let is_open = depth > 1 && !get(&row, "php_tree_stop").is_some_and(Value::to_bool);
            self.ids.push((depth, uid));
            let entry: Array = [
                (
                    "HTML",
                    format!(
                        "<span class=\"treeline-icon treeline-icon-join{}\"></span>",
                        if is_last { "bottom" } else { "" }
                    )
                    .into(),
                ),
                ("icon", page_icon(shell, &row)?.into()),
                ("depthData", depth_data.into()),
                ("row", Value::Array(row)),
            ]
            .into_iter()
            .collect();
            self.entries.push(Value::Array(entry));
            if is_open {
                let depth_data = format!(
                    "{depth_data}<span class=\"treeline-icon treeline-icon-{}\"></span>",
                    if is_last { "clear" } else { "line" }
                );
                self.collect(shell, uid, depth - 1, &depth_data)?;
            }
        }
        Ok(())
    }
}

/// `AbstractTreeView::getIcon()`.
fn page_icon(shell: &Shell<'_, '_>, row: &Array) -> Result<String, Error> {
    let icons = &shell.scope.backend.icon_factory;
    let icon = if get(row, "is_siteroot").is_some_and(Value::to_bool) {
        icons.get_icon("apps-pagetree-folder-root", IconSize::Small, None, None)
    } else {
        icons.get_icon_for_record("pages", row, IconSize::Small)
    }
    .map_err(fluid_error)?;
    icon.set_title(Some(&htmlspecialchars(&get_string(row, "title"))));
    icon.render(None).map_err(fluid_error)
}

/// `BackendUtility::getUserNames()` and `getGroupNames()`: the records by uid, sorted by title.
fn names(shell: &Shell<'_, '_>, table: &str, title: &str) -> Result<Vec<(i64, Array)>, Error> {
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = shell.scope.database.query_builder(restrictions);
    let condition = query.expr().eq("pid", 0);
    query.select(&["*"]).from(table, None).and_where(condition);
    let rows = query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?;
    let utility = shell.utility();
    let mut names = Vec::new();
    for row in rows {
        let mut row = typo3_authentication::row_to_array(&row);
        let name = get_record_title(&utility, table, &row, false, true)?;
        row.insert(title, name);
        names.push((get_int(&row, "uid"), row));
    }
    names.sort_by_key(|(_, row)| get_string(row, title).to_ascii_lowercase());
    Ok(names)
}

fn users(shell: &Shell<'_, '_>) -> Result<Vec<(i64, Array)>, Error> {
    names(shell, "be_users", "username")
}

fn groups(shell: &Shell<'_, '_>) -> Result<Vec<(i64, Array)>, Error> {
    names(shell, "be_groups", "title")
}

/// The records for a template, with only one of their fields.
fn names_value(names: Vec<(i64, Array)>, title: &str) -> Value {
    let names: Array = names
        .into_iter()
        .map(|(uid, row)| {
            let row: Array = [(title, get_string(&row, title))].into_iter().collect();
            (Key::Int(uid), Value::Array(row))
        })
        .collect();
    names.into()
}

fn name_of(names: Vec<(i64, Array)>, uid: i64, title: &str) -> Value {
    let name = names.into_iter().find(|(id, _)| *id == uid);
    name.map_or_else(String::new, |(_, row)| get_string(&row, title))
        .into()
}

struct Controller<'s, 'a> {
    shell: Shell<'s, 'a>,
    id: i64,
    depth: i64,
    return_url: String,
    page: Array,
}

/// `handleRequest()`.
pub(crate) fn handle_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let number = |name: &str| parameter(request, name).map_or(0, |value| to_int(&value));
    let mut depth = number("depth");
    {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        if depth == 0 {
            depth = user
                .session_data(DEPTH_IN_SESSION)
                .as_ref()
                .map_or(0, to_int);
        } else {
            user.set_and_save_session_data(&scope.auth(), DEPTH_IN_SESSION, depth.into())?;
        }
    }
    let utility = shell.utility();
    let mut id = number("id");
    if get_record(&utility, "pages", &Value::Int(id), "uid", "", true)?.is_none() {
        id = 0;
    }
    let text = |name: &str| parameter(request, name).map(|value| to_string(&value));
    let return_url = sanitize_local_url(
        &text("returnUrl").unwrap_or_default(),
        request,
        &scope.instance.environment,
    );
    let page = match read_page_access(&utility, id, " 1=1")? {
        Some(page) => page,
        None => [
            ("title", Value::from(crate::page::sitename(scope))),
            ("uid", 0.into()),
            ("pid", 0.into()),
        ]
        .into_iter()
        .collect(),
    };
    drop(utility);
    let controller = Controller {
        shell,
        id,
        depth,
        return_url,
        page,
    };
    match text("action").as_deref().unwrap_or("index") {
        "update" => controller.update(),
        "edit" => controller.edit(),
        action => controller.index(action),
    }
}

impl<'s, 'a> Controller<'s, 'a> {
    fn uri(&self, parameters: &[(&str, Value)]) -> Result<String, Error> {
        self.shell.uri(ROUTE, &parameters.iter().cloned().collect())
    }

    /// The module template with its title, breadcrumb and bookmark.
    fn view(&self, action: &str) -> Result<ModuleTemplate<'_, 's, 'a>, Error> {
        let shell = &self.shell;
        let mut view = ModuleTemplate::new(shell, ROUTE)?;
        view.shared_icons = true;
        shell.scope.backend.icon_factory.flush_cache();
        let title = shell.sl("beuser.modules.permissions:title")?;
        let page_title = get_string(&self.page, "title");
        let page_title = match page_title.as_str() {
            "0" => "",
            title if self.id != 0 => title,
            _ => "",
        };
        view.set_title(&title, page_title);
        if self.id != 0 {
            view.doc_header.breadcrumb = Breadcrumb::Page(self.page.clone());
        }
        let record_title = get_record_title(&shell.utility(), "pages", &self.page, false, true)?;
        let arguments = [("id", Value::Int(self.id)), ("action", action.into())];
        view.set_shortcut_context(
            ROUTE,
            &format!("{title}: {record_title} [{}]", self.id),
            &arguments.into_iter().collect(),
        )?;
        Ok(view)
    }

    /// The menu with the depth of the tree.
    fn depth_button(&self, view: &ModuleTemplate<'_, 's, 'a>) -> Result<Button, Error> {
        let shell = &self.shell;
        let mut items =
            vec![DropDownItem::new(DropDownKind::Header).with_label(label(shell, "Depth")?)];
        for level in DEPTH_LEVELS {
            let unit = label(shell, if level == 1 { "level" } else { "levels" })?;
            let href = self.uri(&[("id", self.id.into()), ("depth", level.into())])?;
            items.push(
                DropDownItem::new(DropDownKind::Radio)
                    .with_active(self.depth == level)
                    .with_label(format!("{level} {unit}"))
                    .with_href(href),
            );
        }
        let button = DropDownButton {
            label: shell.sl(&format!("{CORE}labels.view"))?,
            show_label_text: true,
            items,
            ..Default::default()
        };
        let icon = view.icon("actions-cog", IconSize::Small)?;
        Ok(Button::DropDown(button.with_icon(icon)))
    }

    /// `indexAction()`.
    fn index(&self, action: &str) -> Result<Response, Error> {
        let shell = &self.shell;
        let mut view = self.view(action)?;
        if action == "index" {
            let button = self.depth_button(&view)?;
            view.doc_header.add_button(button, "right", 2);
        }
        let return_url = self.uri(&[
            ("id", self.id.into()),
            ("depth", self.depth.into()),
            ("action", "index".into()),
        ])?;
        let variables = [
            ("currentId", Value::Int(self.id)),
            ("viewTree", self.tree()?),
            ("beUsers", names_value(users(shell)?, "username")),
            ("beGroups", names_value(groups(shell)?, "title")),
            ("depth", self.depth.into()),
            ("returnUrl", return_url.into()),
        ];
        view.render_response(
            Some("Permission/Index"),
            None,
            variables.into_iter().collect(),
        )
    }

    /// `getTree()`: the page, then those below it.
    fn tree(&self) -> Result<Value, Error> {
        let shell = &self.shell;
        let icons = &shell.scope.backend.icon_factory;
        let icon = if self.id != 0 {
            icons.get_icon_for_record("pages", &self.page, IconSize::Small)
        } else {
            icons.get_icon("apps-pagetree-root", IconSize::Small, None, None)
        }
        .and_then(|icon| icon.render(None))
        .map_err(fluid_error)?;
        let title = get_record_icon_alt_text(&shell.utility(), &self.page, "pages", true)?;
        let page: Array = [
            ("row", Value::Array(self.page.clone())),
            ("HTML", "".into()),
            (
                "icon",
                format!("<span title=\"{title}\">{icon}</span>").into(),
            ),
        ]
        .into_iter()
        .collect();
        let mut tree = PageTree {
            entries: vec![Value::Array(page)],
            ids: Vec::new(),
        };
        tree.collect(shell, self.id, self.depth, "")?;
        Ok(tree.entries.into_iter().collect::<Array>().into())
    }

    /// `editAction()`.
    fn edit(&self) -> Result<Response, Error> {
        let shell = &self.shell;
        let mut view = self.view("edit")?;
        if !self.return_url.is_empty() {
            let button = LinkButton {
                href: self.return_url.clone(),
                title: shell.sl(&format!("{CORE}labels.close"))?,
                icon: Some(view.icon("actions-close", IconSize::Small)?),
                show_label_text: true,
                ..Default::default()
            };
            view.doc_header.add_button(Button::Link(button), "left", 1);
        }
        let save = InputButton {
            name: "_save".into(),
            value: "1".into(),
            title: shell.sl(&format!("{CORE}rm.saveCloseDoc"))?,
            form: "PermissionControllerEdit".into(),
            show_label_text: true,
            ..Default::default()
        }
        .with_icon(view.icon("actions-document-save", IconSize::Small)?);
        view.doc_header.add_button(Button::Input(save), "left", 2);

        let none = label(shell, "selectNone")?;
        let unchanged = label(shell, "selectUnchanged")?;
        let options = |names: Vec<(i64, Array)>, title: &str| -> Value {
            let first = (Key::Int(0), Value::from(none.as_str()));
            let last = (Key::Int(-1), Value::from(unchanged.as_str()));
            let names = names
                .into_iter()
                .map(|(uid, row)| (Key::Int(uid), get_string(&row, title).into()));
            let options: Array = std::iter::once(first)
                .chain(names)
                .chain(std::iter::once(last))
                .collect();
            options.into()
        };
        let field = |name: &str| get(&self.page, name).cloned().unwrap_or(Value::Int(0));
        let form_action = self.uri(&[
            ("action", "update".into()),
            ("id", self.id.into()),
            ("depth", self.depth.into()),
            ("returnUrl", self.return_url.as_str().into()),
        ])?;
        let variables = [
            ("id", Value::Int(self.id)),
            ("depth", self.depth.into()),
            ("currentBeUser", field("perms_userid")),
            ("beUserData", options(users(shell)?, "username")),
            ("currentBeGroup", field("perms_groupid")),
            ("beGroupData", options(groups(shell)?, "title")),
            ("pageInfo", self.page.clone().into()),
            ("returnUrl", self.return_url.as_str().into()),
            ("recursiveSelectOptions", self.recursive_options()?),
            ("formAction", form_action.into()),
        ];
        view.render_response(
            Some("Permission/Edit"),
            None,
            variables.into_iter().collect(),
        )
    }

    /// `getRecursiveSelectOptions()`: the pages of the first level, of the first two, …
    fn recursive_options(&self) -> Result<Value, Error> {
        let shell = &self.shell;
        let mut tree = PageTree::default();
        tree.collect(shell, self.id, RECURSIVE_LEVELS, "")?;
        let mut options: Array = [("", label(shell, "selectNone")?)].into_iter().collect();
        let mut ids: Vec<String> = Vec::new();
        for depth in (1..=RECURSIVE_LEVELS).rev() {
            let level = tree.ids.iter().filter(|(level, _)| *level == depth);
            let known = ids.len();
            ids.extend(level.map(|(_, uid)| uid.to_string()));
            if ids.len() == known {
                continue;
            }
            let levels = RECURSIVE_LEVELS - depth + 1;
            let option = format!(
                "{} {levels} {} ({} {})",
                label(shell, "recursive")?,
                label(shell, if levels == 1 { "level" } else { "levels" })?,
                ids.len(),
                label(
                    shell,
                    if ids.len() == 1 {
                        "page_affected"
                    } else {
                        "pages_affected"
                    }
                )?
            );
            options.insert(ids.join(","), option);
        }
        Ok(options.into())
    }

    /// `updateAction()`.
    fn update(&self) -> Result<Response, Error> {
        let body = self.shell.request.body.clone().unwrap_or_default();
        let part = |name: &str| to_array(body.get(&Key::from(name)).cloned());
        let (data, mirror) = (part("data"), part("mirror"));
        let mut pages = Array::new();
        for (page, properties) in data.array_at(&["pages"]).into_iter().flat_map(Array::iter) {
            let mut properties = properties.clone();
            if let Value::Array(properties) = &mut properties {
                for field in ["perms_userid", "perms_groupid"] {
                    if get(properties, field).map_or(0, to_int) == -1 {
                        properties.remove(&Key::from(field));
                    }
                }
            }
            pages.insert(page.clone(), properties.clone());
            let mirrored = mirror
                .array_at(&["pages"])
                .and_then(|pages| pages.get(page));
            if let Some(mirrored) = mirrored.filter(|mirrored| mirrored.to_bool()) {
                for uid in int_explode(&to_string(mirrored), false) {
                    pages.insert(uid, properties.clone());
                }
            }
        }
        process_pages(&self.shell, pages)?;
        let mut response = Response::new(303);
        response
            .headers
            .set("location", vec![self.return_url.clone()]);
        Ok(response)
    }
}

/// Runs the `DataHandler` with a data map of pages.
fn process_pages(shell: &Shell<'_, '_>, pages: Array) -> Result<(), Error> {
    let data = [("pages", pages)].into_iter().collect();
    with_data_handler(shell, |data_handler| {
        data_handler
            .start(data, Array::new())
            .map_err(data_handler_error)?;
        data_handler.process_datamap().map_err(data_handler_error)
    })
}

/// `handleAjaxRequest()`.
pub(crate) fn handle_ajax_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let body = request.body.clone().unwrap_or_default();
    let value = |name: &str| get(&body, name).cloned().unwrap_or(Value::Null);
    let int = |name: &str| to_int(&value(name));
    let failure = |message: &str| Ok(Response::html(message, 500, &[]));
    let page = value("page");
    if typo3_fluid_typo3::php::compare(&page, &Value::Int(0)) <= 0 {
        return failure("This script cannot be called directly");
    }
    let page_key = to_string(&page);
    let change = |field: &str, value: i64| {
        let mut pages = Array::new();
        pages.set_at(&[&page_key, field], value);
        process_pages(&shell, pages)
    };
    let element = |prefix: &str| Value::from(format!("{prefix}_{page_key}"));
    let selector = |names: Vec<(i64, Array)>, uid: i64, title: &str| {
        let is_unknown = !names.iter().any(|(id, _)| *id == uid);
        (names_value(names, title), Value::Bool(is_unknown))
    };
    let (template, variables) = match to_string(&value("action")).as_str() {
        "show_change_owner_selector" => {
            let owner = int("ownerUid");
            let (users, is_unknown) = selector(users(&shell)?, owner, "username");
            (
                "Permission/ChangeOwnerSelector",
                vec![
                    ("elementId", element("o")),
                    ("ownerUid", owner.into()),
                    ("username", value("username")),
                    ("users", users),
                    ("addCurrentUser", is_unknown),
                ],
            )
        }
        "show_change_group_selector" => {
            let group = int("groupUid");
            let (groups, is_unknown) = selector(groups(&shell)?, group, "title");
            let name = value("groupname");
            (
                "Permission/ChangeGroupSelector",
                vec![
                    ("elementId", element("g")),
                    ("groupUid", group.into()),
                    ("groupname", if name.is_null() { "".into() } else { name }),
                    ("groups", groups),
                    ("addCurrentGroup", is_unknown),
                ],
            )
        }
        "toggle_edit_lock" => {
            let state = i64::from(int("editLockState") == 0);
            change("editlock", state)?;
            (
                "Permission/ToggleEditLock",
                vec![
                    ("elementId", element("el")),
                    ("editLockState", state.into()),
                ],
            )
        }
        "change_owner" => {
            let owner = int("newOwnerUid");
            if owner < 0 {
                return failure("An error occurred: No page owner uid specified");
            }
            change("perms_userid", owner)?;
            let name = name_of(users(&shell)?, owner, "username");
            (
                "Permission/ChangeOwner",
                vec![("userId", owner.into()), ("username", name)],
            )
        }
        "change_group" => {
            let group = int("newGroupUid");
            if group < 0 {
                return failure("An error occurred: No page group uid specified");
            }
            change("perms_groupid", group)?;
            let name = name_of(groups(&shell)?, group, "title");
            (
                "Permission/ChangeGroup",
                vec![("groupId", group.into()), ("groupname", name)],
            )
        }
        _ => {
            let bits = match value("mode").as_str() {
                Some("delete") => -int("bits"),
                _ => int("bits"),
            };
            let permissions = int("permissions") + bits;
            let who = value("who");
            change(&format!("perms_{}", to_string(&who)), permissions)?;
            (
                "Permission/ChangePermission",
                vec![("permission", permissions.into()), ("scope", who)],
            )
        }
    };
    let view = shell.view()?;
    let mut all: Array = variables.into_iter().collect();
    all.insert("pageId", page);
    view.assign_multiple(&all).map_err(fluid_error)?;
    let html = view.render(Some(template)).map_err(fluid_error)?;
    Ok(Response::html(&value_string(&html), 200, &[]))
}
