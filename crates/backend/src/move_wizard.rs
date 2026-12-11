//! The "move page" and "move content element" wizards: `Page\MovePageController` (`move_page`)
//! and `ContentElement\MoveElementController` (`move_element`) with the position maps of
//! `AbstractContentPagePositionMap` (moving, and creating for the new content element wizard).
//! The paste buttons send their commands to `record_process`.

use typo3_backend_utility::php::{get_int, get_string};
use typo3_database::{Order, Restriction, Restrictions};
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::page_layout::backend_layout::{BackendLayoutCache, backend_layout_for_page};
use crate::php::{htmlspecialchars, to_int, to_string};
use crate::shell::Shell;
use crate::view::{fluid_error, value_string};
use typo3_authentication::user::Permission;

fn query_int(request: &BackendRequest, name: &str) -> i64 {
    request.query.get(&Key::from(name)).map(to_int).unwrap_or(0)
}

fn query_bool(request: &BackendRequest, name: &str) -> bool {
    request
        .query
        .get(&Key::from(name))
        .is_some_and(Value::to_bool)
}

/// `setUpBasicPageRendererForBackend()` with the modules and labels of a wizard.
fn set_up_renderer(
    shell: &Shell<'_, '_>,
    modules: &[&str],
    instruction: (&str, &str),
    label_files: &[&str],
) -> Result<(), Error> {
    let mut renderer = shell.renderer.borrow_mut();
    crate::page::set_up_basic_page_renderer(
        shell.scope,
        shell.request,
        &mut renderer,
        shell.locale.name(),
    )?;
    for module in modules {
        renderer
            .load_java_script_module(module)
            .map_err(crate::page::page_renderer_error)?;
    }
    let mut module = JavaScriptModuleInstruction::create(instruction.0, Some(instruction.1));
    module.instance(Vec::new());
    renderer
        .add_java_script_module_instruction(module)
        .map_err(crate::page::page_renderer_error)?;
    for file in label_files {
        renderer.add_inline_language_label_file(file, "", "");
    }
    Ok(())
}

/// The rendered wizard: the content alone, or the whole page.
fn respond(
    shell: &Shell<'_, '_>,
    template: &str,
    variables: Array,
    content_only: bool,
) -> Result<Response, Error> {
    let view = shell.view()?;
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let content = value_string(&view.render(Some(template)).map_err(fluid_error)?);
    if content_only {
        return Ok(Response::html(&content, 200, &[]));
    }
    let scope = shell.scope;
    let request = shell.request;
    let mut renderer = shell.renderer.borrow_mut();
    renderer.set_body_content(&format!("<body>{content}"));
    renderer.set_backend(crate::page::backend_settings(
        scope,
        request,
        shell.locale.name(),
    )?);
    let html = renderer
        .render(&crate::page::resource_request(request))
        .map_err(crate::page::page_renderer_error)?;
    if let Some(nonce) = renderer.nonce() {
        *scope.nonce.borrow_mut() = nonce.clone();
    }
    Ok(Response::html(&html, 200, &[]))
}

/// `BackendUtility::getRecordWSOL('pages', $uid)`.
fn page(shell: &Shell<'_, '_>, uid: i64) -> Result<Option<Array>, Error> {
    typo3_backend_utility::record::get_record_wsol(&shell.utility(), "pages", uid, "*")
}

fn does_user_have_access(
    shell: &Shell<'_, '_>,
    row: &Array,
    permission: i64,
) -> Result<bool, Error> {
    let scope = shell.scope;
    let user = scope.user.borrow();
    user.as_ref()
        .expect("backend user")
        .does_user_have_access(&scope.auth(), row, permission)
}

