//! The grid of the page layout: `Grid`, `GridRow`, `GridColumn`, `GridColumnItem` and
//! `LanguageColumn`, and their values as the templates read them. Getters with side effects
//! (record icons share their instances and titles, previews resolve relations into the identity
//! map) are evaluated in the order the templates evaluate them.

use std::cell::RefCell;
use std::collections::HashMap;

use indexmap::IndexMap;
use typo3_authentication::Permission;
use typo3_backend_utility::php::{get, get_int, get_string, sprintf};
use typo3_fluid_typo3::icon::IconSize;
use typo3_php::{Array, Key, Value};

use super::Controller;
use super::context::PageLayoutContext;
use super::record::Record;
use crate::Error;
use crate::php::{to_int, to_string};
use crate::view::fluid_error;

/// The column an item belongs to (`GridColumnItem::getColumn()`).
#[derive(Clone)]
pub(crate) struct ColumnInfo {
    pub number: Option<i64>,
    pub name: String,
    pub context: PageLayoutContext,
}

/// `GridColumnItem`.
#[derive(Clone)]
pub(crate) struct Item {
    pub id: usize,
    pub context: PageLayoutContext,
    pub column: ColumnInfo,
    pub record: Record,
    pub table: String,
    pub translations: IndexMap<i64, Item>,
}

/// `GridColumn`.
#[derive(Clone)]
pub(crate) struct Column {
    pub context: PageLayoutContext,
    pub definition: Array,
    pub items: Vec<Item>,
}

/// `GridRow`: the columns by colPos (`''` for columns without colPos).
#[derive(Clone, Default)]
pub(crate) struct Row {
    pub columns: Vec<(Key, Column)>,
}

impl Row {
    /// `addColumn()`: a later column with the same key replaces the earlier one in its place.
    pub fn add_column(&mut self, column: Column) {
        let key = match column.number() {
            Some(number) => Key::Int(number),
            None => Key::String(Vec::new()),
        };
        match self
            .columns
            .iter_mut()
            .find(|(existing, _)| *existing == key)
        {
            Some(entry) => entry.1 = column,
            None => self.columns.push((key, column)),
        }
    }
}

/// `Grid`.
#[derive(Clone)]
pub(crate) struct Grid {
    pub context: PageLayoutContext,
    pub rows: Vec<Row>,
}

impl Grid {
    /// `getColumns()`: the columns of all rows, the first of a colPos wins.
    pub fn columns(&self) -> Vec<(Key, &Column)> {
        let mut columns: Vec<(Key, &Column)> = Vec::new();
        for row in &self.rows {
            for (key, column) in &row.columns {
                if !columns.iter().any(|(existing, _)| existing == key) {
                    columns.push((key.clone(), column));
                }
            }
        }
        columns
    }

    /// `getColumns()[$columnNumber]`.
    pub fn column(&self, number: &Value) -> Option<&Column> {
        let key = match number {
            Value::Int(i) => Key::Int(*i),
            other => Key::from_bytes(to_string(other).as_bytes()),
        };
        self.columns()
            .into_iter()
            .find(|(existing, _)| *existing == key)
            .map(|(_, column)| column)
    }
}

/// `LanguageColumn`.
#[derive(Clone)]
pub(crate) struct LanguageColumn {
    pub context: PageLayoutContext,
    pub grid: Grid,
    pub translation_info: Array,
}

impl Column {
    pub fn number(&self) -> Option<i64> {
        self.definition
            .get(&Key::from("colPos"))
            .filter(|value| !value.is_null())
            .map(to_int)
    }

    pub fn name(&self) -> String {
        self.definition
            .get(&Key::from("name"))
            .filter(|value| !value.is_null())
            .map(to_string)
            .unwrap_or_else(|| "default".into())
    }

    pub fn info(&self) -> ColumnInfo {
        ColumnInfo {
            number: self.number(),
            name: self.name(),
            context: self.context.clone(),
        }
    }

