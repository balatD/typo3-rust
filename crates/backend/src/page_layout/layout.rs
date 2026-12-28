//! `PageLayoutController::createPageLayoutContext()` and `BackendLayoutRenderer::drawContent()`:
//! the grid of the backend layout in the "Layout" view, the language columns of the "Language
//! Comparison" view, and the unused content elements.

use std::rc::Rc;

use typo3_backend_utility::php::get_int;
use typo3_backend_utility::record::get_record;
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_php::{Array, Key, Value};

use super::context::{
    DrawingConfiguration, Runtime, content_records_of_column, flat_content_records,
    translation_data, unused_records,
};
use super::grid::{Column, Evaluated, Grid, Item, LanguageColumn, Row};
use super::record::Record;
use super::{Controller, PageViewMode};
use crate::Error;
use crate::page_context::create_from_request;
use crate::shell::Shell;
use crate::view::{fluid_error, value_string};

pub(crate) use super::context::PageLayoutContext;

/// `PageLayoutController::createPageLayoutContext()`.
pub(crate) fn create_page_layout_context(
    controller: &Controller<'_, '_, '_>,
) -> Result<PageLayoutContext, Error> {
    let runtime = Rc::new(Runtime::default());
    let page_context = Rc::new(controller.page_context.clone());
    let layout = super::backend_layout::backend_layout_for_page(
        controller.shell,
        &runtime.layouts,
        page_context.page_id,
    )?;
    let view_mode = controller.effective_view_mode()?;
    let mut drawing =
        DrawingConfiguration::create(&layout, &page_context.page_ts_config, view_mode);
    drawing.show_hidden = controller.show_hidden();
    drawing.selected_language_ids = if page_context.selected_language_ids.is_empty() {
        vec![0]
    } else {
        page_context.selected_language_ids.clone()
    };
    let site_languages =
        page_context
            .site
            .available_languages(controller.shell, true, page_context.page_id)?;
    let site_language = page_context
        .site
        .language(0)
        .or_else(|| page_context.site.all_languages().into_iter().next())
        .ok_or_else(|| Error::unsupported("sites without languages"))?;
    Ok(PageLayoutContext {
        page_context,
        backend_layout: layout,
        drawing,
        site_languages,
        site_language,
        localized_page_record: None,
        return_url: controller
            .shell
            .request
            .normalized_params
            .request_uri
            .clone(),
        runtime,
    })
}

/// `RenderContentElementPreviewViewHelper` of EXT:form: the preview of a content element outside of the page
/// module. Its links to the edit form return to the URI of the request.
pub(crate) fn content_element_preview(shell: &Shell<'_, '_>, uid: i64) -> Result<String, Error> {
    let utility = shell.utility();
    let row = get_record(&utility, "tt_content", &uid.into(), "*", "", true)?;
    let Some(row) = row.filter(|row| !row.is_empty()) else {
        return Ok(String::new());
    };
    let context = create_from_request(shell, get_int(&row, "pid"), None);
    let context = match context {
        Err(error @ Error::Unsupported(_)) => return Err(error),
        Err(_) => return Ok(String::new()),
        Ok(context) => context,
    };
    let controller = Controller {
        shell,
        page_context: &context,
        module_data: Array::new(),
        fal: std::cell::OnceCell::new(),
        content: std::cell::OnceCell::new(),
    };
    let context = create_page_layout_context(&controller)?;
    let column = Column {
        context: context.clone(),
        definition: Array::new(),
        items: Vec::new(),
    };
    let schema = utility.schema("tt_content").expect("tt_content schema");
    let record = Record::resolve(&schema, &context.runtime, "tt_content", &row)?;
    let item = Item {
        id: Ids::default().next(),
        context,
        column: column.info(),
        record,
        table: "tt_content".into(),
        translations: Default::default(),
    };
    super::preview::preview(&controller, &item)
}

