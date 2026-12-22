//! `ElementInformationController` of `typo3/cms-backend` (`show_item`): the information window
//! of a record, a file or a folder with its field values, the preview of files and the
//! references from and to it.

use std::rc::Rc;

use typo3_authentication::user::{PageReference, Permission};
use typo3_backend_utility::php::{get, get_int, get_string};
use typo3_backend_utility::processed_value::{self, Request as ProcessedValue};
use typo3_backend_utility::{TcaSchema, record as records};
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::resource::Resource;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_resource::factory::FileOrFolder;
use typo3_resource::file::{AnyFile, FileType};
use typo3_resource::{File, Folder};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::fal::{BackendFal, fal_error};
use crate::php::{htmlspecialchars, key_string, to_int, to_string};
use crate::shell::Shell;
use crate::template::ModuleTemplate;
use crate::view::fluid_error;

const TEMPLATE: &str = "ContentElement/ElementInformation";
const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
const GENERAL: &str = "LLL:EXT:core/Resources/Private/Language/locallang_general.xlf:";
const COMMON: &str = "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:";

/// What the window shows (`$type` with the object of the type).
enum Element {
    Record,
    File(Rc<File>),
    Folder(Folder),
}

struct ElementInformation<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    utility: &'h typo3_backend_utility::Context<'h>,
    fal: &'h BackendFal<'h>,
    table: String,
    row: Array,
    element: Element,
}

fn map<const N: usize>(entries: [(&str, Value); N]) -> Array {
    entries.into_iter().collect()
}

/// `mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "show_item")?;
    view.doc_header.enabled = false;
    let Some(table) = get(&request.query, "table").filter(|table| !table.is_null()) else {
        return Err(Error::engine(
            "TcaSchemaFactory::has(): Argument #1 ($schemaName) must be of type string, null given",
        ));
    };
    let utility = shell.utility();
    let fal = crate::fal::fal(&shell)?;
    let mut information = ElementInformation {
        shell: &shell,
        utility: &utility,
        fal: &fal,
        table: to_string(table),
        row: Array::new(),
        element: Element::Record,
    };
    let uid = get_string(&request.query, "uid");
    let allowed = information.load(&uid)?;
    let mut variables = map([
        ("accessAllowed", Value::Bool(allowed)),
        ("hookContent", Value::from("")),
    ]);
    if !allowed {
        return view.render_response(Some(TEMPLATE), None, variables);
    }
    let title = information.page_title()?;
    view.set_title(
        &format!(
            "{}: {}",
            get_string(&title, "table"),
            get_string(&title, "title")
        ),
        "",
    );
    let return_url = crate::edit_document::sanitize_local_url(
        scope,
        request,
        &get_string(&request.query, "returnUrl"),
    )?;
    let title_length = get(&shell.uc(), "titleLen")
        .filter(|length| !length.is_null())
        .cloned()
        .unwrap_or(Value::Int(20));
    for part in [
        title,
        information.preview()?,
        information.properties()?,
        information.references(to_int(&Value::from(uid)))?,
        map([
            ("returnUrl", Value::from(return_url)),
            ("maxTitleLength", title_length),
        ]),
    ] {
        for (name, value) in part.iter() {
            variables.insert(name.clone(), value.clone());
        }
    }
    view.render_response(Some(TEMPLATE), None, variables)
}