    /// `isActive()`.
    pub fn is_active(&self) -> bool {
        self.number()
            .is_some_and(|number| self.context.drawing.is_active_column(number))
    }

    /// `isUnused()`.
    pub fn is_unused(&self) -> bool {
        self.name() == "unused" && self.number().is_none()
    }

    /// `isUnassigned()`.
    pub fn is_unassigned(&self) -> bool {
        self.name() != "unused" && self.number().is_none()
    }
}

/// Whether the page is locked for editing (`pages` `editlock`).
fn page_edit_locked(controller: &Controller<'_, '_, '_>, page: &Array) -> bool {
    let utility = controller.shell.utility();
    let schema = utility.schema("pages").expect("pages schema");
    schema
        .edit_lock_field()
        .is_some_and(|field| get(page, &field).is_some_and(Value::to_bool))
}

fn user<R>(
    controller: &Controller<'_, '_, '_>,
    f: impl FnOnce(&typo3_authentication::BackendUser) -> R,
) -> R {
    let user = controller.shell.scope.user.borrow();
    f(user.as_ref().expect("backend user"))
}

fn has_access(
    controller: &Controller<'_, '_, '_>,
    page: &Array,
    permission: i64,
) -> Result<bool, Error> {
    let scope = controller.shell.scope;
    let user = scope.user.borrow();
    user.as_ref()
        .expect("backend user")
        .does_user_have_access(&scope.auth(), page, permission)
}

/// `GridColumn::isContentEditable()` of a column.
pub(crate) fn column_content_editable(
    controller: &Controller<'_, '_, '_>,
    column: &ColumnInfo,
) -> Result<bool, Error> {
    if column.name == "unused" || column.number.is_none() {
        return Ok(false);
    }
    if user(controller, |user| user.is_admin()) {
        return Ok(true);
    }
    let page = column.context.page_record();
    Ok(has_access(controller, &page, Permission::CONTENT_EDIT)?
        && user(controller, |user| {
            user.check_language_access(column.context.site_language.language_id)
        })
        && !page_edit_locked(controller, &page))
}

impl Item {
    /// `getRecordType()`.
    pub fn record_type(&self) -> String {
        self.record.record_type.clone().unwrap_or_default()
    }

    /// `getRow()`.
    pub fn row(&self) -> &Array {
        &self.record.row
    }

    fn schema(
        &self,
        controller: &Controller<'_, '_, '_>,
    ) -> std::rc::Rc<typo3_backend_utility::TcaSchema> {
        controller
            .shell
            .utility()
            .schema(&self.table)
            .expect("schema of a content record")
    }

    /// `isDisabled()`.
    pub fn is_disabled(&self, controller: &Controller<'_, '_, '_>) -> bool {
        let schema = self.schema(controller);
        let now = controller.shell.scope.globals.exec_time;
        let row = self.row();
        schema
            .disabled_field()
            .is_some_and(|field| get(row, &field).is_some_and(Value::to_bool))
            || schema
                .start_time_field()
                .is_some_and(|field| get(row, &field).map(to_int).unwrap_or(0) > now)
            || schema.end_time_field().is_some_and(|field| {
                let end = get(row, &field).cloned().unwrap_or(Value::Int(0));
                !matches!(end, Value::Int(0)) && to_int(&end) < now
            })
    }

    /// `getTypeColumn()`.
    fn type_column(&self, controller: &Controller<'_, '_, '_>) -> String {
        let schema = self.schema(controller);
        if schema.supports_sub_schema() && !schema.type_is_foreign_pointer() {
            schema.type_field().unwrap_or_default()
        } else {
            String::new()
        }
    }