/// A view of the backend templates that keeps the icon instances of the request; the context
/// is assigned before rendering, as the templates read it lazily.
fn create_view(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
) -> Result<typo3_fluid::TemplateView, Error> {
    let shell = controller.shell;
    let package = shell
        .request
        .route
        .as_ref()
        .map(|result| result.route.package_name.clone())
        .unwrap_or_default();
    let mut packages = vec!["typo3/cms-backend".to_string()];
    if !package.is_empty() && !packages.contains(&package) {
        packages.push(package);
    }
    let view =
        crate::view::create_backend_view_keeping_icons(shell, shell.renderer.clone(), &packages)?;
    let user = shell.scope.user.borrow();
    let user = user.as_ref().expect("backend user");
    let variables: Array = [
        (
            "hideRestrictedColumns",
            Value::Bool(context.drawing.hide_restricted_columns),
        ),
        (
            "allowEditContent",
            Value::Bool(user.check("tables_modify", "tt_content")),
        ),
        (
            "maxTitleLength",
            user.uc
                .get(&Key::from("titleLen"))
                .cloned()
                .unwrap_or(Value::Int(20)),
        ),
    ]
    .into_iter()
    .collect();
    view.assign_multiple(&variables).map_err(fluid_error)?;
    Ok(view)
}

fn allow_edit_content(controller: &Controller<'_, '_, '_>) -> bool {
    controller
        .shell
        .scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(|user| user.check("tables_modify", "tt_content"))
}

/// Numbers the items of a page layout.
#[derive(Default)]
struct Ids(std::cell::Cell<usize>);

impl Ids {
    fn next(&self) -> usize {
        let id = self.0.get();
        self.0.set(id + 1);
        id
    }
}

/// `BackendLayoutRenderer::getGridForPageLayoutContext()`.
fn grid_for_context(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
    ids: &Ids,
) -> Result<Grid, Error> {
    let language = if context.drawing.is_language_comparison_mode() {
        context.site_language.language_id
    } else {
        context.drawing.primary_language_id()
    };
    let utility = controller.shell.utility();
    let schema = utility.schema("tt_content").expect("tt_content schema");
    let mut grid = Grid {
        context: context.clone(),
        rows: Vec::new(),
    };
    for row in typo3_php::sort::ksort(&context.backend_layout.rows()).values() {
        let mut grid_row = Row::default();
        let Value::Array(row) = row else {
            grid.rows.push(grid_row);
            continue;
        };
        if let Some(Value::Array(columns)) = row.get(&Key::from("columns.")) {
            for definition in columns.values() {
                let definition = match definition {
                    Value::Array(definition) => definition.clone(),
                    _ => Array::new(),
                };
                let mut column = Column {
                    context: context.clone(),
                    definition,
                    items: Vec::new(),
                };
                if let Some(number) = column.number() {
                    for record in content_records_of_column(controller, context, number, language)?
                    {
                        let record =
                            Record::resolve(&schema, &context.runtime, "tt_content", &record)?;
                        column.items.push(Item {
                            id: ids.next(),
                            context: context.clone(),
                            column: column.info(),
                            record,
                            table: "tt_content".into(),
                            translations: Default::default(),
                        });
                    }
                }
                grid_row.add_column(column);
            }
        }
        grid.rows.push(grid_row);
    }
    Ok(grid)
}