/// `MovePageController::mainAction()`.
pub(crate) fn move_page_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let content_only = query_bool(request, "contentOnly");
    set_up_renderer(
        &shell,
        &["@typo3/backend/tree/page-browser.js"],
        ("@typo3/backend/wizard/move-page.js", "MovePage"),
        &[
            "EXT:core/Resources/Private/Language/locallang_core.xlf",
            "EXT:core/Resources/Private/Language/locallang_misc.xlf",
            "EXT:backend/Resources/Private/Language/Wizards/move_page.xlf",
        ],
    )?;
    let target = query_int(request, "expandPage");
    let page_to_move = query_int(request, "uid");
    let make_copy = query_bool(request, "makeCopy");
    let mut variables = if target != 0 {
        move_page_variables(&shell, page_to_move, target)?
    } else {
        Array::new()
    };
    let parameters: Array = [
        ("uid", Value::Int(page_to_move)),
        ("makeCopy", Value::Bool(!make_copy)),
    ]
    .into_iter()
    .collect();
    for (name, value) in [
        ("activePage", Value::Int(target)),
        (
            "contentOnly",
            request
                .query
                .get(&Key::from("contentOnly"))
                .cloned()
                .unwrap_or(Value::Bool(false)),
        ),
        ("makeCopyChecked", Value::Bool(make_copy)),
        (
            "makeCopyUrl",
            Value::from(shell.uri("move_page", &parameters)?),
        ),
    ] {
        variables.insert(name, value);
    }
    respond(&shell, "Page/MovePage", variables, content_only)
}

/// `MovePageController::getContentVariables()`.
fn move_page_variables(
    shell: &Shell<'_, '_>,
    page_to_move: i64,
    target: i64,
) -> Result<Array, Error> {
    let element = page(shell, page_to_move)?;
    let Some(target_row) = page(shell, target)? else {
        return Err(Error::engine(
            "doesUserHaveAccess(): Argument #1 ($row) must be of type array, null given",
        ));
    };
    if !does_user_have_access(shell, &target_row, Permission::PAGE_EDIT)? {
        return Ok(Array::new());
    }
    let Some(element) = element else {
        return Err(Error::unsupported("moving a page which does not exist"));
    };
    let utility = shell.utility();
    let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
    let describe = |row: &Array, uid: i64| -> Result<Value, Error> {
        Ok(Value::Array(
            [
                ("record", Value::Array(row.clone())),
                (
                    "recordTooltip",
                    Value::from(typo3_backend_utility::record::get_record_icon_alt_text(
                        &utility, row, "pages", false,
                    )?),
                ),
                (
                    "recordTitle",
                    Value::from(typo3_backend_utility::record::get_record_title(
                        &utility, "pages", row, false, true,
                    )?),
                ),
                (
                    "recordPath",
                    Value::from(typo3_backend_utility::record::get_record_path(
                        &utility, uid, &clause, 0,
                    )?),
                ),
            ]
            .into_iter()
            .collect(),
        ))
    };
    let target_uid = get_int(&target_row, "uid");
    let positions: Array = [
        (
            "above",
            Value::Int(target_for_above_insert(shell, &target_row)?),
        ),
        (
            "inside",
            target_row
                .get(&Key::from("uid"))
                .cloned()
                .unwrap_or(Value::Null),
        ),
        ("below", Value::Int(-target_uid)),
    ]
    .into_iter()
    .collect();
    Ok([
        (
            "targetHasSubpages",
            Value::Bool(!subpages(shell, target)?.is_empty()),
        ),
        ("element", describe(&element, page_to_move)?),
        ("target", describe(&target_row, target)?),
        ("positions", Value::Array(positions)),
        (
            "hasEditPermissions",
            Value::Bool(does_user_have_access(
                shell,
                &element,
                Permission::PAGE_EDIT,
            )?),
        ),
        ("isDifferentPage", Value::Bool(page_to_move != target_uid)),
    ]
    .into_iter()
    .collect())
}

/// `getTargetForAboveInsert()`.
fn target_for_above_insert(shell: &Shell<'_, '_>, target: &Array) -> Result<i64, Error> {
    let uid = get_int(target, "uid");
    let pid = get_int(target, "pid");
    let siblings = subpages(shell, pid)?;
    if let Some(position) = siblings.iter().position(|sibling| *sibling == uid)
        && position > 0
    {
        return Ok(-siblings[position - 1]);
    }
    Ok(pid)
}