    /// `getContentTypeLabel()`.
    pub fn content_type_label(&self, controller: &Controller<'_, '_, '_>) -> Result<String, Error> {
        let record_type = self.record_type();
        if record_type.is_empty() {
            return Ok(String::new());
        }
        let labels = content_type_labels(controller)?;
        let mut label = labels.get(&record_type).cloned().unwrap_or_default();
        if label.is_empty() {
            let utility = controller.shell.utility();
            let type_column = self.type_column(controller);
            let ts_config =
                typo3_backend_utility::tsconfig::pages_ts_config(&utility, self.record.pid())?;
            let column_ts_config = match crate::php::path(
                &ts_config,
                &[
                    "TCEFORM.",
                    &format!("{}.", self.table),
                    &format!("{type_column}."),
                ],
            ) {
                Some(Value::Array(config)) => config.clone(),
                _ => Array::new(),
            };
            let item = typo3_backend_utility::processed_value::label_for_field_value(
                &utility,
                &self.table,
                &type_column,
                &record_type,
                self.row(),
                &column_ts_config,
            )?;
            label = controller.shell.sl(&item)?;
        }
        Ok(label)
    }

    /// `getWrapperClassName()`.
    fn wrapper_class_name(&self, controller: &Controller<'_, '_, '_>) -> Result<String, Error> {
        let mut classes = Vec::new();
        if self.is_disabled(controller) {
            classes.push("t3-page-ce-hidden t3js-hidden-record");
        }
        if self.is_inconsistent_language(controller)?
            || !super::backend_layout::is_ctype_allowed_in_col_pos_by_page(
                controller.shell,
                &self.context.runtime.layouts,
                &self.record_type(),
                self.column.number.unwrap_or(0),
                self.record.pid(),
            )?
        {
            classes.push("t3-page-ce-warning");
        }
        Ok(classes.join(" "))
    }

    /// `getSiteLanguage()`.
    fn site_language(
        &self,
        controller: &Controller<'_, '_, '_>,
    ) -> Result<crate::page_context::Language, Error> {
        let schema = self.schema(controller);
        let field = schema.language_field().unwrap_or_default();
        self.context
            .site_language_by_id(get(self.row(), &field).map(to_int).unwrap_or(0))
    }

    /// `isInconsistentLanguage()`.
    fn is_inconsistent_language(&self, controller: &Controller<'_, '_, '_>) -> Result<bool, Error> {
        if self.context.drawing.allow_inconsistent_language_handling {
            return Ok(false);
        }
        if self.site_language(controller)?.language_id == 0 {
            return Ok(false);
        }
        if self.context.language_mode_identifier(controller)? != "mixed" {
            return Ok(false);
        }
        let schema = self.schema(controller);
        let pointer = schema
            .translation_origin_pointer_field()
            .unwrap_or_default();
        Ok(get(self.row(), &pointer).map(to_int).unwrap_or(0) == 0)
    }

    /// `getIcons()`.
    fn icons(&self, controller: &Controller<'_, '_, '_>) -> Result<String, Error> {
        let utility = controller.shell.utility();
        let row = self.row();
        let icon = controller
            .shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record(&self.table, row, IconSize::Small)
            .map_err(fluid_error)?;
        let title = typo3_backend_utility::record::get_record_icon_alt_text(
            &utility,
            row,
            &self.table,
            false,
        )?;
        icon.set_title(Some(&title));
        let mut rendered = icon.render(None).map_err(fluid_error)?;
        if typo3_backend_utility::access::check_record_edit_access(
            &utility,
            &self.table,
            row,
            false,
            false,
        )?
        .is_allowed
        {
            rendered = typo3_backend_utility::record::wrap_click_menu_on_icon(
                &utility,
                &rendered,
                &self.table,
                &Value::Int(self.record.uid()),
                "",
                None,
            )?;
        }
        if let Some(message) = typo3_backend_utility::record::is_record_locked(
            &utility,
            &self.table,
            self.record.uid(),
        )? {
            let lock = controller
                .shell
                .scope
                .backend
                .icon_factory
                .get_icon(
                    "status-user-backend",
                    IconSize::Small,
                    Some("overlay-edit"),
                    None,
                )
                .map_err(fluid_error)?
                .render(None)
                .map_err(fluid_error)?;
            rendered = format!(
                "{rendered} <a href=\"#\" title=\"{}\">{lock}</a>",
                crate::php::htmlspecialchars(&message)
            );
        }
        Ok(rendered)
    }