/// `BackendLayoutRenderer::getLanguageColumnsForPageLayoutContext()`.
fn language_columns(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
    ids: &Ids,
) -> Result<Vec<(i64, LanguageColumn)>, Error> {
    let default_records = flat_content_records(controller, context, 0)?;
    let default_info = translation_data(controller, context, &default_records, 0)?;
    let mut default_column = LanguageColumn {
        context: context.clone(),
        grid: grid_for_context(controller, context, ids)?,
        translation_info: default_info,
    };
    let utility = controller.shell.utility();
    let schema = utility.schema("tt_content").expect("tt_content schema");
    let mut columns: Vec<(i64, LanguageColumn)> = Vec::new();
    for language in context.languages_to_show() {
        let language_id = language.language_id;
        if language_id <= 0 {
            continue;
        }
        let localized = context.clone_for_language(controller, &language)?;
        if localized.localized_page_record.is_none() {
            continue;
        }
        let records = flat_content_records(controller, context, language_id)?;
        let info = translation_data(controller, context, &records, language_id)?;
        let translated = flat_content_records(controller, context, language_id)?;
        if typo3_backend_utility::php::get_string(&info, "mode") == "connected" {
            for row in &mut default_column.grid.rows {
                for (_, column) in &mut row.columns {
                    let column_info = column.info();
                    for item in &mut column.items {
                        for translation in &translated {
                            if matches!(translation.get(&Key::from("l18n_parent")), Some(Value::Int(parent)) if *parent == item.record.uid())
                            {
                                let record = Record::resolve(
                                    &schema,
                                    &context.runtime,
                                    "tt_content",
                                    translation,
                                )?;
                                item.translations.insert(
                                    language_id,
                                    Item {
                                        id: ids.next(),
                                        context: localized.clone(),
                                        column: column_info.clone(),
                                        record,
                                        table: "tt_content".into(),
                                        translations: Default::default(),
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }
        let grid = grid_for_context(controller, &localized, ids)?;
        let column = LanguageColumn {
            context: localized,
            grid,
            translation_info: info,
        };
        match columns.iter_mut().find(|(id, _)| *id == language_id) {
            Some(entry) => entry.1 = column,
            None => columns.push((language_id, column)),
        }
    }
    let mut all = vec![(0, default_column)];
    for (id, column) in columns {
        if id != 0 {
            all.push((id, column));
        }
    }
    Ok(all)
}

/// `BackendLayoutRenderer::drawContent()`.
pub(crate) fn draw_content(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
) -> Result<String, Error> {
    let view = create_view(controller, context)?;
    let ids = Ids::default();
    let evaluated = Evaluated::default();
    let edit = allow_edit_content(controller);
    if context.drawing.is_language_comparison_mode() {
        let columns = language_columns(controller, context, &ids)?;
        evaluate_language_columns(controller, context, &columns, &evaluated, edit)?;
        let mut values = Array::new();
        for (id, column) in &columns {
            values.insert(
                Key::Int(*id),
                language_column_value(controller, column, &evaluated)?,
            );
        }
        view.assign("languageColumns", Value::Array(values))
            .map_err(fluid_error)?;
    } else {
        let mut grid_context = context.clone();
        let primary = context.drawing.primary_language_id();
        if primary > 0 {
            let language = context.site_language_by_id(primary)?;
            let localized = context.clone_for_language(controller, &language)?;
            if localized.localized_page_record.is_some() {
                grid_context = localized;
            }
        }
        let grid = grid_for_context(controller, &grid_context, &ids)?;
        for row in &grid.rows {
            for (_, column) in &row.columns {
                if column.is_active() || column.is_unused() {
                    for item in &column.items {
                        evaluated.item(controller, item, edit)?;
                    }
                }
            }
        }
        view.assign("grid", evaluated.grid(controller, &grid)?)
            .map_err(fluid_error)?;
        let count = grid.context.backend_layout.col_count();
        let columns: Array = (1..=count)
            .map(|index| (Key::Int(index), Value::Null))
            .collect();
        view.assign("gridColumns", Value::Array(columns))
            .map_err(fluid_error)?;
    }
    view.assign("context", context.to_fluid(controller)?)
        .map_err(fluid_error)?;
    let rendered = view
        .render(Some("PageLayout/PageLayout"))
        .map_err(fluid_error)?;
    let mut html = value_string(&rendered);
    html.push_str(&render_unused(controller, context, &ids)?);
    Ok(html)
}

/// `BackendLayoutRenderer::renderUnused()`.
fn render_unused(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
    ids: &Ids,
) -> Result<String, Error> {
    let view = create_view(controller, context)?;
    let unused = unused_records(controller, context)?;
    if unused.is_empty() {
        return Ok(String::new());
    }
    let shell = controller.shell;
    let layout = "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:";
    shell.flash_messages.enqueue(
        "core.template.flashMessages",
        FlashMessage {
            message: shell.sl(&format!("{layout}staleUnusedElementsWarning"))?,
            title: shell.sl(&format!("{layout}staleUnusedElementsWarningTitle"))?,
            severity: Severity::Warning,
            store_in_session: false,
        },
    );
    let utility = shell.utility();
    let schema = utility.schema("tt_content").expect("tt_content schema");
    let definition: Array = [("name", Value::from("unused"))].into_iter().collect();
    let mut column = Column {
        context: context.clone(),
        definition,
        items: Vec::new(),
    };
    for record in unused {
        let record = Record::resolve(&schema, &context.runtime, "tt_content", &record)?;
        column.items.push(Item {
            id: ids.next(),
            context: context.clone(),
            column: column.info(),
            record,
            table: "tt_content".into(),
            translations: Default::default(),
        });
    }
    let mut row = Row::default();
    row.add_column(column);
    let grid = Grid {
        context: context.clone(),
        rows: vec![row],
    };
    let evaluated = Evaluated::default();
    let edit = allow_edit_content(controller);
    for (_, column) in &grid.rows[0].columns {
        for item in &column.items {
            evaluated.item(controller, item, edit)?;
        }
    }
    view.assign("grid", evaluated.grid(controller, &grid)?)
        .map_err(fluid_error)?;
    view.assign("gridColumns", Value::Null)
        .map_err(fluid_error)?;
    view.assign("context", context.to_fluid(controller)?)
        .map_err(fluid_error)?;
    let rendered = view
        .render(Some("PageLayout/UnusedRecords"))
        .map_err(fluid_error)?;
    Ok(value_string(&rendered))
}

/// Evaluates the items in the order `PageLayout/LanguageColumns` renders them.
fn evaluate_language_columns(
    controller: &Controller<'_, '_, '_>,
    context: &PageLayoutContext,
    columns: &[(i64, LanguageColumn)],
    evaluated: &Evaluated,
    edit: bool,
) -> Result<(), Error> {
    let mode = |column: &LanguageColumn| {
        typo3_backend_utility::php::get_string(&column.translation_info, "mode")
    };
    let active: Vec<Value> = context.drawing.active_columns.values().cloned().collect();
    if context.has_multi_languages() {
        let has_connected = columns
            .iter()
            .any(|(id, column)| *id > 0 && mode(column) == "connected");
        let default = &columns[0].1;
        for number in &active {
            let Some(default_column) = default.grid.column(&Value::Int(crate::php::to_int(number)))
            else {
                continue;
            };
            if !default_column.items.is_empty() && has_connected {
                for (index, item) in default_column.items.iter().enumerate() {
                    evaluated.item(controller, item, edit)?;
                    for (id, column) in columns.iter().filter(|(id, _)| *id > 0) {
                        if mode(column) == "connected" {
                            if let Some(translation) = item.translations.get(id) {
                                evaluated.item(controller, translation, edit)?;
                            }
                        } else if index == 0
                            && let Some(language_column) =
                                column.grid.column(&Value::Int(crate::php::to_int(number)))
                        {
                            for item in &language_column.items {
                                evaluated.item(controller, item, edit)?;
                            }
                        }
                    }
                }
            } else {
                for item in &default_column.items {
                    evaluated.item(controller, item, edit)?;
                }
                for (_, column) in columns.iter().filter(|(id, _)| *id > 0) {
                    if mode(column) != "connected"
                        && let Some(language_column) =
                            column.grid.column(&Value::Int(crate::php::to_int(number)))
                    {
                        for item in &language_column.items {
                            evaluated.item(controller, item, edit)?;
                        }
                    }
                }
            }
        }
    } else {
        for number in &active {
            for (_, column) in columns {
                if column.grid.columns().is_empty() {
                    continue;
                }
                if let Some(grid_column) =
                    column.grid.column(&Value::Int(crate::php::to_int(number)))
                    && (grid_column.is_active() || grid_column.is_unused())
                {
                    for item in &grid_column.items {
                        evaluated.item(controller, item, edit)?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// `LanguageColumn` as `PageLayout/LanguageColumns` reads it.
fn language_column_value(
    controller: &Controller<'_, '_, '_>,
    column: &LanguageColumn,
    evaluated: &Evaluated,
) -> Result<Value, Error> {
    let shell = controller.shell;
    let context = &column.context;
    let page = context.page_record();
    let localized = context.localized_page_record.clone();
    let record = localized
        .clone()
        .filter(|record| !record.is_empty())
        .unwrap_or_else(|| page.clone());
    let page_record_uid = localized
        .as_ref()
        .and_then(|record| record.get(&Key::from("uid")).cloned())
        .or_else(|| page.get(&Key::from("uid")).cloned())
        .unwrap_or(Value::Null);
    let allow_edit_page = {
        let scope = shell.scope;
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        user.does_user_have_access(
            &scope.auth(),
            &page,
            typo3_authentication::Permission::PAGE_EDIT,
        )? && user.check("tables_modify", "pages")
            && user.check_language_access(context.site_language.language_id)
    };
    let preview_record = localized.clone().unwrap_or_else(|| page.clone());
    let preview_page_id = if get_int(&preview_record, "l10n_parent") > 0 {
        get_int(&preview_record, "l10n_parent")
    } else {
        get_int(&preview_record, "uid")
    };
    let allow_view_page = preview_page_id != 0
        && preview_record
            .get(&Key::from("doktype"))
            .is_some_and(|value| !value.is_null())
        && get_int(&preview_record, "t3ver_state") != 2
        && controller
            .is_previewable_doktype(preview_page_id, get_int(&preview_record, "doktype"))?;
    let mut preview_attributes = String::new();
    if allow_view_page {
        let uri = crate::preview::page_uri(
            shell.scope,
            preview_page_id,
            context.site_language.language_id,
        )?;
        if !uri.is_empty() {
            shell
                .renderer
                .borrow_mut()
                .load_java_script_module("@typo3/backend/action-dispatcher.js")
                .map_err(crate::page::page_renderer_error)?;
            let arguments: Array = [
                Value::from(uri),
                Value::Null,
                Value::from("newTYPO3frontendWindow"),
            ]
            .into_iter()
            .collect();
            preview_attributes = format!(
                " {}",
                typo3_backend_utility::php::implode_attributes(&[
                    (
                        "data-dispatch-action".to_string(),
                        "TYPO3.WindowManager.localOpen".to_string()
                    ),
                    (
                        "data-dispatch-args".to_string(),
                        crate::shell::json(&Value::Array(arguments), 0)
                    ),
                ])
            );
        }
    }
    let mut pages = Array::new();
    pages.insert(Key::Int(crate::php::to_int(&page_record_uid)), "edit");
    let mut override_values = Array::new();
    let mut override_pages = Array::new();
    override_pages.insert("sys_language_uid", context.site_language.language_id);
    override_values.insert("pages", Value::Array(override_pages));
    let parameters: Array = [
        (
            "edit",
            Value::Array([("pages", Value::Array(pages))].into_iter().collect()),
        ),
        ("module", Value::from("web_layout")),
        ("returnUrl", Value::from(context.return_url.as_str())),
        ("overrideVals", Value::Array(override_values)),
    ]
    .into_iter()
    .collect();
    let values: Array = [
        ("context", context.to_fluid(controller)?),
        ("grid", evaluated.grid(controller, &column.grid)?),
        (
            "translationData",
            Value::Array(column.translation_info.clone()),
        ),
        ("pageRecordUid", page_record_uid),
        ("allowEditPage", Value::Bool(allow_edit_page)),
        (
            "recordIdentity",
            Value::from(crate::template::record_identity(
                shell, "pages", &record, true,
            )?),
        ),
        ("allowViewPage", Value::Bool(allow_view_page)),
        ("previewUrlAttributes", Value::from(preview_attributes)),
        (
            "pageEditUrl",
            Value::from(shell.uri("record_edit_contextual", &parameters)?),
        ),
        (
            "fullPageEditUrl",
            Value::from(shell.uri("record_edit", &parameters)?),
        ),
    ]
    .into_iter()
    .collect();
    Ok(Value::Array(values))
}

impl PageLayoutContext {
    /// The context as `PageLayout/PageModule` reads it.
    pub fn to_module_fluid(&self) -> Value {
        let comparison = self.drawing.view_mode == PageViewMode::LanguageComparisonView;
        let drawing: Array = [("languageComparisonMode", Value::Bool(comparison))]
            .into_iter()
            .collect();
        Value::Array(
            [("drawingConfiguration", Value::Array(drawing))]
                .into_iter()
                .collect(),
        )
    }
}