/// `getSubpagesForPageId()`: the uids of the visible subpages in the default language.
fn subpages(shell: &Shell<'_, '_>, page: i64) -> Result<Vec<i64>, Error> {
    let mut query = shell
        .scope
        .database
        .query_builder(crate::record_list::translation::live_restrictions(shell));
    let pid = query.create_named_parameter(page);
    let conditions = [
        query.expr().eq("pid", &pid),
        query.expr().eq("sys_language_uid", 0),
    ];
    query.select(&["uid"]).from("pages", None);
    for condition in conditions {
        query.and_where(condition);
    }
    let clause = typo3_backend_utility::record::strip_logical_operator_prefix(
        &shell.utility().page_perms_clause(Permission::PAGE_SHOW),
    );
    if !clause.is_empty() {
        query.and_where(clause);
    }
    query.order_by("sorting", Order::Asc);
    Ok(query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?
        .iter()
        .map(|row| get_int(&typo3_authentication::row_to_array(row), "uid"))
        .collect())
}

/// `MoveElementController::mainAction()`.
pub(crate) fn move_element_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let content_only = query_bool(request, "contentOnly");
    set_up_renderer(
        &shell,
        &[
            "@typo3/backend/global-event-handler.js",
            "@typo3/backend/tree/page-browser.js",
        ],
        (
            "@typo3/backend/wizard/move-content-element.js",
            "MoveContentElement",
        ),
        &[
            "EXT:core/Resources/Private/Language/locallang_misc.xlf",
            "EXT:backend/Resources/Private/Language/Wizards/move_content_elements.xlf",
        ],
    )?;
    let mut variables = move_element_variables(&shell, request)?;
    variables.insert(
        "contentOnly",
        request
            .query
            .get(&Key::from("contentOnly"))
            .cloned()
            .unwrap_or(Value::Bool(false)),
    );
    respond(
        &shell,
        "ContentElement/MoveElement",
        variables,
        content_only,
    )
}

/// `MoveElementController::getContentVariables()`.
fn move_element_variables(shell: &Shell<'_, '_>, request: &BackendRequest) -> Result<Array, Error> {
    let parameter = |name: &str| crate::simple_data_handler::parameter(request, name);
    let uid = parameter("uid").map(|v| to_int(&v)).unwrap_or(0);
    let page_id = parameter("expandPage").map(|v| to_int(&v)).unwrap_or(0);
    let language = parameter("sys_language").map(|v| to_int(&v)).unwrap_or(0);
    let make_copy = parameter("makeCopy").is_some_and(|v| v.to_bool());
    if uid == 0 {
        return Ok(Array::new());
    }
    let utility = shell.utility();
    let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
    let element = typo3_backend_utility::record::get_record_wsol(&utility, "tt_content", uid, "*")?
        .ok_or_else(|| {
            Error::engine("getRecordTitle(): Argument #2 ($row) must be of type array, null given")
        })?;
    let page_info = typo3_backend_utility::record::read_page_access(&utility, page_id, &clause)?;
    let title = typo3_backend_utility::record::get_record_title(
        &utility,
        "tt_content",
        &element,
        false,
        true,
    )?;
    let mut variables: Array = [
        ("record", Value::Array(element)),
        ("makeCopyChecked", Value::Bool(make_copy)),
        (
            "pageInfo",
            page_info
                .clone()
                .map(Value::Array)
                .unwrap_or(Value::Bool(false)),
        ),
        (
            "recordTitle",
            Value::from(typo3_backend_utility::record::crop_to_title_length(
                &utility, &title, 0,
            )),
        ),
    ]
    .into_iter()
    .collect();
    let Some(page_info) = page_info else {
        return Ok(variables);
    };
    let page_uid = get_int(&page_info, "uid");
    let in_web_mount = {
        let user = shell.scope.user.borrow();
        user.as_ref().expect("backend user").is_in_web_mount(
            &shell.scope.auth(),
            typo3_authentication::user::PageReference::Id(page_uid),
        )?
    };
    if in_web_mount.is_none() {
        return Ok(variables);
    }
    let page_title = typo3_backend_utility::record::get_record_title(
        &utility, "pages", &page_info, false, true,
    )?;
    let page_record: Array = [
        (
            "recordTooltip",
            Value::from(typo3_backend_utility::record::get_record_icon_alt_text(
                &utility, &page_info, "pages", false,
            )?),
        ),
        (
            "recordTitle",
            Value::from(typo3_backend_utility::record::crop_to_title_length(
                &utility,
                &page_title,
                0,
            )),
        ),
    ]
    .into_iter()
    .collect();
    variables.insert("pageRecord", Value::Array(page_record));
    let map = PositionMap {
        shell,
        kind: PositionMapKind::Moving {
            move_uid: uid,
            copy_mode: if make_copy { "copy" } else { "move" },
        },
        language,
    };
    variables.insert(
        "contentElementColumns",
        map.content_element_columns(page_id)?,
    );
    Ok(variables)
}