    /// `isEditable()`.
    fn is_editable(&self, controller: &Controller<'_, '_, '_>) -> Result<bool, Error> {
        if user(controller, |user| user.is_admin()) {
            return Ok(true);
        }
        let utility = controller.shell.utility();
        let page = self.context.page_record();
        Ok(has_access(controller, &page, Permission::CONTENT_EDIT)?
            && typo3_backend_utility::access::check_record_edit_access(
                &utility,
                &self.table,
                self.row(),
                false,
                false,
            )?
            .is_allowed
            && !page_edit_locked(controller, &page))
    }

    /// `isDragAndDropAllowed()`.
    fn is_drag_and_drop_allowed(&self, controller: &Controller<'_, '_, '_>) -> Result<bool, Error> {
        let schema = self.schema(controller);
        let pointer = schema
            .translation_origin_pointer_field()
            .unwrap_or_default();
        if get(self.row(), &pointer).map(to_int).unwrap_or(0) != 0 {
            return Ok(false);
        }
        if user(controller, |user| user.is_admin()) {
            return Ok(true);
        }
        let page = self.context.page_record();
        let edit_lock = schema.edit_lock_field().unwrap_or_default();
        let utility = controller.shell.utility();
        Ok(!get(self.row(), &edit_lock).is_some_and(Value::to_bool)
            && !page_edit_locked(controller, &page)
            && has_access(controller, &page, Permission::CONTENT_EDIT)?
            && typo3_backend_utility::access::check_auth_mode(
                &utility,
                &self.table,
                &self.type_column(controller),
                &self.record_type(),
            ))
    }

    /// `getEditUrl()` and `getContextualEditUrl()`.
    fn edit_urls(&self, controller: &Controller<'_, '_, '_>) -> Result<(String, String), Error> {
        let anchor = format!("#element-{}-{}", self.table, self.record.uid());
        let parameters = super::preview::edit_parameters(
            &self.table,
            self.record.uid(),
            Some("web_layout"),
            &format!("{}{anchor}", self.context.return_url),
        );
        Ok((
            format!(
                "{}{anchor}",
                controller.shell.uri("record_edit", &parameters)?
            ),
            controller
                .shell
                .uri("record_edit_contextual", &parameters)?,
        ))
    }

    fn disabled_field(&self, controller: &Controller<'_, '_, '_>) -> Option<String> {
        self.schema(controller).disabled_field()
    }

    /// `isVisibilityToggling()`.
    fn is_visibility_toggling(&self, controller: &Controller<'_, '_, '_>) -> Result<bool, Error> {
        let Some(field_name) = self
            .disabled_field(controller)
            .filter(|name| !name.is_empty() && name != "0")
        else {
            return Ok(false);
        };
        let schema = self.schema(controller);
        let Some(field) = schema.field(&field_name) else {
            return Ok(false);
        };
        // SynchronizedTranslationField::isSynchronized()
        let synchronized = if schema.is_language_aware() {
            let pointer = schema
                .translation_origin_pointer_field()
                .unwrap_or_default();
            if get(self.row(), &pointer).map(to_int).unwrap_or(0) <= 0 {
                false
            } else if get_string(&field.definition, "l10n_mode") == "exclude" {
                true
            } else if crate::php::path(
                &field.configuration,
                &["behaviour", "allowLanguageSynchronization"],
            )
            .is_some_and(Value::to_bool)
            {
                return Err(Error::unsupported("synchronized translation fields"));
            } else {
                false
            }
        } else {
            false
        };
        Ok(!synchronized
            && (!field.supports_access_control()
                || user(controller, |user| {
                    user.check(
                        "non_exclude_fields",
                        &format!("{}:{field_name}", self.table),
                    )
                })))
    }

