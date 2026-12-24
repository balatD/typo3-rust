//! `PagePositionMap` of `typo3/cms-backend`: the page tree around a page (`PageTreeView`) with
//! links creating a page at each position the user may create one.

use std::cell::RefCell;
use std::collections::HashMap;

use typo3_authentication::user::{PageReference, Permission};
use typo3_backend_utility::php::{get, get_int, get_string};
use typo3_database::Order;
use typo3_fluid_typo3::icon::IconSize;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::Error;
use crate::php::{htmlspecialchars, path, to_string};
use crate::shell::Shell;

/// `PagePositionMap::$depth`.
const DEPTH: i64 = 2;

/// `AbstractTreeView::$fieldArray`.
pub(crate) const FIELDS: [&str; 28] = [
    "uid",
    "pid",
    "title",
    "is_siteroot",
    "doktype",
    "nav_title",
    "mount_pid",
    "php_tree_stop",
    "t3ver_state",
    "hidden",
    "starttime",
    "endtime",
    "fe_group",
    "module",
    "extendToSubpages",
    "nav_hide",
    "t3ver_wsid",
    "crdate",
    "tstamp",
    "sorting",
    "deleted",
    "perms_userid",
    "perms_groupid",
    "perms_user",
    "perms_group",
    "perms_everybody",
    "editlock",
    "l18n_cfg",
];

/// An entry of `PageTreeView::$tree`.
struct Node {
    row: Array,
    inverted_depth: i64,
}

impl Node {
    fn uid(&self) -> i64 {
        get_int(&self.row, "uid")
    }

    fn pid(&self) -> i64 {
        get_int(&self.row, "pid")
    }
}

/// `PageTreeView::getTree()`: only the current page is expanded.
fn collect(
    shell: &Shell<'_, '_>,
    parent: i64,
    depth: i64,
    current: i64,
    clause: &str,
    tree: &mut Vec<Node>,
) -> Result<(), Error> {
    let scope = shell.scope;
    let mut query = scope
        .database
        .query_builder(crate::record_list::translation::live_restrictions(shell));
    let pid = query.create_named_parameter(parent);
    let conditions = [
        query.expr().eq("pid", &pid),
        query.expr().eq("deleted", 0),
        query.expr().eq("sys_language_uid", 0),
        typo3_backend_utility::record::strip_logical_operator_prefix(clause),
    ];
    query.select(&FIELDS).from("pages", None);
    for condition in conditions.into_iter().filter(|part| !part.is_empty()) {
        query.and_where(condition);
    }
    query.order_by("sorting", Order::Asc);
    for row in query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?
    {
        let row = typo3_authentication::row_to_array(&row);
        let in_web_mount = scope
            .user
            .borrow()
            .as_ref()
            .expect("backend user")
            .is_in_web_mount(&scope.auth(), PageReference::Row(&row))?
            .is_some();
        if !in_web_mount {
            continue;
        }
        let uid = get_int(&row, "uid");
        let expand = uid == current && !get(&row, "php_tree_stop").is_some_and(Value::to_bool);
        tree.push(Node {
            row,
            inverted_depth: depth,
        });
        if depth > 1 && expand {
            collect(shell, uid, depth - 1, current, clause, tree)?;
        }
    }
    Ok(())
}

struct PositionMap<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    return_url: &'h str,
    may_create: RefCell<HashMap<i64, bool>>,
}