/// `ContentMovingPagePositionMap`.
pub(crate) struct PositionMap<'h, 's, 'a> {
    pub shell: &'h Shell<'s, 'a>,
    pub kind: PositionMapKind,
    pub language: i64,
}

/// `ContentMovingPagePositionMap` or `ContentCreationPagePositionMap`.
pub(crate) enum PositionMapKind {
    Moving {
        move_uid: i64,
        copy_mode: &'static str,
    },
    Creating {
        default_values: Array,
        save_and_close: bool,
        return_url: String,
    },
}

/// A column of `getColumnsConfiguration()`.
struct Column {
    title: String,
    col_pos: i64,
    restricted: bool,
}

impl PositionMap<'_, '_, '_> {
    fn icon(&self, identifier: &str) -> Result<String, Error> {
        self.shell
            .scope
            .backend
            .icon_factory
            .get_icon(identifier, IconSize::Small, None, None)
            .and_then(|icon| icon.render(None))
            .map_err(fluid_error)
    }

    /// `insertPositionIcon()`.
    fn insert_position_icon(
        &self,
        row: Option<&Array>,
        col_pos: i64,
        pid: i64,
    ) -> Result<String, Error> {
        let copy_mode = match &self.kind {
            PositionMapKind::Moving { copy_mode, .. } => *copy_mode,
            PositionMapKind::Creating {
                default_values,
                save_and_close,
                return_url,
            } => {
                return self.insert_creation_icon(
                    row,
                    col_pos,
                    pid,
                    default_values,
                    *save_and_close,
                    return_url,
                );
            }
        };
        let position = match row {
            Some(row) => format!("-{}", get_string(row, "uid")),
            None => pid.to_string(),
        };
        let attributes = vec![
            ("data-action".to_string(), "paste".to_string()),
            ("data-position".to_string(), position),
            ("data-colpos".to_string(), col_pos.to_string()),
        ];
        let label = htmlspecialchars(&self.shell.sl(&format!(
            "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:{}",
            if copy_mode == "move" {
                "moveElementToHere"
            } else {
                "copyElementToHere"
            }
        ))?);
        Ok(format!(
            "\n            <div class=\"page-position-action\">\n                <button class=\"btn btn-default\" title=\"{label}\" {}>\n                    {} <span class=\"t3js-button-label\">{label}</span>\n                </button>\n            </div>",
            typo3_backend_utility::php::implode_attributes(&attributes),
            self.icon("actions-arrow-left-alt")?
        ))
    }

    /// `ContentCreationPagePositionMap::insertPositionIcon()`: FormEngine (or `tce_db` for types
    /// created without a form) with the default values and the position.
    fn insert_creation_icon(
        &self,
        row: Option<&Array>,
        col_pos: i64,
        pid: i64,
        default_values: &Array,
        save_and_close: bool,
        return_url: &str,
    ) -> Result<String, Error> {
        let shell = self.shell;
        let target_pid = match row {
            Some(row) => -get_int(row, "uid"),
            None => pid,
        };
        let mut values = default_values.clone();
        let target = if save_and_close {
            values.insert("colPos", Value::Int(col_pos));
            values.insert("pid", Value::Int(target_pid));
            values.insert("sys_language_uid", Value::Int(self.language));
            let mut records = Array::new();
            records.insert(
                crate::new_content_element::unique_id("NEW").as_str(),
                Value::Array(values),
            );
            let data: Array = [("tt_content", Value::Array(records))]
                .into_iter()
                .collect();
            let parameters: Array = [
                ("data", Value::Array(data)),
                ("redirect", Value::from(return_url)),
            ]
            .into_iter()
            .collect();
            shell.uri("tce_db", &parameters)?
        } else {
            values.insert("colPos", Value::Int(col_pos));
            values.insert("sys_language_uid", Value::Int(self.language));
            let mut new = Array::new();
            new.insert(Key::Int(target_pid), Value::from("new"));
            let edit: Array = [("tt_content", Value::Array(new))].into_iter().collect();
            let defaults: Array = [("tt_content", Value::Array(values))].into_iter().collect();
            let parameters: Array = [
                ("edit", Value::Array(edit)),
                ("returnUrl", Value::from(return_url)),
                ("defVals", Value::Array(defaults)),
            ]
            .into_iter()
            .collect();
            shell.uri("record_edit", &parameters)?
        };
        let label = htmlspecialchars(&shell.sl(
            "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:insertNewRecordHere",
        )?);
        Ok(format!(
            "\n            <div class=\"page-position-action\">\n                <button type=\"button\" class=\"btn btn-default btn-sm\" data-target=\"{}\" title=\"{label}\">\n                    {} {label}\n                </button>\n            </div>",
            htmlspecialchars(&target),
            self.icon("actions-arrow-left-alt")?
        ))
    }

    /// `getRecordHeader()`.
    fn record_header(&self, row: &Array) -> Result<String, Error> {
        let utility = self.shell.utility();
        let icon = self
            .shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record("tt_content", row, IconSize::Small)
            .and_then(|icon| icon.render(None))
            .map_err(fluid_error)?;
        let move_uid = match &self.kind {
            PositionMapKind::Moving { move_uid, .. } => *move_uid,
            PositionMapKind::Creating { .. } => {
                return Ok(format!(
                    "\n            <div class=\"page-position-record\">\n                <span title=\"{}\">\n                    {icon}\n                    {}\n                </span>\n            </div>",
                    typo3_backend_utility::record::get_record_icon_alt_text(
                        &utility,
                        row,
                        "tt_content",
                        true
                    )?,
                    typo3_backend_utility::record::get_record_title(
                        &utility,
                        "tt_content",
                        row,
                        true,
                        true
                    )?,
                ));
            }
        };
        let moved = move_uid == get_int(row, "uid");
        Ok(format!(
            "\n            <div class=\"page-position-record\">\n                <span title=\"{}\">\n                    {icon}\n                    {}\n                    {}\n                    {}\n                </span>\n            </div>",
            typo3_backend_utility::record::get_record_icon_alt_text(
                &utility,
                row,
                "tt_content",
                true
            )?,
            if moved { "<strong>" } else { "" },
            typo3_backend_utility::record::get_record_title(
                &utility,
                "tt_content",
                row,
                true,
                true
            )?,
            if moved { "</strong>" } else { "" },
        ))
    }

    /// `getColumnsConfiguration()`.
    fn columns(&self, page: i64, cache: &BackendLayoutCache) -> Result<Vec<Column>, Error> {
        let layout = backend_layout_for_page(self.shell, cache, page)?;
        let mut columns: Vec<Column> = layout
            .used_columns()
            .iter()
            .map(|(col_pos, label)| Column {
                title: to_string(label),
                col_pos: to_int(&match col_pos {
                    Key::Int(i) => Value::Int(*i),
                    Key::String(s) => Value::String(s.clone()),
                }),
                restricted: false,
            })
            .collect();
        let utility = self.shell.utility();
        let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page)?;
        let shared = crate::php::path(&ts_config, &["mod.", "SHARED.", "colPos_list"])
            .map(to_string)
            .unwrap_or_default();
        let shared = shared.trim();
        if !shared.is_empty() {
            let active = typo3_backend_utility::php::int_explode(shared, false);
            if !columns.is_empty() && !active.is_empty() {
                for column in &mut columns {
                    if !active.contains(&column.col_pos) {
                        column.restricted = true;
                    }
                }
            }
        }
        Ok(columns)
    }

    /// `printContentElementColumns()`.
    pub(crate) fn content_element_columns(&self, pid: i64) -> Result<Value, Error> {
        let cache = BackendLayoutCache::default();
        let columns = self.columns(pid, &cache)?;
        let mut lines: Vec<(i64, Vec<String>)> = Vec::new();
        for column in &columns {
            if column.restricted {
                continue;
            }
            let mut restrictions = Restrictions::default();
            restrictions.add(Restriction::Deleted);
            let workspace = self
                .shell
                .scope
                .user
                .borrow()
                .as_ref()
                .map_or(0, |user| user.workspace.max(0));
            restrictions.add(Restriction::Workspace {
                workspace_id: workspace,
                include_all_versioned_records: false,
            });
            let mut query = self.shell.scope.database.query_builder(restrictions);
            let pid_parameter = query.create_named_parameter(pid);
            let col_pos = query.create_named_parameter(column.col_pos);
            let language = query.create_named_parameter(self.language);
            let conditions = [
                query.expr().eq("pid", &pid_parameter),
                query.expr().eq("colPos", &col_pos),
                query.expr().eq("sys_language_uid", &language),
            ];
            query
                .select_literal(vec!["*".into()])
                .from("tt_content", None);
            for condition in conditions {
                query.and_where(condition);
            }
            query.order_by("sorting", Order::Asc);
            let mut entries = vec![self.insert_position_icon(None, column.col_pos, pid)?];
            for row in query
                .fetch_all()
                .map_err(typo3_backend_utility::database_error)?
            {
                let row = typo3_authentication::row_to_array(&row);
                entries.push(self.record_header(&row)?);
                entries.push(self.insert_position_icon(Some(&row), column.col_pos, pid)?);
            }
            match lines
                .iter_mut()
                .find(|(position, _)| *position == column.col_pos)
            {
                Some(existing) => existing.1 = entries,
                None => lines.push((column.col_pos, entries)),
            }
        }
        Ok(Value::from(self.record_map(&lines, &columns, pid, &cache)?))
    }

    /// `printRecordMap()`.
    fn record_map(
        &self,
        lines: &[(i64, Vec<String>)],
        columns: &[Column],
        pid: i64,
        cache: &BackendLayoutCache,
    ) -> Result<String, Error> {
        let shell = self.shell;
        let utility = shell.utility();
        let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, pid)?;
        let hide_restricted =
            crate::php::path(&ts_config, &["mod.", "web_layout.", "hideRestrictedCols"])
                .is_some_and(Value::to_bool);
        let layout = backend_layout_for_page(shell, cache, pid)?;
        let list = |col_pos: i64| -> String {
            match lines.iter().find(|(position, _)| *position == col_pos) {
                Some((_, entries)) if !entries.is_empty() => format!(
                    "\n                                <ul>\n                                    {}\n                                </ul>",
                    entries
                        .iter()
                        .map(|line| format!("<li>{line}</li>"))
                        .collect::<Vec<_>>()
                        .join("\n")
                ),
                _ => String::new(),
            }
        };
        let no_access = htmlspecialchars(
            &shell
                .sl("LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:noAccess")?,
        );
        let Some(Value::Array(configuration)) =
            crate::php::path(&layout.structure, &["__config", "backend_layout."]).cloned()
        else {
            return Err(Error::unsupported(
                "position maps of pages without backend layout configuration",
            ));
        };
        let col_count = get_int(&configuration, "colCount");
        let row_count = get_int(&configuration, "rowCount");
        let mut table_rows = Vec::new();
        for row in 1..=row_count {
            let Some(Value::Array(row_config)) =
                crate::php::path(&configuration, &["rows.", &format!("{row}.")]).cloned()
            else {
                continue;
            };
            if row_config.is_empty() {
                continue;
            }
            let mut cells = Vec::new();
            for col in 1..=col_count {
                let Some(Value::Array(column_config)) =
                    crate::php::path(&row_config, &["columns.", &format!("{col}.")]).cloned()
                else {
                    continue;
                };
                if column_config.is_empty() {
                    continue;
                }
                let mut class = "col-nowrap col-min".to_string();
                let mut extra: Vec<(String, String)> = Vec::new();
                for span in ["colspan", "rowspan"] {
                    if let Some(value) = column_config.get(&Key::from(span)) {
                        extra.push((span.to_string(), to_string(value)));
                    }
                }
                let mut column_key = None;
                let mut column_title = String::new();
                let mut restricted = false;
                let mut unassigned = true;
                if let Some(col_pos) = column_config.get(&Key::from("colPos")) {
                    let key = to_int(col_pos);
                    column_key = Some(key);
                    for column in columns {
                        if column.col_pos == key {
                            column_title = format!(
                                "<strong>{}</strong>",
                                htmlspecialchars(&shell.sl(&column.title)?)
                            );
                            restricted = column.restricted;
                            unassigned = false;
                        }
                    }
                }
                let mut content = String::new();
                if restricted {
                    if hide_restricted {
                        class = "hidden".into();
                    } else {
                        content = format!(
                            "\n                                <p class=\"column-title\">\n                                    {column_title} <em>({no_access})</em>\n                                </p>"
                        );
                        class.push_str(" danger");
                    }
                } else if unassigned {
                    if hide_restricted {
                        class = "hidden".into();
                    } else {
                        let name = column_config
                            .get(&Key::from("name"))
                            .map(to_string)
                            .unwrap_or_default();
                        content = format!(
                            "\n{}<em>\n{}{}\n{} ({})\n{}</em>",
                            " ".repeat(32),
                            " ".repeat(36),
                            htmlspecialchars(&shell.sl(&name)?),
                            " ".repeat(36),
                            htmlspecialchars(&shell.sl(
                                "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:notAssigned"
                            )?),
                            " ".repeat(32)
                        );
                        class.push_str(" warning");
                    }
                } else {
                    content = format!("<p class=\"column-title\">{column_title}</p>");
                    if let Some(key) = column_key {
                        content.push_str(&list(key));
                    }
                }
                let mut attributes = vec![("class".to_string(), class)];
                attributes.extend(extra);
                cells.push(format!(
                    "<td {}>{content}</td>",
                    implode_attributes_keep(&attributes)
                ));
            }
            table_rows.push(format!("<tr>{}</tr>", cells.join("\n")));
        }
        let table_content = format!(
            "<colgroup>{}</colgroup><tbody>{}</tbody>",
            format!("<col span=\"1\" style=\"width: calc(100% / {col_count})\">")
                .repeat(col_count.max(0) as usize),
            table_rows.join("\n")
        );
        Ok(format!(
            "\n            <table class=\"page-position-grid\">\n                {table_content}\n            </table>"
        ))
    }
}

/// `GeneralUtility::implodeAttributes($attributes)`: values as they are, empty ones left out.
fn implode_attributes_keep(attributes: &[(String, String)]) -> String {
    attributes
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(name, value)| format!("{name}=\"{value}\""))
        .collect::<Vec<_>>()
        .join(" ")
}