    /// `isDelible()`.
    fn is_delible(&self, controller: &Controller<'_, '_, '_>) -> Result<bool, Error> {
        if !has_access(
            controller,
            &self.context.page_record(),
            Permission::CONTENT_EDIT,
        )? {
            return Ok(false);
        }
        let ts_config = controller.shell.ts_config()?;
        let disabled = crate::php::path(&ts_config, &["options.", "disableDelete.", &self.table])
            .or_else(|| crate::php::path(&ts_config, &["options.", "disableDelete"]));
        Ok(!disabled.is_some_and(Value::to_bool))
    }

    /// `getDeleteMessage()`.
    fn delete_message(&self, controller: &Controller<'_, '_, '_>) -> Result<String, Error> {
        let shell = controller.shell;
        let utility = shell.utility();
        let title = typo3_backend_utility::record::get_record_title(
            &utility,
            &self.table,
            self.row(),
            false,
            true,
        )?;
        let mut info = typo3_backend_utility::record::crop_to_title_length(&utility, &title, 0);
        if utility.shall_display_debug_information() {
            info.push_str(&format!(" [{}:{}]", self.table, self.record.uid()));
        }
        let references = typo3_backend_utility::record::reference_count(
            &utility,
            &self.table,
            self.record.uid(),
        )?;
        let mut message = String::new();
        if references != 0 {
            message = sprintf(
                &format!("\n{}", shell.sl("core.core:labels.referencesToRecord")?),
                &[&references.to_string()],
            );
        }
        let translations = record_translation_count(controller, &self.table, &self.record)?;
        if translations > 0 {
            message.push_str(&format!(
                "\n{}",
                sprintf(
                    &shell.sl("core.core:labels.translationsOfRecord")?,
                    &[&translations.to_string()]
                )
            ));
        }
        Ok(format!(
            "{}{message}",
            sprintf(
                &shell.sl(
                    "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:deleteWarning"
                )?,
                &[info.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])]
            )
        ))
    }

    /// `getDeleteUrl()`.
    fn delete_url(&self, controller: &Controller<'_, '_, '_>) -> Result<String, Error> {
        let mut command = Array::new();
        command.insert("delete", 1);
        let mut records = Array::new();
        records.insert(Key::Int(self.record.uid()), Value::Array(command));
        let mut tables = Array::new();
        tables.insert(self.table.as_str(), Value::Array(records));
        let parameters: Array = [
            ("cmd", Value::Array(tables)),
            ("redirect", Value::from(self.context.return_url.as_str())),
        ]
        .into_iter()
        .collect();
        controller.shell.uri("tce_db", &parameters)
    }

    /// `getNewContentAfterUrl()`.
    fn new_content_after_url(&self, controller: &Controller<'_, '_, '_>) -> Result<String, Error> {
        let parameters: Array = [
            ("id", Value::Int(self.context.page_id())),
            (
                "sys_language_uid",
                Value::Int(self.context.site_language.language_id),
            ),
            ("colPos", self.column.number.map_or(Value::Null, Value::Int)),
            ("uid_pid", Value::Int(-self.record.uid())),
            ("returnUrl", Value::from(self.context.return_url.as_str())),
        ]
        .into_iter()
        .collect();
        controller
            .shell
            .uri("new_content_element_wizard", &parameters)
    }

    /// The values of the item in the order `PageLayout/Record` reads them.
    fn evaluate(
        &self,
        controller: &Controller<'_, '_, '_>,
        allow_edit_content: bool,
    ) -> Result<Array, Error> {
        let mut values = Array::new();
        values.insert("table", self.table.as_str());
        values.insert("record", self.record.to_fluid());
        values.insert("context", self.context.to_fluid(controller)?);
        values.insert("disabled", self.is_disabled(controller));
        values.insert("wrapperClassName", self.wrapper_class_name(controller)?);
        values.insert("contentTypeLabel", self.content_type_label(controller)?);
        if allow_edit_content {
            values.insert(
                "dragAndDropAllowed",
                self.is_drag_and_drop_allowed(controller)?,
            );
        }
        values.insert("icons", self.icons(controller)?);
        values.insert(
            "siteLanguage",
            Value::Array(self.site_language(controller)?.to_array()),
        );
        let editable = self.is_editable(controller)?;
        values.insert("editable", editable);
        if editable && allow_edit_content {
            let (edit_url, contextual_edit_url) = self.edit_urls(controller)?;
            values.insert("contextualEditUrl", contextual_edit_url);
            values.insert("editUrl", edit_url);
            let toggling = self.is_visibility_toggling(controller)?;
            values.insert("visibilityToggling", toggling);
            if toggling {
                let field = self.disabled_field(controller).unwrap_or_default();
                let hidden = get(self.row(), &field).is_some_and(Value::to_bool);
                let layout = "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:";
                values.insert(
                    "visibilityToggleTitle",
                    controller.shell.sl(&format!(
                        "{layout}{}",
                        if hidden { "unHide" } else { "hide" }
                    ))?,
                );
                values.insert(
                    "visibilityToggleIconName",
                    if hidden { "unhide" } else { "hide" },
                );
            }
            let delible = self.is_delible(controller)?;
            values.insert("delible", delible);
            if delible {
                values.insert("deleteUrl", self.delete_url(controller)?);
                values.insert("deleteMessage", self.delete_message(controller)?);
            }
        }
        values.insert("preview", super::preview::preview(controller, self)?);
        values.insert("footerInfo", super::preview::footer(controller, self)?);
        values.insert(
            "inconsistentLanguage",
            self.is_inconsistent_language(controller)?,
        );
        let column_editable = column_content_editable(controller, &self.column)?;
        let column: Array = [("contentEditable", Value::Bool(column_editable))]
            .into_iter()
            .collect();
        values.insert("column", Value::Array(column));
        if allow_edit_content && column_editable {
            values.insert(
                "newContentAfterUrl",
                self.new_content_after_url(controller)?,
            );
        }
        Ok(values)
    }
}