impl PositionMap<'_, '_, '_> {
    /// `checkNewPageInPid()`.
    fn may_create_in(&self, pid: i64) -> Result<bool, Error> {
        if let Some(allowed) = self.may_create.borrow().get(&pid) {
            return Ok(*allowed);
        }
        let scope = self.shell.scope;
        let page = typo3_backend_utility::record::get_record(
            &self.shell.utility(),
            "pages",
            &Value::Int(pid),
            "*",
            "",
            true,
        )?;
        let allowed = match page {
            _ if self.shell.is_admin() => true,
            Some(page) => scope
                .user
                .borrow()
                .as_ref()
                .expect("backend user")
                .does_user_have_access(&scope.auth(), &page, Permission::PAGE_NEW)?,
            None => false,
        };
        self.may_create.borrow_mut().insert(pid, allowed);
        Ok(allowed)
    }

    /// `getActionLink()`.
    fn action_link(&self, pid: i64, new_page_pid: i64) -> Result<String, Error> {
        let ts_config =
            typo3_backend_utility::tsconfig::pages_ts_config(&self.shell.utility(), new_page_pid)?;
        if let Some(route) = path(&ts_config, &["mod.", "newPageWizard.", "override"])
            .filter(|route| route.to_bool())
        {
            let parameters: Array = [
                ("positionPid", Value::Int(pid)),
                ("newPageId", Value::Int(new_page_pid)),
                ("cmd", Value::from("crPage")),
                ("returnUrl", Value::from(self.return_url)),
            ]
            .into_iter()
            .collect();
            return self.shell.uri(&to_string(route), &parameters);
        }
        let mut parameters = Array::new();
        parameters.set_at(&["edit", "pages", &pid.to_string()], "new");
        parameters.insert("returnNewPageId", "1");
        parameters.insert("returnUrl", self.return_url);
        self.shell.uri("record_edit", &parameters)
    }

    /// The link with the insert icon.
    fn insert_link(&self, pid: i64, new_page_pid: i64) -> Result<String, Error> {
        let icon = self
            .shell
            .scope
            .backend
            .icon_factory
            .get_icon("actions-arrow-left-alt", IconSize::Small, None, None)
            .and_then(|icon| icon.render(None))
            .map_err(crate::view::fluid_error)?;
        Ok(format!(
            "<span class=\"text-nowrap\"><a href=\"{}\" title=\"{}\">{icon}</a></span>",
            htmlspecialchars(&self.action_link(pid, new_page_pid)?),
            htmlspecialchars(&self.shell.sl(
                "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:insertNewPageHere"
            )?),
        ))
    }

    /// The icon and the title of a page.
    fn title(&self, node: &Node, current: i64) -> Result<String, Error> {
        let utility = self.shell.utility();
        let icon = self
            .shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record("pages", &node.row, IconSize::Small)
            .map_err(crate::view::fluid_error)?;
        icon.set_title(Some(
            &typo3_backend_utility::record::get_record_icon_alt_text(
                &utility, &node.row, "pages", false,
            )?,
        ));
        let title = htmlspecialchars(&typo3_backend_utility::record::crop_to_title_length(
            &utility,
            &get_string(&node.row, "title"),
            0,
        ));
        Ok(format!(
            "<span class=\"text-nowrap\">{} {}</span>",
            icon.render(None).map_err(crate::view::fluid_error)?,
            if node.uid() == current {
                format!("<strong>{title}</strong>")
            } else {
                title
            }
        ))
    }
}

/// `positionTree()`.
pub(crate) fn position_tree(
    shell: &Shell<'_, '_>,
    id: i64,
    page_info: &Array,
    perms_clause: &str,
    return_url: &str,
) -> Result<String, Error> {
    let map = PositionMap {
        shell,
        return_url,
        may_create: RefCell::new(HashMap::new()),
    };
    let mut tree = Vec::new();
    collect(
        shell,
        get_int(page_info, "pid"),
        DEPTH,
        id,
        perms_clause,
        &mut tree,
    )?;
    let mut lines: Vec<String> = Vec::new();
    let mut latest: HashMap<i64, &Node> = HashMap::new();
    let mut latest_depth = DEPTH;
    for (index, node) in tree.iter().enumerate() {
        let depth = node.inverted_depth;
        if latest_depth > depth {
            lines.push(format!(
                "<ul class=\"treelist\" style=\"margin-left: {}px;\">",
                depth * 16 + 9
            ));
        }
        latest_depth = depth;
        latest.insert(depth, node);
        let previous_pid = match index.checked_sub(1).map(|index| &tree[index]) {
            None => node.pid(),
            Some(previous) => {
                if previous.uid() == id
                    && map.may_create_in(id)?
                    && previous.inverted_depth <= depth
                {
                    lines.push(format!(
                        "<ul class=\"treelist\" style=\"margin-left: {}px;\"><li>{}</li></ul>",
                        (depth - 1) * 16 + 9,
                        map.insert_link(id, id)?
                    ));
                }
                if previous.inverted_depth > depth {
                    node.pid()
                } else if previous.inverted_depth < depth {
                    if map.may_create_in(previous.pid())? {
                        lines.push(format!(
                            "<li>{}</li>",
                            map.insert_link(-previous.uid(), previous.pid())?
                        ));
                    }
                    let previous_pid = -previous.pid();
                    if previous_pid != node.pid() {
                        lines.push("</ul>".into());
                    }
                    previous_pid
                } else {
                    -previous.uid()
                }
            }
        };
        if map.may_create_in(node.pid())? {
            lines.push(map.insert_link(previous_pid, node.pid())?);
        }
        lines.push(map.title(node, id)?);
    }
    let Some(last) = tree.last() else {
        return Err(Error::unsupported(
            "the page position map without visible pages",
        ));
    };
    if last.uid() == id && map.may_create_in(id)? {
        lines.push(format!(
            "<ul class=\"treelist\" style=\"margin-left: 25px\"><li>{}</li></ul>",
            map.insert_link(id, id)?
        ));
    }
    for depth in latest_depth..=DEPTH {
        let node = latest[&depth];
        if map.may_create_in(node.pid())? {
            if latest_depth < depth {
                lines.push("</ul>".into());
            }
            lines.push(map.insert_link(-node.uid(), node.pid())?);
        }
    }
    let mut code = "<ul class=\"treelist\">".to_string();
    for line in lines {
        if line.starts_with("<ul") || line.starts_with("</ul") {
            code.push_str(&line);
        } else {
            code.push_str(&format!("<li>{line}</li>"));
        }
    }
    code.push_str("</ul>");
    Ok(code)
}