impl ElementInformation<'_, '_, '_> {
    /// Reads the record, file or folder; whether the user may see it.
    fn load(&mut self, uid: &str) -> Result<bool, Error> {
        let clause = self.utility.page_perms_clause(Permission::PAGE_SHOW);
        if let Some(schema) = self.utility.schema(&self.table) {
            let uid = to_int(&Value::from(uid));
            let may_select = self
                .shell
                .scope
                .user
                .borrow()
                .as_ref()
                .expect("backend user")
                .check("tables_select", &self.table);
            if uid == 0 || !may_select {
                return Ok(false);
            }
            if self.table == "pages" {
                self.row =
                    records::read_page_access(self.utility, uid, &clause)?.unwrap_or_default();
                return Ok(!self.row.is_empty());
            }
            self.row =
                records::get_record_wsol(self.utility, &self.table, uid, "*")?.ok_or_else(|| {
                    Error::engine(
                        "Cannot assign null to property ElementInformationController::$row of type array",
                    )
                })?;
            let pid = get_int(&self.row, "pid");
            return Ok(records::read_page_access(self.utility, pid, &clause)?
                .is_some_and(|page| !page.is_empty())
                || (pid == 0 && schema.ignores_root_level_restriction()));
        }
        if !matches!(self.table.as_str(), "_FILE" | "_FOLDER" | "sys_file") {
            return Ok(false);
        }
        let fal = &self.fal.fal;
        match typo3_resource::factory::retrieve_file_or_folder_object(fal, uid)
            .map_err(fal_error)?
        {
            Some(FileOrFolder::Folder(folder)) => {
                let allowed = folder
                    .check_action_permission(fal, "read")
                    .map_err(fal_error)?;
                self.element = Element::Folder(folder);
                Ok(allowed)
            }
            Some(FileOrFolder::File(AnyFile::File(file))) => {
                let allowed = file
                    .check_action_permission(fal, "read")
                    .map_err(fal_error)?;
                self.table = "sys_file".into();
                self.row = records::get_record_wsol(self.utility, &self.table, file.uid(), "*")?
                    .unwrap_or_default();
                self.element = Element::File(file);
                Ok(allowed)
            }
            _ => Ok(false),
        }
    }

    fn schema(&self, table: &str) -> Result<Rc<TcaSchema>, Error> {
        self.utility.schema(table).ok_or_else(|| {
            Error::exception(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
                1661540376,
                format!("No TCA schema exists for the name \"{table}\"."),
            )
        })
    }

    fn table_title(&self, table: &str) -> Result<String, Error> {
        self.shell.sl(&self.schema(table)?.title())
    }

    fn record_icon(&self, table: &str, row: &Array) -> Result<String, Error> {
        self.shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record(table, row, IconSize::Small)
            .and_then(|icon| icon.render(None))
            .map_err(fluid_error)
    }

    /// `getPageTitle()`.
    fn page_title(&self) -> Result<Array, Error> {
        let fal = &self.fal.fal;
        let (title, table, icon) = match &self.element {
            Element::Folder(folder) => (
                htmlspecialchars(folder.name()),
                self.shell.sl(&format!("{COMMON}folder"))?,
                Some(crate::fal::folder_icon_identifiers(
                    fal, folder, false, false,
                )?),
            ),
            element => (
                records::get_record_title(self.utility, &self.table, &self.row, false, true)?,
                self.table_title(&self.table)?,
                match element {
                    Element::File(file) => {
                        Some(crate::fal::file_icon_identifiers(self.shell, fal, file)?)
                    }
                    _ => None,
                },
            ),
        };
        let icon = match icon {
            Some(identifiers) => crate::fal::icon(self.shell, &identifiers, IconSize::Small)?
                .render(None)
                .map_err(fluid_error)?,
            None => self.record_icon(&self.table, &self.row)?,
        };
        Ok(map([
            ("title", Value::from(title)),
            ("table", Value::from(table)),
            ("icon", Value::from(icon)),
        ]))
    }

    /// `getPreview()`.
    fn preview(&self) -> Result<Array, Error> {
        let Element::File(file) = &self.element else {
            return Ok(Array::new());
        };
        let fal = &self.fal.fal;
        if file.is_missing(fal).map_err(fal_error)? {
            return Ok(map([("missingFile", Value::from(file.name()))]));
        }
        let resource = Resource::File(file.clone());
        let renderer = typo3_fluid_typo3::rendering::renderer(fal, &resource).map_err(fal_error)?;
        let mut edit_url = String::new();
        let metadata_uid = file
            .properties(fal)
            .map_err(fal_error)?
            .get(&Key::from("metadata_uid"))
            .filter(|uid| uid.to_bool())
            .cloned();
        if let Some(uid) = metadata_uid
            && file.uid() != 0
            && file
                .check_action_permission(fal, "editMeta")
                .map_err(fal_error)?
            && self
                .shell
                .scope
                .user
                .borrow()
                .as_ref()
                .expect("backend user")
                .check("tables_modify", "sys_file_metadata")
        {
            edit_url = self.edit_url("sys_file_metadata", to_int(&uid))?;
        }
        let url = file.public_url(fal).map_err(fal_error)?.unwrap_or_default();
        let mut preview = map([
            ("url", Value::from(url)),
            ("editMetadataUrl", Value::from(edit_url)),
        ]);
        let metadata = file.metadata(fal).map_err(fal_error)?;
        let limited = |name: &str, maximum: i64| {
            let size = get(&metadata, name)
                .filter(|size| !size.is_null())
                .map_or(maximum, |size| to_int(size).min(maximum));
            Value::from(format!("{size}m"))
        };
        let (width, height) = (limited("width", 590), limited("height", 400));
        if let Some(renderer) = renderer {
            let html = renderer
                .render(fal, &resource, &width, &height, Array::new(), None)
                .map_err(fal_error)?;
            preview.insert("fileRenderer", html);
        } else if file.is_image(fal).map_err(fal_error)? {
            preview.insert(
                "fileObject",
                crate::fal::template_file(self.shell, file.clone()),
            );
            preview.insert("width", width);
            preview.insert("height", height);
        }
        Ok(preview)
    }

    /// `getFieldList()` with the visible fields of `VisibleSchemaFieldsCollector`.
    fn field_list(&self, table: &str, row: &Array) -> Result<Vec<String>, Error> {
        let Some(schema) = self.utility.schema(table) else {
            return Ok(Vec::new());
        };
        let excluded = [
            schema.ancestor_reference_field(),
            schema.translation_origin_pointer_field(),
            schema.translation_diff_source_field(),
        ];
        let is_overlay = schema
            .translation_origin_pointer_field()
            .is_some_and(|field| get_int(row, &field) > 0);
        let user = self.shell.scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        let mut fields = Vec::new();
        for field in records::schema_for_record(self.utility, table, row)?.fields() {
            let shared = is_overlay
                && get_string(&field.definition, "l10n_mode") == "exclude"
                && !typo3_backend_utility::php::in_list(
                    &get_string(&field.definition, "l10n_display"),
                    "defaultAsReadonly",
                );
            if excluded.iter().flatten().any(|name| *name == field.name)
                || shared
                || (field.supports_access_control()
                    && !user.check("non_exclude_fields", &format!("{table}:{}", field.name)))
            {
                continue;
            }
            fields.push(field.name.clone());
        }
        for field in schema.fields().iter().filter(|field| field.is_searchable()) {
            if !fields.contains(&field.name) {
                fields.push(field.name.clone());
            }
        }
        Ok(fields)
    }

    /// A field of the properties table.
    fn property(
        &self,
        schema: &TcaSchema,
        name: &str,
        value: &Value,
        row: &Array,
    ) -> Result<Array, Error> {
        let label = self
            .shell
            .sl(&schema.field(name).expect("field of the schema").label)?;
        let label = if label.is_empty() || label == "0" {
            name.to_string()
        } else {
            label
        };
        let value = processed_value::get_processed_value(
            self.utility,
            &ProcessedValue {
                table: schema.table(),
                column: name,
                value: value.clone(),
                uid: get(row, "uid").cloned().unwrap_or(Value::Int(0)),
                full_row: Some(row),
                ..Default::default()
            },
        )?;
        Ok(property(value.unwrap_or(Value::Null), label))
    }

    /// `getPropertiesForTable()`.
    fn properties(&self) -> Result<Array, Error> {
        let shell = self.shell;
        let fal = &self.fal.fal;
        let is_file = matches!(self.element, Element::File(_));
        let mut fields = Array::new();
        let schema = self.utility.schema(&self.table);
        if let Some(schema) = &schema {
            for name in self.field_list(&self.table, &self.row)? {
                let skipped = if is_file {
                    matches!(name.as_str(), "fileinfo" | "size")
                } else {
                    name == "mfa" && matches!(self.table.as_str(), "be_users" | "fe_users")
                };
                if skipped || !schema.has_field(&name) {
                    continue;
                }
                let Some(value) = self.row.get(&Key::from(name.as_str())) else {
                    continue;
                };
                fields.push(self.property(schema, &name, value, &self.row)?);
            }
        }
        let parent = match &self.element {
            Element::Record => None,
            Element::Folder(folder) => {
                fields.insert(
                    "storage",
                    property(
                        Value::from(folder.storage().name()),
                        shell.sl(
                            "LLL:EXT:core/Resources/Private/Language/locallang_tca.xlf:sys_file.storage",
                        )?,
                    ),
                );
                Some(folder.parent_folder(fal).map_err(fal_error)?)
            }
            Element::File(file) => Some(file.parent_folder(fal).map_err(fal_error)?),
        };
        if let Some(parent) = parent {
            fields.insert(
                "folder",
                property(
                    Value::from(parent.readable_path(fal, None).map_err(fal_error)?),
                    shell.sl(&format!("{COMMON}folder"))?,
                ),
            );
        }
        if let Element::File(file) = &self.element {
            if file.file_type(fal).map_err(fal_error)? == FileType::Image {
                for name in ["width", "height"] {
                    let size = file.property(fal, name).map_err(fal_error)?;
                    fields.insert(
                        name,
                        property(
                            Value::from(format!("{}px", to_string(&size))),
                            shell.sl(&format!("{GENERAL}LGL.{name}"))?,
                        ),
                    );
                }
            }
            let size = to_int(&file.property(fal, "size").map_err(fal_error)?);
            let units = shell.sl("core.common:byteSizeUnits")?;
            let label = schema
                .as_ref()
                .and_then(|schema| schema.field("size"))
                .map(|field| field.label.clone())
                .unwrap_or_default();
            fields.insert(
                "size",
                property(
                    Value::from(format!(
                        "{} ({})",
                        crate::file_list::format_size(size, &htmlspecialchars(&units)),
                        self.size_in_bytes(size)?
                    )),
                    shell.sl(&label)?,
                ),
            );
            self.metadata_properties(&mut fields)?;
        }
        Ok(map([
            ("extraFields", Value::Array(self.extra_fields()?)),
            ("fields", Value::Array(fields)),
        ]))
    }

    /// The label `core.core:size_in_bytes`, an ICU message with a plural form.
    fn size_in_bytes(&self, size: i64) -> Result<String, Error> {
        if self.shell.locale.name() != "en" {
            return Err(Error::unsupported(
                "the ICU message size_in_bytes in other languages than English",
            ));
        }
        let digits = size.to_string();
        let mut grouped = String::new();
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(digit);
        }
        Ok(format!(
            "{grouped} {}",
            if size == 1 { "byte" } else { "bytes" }
        ))
    }

    /// The fields of the metadata of a file.
    fn metadata_properties(&self, fields: &mut Array) -> Result<(), Error> {
        const TABLE: &str = "sys_file_metadata";
        let metadata = typo3_resource::index::metadata_repository::find_by_file_uid(
            &self.fal.fal,
            get_int(&self.row, "uid"),
        )
        .map_err(fal_error)?;
        if metadata.is_empty() {
            return Ok(());
        }
        let schema = self.schema(TABLE)?;
        let allowed = self.field_list(TABLE, &metadata)?;
        for (name, value) in metadata.iter() {
            let name = key_string(name);
            if name != "crdate" && allowed.contains(&name) && schema.has_field(&name) {
                fields.push(self.property(&schema, &name, value, &metadata)?);
            }
        }
        Ok(())
    }

    /// `getExtraFields()`.
    fn extra_fields(&self) -> Result<Array, Error> {
        let label = |key: &str| -> Result<String, Error> {
            Ok(htmlspecialchars(&self.shell.sl(key)?)
                .trim_end_matches(':')
                .to_string())
        };
        let datetime = |field: &str, key: &str, stripped: bool| -> Result<Array, Error> {
            let key = format!("{GENERAL}{key}");
            Ok(map([
                (
                    "value",
                    Value::from(typo3_backend_utility::date::datetime(
                        self.utility,
                        get_int(&self.row, field),
                    )),
                ),
                (
                    "fieldLabel",
                    Value::from(if stripped {
                        label(&key)?
                    } else {
                        self.shell.sl(&key)?
                    }),
                ),
                ("isDatetime", Value::Bool(true)),
            ]))
        };
        let mut fields = Array::new();
        match &self.element {
            Element::Folder(folder) => {
                fields.insert(
                    "uid",
                    map([("value", Value::from(folder.combined_identifier()))]),
                );
                return Ok(fields);
            }
            Element::File(_) => {
                fields.insert(
                    "uid",
                    map([("value", Value::Int(get_int(&self.row, "uid")))]),
                );
                for (field, key) in [
                    ("creation_date", "LGL.creationDate"),
                    ("modification_date", "LGL.timestamp"),
                ] {
                    fields.insert(field, datetime(field, key, false)?);
                }
                return Ok(fields);
            }
            Element::Record => {}
        }
        let schema = self.schema(&self.table)?;
        fields.insert(
            "uid",
            map([
                (
                    "value",
                    get(&self.row, "uid").cloned().unwrap_or(Value::Null),
                ),
                (
                    "fieldLabel",
                    Value::from(label(&format!("{CORE}show_item.php.uid"))?),
                ),
            ]),
        );
        for (field, key) in [
            (schema.created_at_field(), "LGL.creationDate"),
            (schema.updated_at_field(), "LGL.timestamp"),
        ] {
            if let Some(field) = field {
                fields.insert(field.as_str(), datetime(&field, key, true)?);
            }
        }
        if let Some(creator) = self.creator()? {
            fields.insert(
                "creatorRecord",
                map([
                    ("value", Value::Array(creator)),
                    (
                        "fieldLabel",
                        Value::from(label(&format!("{GENERAL}LGL.creationUserId"))?),
                    ),
                ]),
            );
        }
        Ok(fields)
    }

    /// The backend user who created the record, by its history.
    fn creator(&self) -> Result<Option<Array>, Error> {
        let uid = get_int(&self.row, "uid");
        let creation =
            crate::record_history::creation_information(self.shell.scope, &self.table, uid)?;
        let Some(user) = creation
            .filter(|entry| get_string(entry, "usertype") == "BE")
            .map(|entry| get_int(&entry, "userid"))
            .filter(|user| *user != 0)
        else {
            return Ok(None);
        };
        records::get_record(self.utility, "be_users", &Value::Int(user), "*", "", true)
    }

    fn edit_url(&self, table: &str, uid: i64) -> Result<String, Error> {
        let mut parameters = Array::new();
        parameters.set_at(&["edit", table, &uid.to_string()], "edit");
        parameters.insert("returnUrl", self.request_uri());
        self.shell.uri("record_edit", &parameters)
    }

    fn request_uri(&self) -> String {
        self.shell.request.normalized_params.request_uri.clone()
    }

    /// `getReferences()`.
    fn references(&self, uid: i64) -> Result<Array, Error> {
        match &self.element {
            Element::Record => Ok(map([
                (
                    "refLines",
                    Value::Array(self.references_to(&self.table, uid)?),
                ),
                ("refFromLines", Value::Array(self.references_from(uid)?)),
            ])),
            Element::File(file) => Ok(map([(
                "refLines",
                Value::Array(self.references_to("sys_file", file.uid())?),
            )])),
            Element::Folder(_) => Ok(Array::new()),
        }
    }

    /// The rows of the reference index with a table and uid; other than for administrators,
    /// `filtered` has to be a table the user may read.
    fn reference_index(
        &self,
        (table_field, table): (&str, &str),
        (uid_field, uid): (&str, i64),
        filtered: &str,
    ) -> Result<Vec<Array>, Error> {
        let scope = self.shell.scope;
        let mut query = scope.database.query_builder(Default::default());
        let table = query.create_named_parameter(table);
        let uid = query.create_named_parameter(uid);
        let mut conditions = vec![
            query.expr().eq(table_field, &table),
            query.expr().eq(uid_field, &uid),
        ];
        if !self.shell.is_admin() {
            let tables = scope
                .user
                .borrow()
                .as_ref()
                .and_then(|user| user.group_data.get("tables_select").map(str::to_string))
                .unwrap_or_default();
            let tables: Vec<String> = typo3_backend_utility::php::trim_explode(",", &tables, false)
                .iter()
                .map(|table| query.expr().literal(table))
                .collect();
            conditions.push(query.expr().in_list(filtered, &tables));
        }
        query
            .select_literal(vec!["*".into()])
            .from("sys_refindex", None);
        for condition in conditions {
            query.and_where(condition);
        }
        Ok(query
            .fetch_all()
            .map_err(typo3_backend_utility::database_error)?
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect())
    }

    /// `makeRef()`.
    fn references_to(&self, table: &str, uid: i64) -> Result<Array, Error> {
        let mut lines = Array::new();
        for row in self.reference_index(("ref_table", table), ("ref_uid", uid), "tablename")? {
            let row = if get_string(&row, "tablename") == "sys_file_reference" {
                match self.record_of_file_reference(get_int(&row, "recuid"))? {
                    Some(row) => row,
                    None => continue,
                }
            } else {
                row
            };
            let (table, uid) = (get_string(&row, "tablename"), get_int(&row, "recuid"));
            if let Some(line) = self.reference_line(&table, uid, &row)? {
                lines.push(line);
            }
        }
        Ok(lines)
    }

    /// `makeRefFrom()`.
    fn references_from(&self, uid: i64) -> Result<Array, Error> {
        let mut lines = Array::new();
        for row in self.reference_index(("tablename", &self.table), ("recuid", uid), "ref_table")? {
            let (table, uid) = (get_string(&row, "ref_table"), get_int(&row, "ref_uid"));
            if let Some(line) = self.reference_line(&table, uid, &row)? {
                lines.push(line);
            }
        }
        Ok(lines)
    }

    /// The line of a reference; `None` for tables without TCA and pages the user cannot access.
    fn reference_line(&self, table: &str, uid: i64, row: &Array) -> Result<Option<Array>, Error> {
        let Some(schema) = self.utility.schema(table) else {
            return Ok(None);
        };
        let title = self.table_title(table)?;
        let mut line = map([
            ("row", Value::Array(row.clone())),
            (
                "title",
                Value::from(if title.is_empty() {
                    table.to_string()
                } else {
                    title
                }),
            ),
            (
                "labelForTableColumn",
                Value::from(self.column_label(&schema, &get_string(row, "field"))?),
            ),
        ]);
        let Some(record) = records::get_record_wsol(self.utility, table, uid, "*")? else {
            return Ok(Some(line));
        };
        if !self.can_access_page(&schema, &record)? {
            return Ok(None);
        }
        line.insert("url", self.edit_url(table, uid)?);
        line.insert("icon", self.record_icon(table, &record)?);
        line.insert(
            "recordTitle",
            records::get_record_title(self.utility, table, &record, false, true)?,
        );
        line.insert("actions", self.record_actions(table, uid)?);
        line.insert("record", record);
        Ok(Some(line))
    }

    /// `transformFileReferenceToRecordReference()`.
    fn record_of_file_reference(&self, uid: i64) -> Result<Option<Array>, Error> {
        let mut query = self.shell.scope.database.query_builder(Default::default());
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", &parameter);
        query
            .select_literal(vec!["*".into()])
            .from("sys_file_reference", None)
            .and_where(condition);
        let reference = query
            .fetch_one()
            .map_err(typo3_backend_utility::database_error)?;
        Ok(reference.map(|reference| {
            let reference = typo3_authentication::row_to_array(&reference);
            let field = |name: &str| get(&reference, name).cloned().unwrap_or(Value::Null);
            map([
                ("recuid", field("uid_foreign")),
                ("tablename", field("tablenames")),
                ("field", field("fieldname")),
                ("flexpointer", Value::from("")),
                ("softref_key", Value::from("")),
                ("sorting", field("sorting_foreign")),
            ])
        }))
    }

    /// `getLabelForTableColumn()`.
    fn column_label(&self, schema: &TcaSchema, field: &str) -> Result<String, Error> {
        let label = match schema.field(field) {
            Some(definition) if !definition.label.is_empty() && definition.label != "0" => {
                self.shell.sl(&definition.label)?
            }
            _ => field.to_string(),
        };
        Ok(if label.trim().is_empty() {
            field.to_string()
        } else {
            label
        })
    }

    /// `canAccessPage()`.
    fn can_access_page(&self, schema: &TcaSchema, record: &Array) -> Result<bool, Error> {
        let scope = self.shell.scope;
        let is_page = schema.table() == "pages";
        let pid = get_int(record, if is_page { "uid" } else { "pid" });
        let page = if is_page {
            PageReference::Row(record)
        } else {
            PageReference::Id(pid)
        };
        let in_web_mount = scope
            .user
            .borrow()
            .as_ref()
            .expect("backend user")
            .is_in_web_mount(&scope.auth(), page)?
            .is_some();
        Ok(in_web_mount || (pid == 0 && schema.ignores_root_level_restriction()))
    }

    /// `getRecordActions()`.
    fn record_actions(&self, table: &str, uid: i64) -> Result<Array, Error> {
        if uid < 0 {
            return Ok(Array::new());
        }
        let history = map([
            ("element", Value::from(format!("{table}:{uid}"))),
            ("returnUrl", Value::from(self.request_uri())),
        ]);
        let mut actions = map([
            ("recordEditUrl", Value::from(self.edit_url(table, uid)?)),
            (
                "recordHistoryUrl",
                Value::from(self.shell.uri("record_history", &history)?),
            ),
        ]);
        if table != "pages" {
            return Ok(actions);
        }
        let parameters = map([
            ("id", Value::Int(uid)),
            ("returnUrl", Value::from(self.request_uri())),
        ]);
        actions.insert("recordsModuleUrl", self.shell.uri("records", &parameters)?);
        let page = records::get_record(self.utility, "pages", &Value::Int(uid), "*", "", true)?
            .unwrap_or_default();
        // the site is looked up with the root line of the page itself: a translated root page has
        // none
        let root_line: Vec<i64> =
            typo3_authentication::user::be_root_line(&self.shell.scope.auth(), uid, "", &[])?
                .iter()
                .map(|page| get_int(page, "uid"))
                .collect();
        if let Some((page, language)) = crate::record_list::previewable_page(self.shell, &page)?
            && self
                .shell
                .scope
                .instance
                .sites()
                .by_page_id(page, &root_line)
                .is_ok()
        {
            let uri = crate::preview::page_uri(self.shell.scope, page, language)?;
            if !uri.is_empty() {
                let attributes: Vec<(String, String)> =
                    crate::record_list::dispatcher_attributes(self.shell, &uri)?
                        .into_iter()
                        .map(|(name, value)| (format!("data-{name}"), value))
                        .collect();
                actions.insert(
                    "previewUrlAttributes",
                    format!(
                        " {}",
                        typo3_backend_utility::php::implode_attributes(&attributes)
                    ),
                );
            }
        }
        Ok(actions)
    }
}

fn property(value: Value, label: String) -> Array {
    map([("fieldValue", value), ("fieldLabel", Value::from(label))])
}