/// `LocalizationRepository::getRecordTranslations($table, $record)`: the number of translations.
fn record_translation_count(
    controller: &Controller<'_, '_, '_>,
    table: &str,
    record: &Record,
) -> Result<usize, Error> {
    let utility = controller.shell.utility();
    let Some(schema) = utility.schema(table) else {
        return Ok(0);
    };
    let (Some(language_field), Some(pointer_field)) = (
        schema.language_field(),
        schema.translation_origin_pointer_field(),
    ) else {
        return Ok(0);
    };
    if record.uid() == 0 {
        return Ok(0);
    }
    let mut restrictions = typo3_database::Restrictions::default();
    restrictions.add(typo3_database::Restriction::Deleted);
    restrictions.add(typo3_database::Restriction::Workspace {
        workspace_id: 0,
        include_all_versioned_records: false,
    });
    let mut query = controller.shell.scope.database.query_builder(restrictions);
    let uid = query.create_named_parameter(record.uid());
    let expression = query.expr();
    let parent = match schema.translation_source_field() {
        Some(source) => {
            let zero = query.create_named_parameter(0);
            let expression = query.expr();
            expression.or(vec![
                expression.eq(&source, &uid),
                expression.and(vec![
                    expression.eq(&source, &zero),
                    expression.eq(&pointer_field, &uid),
                ]),
            ])
        }
        None => expression.eq(&pointer_field, &uid),
    };
    let zero = query.create_named_parameter(0);
    let language = query.expr().gt(&language_field, &zero);
    let pid = query.create_named_parameter(record.pid());
    let page = query.expr().eq("pid", &pid);
    query
        .select(&["*"])
        .from(table, None)
        .and_where(parent)
        .and_where(language)
        .and_where(page);
    let mut languages: Vec<i64> = Vec::new();
    for row in query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?
    {
        let row = typo3_authentication::row_to_array(&row);
        if get_int(&row, "t3ver_state") == 2 {
            continue;
        }
        let language = get_int(&row, &language_field);
        if !languages.contains(&language) {
            languages.push(language);
        }
    }
    Ok(languages.len())
}

/// `PageLayoutContext::getContentTypeLabels()`: the translated labels of the CType items.
fn content_type_labels(
    controller: &Controller<'_, '_, '_>,
) -> Result<HashMap<String, String>, Error> {
    let utility = controller.shell.utility();
    let schema = utility.schema("tt_content").expect("tt_content schema");
    let mut labels = HashMap::new();
    if schema.supports_sub_schema() {
        if schema.type_is_foreign_pointer() {
            return Err(Error::unsupported("content types from foreign records"));
        }
        let field = schema.type_field().unwrap_or_default();
        if let Some(field) = schema.field(&field)
            && let Some(Value::Array(items)) = field.configuration.get(&Key::from("items"))
        {
            for item in items.values() {
                if let Value::Array(item) = item {
                    let value = get(item, "value").map(to_string).unwrap_or_default();
                    labels.insert(value, controller.shell.sl(&get_string(item, "label"))?);
                }
            }
        }
    }
    Ok(labels)
}

/// The evaluated values of the items, by item id.
#[derive(Default)]
pub(crate) struct Evaluated {
    values: RefCell<HashMap<usize, Value>>,
}

impl Evaluated {
    /// Evaluates an item (once).
    pub fn item(
        &self,
        controller: &Controller<'_, '_, '_>,
        item: &Item,
        allow_edit_content: bool,
    ) -> Result<(), Error> {
        if self.values.borrow().contains_key(&item.id) {
            return Ok(());
        }
        let values = item.evaluate(controller, allow_edit_content)?;
        self.values
            .borrow_mut()
            .insert(item.id, Value::Array(values));
        Ok(())
    }

    /// The value of an item; items the templates do not render are only counted.
    fn value(&self, item: &Item) -> Value {
        let mut value = match self.values.borrow().get(&item.id) {
            Some(Value::Array(values)) => values.clone(),
            _ => [
                ("table", Value::from(item.table.as_str())),
                ("record", item.record.to_fluid()),
            ]
            .into_iter()
            .collect(),
        };
        let mut translations = Array::new();
        for (language, translation) in &item.translations {
            translations.insert(Key::Int(*language), self.value(translation));
        }
        value.insert("translations", Value::Array(translations));
        Value::Array(value)
    }

    /// `GridColumn` as the templates read it.
    pub fn column(
        &self,
        controller: &Controller<'_, '_, '_>,
        column: &Column,
    ) -> Result<Value, Error> {
        let shell = controller.shell;
        let context = &column.context;
        let number = column.number();
        let mut items = Array::new();
        for item in &column.items {
            items.push(self.value(item));
        }
        let configuration = match number {
            Some(number) => {
                super::backend_layout::col_pos_configuration(&context.backend_layout, number)
            }
            None => Array::new(),
        };
        let mut title = String::new();
        for (key, name) in context.backend_layout.used_columns().iter() {
            if matches!(key, Key::Int(colpos) if Some(*colpos) == number) {
                title = shell.sl(&to_string(name))?;
            }
        }
        let layout = "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:";
        let name = column.name();
        let identifier = column
            .definition
            .get(&Key::from("identifier"))
            .filter(|value| !value.is_null())
            .map(to_string);
        let page = context.page_record();
        let edit_url = if column.items.is_empty()
            || !has_access(controller, &page, Permission::CONTENT_EDIT)?
            || !user(controller, |user| {
                user.check_language_access(context.site_language.language_id)
            }) {
            Value::Null
        } else {
            let uids: Vec<String> = column
                .items
                .iter()
                .map(|item| item.record.uid().to_string())
                .collect();
            let mut records = Array::new();
            records.insert(Key::from_bytes(uids.join(",").as_bytes()), "edit");
            let mut tables = Array::new();
            tables.insert("tt_content", Value::Array(records));
            let parameters: Array = [
                ("edit", Value::Array(tables)),
                ("module", Value::from("web_layout")),
                ("returnUrl", Value::from(context.return_url.as_str())),
            ]
            .into_iter()
            .collect();
            Value::from(shell.uri("record_edit", &parameters)?)
        };
        let new_content_url = {
            let parameters: Array = [
                ("id", Value::Int(context.page_id())),
                (
                    "sys_language_uid",
                    Value::Int(context.site_language.language_id),
                ),
                ("colPos", number.map_or(Value::Null, Value::Int)),
                ("uid_pid", Value::Int(context.page_id())),
                ("returnUrl", Value::from(context.return_url.as_str())),
            ]
            .into_iter()
            .collect();
            shell.uri("new_content_element_wizard", &parameters)?
        };
        let slide_mode = match column
            .definition
            .get(&Key::from("slideMode"))
            .map(to_string)
            .as_deref()
        {
            Some("slide") => "slide",
            Some("collect") => "collect",
            Some("collectReverse") => "collectReverse",
            _ => "none",
        };
        let comparison = context.drawing.is_language_comparison_mode();
        let span = |name: &str| {
            if comparison {
                1
            } else {
                column
                    .definition
                    .get(&Key::from(name))
                    .map(to_int)
                    .unwrap_or(1)
            }
        };
        let identifier_cleaned = identifier
            .clone()
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect::<String>()
            .to_lowercase();
        let values: Array = [
            ("columnNumber", number.map_or(Value::Null, Value::Int)),
            ("columnName", Value::from(name.as_str())),
            ("unused", Value::Bool(column.is_unused())),
            ("unassigned", Value::Bool(column.is_unassigned())),
            ("active", Value::Bool(column.is_active())),
            ("identifier", identifier.map_or(Value::Null, Value::from)),
            ("identifierCleaned", Value::from(identifier_cleaned)),
            ("colSpan", Value::Int(span("colspan"))),
            ("rowSpan", Value::Int(span("rowspan"))),
            ("context", context.to_fluid(controller)?),
            (
                "allowedContentTypes",
                Value::from(
                    get(&configuration, "allowedContentTypes")
                        .map(to_string)
                        .unwrap_or_default(),
                ),
            ),
            (
                "disallowedContentTypes",
                Value::from(
                    get(&configuration, "disallowedContentTypes")
                        .map(to_string)
                        .unwrap_or_default(),
                ),
            ),
            ("items", Value::Array(items)),
            ("editUrl", edit_url),
            ("newContentUrl", Value::from(new_content_url)),
            ("title", Value::from(title)),
            (
                "titleInaccessible",
                Value::from(format!(
                    "{} ({})",
                    shell.sl(&name)?,
                    shell.sl(&format!("{layout}noAccess"))?
                )),
            ),
            (
                "titleUnassigned",
                Value::from(format!(
                    "{} ({})",
                    shell.sl(&name)?,
                    shell.sl(&format!("{layout}notAssigned"))?
                )),
            ),
            (
                "slideMode",
                Value::Array([("value", Value::from(slide_mode))].into_iter().collect()),
            ),
            ("beforeSectionMarkup", Value::from("")),
            ("afterSectionMarkup", Value::from("")),
            (
                "contentEditable",
                Value::Bool(column_content_editable(controller, &column.info())?),
            ),
        ]
        .into_iter()
        .collect();
        Ok(Value::Array(values))
    }

    /// `Grid` as the templates read it: `rows` with their `columns`, and `columns`.
    pub fn grid(&self, controller: &Controller<'_, '_, '_>, grid: &Grid) -> Result<Value, Error> {
        let mut rows = Array::new();
        for row in &grid.rows {
            let mut columns = Array::new();
            for (key, column) in &row.columns {
                columns.insert(key.clone(), self.column(controller, column)?);
            }
            rows.push(Value::Array(
                [("columns", Value::Array(columns))].into_iter().collect(),
            ));
        }
        let mut columns = Array::new();
        for (key, column) in grid.columns() {
            columns.insert(key, self.column(controller, column)?);
        }
        Ok(Value::Array(
            [
                ("rows", Value::Array(rows)),
                ("columns", Value::Array(columns)),
                ("context", grid.context.to_fluid(controller)?),
            ]
            .into_iter()
            .collect(),
        ))
    }
}
