//! The Filelist module (`media_management`): `FileListController` with its document header,
//! `FileList` (tiles and list view, search, sorting, pagination, the actions of the resources),
//! `ResourceView` and the breadcrumb of resources (`ResourceBreadcrumbProvider`).

use std::cmp::Ordering;
use std::rc::Rc;

use typo3_fluid_typo3::icon::{Icon, IconSize};
use typo3_fluid_typo3::messaging::Severity;
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};
use typo3_resource::event::EventResource;
use typo3_resource::{FilterMode, Folder, class, folder_role};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::clipboard::Clipboard;
use crate::event::ProcessFileListActionsEvent;
use crate::fal::{BackendFal, fal_error};
use crate::php::{htmlspecialchars, path, to_int, to_string};
use crate::shell::Shell;
use crate::template::{
    Attributes, Breadcrumb, Button, DropDownButton, DropDownItem, DropDownKind, GenericButton,
    LinkButton, ModuleTemplate,
};
use crate::view::{fluid_error, value_string};

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
const COMMON: &str = "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:";
const MOD_FILE_LIST: &str =
    "LLL:EXT:filelist/Resources/Private/Language/locallang_mod_file_list.xlf:";
const FILELIST: &str = "LLL:EXT:filelist/Resources/Private/Language/locallang.xlf:";

/// `JsConfirmation::DELETE`.
const JS_CONFIRMATION_DELETE: i64 = 4;

/// A file or a folder (`ResourceInterface`).
#[derive(Clone)]
pub(crate) enum Resource {
    File(Rc<typo3_resource::File>),
    Folder(Folder),
}

impl Resource {
    pub fn storage(&self) -> Rc<typo3_resource::ResourceStorage> {
        match self {
            Resource::File(file) => file.storage(),
            Resource::Folder(folder) => folder.storage(),
        }
    }

    pub fn identifier(&self) -> String {
        match self {
            Resource::File(file) => file.identifier(),
            Resource::Folder(folder) => folder.identifier().to_string(),
        }
    }

    /// `checkActionPermission()`.
    pub fn check_action_permission(
        &self,
        fal: &typo3_resource::Fal<'_>,
        action: &str,
    ) -> Result<bool, Error> {
        match self {
            Resource::File(file) => file.check_action_permission(fal, action),
            Resource::Folder(folder) => folder.check_action_permission(fal, action),
        }
        .map_err(fal_error)
    }

    /// `getHashedIdentifier()`.
    fn hashed_identifier(&self) -> Result<String, Error> {
        match self {
            Resource::File(file) => Ok(file.hashed_identifier()),
            Resource::Folder(folder) => folder.hashed_identifier().map_err(fal_error),
        }
    }
}

/// `md5()`.
pub(crate) fn md5(text: &str) -> String {
    use md5::Digest;
    md5::Md5::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `GeneralUtility::md5int()`.
pub(crate) fn md5int(text: &str) -> i64 {
    i64::from_str_radix(&md5(text)[..7], 16).unwrap_or(0)
}

/// `GeneralUtility::formatSize()` with the decimal point of the C locale.
pub(crate) fn format_size(size: i64, labels: &str) -> String {
    let (base, labels): (f64, Vec<String>) = match labels {
        "" | "iec" => (
            1024.0,
            [" ", " Ki", " Mi", " Gi", " Ti", " Pi", " Ei", " Zi", " Yi"]
                .iter()
                .map(|label| label.to_string())
                .collect(),
        ),
        "si" => (
            1000.0,
            [" ", " k", " M", " G", " T", " P", " E", " Z", " Y"]
                .iter()
                .map(|label| label.to_string())
                .collect(),
        ),
        labels => (
            1024.0,
            labels
                .replace('"', "")
                .split('|')
                .map(str::to_string)
                .collect(),
        ),
    };
    let size = size.max(0) as f64;
    let mut multiplier = ((if size > 0.0 { size.ln() } else { 0.0 }) / base.ln()).floor();
    let units = size / base.powf(multiplier);
    if units > base * 0.9 {
        multiplier += 1.0;
    }
    let multiplier = multiplier.min((labels.len() - 1) as f64);
    let units = size / base.powf(multiplier);
    let decimals = if multiplier > 0.0 && units < 20.0 {
        2
    } else {
        0
    };
    format!(
        "{}{}",
        String::from_utf8_lossy(&typo3_php::format::number_format(
            units, decimals, b".", b""
        )),
        labels[multiplier as usize]
    )
}

/// `SortDirection`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SortDirection {
    Ascending,
    Descending,
}

impl SortDirection {
    fn try_from(value: &str) -> Option<Self> {
        match value {
            "asc" => Some(Self::Ascending),
            "desc" => Some(Self::Descending),
            _ => None,
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::Ascending => "asc",
            Self::Descending => "desc",
        }
    }

    fn icon_identifier(self) -> &'static str {
        match self {
            Self::Ascending => "actions-sort-amount-up",
            Self::Descending => "actions-sort-amount-down",
        }
    }
}

/// `ViewMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    List,
    Tiles,
}

impl ViewMode {
    fn try_from(value: &str) -> Option<Self> {
        match value {
            "list" => Some(Self::List),
            "tiles" => Some(Self::Tiles),
            _ => None,
        }
    }

    fn value(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Tiles => "tiles",
        }
    }
}

/// `ResourceView` with the URLs and flags `FileList::render()` sets.
struct ResourceView {
    resource: Resource,
    icon: Rc<Icon>,
    edit_metadata: bool,
    edit_data_uri: Option<String>,
    edit_content_uri: Option<String>,
    is_downloadable: bool,
    is_selectable: bool,
    is_selected: bool,
}

impl ResourceView {
    fn uid(&self) -> Option<i64> {
        match &self.resource {
            Resource::File(file) => Some(file.uid()),
            Resource::Folder(_) => None,
        }
    }

    fn identifier(&self) -> String {
        format!(
            "{}:{}",
            self.resource.storage().uid(),
            self.resource.identifier()
        )
    }

    fn file(&self) -> Option<&Rc<typo3_resource::File>> {
        match &self.resource {
            Resource::File(file) => Some(file),
            Resource::Folder(_) => None,
        }
    }

    fn meta_data_uid(&self, fal: &typo3_resource::Fal<'_>) -> Result<Option<i64>, Error> {
        match &self.resource {
            Resource::File(file) if self.can_edit_metadata(fal)? => Ok(Some(
                file.metadata(fal)
                    .map_err(fal_error)?
                    .get(&Key::from("uid"))
                    .map(to_int)
                    .unwrap_or(0),
            )),
            _ => Ok(None),
        }
    }

    fn kind(&self) -> &'static str {
        match self.resource {
            Resource::Folder(_) => "folder",
            Resource::File(_) => "file",
        }
    }

    fn name(&self, shell: &Shell<'_, '_>, fal: &typo3_resource::Fal<'_>) -> Result<String, Error> {
        match &self.resource {
            Resource::Folder(folder) => {
                crate::file_tree::resolve_special_folder_name(shell, fal, folder)
            }
            Resource::File(file) => Ok(file.name()),
        }
    }

    fn path(&self, fal: &typo3_resource::Fal<'_>) -> Result<String, Error> {
        let folder = match &self.resource {
            Resource::File(file) if !file.is_missing(fal).map_err(fal_error)? => {
                file.parent_folder(fal).map_err(fal_error)?
            }
            Resource::File(_) => return Ok(String::new()),
            Resource::Folder(folder) => folder.clone(),
        };
        folder.readable_path(fal, None).map_err(fal_error)
    }

    fn public_url(&self, fal: &typo3_resource::Fal<'_>) -> Result<Option<String>, Error> {
        match &self.resource {
            Resource::File(file) => file.public_url(fal).map_err(fal_error),
            Resource::Folder(_) => Ok(None),
        }
    }

    fn preview(
        &self,
        fal: &typo3_resource::Fal<'_>,
    ) -> Result<Option<Rc<typo3_resource::File>>, Error> {
        match &self.resource {
            Resource::File(file)
                if file.is_image(fal).map_err(fal_error)?
                    || file.is_media_file(fal).map_err(fal_error)? =>
            {
                Ok(Some(file.clone()))
            }
            _ => Ok(None),
        }
    }

    fn updated_at(&self, fal: &typo3_resource::Fal<'_>) -> Result<i64, Error> {
        match &self.resource {
            Resource::File(file) => file.modification_time(fal),
            Resource::Folder(folder) => folder.modification_time(fal),
        }
        .map_err(fal_error)
    }

    fn created_at(&self, fal: &typo3_resource::Fal<'_>) -> Result<i64, Error> {
        match &self.resource {
            Resource::File(file) => file.creation_time(fal),
            Resource::Folder(folder) => folder.creation_time(fal),
        }
        .map_err(fal_error)
    }

    /// `getCheckboxConfig()`: class, name, value and checked state.
    fn checkbox_config(
        &self,
        fal: &typo3_resource::Fal<'_>,
    ) -> Result<Option<(String, String, bool)>, Error> {
        if !self.resource.check_action_permission(fal, "read")? {
            return Ok(None);
        }
        Ok(Some((
            format!("CBC[_FILE|{}]", md5(&self.identifier())),
            self.identifier(),
            self.is_selected,
        )))
    }

    fn is_missing(&self, fal: &typo3_resource::Fal<'_>) -> Result<bool, Error> {
        match &self.resource {
            Resource::File(file) => file.is_missing(fal).map_err(fal_error),
            Resource::Folder(_) => Ok(false),
        }
    }

    fn can_edit_metadata(&self, fal: &typo3_resource::Fal<'_>) -> Result<bool, Error> {
        Ok(matches!(self.resource, Resource::File(_))
            && self.resource.check_action_permission(fal, "editMeta")?
            && self.edit_metadata)
    }

    fn can(&self, fal: &typo3_resource::Fal<'_>, action: &str) -> Result<bool, Error> {
        self.resource.check_action_permission(fal, action)
    }

    fn can_replace(&self, fal: &typo3_resource::Fal<'_>) -> Result<bool, Error> {
        match &self.resource {
            Resource::File(_) => self.can(fal, "replace"),
            Resource::Folder(_) => Ok(false),
        }
    }

    /// An icon of the view in another size (`clone $icon; $icon->setSize()`).
    fn render_icon(&self, size: IconSize) -> Result<String, Error> {
        let original = self.icon.size();
        self.icon.set_size(size);
        let html = self.icon.render(None).map_err(fluid_error);
        self.icon.set_size(original);
        html
    }
}

/// `Mode` of the file list: the Filelist module or an element browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListMode {
    Manage,
    Browse,
}

/// A `Matcher` of resources (`resourceDisplayMatcher`, `resourceSelectableMatcher`).
pub(crate) type Matcher = Rc<dyn Fn(&typo3_resource::Fal<'_>, &Resource) -> Result<bool, Error>>;

/// `FileList`.
pub(crate) struct FileList<'f, 's, 'a> {
    shell: &'f Shell<'s, 'a>,
    fal: &'f BackendFal<'f>,
    mode: ListMode,
    display_matcher: Option<Matcher>,
    selectable_matcher: Option<Matcher>,
    selected_matcher: Option<Matcher>,
    /// The packages of the view (`['typo3/cms-filelist']` in element browsers).
    view_packages: Option<Vec<String>>,
    view_mode: ViewMode,
    items_per_page: i64,
    current_page: i64,
    total_bytes: i64,
    total_items: i64,
    sort_field: String,
    sort_direction: SortDirection,
    thumbs: bool,
    max_title_length: i64,
    field_array: Vec<String>,
    folder: Folder,
    clip_obj: Clipboard,
    search_term: Option<String>,
    ts_config: Array,
}

impl<'f, 's, 'a> FileList<'f, 's, 'a> {
    /// `new FileList($request)` with `start($folder, ..., Mode::BROWSE)` for element browsers.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn for_browser(
        shell: &'f Shell<'s, 'a>,
        fal: &'f BackendFal<'f>,
        folder: Folder,
        current_page: i64,
        sort_field: &str,
        descending: bool,
        list_view: bool,
        thumbs: bool,
    ) -> Result<Self, Error> {
        let ts_config = shell.ts_config()?;
        Ok(Self {
            shell,
            fal,
            mode: ListMode::Browse,
            display_matcher: None,
            selectable_matcher: None,
            selected_matcher: None,
            view_packages: Some(vec!["typo3/cms-filelist".to_string()]),
            view_mode: if list_view {
                ViewMode::List
            } else {
                ViewMode::Tiles
            },
            items_per_page: path(&ts_config, &["options.", "file_list.", "filesPerPage"])
                .map_or(40, to_int)
                .max(1),
            current_page: current_page.clamp(1, 100000),
            total_bytes: 0,
            total_items: 0,
            sort_field: sort_field.to_string(),
            sort_direction: if descending {
                SortDirection::Descending
            } else {
                SortDirection::Ascending
            },
            thumbs,
            max_title_length: shell
                .uc()
                .get(&Key::from("titleLen"))
                .map_or(1, to_int)
                .max(30),
            field_array: [
                "_SELECTOR_",
                "icon",
                "name",
                "_CONTROL_",
                "record_type",
                "size",
            ]
            .iter()
            .map(|field| field.to_string())
            .collect(),
            folder,
            clip_obj: Clipboard::initialize(shell)?,
            search_term: None,
            ts_config,
        })
    }

    /// `setResourceDisplayMatcher()` and `setResourceSelectableMatcher()`.
    pub(crate) fn set_matchers(&mut self, display: Option<Matcher>, selectable: Option<Matcher>) {
        self.display_matcher = display;
        self.selectable_matcher = selectable;
    }

    /// `setResourceSelectedMatcher()`.
    pub(crate) fn set_selected_matcher(&mut self, selected: Matcher) {
        self.selected_matcher = Some(selected);
    }

    /// `render($searchDemand, $view)` of an element browser.
    pub(crate) fn render_browser(&mut self, search_term: Option<String>) -> Result<String, Error> {
        self.search_term = search_term;
        self.render()
    }

    /// `setColumnsToRender()` with the columns the user selected for files.
    pub(crate) fn set_selected_columns(&mut self) {
        let fields: Vec<String> = {
            let user = self.shell.scope.user.borrow();
            match user.as_ref().and_then(|user| {
                user.module_data(&self.shell.scope.auth(), "list/displayFields", "")
            }) {
                Some(Value::Array(fields)) => match fields.get(&Key::from("_FILE")) {
                    Some(Value::Array(fields)) => fields.values().map(to_string).collect(),
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            }
        };
        self.set_columns_to_render(&fields);
    }

    /// `getSortableFields()` with the labels of `getFieldLabel()`.
    pub(crate) fn sortable_field_labels(&self) -> Result<Vec<(String, String)>, Error> {
        self.sortable_fields()
            .into_iter()
            .map(|field| {
                let label = self.field_label(&field)?;
                Ok((field, label))
            })
            .collect()
    }

    /// `createModuleUri()`.
    pub(crate) fn browser_module_uri(&self) -> Result<String, Error> {
        self.module_uri(Array::new())
    }
}

impl FileList<'_, '_, '_> {
    fn sl(&self, label: &str) -> Result<String, Error> {
        self.shell.sl(label)
    }

    fn icon(&self, identifier: &str) -> Result<Rc<Icon>, Error> {
        self.shell
            .scope
            .backend
            .icon_factory
            .get_icon(identifier, IconSize::Small, None, None)
            .map_err(fluid_error)
    }

    fn render_icon(&self, identifier: &str) -> Result<String, Error> {
        self.icon(identifier)?.render(None).map_err(fluid_error)
    }

    fn file_list_ts(&self, keys: &[&str]) -> Option<&Value> {
        let mut full = vec!["options.", "file_list."];
        full.extend_from_slice(keys);
        path(&self.ts_config, &full)
    }

    fn check_language_access(&self, language: i64) -> bool {
        self.shell
            .scope
            .user
            .borrow()
            .as_ref()
            .is_some_and(|user| user.check_language_access(language))
    }

    /// `UserPermissions::$editMetaData`.
    fn edit_metadata(&self) -> bool {
        self.shell
            .scope
            .user
            .borrow()
            .as_ref()
            .is_some_and(|user| user.check("tables_modify", "sys_file_metadata"))
    }

    /// `createListUri()`.
    fn list_uri(&self, priority: Array, base: Array) -> Result<String, Error> {
        let request = self.shell.request;
        let parameter = |name: &str| {
            request
                .body
                .as_ref()
                .and_then(|body| body.get(&Key::from(name)))
                .or_else(|| request.query.get(&Key::from(name)))
                .filter(|value| value.to_bool())
                .cloned()
        };
        let mut base = base;
        if let Some(mode) = parameter("mode") {
            base.insert("mode", mode);
        }
        for name in [
            "fieldReference",
            "allowedTypes",
            "disallowedFileExtensions",
            "irreObjectId",
        ] {
            if let Some(value) = parameter(name) {
                base.insert(name, value);
            }
        }
        if let Some(act) = parameter("act") {
            base.insert("act", act);
        }
        if let Some(parameters) = parameter("P") {
            base.insert("P", parameters);
        }
        let mut parameters = typo3_php::standard::array_replace_recursive(&base, &priority);
        let id = parameters
            .get(&Key::from("id"))
            .cloned()
            .unwrap_or(Value::Null);
        parameters.insert("expandFolder", id);
        let parameters: Array = parameters
            .iter()
            .filter(|(_, value)| match value {
                Value::Array(array) => !array.is_empty(),
                other => !to_string(other).trim().is_empty(),
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let route = request
            .route
            .as_ref()
            .map(|result| result.route.identifier.clone())
            .unwrap_or_default();
        self.shell.uri(&route, &parameters)
    }

    /// `createBaseParams()` without the excluded parameters.
    fn base_params(&self, exclude: &[&str]) -> Array {
        let mut parameters = Array::new();
        if !exclude.contains(&"id") {
            parameters.insert("id", self.folder.combined_identifier());
        }
        if !exclude.contains(&"currentPage") {
            parameters.insert("currentPage", self.current_page);
        }
        if !exclude.contains(&"searchTerm") {
            parameters.insert("searchTerm", self.search_term.clone().unwrap_or_default());
        }
        parameters
    }

    /// `createModuleUri()`.
    pub(crate) fn module_uri(&self, parameters: Array) -> Result<String, Error> {
        self.list_uri(parameters, self.base_params(&[]))
    }

    /// `createModuleUriForElement()`.
    fn module_uri_for_element(&self, uid: i64) -> Result<String, Error> {
        Ok(format!(
            "{}#filelist-element-{uid}",
            self.module_uri(Array::new())?
        ))
    }

    fn is_edit_metadata_allowed(&self, file: &Rc<typo3_resource::File>) -> Result<bool, Error> {
        Ok(file
            .check_action_permission(&self.fal.fal, "editMeta")
            .map_err(fal_error)?
            && self.edit_metadata())
    }

    /// `createEditDataUriForResource()`.
    fn edit_data_uri(&self, resource: &Resource) -> Result<Option<String>, Error> {
        let Resource::File(file) = resource else {
            return Ok(None);
        };
        if !self.is_edit_metadata_allowed(file)? {
            return Ok(None);
        }
        let uid = file
            .metadata(&self.fal.fal)
            .map_err(fal_error)?
            .get(&Key::from("uid"))
            .cloned()
            .unwrap_or(Value::Null);
        if !uid.to_bool() {
            return Ok(None);
        }
        let mut edit = Array::new();
        edit.insert(
            "sys_file_metadata",
            Value::Array(
                [(Key::from(to_string(&uid).as_str()), Value::from("edit"))]
                    .into_iter()
                    .collect(),
            ),
        );
        let parameters: Array = [
            ("edit", Value::Array(edit)),
            ("module", Value::from("media_management")),
            (
                "returnUrl",
                Value::from(self.module_uri_for_element(file.uid())?),
            ),
        ]
        .into_iter()
        .collect();
        Ok(Some(self.shell.uri("record_edit", &parameters)?))
    }

    /// `createEditContentUriForResource()`.
    fn edit_content_uri(&self, resource: &Resource) -> Result<Option<String>, Error> {
        let Resource::File(file) = resource else {
            return Ok(None);
        };
        if !file
            .check_action_permission(&self.fal.fal, "write")
            .map_err(fal_error)?
            || !file.is_text_file(&self.fal.fal)
        {
            return Ok(None);
        }
        let parameters: Array = [
            ("target", Value::from(file.combined_identifier())),
            ("returnUrl", Value::from(self.module_uri(Array::new())?)),
        ]
        .into_iter()
        .collect();
        Ok(Some(self.shell.uri("file_edit", &parameters)?))
    }

    /// `setColumnsToRender()`.
    fn set_columns_to_render(&mut self, additional: &[String]) {
        let tca = &self.shell.scope.instance.tca;
        let has_field = |table: &str, field: &str| {
            tca.columns(table)
                .is_some_and(|columns| columns.contains_key(field))
        };
        for field in additional {
            if !has_field("sys_file", field) && !has_field("sys_file_metadata", field) {
                continue;
            }
            if !self.field_array.contains(field) {
                self.field_array.push(field.clone());
            }
        }
    }

    fn is_field_sortable(field: &str) -> bool {
        !["icon", "rw", "_SELECTOR_", "_CONTROL_", "_PATH_"].contains(&field)
    }

    /// `getSortableFields()`.
    fn sortable_fields(&self) -> Vec<String> {
        self.field_array
            .iter()
            .filter(|field| Self::is_field_sortable(field))
            .cloned()
            .collect()
    }

    /// `getConcreteTableName()`.
    fn concrete_table(&self, field: &str) -> &'static str {
        let has = self
            .shell
            .scope
            .instance
            .tca
            .columns("sys_file")
            .is_some_and(|columns| columns.contains_key(field));
        if has { "sys_file" } else { "sys_file_metadata" }
    }

    /// `getFieldLabel()`.
    fn field_label(&self, field: &str) -> Result<String, Error> {
        let special = self.sl(&format!("{CORE}labels.{field}"))?;
        if !special.is_empty() && special != "0" {
            return Ok(special);
        }
        let custom = self.sl(&format!("{MOD_FILE_LIST}c_{field}"))?;
        if !custom.is_empty() && custom != "0" {
            return Ok(custom);
        }
        let table = self.concrete_table(field);
        let utility = self.shell.utility();
        let label = utility
            .schema(table)
            .and_then(|schema| {
                schema
                    .field(field)
                    .map(|definition| definition.label.clone())
            })
            .filter(|label| !label.is_empty() && label != "0");
        let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, 0)?;
        let configuration = match path(
            &ts_config,
            &["TCEFORM.", &format!("{table}."), &format!("{field}.")],
        ) {
            Some(Value::Array(configuration)) => configuration.clone(),
            _ => Array::new(),
        };
        let fallback = configuration
            .get(&Key::from("label"))
            .map(to_string)
            .or(label)
            .unwrap_or_else(|| format!("{CORE}labels.{field}"));
        let input = configuration
            .get(&Key::from("label."))
            .cloned()
            .unwrap_or(Value::Array(Array::new()));
        let label = self
            .shell
            .language()
            .translate_label(&input, &fallback)
            .map_err(crate::controller::localization_error)?;
        Ok(if label.is_empty() || label == "0" {
            field.to_string()
        } else {
            label
        })
    }

    /// `sortResources()` with the ICU collator of the user's locale and numeric collation.
    fn sort_resources(&self, resources: Vec<Resource>) -> Result<Vec<Resource>, Error> {
        let multiplier = if self.sort_direction == SortDirection::Descending {
            Ordering::reverse
        } else {
            std::convert::identity
        };
        let mut values = Vec::new();
        for resource in &resources {
            values.push(self.sorting_value(resource)?);
        }
        let collator = typo3_php::collator::Collator::new(self.shell.locale.name(), true);
        if let Some(value) = values.iter().find(|value| !collator.supports(value)) {
            return Err(Error::unsupported(format!(
                "sorting \"{value}\" in the collation of {}",
                self.shell.locale.name()
            )));
        }
        let mut indexes: Vec<usize> = (0..resources.len()).collect();
        indexes.sort_by(|&a, &b| {
            let ordering = match (&resources[a], &resources[b]) {
                (Resource::File(_), Resource::Folder(_)) => Ordering::Greater,
                (Resource::Folder(_), Resource::File(_)) => Ordering::Less,
                _ => collator.compare(&values[a], &values[b]).then(a.cmp(&b)),
            };
            multiplier(ordering)
        });
        Ok(indexes
            .into_iter()
            .map(|index| resources[index].clone())
            .collect())
    }

    /// `getSortingValue()`.
    fn sorting_value(&self, resource: &Resource) -> Result<String, Error> {
        let fal = &self.fal.fal;
        let rw = |resource: &Resource| -> Result<String, Error> {
            Ok(format!(
                "{}{}",
                if resource.check_action_permission(fal, "read")? {
                    "R"
                } else {
                    ""
                },
                if resource.check_action_permission(fal, "write")? {
                    "W"
                } else {
                    ""
                }
            ))
        };
        Ok(match resource {
            Resource::File(file) => match self.sort_field.as_str() {
                "fileext" => file.extension(),
                "size" => format!("{}s", file.size(fal).map_err(fal_error)?),
                "rw" => rw(resource)?,
                "_REF_" => format!("{}ref", self.file_reference_count(file.uid())?),
                "tstamp" => format!("{}t", file.modification_time(fal).map_err(fal_error)?),
                "crdate" => format!("{}c", file.creation_time(fal).map_err(fal_error)?),
                "file" => file.name(),
                field => {
                    if file.has_property(fal, field).map_err(fal_error)? {
                        crate::php::to_string(&file.property(fal, field).map_err(fal_error)?)
                    } else {
                        String::new()
                    }
                }
            },
            Resource::Folder(folder) => match self.sort_field.as_str() {
                "size" => {
                    let count = match folder.file_count(fal, false) {
                        Ok(count) => count,
                        Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => 0,
                        Err(error) => return Err(fal_error(error)),
                    };
                    format!("0{count}s")
                }
                "rw" => rw(resource)?,
                "name" => folder.name().to_string(),
                "tstamp" => format!("{}t", folder.modification_time(fal).map_err(fal_error)?),
                "crdate" => format!("{}c", folder.creation_time(fal).map_err(fal_error)?),
                _ => String::new(),
            },
        })
    }

    /// `getFileReferenceCount()`.
    fn file_reference_count(&self, uid: i64) -> Result<i64, Error> {
        let rows = self
            .shell
            .scope
            .instance
            .connection
            .fetch_all(
                "SELECT COUNT(*) AS count FROM sys_refindex WHERE (ref_table = 'sys_file') AND (ref_uid = :uid) AND (tablename <> 'sys_file_metadata')",
                &[(":uid".into(), typo3_database::Value::Int(uid))],
            )
            .map_err(typo3_backend_utility::database_error)?;
        Ok(rows
            .first()
            .and_then(|row| row.get("count"))
            .map(typo3_database::Value::as_int)
            .unwrap_or(0))
    }

    /// `render()`.
    fn render(&mut self) -> Result<String, Error> {
        let fal = &self.fal.fal;
        let storage = self.folder.storage();
        storage.reset_file_and_folder_name_filters_to_default();
        if !storage.is_browsable(fal) {
            return Ok(String::new());
        }
        let mut folders: Vec<Folder> = Vec::new();
        let files: Vec<Rc<typo3_resource::File>>;
        match &self.search_term {
            Some(term) => {
                if !term.is_empty() {
                    self.field_array
                        .insert(3.min(self.field_array.len()), "_PATH_".into());
                } else {
                    folders = storage
                        .folders_in_folder(fal, &self.folder, 0, 0, true, false, "", false)
                        .map_err(fal_error)?
                        .into_values()
                        .collect();
                }
                let demand = typo3_resource::search::FileSearchDemand::for_search_term(term)
                    .with_recursive();
                files = self
                    .folder
                    .search_files(fal, &demand, FilterMode::UseOwnAndStorageFilters)
                    .map_err(fal_error)?;
            }
            None => {
                folders = storage
                    .folders_in_folder(fal, &self.folder, 0, 0, true, false, "", false)
                    .map_err(fal_error)?
                    .into_values()
                    .collect();
                files = self
                    .folder
                    .files(
                        fal,
                        0,
                        0,
                        FilterMode::UseOwnAndStorageFilters,
                        false,
                        "",
                        false,
                    )
                    .map_err(fal_error)?
                    .into_values()
                    .collect();
            }
        }
        if self.selectable_matcher.is_none() {
            self.field_array.retain(|field| field != "_SELECTOR_");
        }
        let mut resources: Vec<Resource> = Vec::new();
        for folder in folders {
            if folder.role(fal).map_err(fal_error)? != folder_role::PROCESSING {
                resources.push(Resource::Folder(folder));
            }
        }
        resources.extend(files.into_iter().map(Resource::File));
        if let Some(matcher) = &self.display_matcher {
            let mut displayed = Vec::new();
            for resource in resources {
                if matcher(fal, &resource)? {
                    displayed.push(resource);
                }
            }
            resources = displayed;
        }
        self.total_items = resources.len() as i64;
        let mut total_bytes = 0;
        for resource in &resources {
            if let Resource::File(file) = resource {
                total_bytes += file.size(fal).map_err(fal_error)?;
            }
        }
        self.total_bytes = total_bytes;
        if !self.sort_field.trim().is_empty() {
            resources = self.sort_resources(resources)?;
        }
        let number_of_pages = ((self.total_items as f64) / (self.items_per_page as f64))
            .ceil()
            .max(1.0) as i64;
        let current_page = self.current_page.min(number_of_pages);
        let offset = ((current_page - 1) * self.items_per_page) as usize;
        let paginated: Vec<Resource> = resources
            .into_iter()
            .skip(offset)
            .take(self.items_per_page as usize)
            .collect();
        let edit_metadata = self.edit_metadata();
        let mut views = Vec::new();
        for resource in paginated {
            let identifiers = match &resource {
                Resource::Folder(folder) => {
                    crate::fal::folder_icon_identifiers(fal, folder, false, false)?
                }
                Resource::File(file) => crate::fal::file_icon_identifiers(self.shell, fal, file)?,
            };
            let icon = crate::fal::icon(self.shell, &identifiers, IconSize::Small)?;
            let is_selectable = match &self.selectable_matcher {
                Some(matcher) => matcher(fal, &resource)?,
                None => false,
            };
            let is_selected = match &self.selected_matcher {
                Some(matcher) => matcher(fal, &resource)?,
                None => false,
            };
            views.push(ResourceView {
                edit_data_uri: self.edit_data_uri(&resource)?,
                edit_content_uri: self.edit_content_uri(&resource)?,
                resource,
                icon,
                edit_metadata,
                is_downloadable: self.mode == ListMode::Manage,
                is_selectable,
                is_selected,
            });
        }
        let last_element = if self.total_items > current_page * self.items_per_page {
            current_page * self.items_per_page
        } else {
            self.total_items
        };
        let current_url = self.list_uri(Array::new(), self.base_params(&["currentPage"]))?;
        let view = match &self.view_packages {
            Some(packages) => crate::view::create_backend_view_keeping_icons(
                self.shell,
                self.shell.renderer.clone(),
                packages,
            )?,
            None => self.shell.view()?,
        };
        let paginator: Array = [("numberOfPages", Value::Int(number_of_pages))]
            .into_iter()
            .collect();
        let variables: Array = [
            ("currentUrl", Value::from(current_url)),
            ("paginator", Value::Array(paginator)),
            ("currentPage", Value::Int(current_page)),
            ("totalPages", Value::Int(number_of_pages)),
            (
                "firstElement",
                Value::Int((current_page - 1) * self.items_per_page + 1),
            ),
            ("lastElement", Value::Int(last_element)),
        ]
        .into_iter()
        .collect();
        view.assign_multiple(&variables).map_err(fluid_error)?;
        let template = if self.view_mode == ViewMode::Tiles {
            let mut tiles = Array::new();
            for resource in &views {
                tiles.push(Value::Array(self.tile(resource)?));
            }
            let variables: Array = [
                ("displayThumbs", Value::Bool(self.thumbs)),
                (
                    "displayCheckbox",
                    Value::Bool(self.selectable_matcher.is_some()),
                ),
                (
                    "defaultLanguageAccess",
                    Value::Bool(self.check_language_access(0)),
                ),
                ("resources", Value::Array(tiles)),
            ]
            .into_iter()
            .collect();
            view.assign_multiple(&variables).map_err(fluid_error)?;
            "Filelist/Tiles"
        } else {
            let header = self.list_table_header()?;
            let body = self.list_table_body(&views)?;
            let variables: Array = [
                (
                    "mode",
                    Value::from(if self.mode == ListMode::Browse {
                        "browse"
                    } else {
                        "manage"
                    }),
                ),
                ("tableHeader", Value::from(header)),
                ("tableBody", Value::from(body)),
            ]
            .into_iter()
            .collect();
            view.assign_multiple(&variables).map_err(fluid_error)?;
            "Filelist/List"
        };
        let images = crate::view_helpers::image::ImageRequests::default();
        images.register(view.rendering_context().view_helper_resolver().registry());
        let rendered = value_string(&view.render(Some(template)).map_err(fluid_error)?);
        images.resolve(self.fal, &rendered)
    }

    /// The tile of a resource as the template reads `ResourceView`.
    fn tile(&self, resource: &ResourceView) -> Result<Array, Error> {
        let fal = &self.fal.fal;
        let preview = match resource.preview(fal)? {
            Some(file) => {
                let mut array = Array::new();
                array.insert("uid", file.uid());
                array.insert("name", file.name());
                array.insert("properties", file.properties(fal).map_err(fal_error)?);
                Value::Array(array)
            }
            None => Value::Null,
        };
        let checkbox = resource
            .checkbox_config(fal)?
            .map(|(name, value, checked)| {
                Value::Array(
                    [
                        ("class", Value::from("t3js-multi-record-selection-check")),
                        ("name", Value::from(name)),
                        ("value", Value::from(value)),
                        ("checked", Value::Bool(checked)),
                    ]
                    .into_iter()
                    .collect(),
                )
            });
        let optional_int = |value: Option<i64>| value.map_or(Value::Null, Value::Int);
        Ok([
            ("isSelected", Value::Bool(resource.is_selected)),
            ("uid", optional_int(resource.uid())),
            ("type", Value::from(resource.kind())),
            ("identifier", Value::from(resource.identifier())),
            ("name", Value::from(resource.name(self.shell, fal)?)),
            ("iconIdentifier", Value::from(resource.icon.identifier())),
            ("preview", preview),
            ("metaDataUid", optional_int(resource.meta_data_uid(fal)?)),
            (
                "publicUrl",
                resource.public_url(fal)?.map_or(Value::Null, Value::from),
            ),
            ("isSelectable", Value::Bool(resource.is_selectable)),
            (
                "iconLarge",
                Value::from(resource.render_icon(IconSize::Large)?),
            ),
            ("missing", Value::Bool(resource.is_missing(fal)?)),
            ("updatedAt", Value::Int(resource.updated_at(fal)?)),
            ("checkboxConfig", checkbox.unwrap_or(Value::Null)),
        ]
        .into_iter()
        .collect())
    }

    /// `addElement()`.
    fn add_element(
        &self,
        data: &[(String, String)],
        attributes: &[(String, String)],
        header: bool,
    ) -> String {
        let column = if header { "th" } else { "td" };
        let mut columns = Vec::new();
        for field in &self.field_array {
            let class = match field.as_str() {
                "_CONTROL_" => "col-control",
                "_SELECTOR_" => "col-checkbox",
                "icon" => "col-icon",
                "name" => "col-title col-responsive",
                _ => "col-nowrap",
            };
            if header && field == "icon" {
                continue;
            }
            let mut cell = vec![("class".to_string(), class.to_string())];
            if header && field == "name" {
                cell.push(("colspan".to_string(), "2".to_string()));
            }
            let content = data
                .iter()
                .find(|(name, _)| name == field)
                .map(|(_, content)| content.as_str())
                .unwrap_or_default();
            columns.push(format!(
                "<{column} {}>{content}</{column}>",
                typo3_backend_utility::php::implode_attributes(&cell)
            ));
        }
        format!(
            "\n            <tr {}>\n                {}\n            </tr>",
            typo3_backend_utility::php::implode_attributes(attributes),
            columns.join("\n")
        )
    }

    /// `renderListTableHeader()`.
    fn list_table_header(&self) -> Result<String, Error> {
        let mut data = Vec::new();
        for field in &self.field_array {
            let content = match field.as_str() {
                "icon" => String::new(),
                "_SELECTOR_" => self.checkbox_actions()?,
                _ => self.field_header(field)?,
            };
            data.push((field.clone(), content));
        }
        Ok(self.add_element(&data, &[], true))
    }

    /// `renderListTableFieldHeader()`.
    fn field_header(&self, field: &str) -> Result<String, Error> {
        let label = self.field_label(field)?;
        if !Self::is_field_sortable(field) {
            return Ok(label);
        }
        let parameters = |direction: SortDirection| -> Array {
            [
                ("sortField", Value::from(field)),
                ("currentPage", Value::Int(0)),
                ("sortDirection", Value::from(direction.value())),
            ]
            .into_iter()
            .collect()
        };
        let active = self.sort_field == field;
        let icon = if active {
            self.render_icon(self.sort_direction.icon_identifier())?
        } else {
            self.render_icon("empty-empty")?
        };
        let dot = |direction: SortDirection| -> Result<String, Error> {
            if active && self.sort_direction == direction {
                self.render_icon("actions-dot")
            } else {
                Ok(String::new())
            }
        };
        Ok(format!(
            r#"
            <div class="dropdown dropdown-static">
                <button class="dropdown-toggle dropdown-toggle-link" type="button" data-bs-toggle="dropdown" aria-expanded="false">
                    {} <div class="{}">{icon}</div>
                </button>
                <ul class="dropdown-menu">
                    <li>
                        <a href="{}" class="dropdown-item">
                            <span class="dropdown-item-columns">
                                <span class="dropdown-item-column dropdown-item-column-icon text-primary">
                                    {}
                                </span>
                                <span class="dropdown-item-column dropdown-item-column-title">
                                    {}
                                </span>
                            </span>
                        </a>
                    </li>
                    <li>
                        <a href="{}" class="dropdown-item">
                            <span class="dropdown-item-columns">
                                <span class="dropdown-item-column dropdown-item-column-icon text-primary">
                                    {}
                                </span>
                                <span class="dropdown-item-column dropdown-item-column-title">
                                    {}
                                </span>
                            </span>
                        </a>
                    </li>
                </ul>
            </div>
        "#,
            htmlspecialchars(&label),
            if active { "text-primary" } else { "" },
            self.module_uri(parameters(SortDirection::Ascending))?,
            dot(SortDirection::Ascending)?,
            self.sl(&format!("{CORE}labels.sorting.asc"))?,
            self.module_uri(parameters(SortDirection::Descending))?,
            dot(SortDirection::Descending)?,
            self.sl(&format!("{CORE}labels.sorting.desc"))?,
        ))
    }

    /// `renderCheckboxActions()`.
    fn checkbox_actions(&self) -> Result<String, Error> {
        if self.total_items == 0 {
            return Ok(String::new());
        }
        let item = |action: &str,
                    disabled: bool,
                    label: &str,
                    icon: &str,
                    indent: &str|
         -> Result<String, Error> {
            let label = htmlspecialchars(&self.sl(&format!("{CORE}{label}"))?);
            Ok(format!(
                "\n            <li>\n                <button type=\"button\" class=\"dropdown-item\"{} data-multi-record-selection-check-action=\"{action}\" title=\"{label}\">\n                    <span class=\"dropdown-item-columns\">\n                        <span class=\"dropdown-item-column dropdown-item-column-icon\" aria-hidden=\"true\">\n{indent}{}\n                        </span>\n                        <span class=\"dropdown-item-column dropdown-item-column-title\">\n                            {label}\n                        </span>\n                    </span>\n                </button>\n            </li>",
                if disabled { " disabled" } else { "" },
                self.render_icon(icon)?,
            ))
        };
        let items = [
            item(
                "check-all",
                true,
                "labels.checkAll",
                "actions-selection-elements-all",
                "                            ",
            )?,
            item(
                "check-none",
                true,
                "labels.uncheckAll",
                "actions-selection-elements-none",
                "                            ",
            )?,
            item(
                "toggle",
                false,
                "labels.toggleSelection",
                "actions-selection-elements-invert",
                "                        ",
            )?,
        ];
        Ok(format!(
            "\n            <div class=\"dropdown\">\n                <button type=\"button\" class=\"dropdown-toggle dropdown-toggle-link t3js-multi-record-selection-check-actions-toggle\" data-bs-toggle=\"dropdown\" data-bs-boundary=\"window\" aria-expanded=\"false\" aria-label=\"{}\">\n                    {}\n                </button>\n                <ul class=\"dropdown-menu t3js-multi-record-selection-check-actions\">\n                    {}\n                </ul>\n            </div>",
            htmlspecialchars(&self.sl(&format!("{CORE}labels.openSelectionOptions"))?),
            self.render_icon("actions-selection")?,
            items.join("\n")
        ))
    }

    /// `renderListTableBody()`.
    fn list_table_body(&self, views: &[ResourceView]) -> Result<String, Error> {
        let fal = &self.fal.fal;
        let mut output = String::new();
        for view in views {
            let uid = view.uid();
            let optional =
                |value: Option<i64>| value.map(|value| value.to_string()).unwrap_or_default();
            let mut attributes: Vec<(String, String)> = vec![
                (
                    "class".into(),
                    if view.is_selected {
                        "selected".into()
                    } else {
                        String::new()
                    },
                ),
                ("data-filelist-element".into(), "true".into()),
                ("data-filelist-type".into(), view.kind().into()),
                ("data-filelist-identifier".into(), view.identifier()),
                (
                    "data-filelist-name".into(),
                    htmlspecialchars(&view.name(self.shell, fal)?),
                ),
                (
                    "data-filelist-icon".into(),
                    view.icon.identifier().to_string(),
                ),
                (
                    "data-filelist-preview".into(),
                    if view.preview(fal)?.is_some() {
                        "true"
                    } else {
                        "false"
                    }
                    .into(),
                ),
                ("data-filelist-uid".into(), optional(uid)),
                (
                    "data-filelist-meta-uid".into(),
                    optional(view.meta_data_uid(fal)?),
                ),
                (
                    "data-filelist-url".into(),
                    view.public_url(fal)?.unwrap_or_default(),
                ),
                (
                    "data-filelist-selectable".into(),
                    if view.is_selectable { "true" } else { "false" }.into(),
                ),
                (
                    "data-filelist-selected".into(),
                    if view.is_selected { "true" } else { "false" }.into(),
                ),
                ("data-multi-record-selection-element".into(), "true".into()),
                (
                    "draggable".into(),
                    if view.can(fal, "move")? {
                        "true"
                    } else {
                        "false"
                    }
                    .into(),
                ),
            ];
            if let Some(uid) = uid {
                attributes.push(("id".into(), format!("filelist-element-{uid}")));
            }
            if self.check_language_access(0) {
                attributes.push(("data-default-language-access".into(), "true".into()));
            }
            let mut data = Vec::new();
            for field in &self.field_array {
                let content = match field.as_str() {
                    "icon" => self.render_icon_column(view)?,
                    "name" => format!(
                        "{}{}",
                        self.render_name(view)?,
                        self.render_thumbnail(view)?
                    ),
                    "size" => self.render_size(view)?,
                    "rw" => self.render_permission(view)?,
                    "record_type" => self.render_type(view)?,
                    "crdate" => self.render_time(view.created_at(fal)?),
                    "tstamp" => self.render_time(view.updated_at(fal)?),
                    "_SELECTOR_" => self.render_selector(view)?,
                    "_PATH_" => htmlspecialchars(&view.path(fal)?),
                    "_REF_" => self.render_reference_count(view)?,
                    "_CONTROL_" => self.render_control(view)?,
                    field => self.render_field(view, field)?,
                };
                data.push((field.clone(), content));
            }
            output.push_str(&self.add_element(&data, &attributes, false));
        }
        Ok(output)
    }

    fn render_time(&self, timestamp: i64) -> String {
        if timestamp == 0 {
            return String::new();
        }
        typo3_backend_utility::date::datetime(&self.shell.utility(), timestamp)
    }

    /// `renderIcon()`.
    fn render_icon_column(&self, view: &ResourceView) -> Result<String, Error> {
        let icon = view.render_icon(IconSize::Small)?;
        if self.mode == ListMode::Browse {
            return Ok(icon);
        }
        typo3_backend_utility::record::wrap_click_menu_on_icon(
            &self.shell.utility(),
            &icon,
            "sys_file",
            &Value::from(view.identifier()),
            "",
            None,
        )
    }

    /// `renderName()`.
    fn render_name(&self, view: &ResourceView) -> Result<String, Error> {
        let fal = &self.fal.fal;
        let name = view.name(self.shell, fal)?;
        let mut resource_name = htmlspecialchars(&name);
        if let Resource::Folder(folder) = &view.resource
            && folder.role(fal).map_err(fal_error)? != folder_role::DEFAULT
        {
            resource_name = format!("<strong>{resource_name}</strong>");
        }
        let attributes = vec![
            ("title".to_string(), name),
            ("type".to_string(), "button".to_string()),
            ("class".to_string(), "btn btn-link".to_string()),
            ("data-filelist-action".to_string(), "primary".to_string()),
        ];
        let mut output = format!(
            "<button {}>{resource_name}</button>",
            typo3_backend_utility::php::implode_attributes(&attributes)
        );
        if view.is_missing(fal)? {
            let label = htmlspecialchars(&self.sl(&format!("{CORE}warning.file_missing"))?);
            output = format!("<span class=\"badge badge-danger\">{label}</span> {output}");
        }
        Ok(output)
    }

    /// `renderThumbnail()`.
    fn render_thumbnail(&self, view: &ResourceView) -> Result<String, Error> {
        let fal = &self.fal.fal;
        let Some(preview) = view.preview(fal)?.filter(|_| self.thumbs) else {
            return Ok(String::new());
        };
        let size = |key: &str| {
            self.file_list_ts(&["thumbnail.", key])
                .map(to_int)
                .unwrap_or(64)
        };
        let mut configuration = Array::new();
        configuration.insert("maxWidth", size("width"));
        configuration.insert("maxHeight", size("height"));
        let processed = preview
            .process(
                fal,
                typo3_resource::processing::CONTEXT_IMAGE_CROP_SCALE_MASK,
                &configuration,
            )
            .map_err(fal_error)?;
        let mut url = processed
            .public_url(fal)
            .map_err(fal_error)?
            .unwrap_or_default();
        if url.is_empty() {
            return Ok(String::new());
        }
        let has_scheme = typo3_site::uri::parse_url(&url)
            .and_then(|parts| parts.scheme)
            .is_some_and(|scheme| !scheme.is_empty());
        if !url.contains('?') && !has_scheme {
            let modification_time = to_int(
                &processed
                    .property(fal, "modification_date")
                    .map_err(fal_error)?,
            );
            url = format!("{url}?{modification_time}");
        }
        url = htmlspecialchars(&url);
        Ok(format!(
            "<br><img src=\"{url}\" width=\"{}\" height=\"{}\" loading=\"lazy\" alt=\"\" />",
            htmlspecialchars(&to_string(
                &processed.property(fal, "width").map_err(fal_error)?
            )),
            htmlspecialchars(&to_string(
                &processed.property(fal, "height").map_err(fal_error)?
            ))
        ))
    }

    /// `renderType()`.
    fn render_type(&self, view: &ResourceView) -> Result<String, Error> {
        let mut content = self.sl(&format!("{COMMON}{}", view.kind()))?;
        if let Resource::File(file) = &view.resource
            && !file.extension().is_empty()
        {
            content.push_str(&format!(" ({})", file.extension().to_ascii_uppercase()));
        }
        Ok(htmlspecialchars(&content))
    }

    /// `renderSize()`.
    fn render_size(&self, view: &ResourceView) -> Result<String, Error> {
        let fal = &self.fal.fal;
        match &view.resource {
            Resource::File(file) => Ok(format_size(
                file.size(fal).map_err(fal_error)?,
                &htmlspecialchars(&self.sl(&format!("{COMMON}byteSizeUnits"))?),
            )),
            Resource::Folder(folder) => {
                let count = match folder.file_count(fal, false) {
                    Ok(count) => count,
                    Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => 0,
                    Err(error) => return Err(fal_error(error)),
                };
                let label = if count == 1 {
                    self.sl(&format!("{COMMON}file"))?
                } else {
                    self.sl(&format!("{MOD_FILE_LIST}files"))?
                };
                Ok(format!("{count} {}", htmlspecialchars(&label)))
            }
        }
    }

    /// `renderPermission()`.
    fn render_permission(&self, view: &ResourceView) -> Result<String, Error> {
        Ok(format!(
            "<strong class=\"text-danger\">{}{}</strong>",
            htmlspecialchars(&self.sl(&format!("{MOD_FILE_LIST}read"))?),
            if view.can(&self.fal.fal, "write")? {
                htmlspecialchars(&self.sl(&format!("{MOD_FILE_LIST}write"))?)
            } else {
                String::new()
            }
        ))
    }

    /// `renderField()`.
    fn render_field(&self, view: &ResourceView, field: &str) -> Result<String, Error> {
        let fal = &self.fal.fal;
        let Resource::File(file) = &view.resource else {
            return Ok(String::new());
        };
        if !file.has_property(fal, field).map_err(fal_error)? {
            return Ok(String::new());
        }
        let value = file.property(fal, field).map_err(fal_error)?;
        if field == "storage" {
            return match typo3_resource::storage_repository::find_by_uid(fal, to_int(&value))
                .map_err(fal_error)?
            {
                Some(storage) => Ok(htmlspecialchars(&storage.name())),
                None => Ok(String::new()),
            };
        }
        let metadata = file.metadata(fal).map_err(fal_error)?;
        let uid = metadata
            .get(&Key::from("uid"))
            .cloned()
            .unwrap_or(Value::Null);
        let processed = typo3_backend_utility::processed_value::get_processed_value_extra(
            &self.shell.utility(),
            self.concrete_table(field),
            field,
            &value,
            self.max_title_length,
            &uid,
            0,
            &metadata,
        )?;
        Ok(htmlspecialchars(&to_string(&processed)))
    }

    /// `renderSelector()`.
    fn render_selector(&self, view: &ResourceView) -> Result<String, Error> {
        let fal = &self.fal.fal;
        let Some((name, value, checked)) = view.checkbox_config(fal)? else {
            return Ok(String::new());
        };
        if !view.is_selectable {
            return Ok(String::new());
        }
        let attributes = vec![
            (
                "class".to_string(),
                "form-check-input t3js-multi-record-selection-check".to_string(),
            ),
            ("type".to_string(), "checkbox".to_string()),
            ("name".to_string(), name),
            ("value".to_string(), value),
            (
                "checked".to_string(),
                if checked {
                    "1".to_string()
                } else {
                    String::new()
                },
            ),
            ("aria-label".to_string(), view.name(self.shell, fal)?),
        ];
        Ok(format!(
            "<span class=\"form-check form-check-type-toggle\"><input {} /></span>",
            typo3_backend_utility::php::implode_attributes(&attributes)
        ))
    }

    /// `renderReferenceCount()`.
    fn render_reference_count(&self, view: &ResourceView) -> Result<String, Error> {
        let Resource::File(file) = &view.resource else {
            return Ok("-".into());
        };
        let count = self.file_reference_count(file.uid())?;
        if count == 0 {
            return Ok("-".into());
        }
        let attributes = vec![
            ("type".to_string(), "button".to_string()),
            ("class".to_string(), "btn btn-sm btn-link".to_string()),
            ("data-filelist-action".to_string(), "show".to_string()),
            (
                "title".to_string(),
                format!(
                    "{} ({count})",
                    self.sl(
                        "LLL:EXT:backend/Resources/Private/Language/locallang.xlf:show_references"
                    )?
                ),
            ),
        ];
        Ok(format!(
            "<button {}>{count}</button>",
            typo3_backend_utility::php::implode_attributes(&attributes)
        ))
    }

    /// `renderControlManage()`.
    fn render_control(&self, view: &ResourceView) -> Result<String, Error> {
        if self.mode == ListMode::Browse {
            return self.render_control_browse(view);
        }
        let primary_actions: Vec<String> = typo3_core::php::trim_explode(
            ",",
            &self
                .file_list_ts(&["primaryActions"])
                .map(to_string)
                .unwrap_or_else(|| "view,metadata,translations,delete".into()),
            false,
        )
        .into_iter()
        .map(str::to_string)
        .collect();
        let mut actions: Vec<(&str, Option<Button>)> = vec![
            ("edit", self.control_edit_content(view)?),
            ("metadata", self.control_edit_metadata(view)?),
            ("translations", self.control_translation(view)?),
            ("view", self.control_view(view)?),
            ("replace", self.control_replace(view)?),
            ("rename", self.control_rename(view)?),
            ("download", self.control_download(view)?),
            ("info", self.control_info(view)?),
            ("delete", self.control_delete(view)?),
            ("copy", self.control_copy(view)?),
            ("cut", self.control_cut(view)?),
            ("paste", self.control_paste(view)?),
            ("updateOnlineMedia", self.control_update_online_media(view)?),
        ];
        let events = &self.shell.scope.instance.events;
        let event = events.dispatch(|| ProcessFileListActionsEvent {
            resource: match &view.resource {
                Resource::File(file) => EventResource::File(file.clone()),
                Resource::Folder(folder) => EventResource::Folder(folder.clone()),
            },
            actions: actions.iter().map(|(name, _)| name.to_string()).collect(),
        })?;
        if let Some(event) = event {
            actions.retain(|(name, _)| event.actions.iter().any(|action| action == name));
        }
        let environment = crate::template::ButtonEnvironment {
            icons: self.shell.scope.backend.icon_factory.clone(),
            renderer: self.shell.renderer.clone(),
        };
        let mut output = String::new();
        let mut secondary = String::new();
        for (name, action) in actions {
            let Some(action) = action else {
                continue;
            };
            if primary_actions.iter().any(|primary| primary == name) {
                let action = match action {
                    Button::Generic(mut button) => {
                        button.medium = true;
                        Button::Generic(button)
                    }
                    Button::Link(mut button) => {
                        button.medium = true;
                        Button::Link(button)
                    }
                    Button::DropDown(mut button) => {
                        button.medium = true;
                        Button::DropDown(button)
                    }
                    other => other,
                };
                output.push_str(&action.render(&environment)?);
                continue;
            }
            let item = match action {
                Button::Generic(button) => {
                    let mut attributes = button.attributes.clone();
                    if !button.classes.is_empty() {
                        attributes.set("class", button.classes.clone());
                    }
                    let mut item = DropDownItem::new(DropDownKind::Item);
                    item.tag = button.tag.clone();
                    item.label = Some(if button.label.is_empty() || button.label == "0" {
                        button.title.clone().unwrap_or_default()
                    } else {
                        button.label.clone()
                    });
                    item.icon = button.icon.clone();
                    item.href = button.href.clone();
                    item.attributes = attributes;
                    item
                }
                Button::Link(button) => {
                    let mut attributes = button.attributes.clone();
                    if !button.classes.is_empty() {
                        attributes.set("class", button.classes.clone());
                    }
                    attributes.set("role", "button");
                    let mut item = DropDownItem::new(DropDownKind::Item);
                    item.label = Some(button.title.clone());
                    item.icon = button.icon.clone();
                    item.href = Some(button.href.clone());
                    item.attributes = attributes;
                    item
                }
                other => {
                    secondary.push_str(&format!("<li>{}</li>", other.render(&environment)?));
                    continue;
                }
            };
            secondary.push_str(&format!("<li>{}</li>", item.render(&environment)?));
        }
        if !secondary.is_empty() {
            let title = htmlspecialchars(&self.sl(&format!("{CORE}cm.more"))?);
            let hash = view.resource.hashed_identifier()?;
            output.push_str(&format!(
                "<div class=\"dropdown\"><button type=\"button\" aria-haspopup=\"menu\" aria-label=\"{title}\" title=\"{title}\" popovertarget=\"actions-{hash}\" class=\"btn btn-default dropdown-toggle dropdown-toggle-no-chevron\">{}</button><ul id=\"actions-{hash}\" class=\"dropdown-menu\" popover>{secondary}</ul></div>",
                self.render_icon("actions-menu-alternative")?
            ));
        }
        Ok(format!("<div class=\"btn-group\">{output}</div>"))
    }

    /// `renderControlBrowse()`: select and info.
    fn render_control_browse(&self, view: &ResourceView) -> Result<String, Error> {
        let select = if view.is_selectable {
            let title = crate::form_engine::sprintf(
                &self.sl(&format!("{CORE}cm.selectFile"))?,
                &[Value::from(view.name(self.shell, &self.fal.fal)?)],
            );
            Some(Button::Generic(
                GenericButton {
                    title: Some(title.clone()),
                    attributes: Attributes::from([
                        ("type", "button".to_string()),
                        ("data-filelist-action", "select".to_string()),
                        ("aria-label", title),
                    ]),
                    ..Default::default()
                }
                .with_icon(self.icon("actions-plus")?),
            ))
        } else {
            None
        };
        let environment = crate::template::ButtonEnvironment {
            icons: self.shell.scope.backend.icon_factory.clone(),
            renderer: self.shell.renderer.clone(),
        };
        let mut actions = Vec::new();
        for action in [select, self.control_info(view)?].into_iter().flatten() {
            let action = match action {
                Button::Generic(mut button) => {
                    button.medium = true;
                    Button::Generic(button)
                }
                other => other,
            };
            let html = action.render(&environment)?;
            if !html.trim().is_empty() {
                actions.push(html);
            }
        }
        if actions.is_empty() {
            return Ok(String::new());
        }
        Ok(format!(
            "<div class=\"btn-group\">{}</div>",
            actions.join(" ")
        ))
    }

    fn control_edit_content(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        let Some(file) = view.file() else {
            return Ok(None);
        };
        if !file.is_text_file(&self.fal.fal) || !view.can(&self.fal.fal, "write")? {
            return Ok(None);
        }
        Ok(Some(Button::Link(LinkButton {
            title: self.sl(&format!("{CORE}cm.editcontent"))?,
            href: view.edit_content_uri.clone().unwrap_or_default(),
            icon: Some(self.icon("actions-page-open")?),
            ..Default::default()
        })))
    }

    fn control_edit_metadata(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        if view.meta_data_uid(&self.fal.fal)?.unwrap_or(0) == 0 || !self.check_language_access(0) {
            return Ok(None);
        }
        Ok(Some(Button::Link(LinkButton {
            title: self.sl(&format!("{CORE}cm.editMetadata"))?,
            href: view.edit_data_uri.clone().unwrap_or_default(),
            icon: Some(self.icon("actions-open")?),
            medium: true,
            ..Default::default()
        })))
    }

    fn control_update_online_media(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        let Some(file) = view.file() else {
            return Ok(None);
        };
        if !view.can_edit_metadata(&self.fal.fal)?
            || !self.check_language_access(0)
            || !typo3_resource::online_media::has_online_media_helper(
                &self.fal.fal,
                &file.extension(),
            )
        {
            return Ok(None);
        }
        let label = "LLL:EXT:filelist/Resources/Private/Language/locallang_mod_file_list.xlf:reloadMetadata";
        Ok(Some(self.generic(
            label,
            "actions-refresh",
            Attributes::from([
                ("type", "button".to_string()),
                ("data-title", self.sl(label)?),
                ("data-filelist-action", "updateOnlineMedia".to_string()),
                (
                    "data-filelist-action-url",
                    self.shell.uri("file_update_online_media", &Array::new())?,
                ),
            ]),
        )?))
    }

    fn control_view(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        let Some(url) = view
            .public_url(&self.fal.fal)?
            .filter(|url| !url.is_empty())
        else {
            return Ok(None);
        };
        Ok(Some(Button::Link(LinkButton {
            title: self.sl(&format!("{CORE}cm.view"))?,
            href: url,
            attributes: Attributes::from([("target", "_blank".to_string())]),
            medium: true,
            icon: Some(self.icon("actions-document-view")?),
            ..Default::default()
        })))
    }

    fn generic(&self, label: &str, icon: &str, attributes: Attributes) -> Result<Button, Error> {
        Ok(Button::Generic(
            GenericButton {
                label: self.sl(label)?,
                attributes,
                ..Default::default()
            }
            .with_icon(self.icon(icon)?),
        ))
    }

    fn control_replace(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        if !view.can_replace(&self.fal.fal)? {
            return Ok(None);
        }
        Ok(Some(self.generic(
            &format!("{CORE}cm.replace"),
            "actions-edit-replace",
            Attributes::from([
                ("type", "button".to_string()),
                ("data-filelist-action", "replace".to_string()),
            ]),
        )?))
    }

    fn control_rename(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        if !view.can(&self.fal.fal, "rename")? {
            return Ok(None);
        }
        Ok(Some(self.generic(
            &format!("{CORE}cm.rename"),
            "actions-edit-rename",
            Attributes::from([
                ("type", "button".to_string()),
                ("data-filelist-action", "rename".to_string()),
            ]),
        )?))
    }

    fn control_download(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        let enabled = self
            .file_list_ts(&["fileDownload.", "enabled"])
            .is_none_or(Value::to_bool);
        if !view.can(&self.fal.fal, "read")? || !enabled || !view.is_downloadable {
            return Ok(None);
        }
        Ok(Some(self.generic(
            &format!("{FILELIST}download"),
            "actions-download",
            Attributes::from([
                ("type", "button".to_string()),
                ("data-filelist-action", "download".to_string()),
                (
                    "data-filelist-action-url",
                    self.shell.uri("file_download", &Array::new())?,
                ),
            ]),
        )?))
    }

    fn control_info(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        if !view.can(&self.fal.fal, "read")? {
            return Ok(None);
        }
        Ok(Some(self.generic(
            &format!("{CORE}cm.info"),
            "actions-document-info",
            Attributes::from([
                ("type", "button".to_string()),
                ("data-filelist-action", "show".to_string()),
            ]),
        )?))
    }

    fn control_delete(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        let fal = &self.fal.fal;
        if !view.can(fal, "delete")? {
            return Ok(None);
        }
        let utility = self.shell.utility();
        let debug = utility.shall_display_debug_information();
        let mut record_info = view.name(self.shell, fal)?;
        let mut reference_count_text = String::new();
        let delete_type = match &view.resource {
            Resource::Folder(_) => {
                if debug {
                    record_info.push_str(&format!(" [{}]", view.identifier()));
                }
                "delete_folder"
            }
            Resource::File(file) => {
                let count = typo3_backend_utility::record::reference_count(
                    &utility,
                    "sys_file",
                    file.uid(),
                )?;
                if count > 0 {
                    reference_count_text = format!(
                        "\n{}",
                        typo3_backend_utility::php::sprintf(
                            &self.sl(&format!("{CORE}labels.referencesToFile"))?,
                            &[&count.to_string()],
                        )
                    );
                }
                if debug {
                    record_info.push_str(&format!(" [sys_file:{}]", file.uid()));
                }
                "delete_file"
            }
        };
        let title = self.sl(&format!("{CORE}cm.delete"))?;
        let confirm = {
            let scope = self.shell.scope;
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("backend user");
            user.js_confirmation(&scope.auth(), JS_CONFIRMATION_DELETE)?
        };
        let content = format!(
            "{}{reference_count_text}",
            typo3_backend_utility::php::sprintf(
                &self.sl(&format!("{CORE}mess.delete"))?,
                &[record_info.trim()]
            )
        );
        Ok(Some(Button::Generic(
            GenericButton {
                label: title.clone(),
                medium: true,
                attributes: Attributes::from([
                    ("type", "button".to_string()),
                    ("data-title", title),
                    ("data-content", content),
                    ("data-filelist-action", "delete".to_string()),
                    ("data-filelist-delete", "true".to_string()),
                    ("data-filelist-delete-identifier", view.identifier()),
                    (
                        "data-filelist-delete-url",
                        self.shell.uri("tce_file", &Array::new())?,
                    ),
                    ("data-filelist-delete-type", delete_type.to_string()),
                    (
                        "data-filelist-delete-check",
                        if confirm { "1" } else { "0" }.to_string(),
                    ),
                    ("data-redirect-url", self.module_uri(Array::new())?),
                ]),
                ..Default::default()
            }
            .with_icon(self.icon("actions-edit-delete")?),
        )))
    }

    /// `createControlTranslation()`.
    fn control_translation(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        let fal = &self.fal.fal;
        let Some(file) = view.file() else {
            return Ok(None);
        };
        let languages: Vec<(i64, crate::record_list::translation::SystemLanguage)> =
            crate::record_list::translation::system_languages(self.shell, 0)?
                .into_iter()
                .filter(|(uid, _)| *uid > 0 && self.check_language_access(*uid))
                .collect();
        let language_aware = self
            .shell
            .utility()
            .schema("sys_file_metadata")
            .is_some_and(|schema| schema.is_language_aware());
        let may_modify = self
            .shell
            .scope
            .user
            .borrow()
            .as_ref()
            .is_some_and(|user| user.check("tables_modify", "sys_file_metadata"));
        if languages.is_empty()
            || !language_aware
            || !file
                .check_action_permission(fal, "editMeta")
                .map_err(fal_error)?
            || !may_modify
        {
            return Ok(None);
        }
        let metadata = file.metadata(fal).map_err(fal_error)?;
        let metadata_uid = metadata.get(&Key::from("uid")).map(to_int).unwrap_or(0);
        let translations = self.metadata_translations(metadata_uid)?;
        let mut items = Vec::new();
        for (language_id, language) in languages {
            let existing = translations.iter().find(|(id, _)| *id == language_id);
            if existing.is_none() && metadata_uid == 0 {
                continue;
            }
            match existing {
                Some((_, uid)) => {
                    let title = typo3_backend_utility::php::sprintf(
                        &self.sl(&format!("{MOD_FILE_LIST}editMetadataForLanguage"))?,
                        &[&language.title],
                    );
                    let mut edit = Array::new();
                    edit.insert(
                        "sys_file_metadata",
                        Value::Array(
                            [(Key::Int(*uid), Value::from("edit"))]
                                .into_iter()
                                .collect(),
                        ),
                    );
                    let parameters: Array = [
                        ("edit", Value::Array(edit)),
                        ("module", Value::from("media_management")),
                        (
                            "returnUrl",
                            Value::from(self.module_uri_for_element(file.uid())?),
                        ),
                    ]
                    .into_iter()
                    .collect();
                    let icon = self
                        .shell
                        .scope
                        .backend
                        .icon_factory
                        .get_icon(
                            &language.flag_icon,
                            IconSize::Small,
                            Some("overlay-edit"),
                            None,
                        )
                        .map_err(fluid_error)?;
                    items.push(
                        DropDownItem::new(DropDownKind::Item)
                            .with_label(title)
                            .with_href(self.shell.uri("record_edit", &parameters)?)
                            .with_icon(icon),
                    );
                }
                None => {
                    let title = typo3_backend_utility::php::sprintf(
                        &self.sl(&format!("{MOD_FILE_LIST}createMetadataForLanguage"))?,
                        &[&language.title],
                    );
                    let mut item = DropDownItem::new(DropDownKind::Item).with_label(title);
                    item.tag = "typo3-backend-localization-button".into();
                    item.attributes = Attributes::from([
                        ("record-type", "sys_file_metadata".to_string()),
                        ("record-uid", metadata_uid.to_string()),
                        ("target-language", language_id.to_string()),
                    ]);
                    if !language.flag_icon.is_empty() {
                        let icon = self
                            .shell
                            .scope
                            .backend
                            .icon_factory
                            .get_icon(
                                &language.flag_icon,
                                IconSize::Small,
                                Some("overlay-new"),
                                None,
                            )
                            .map_err(fluid_error)?;
                        item = item.with_icon(icon);
                    }
                    items.push(item);
                }
            }
        }
        if items.is_empty() {
            return Ok(None);
        }
        Ok(Some(Button::DropDown(
            DropDownButton {
                label: self.sl(&format!("{FILELIST}translations"))?,
                items,
                ..Default::default()
            }
            .with_icon(self.icon("actions-translate")?),
        )))
    }

    /// `getTranslationsForMetaData()`: the uid of the translation by language.
    fn metadata_translations(&self, uid: i64) -> Result<Vec<(i64, i64)>, Error> {
        let rows = self
            .shell
            .scope
            .instance
            .connection
            .fetch_all(
                "SELECT * FROM sys_file_metadata WHERE (l10n_parent = :uid) AND (sys_language_uid > 0)",
                &[(":uid".into(), typo3_database::Value::Int(uid))],
            )
            .map_err(typo3_backend_utility::database_error)?;
        let mut translations: Vec<(i64, i64)> = Vec::new();
        for row in rows {
            let language = row
                .get("sys_language_uid")
                .map(typo3_database::Value::as_int)
                .unwrap_or(0);
            let uid = row
                .get("uid")
                .map(typo3_database::Value::as_int)
                .unwrap_or(0);
            match translations.iter_mut().find(|(id, _)| *id == language) {
                Some(existing) => existing.1 = uid,
                None => translations.push((language, uid)),
            }
        }
        Ok(translations)
    }

    fn control_copy(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        let fal = &self.fal.fal;
        if !view.can(fal, "read")? || !view.can(fal, "copy")? || self.clip_obj.current != "normal" {
            return Ok(None);
        }
        let selected = self.clip_obj.is_selected("_FILE", &md5(&view.identifier())) == "copy";
        Ok(Some(Button::Link(LinkButton {
            title: self.sl(&format!(
                "{CORE}cm.{}",
                if selected { "copyrelease" } else { "copy" }
            ))?,
            href: self
                .clip_obj
                .sel_url_file(self.shell, &view.identifier(), true, selected)?,
            icon: Some(self.icon(if selected {
                "actions-edit-copy-release"
            } else {
                "actions-edit-copy"
            })?),
            ..Default::default()
        })))
    }

    fn control_cut(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        let fal = &self.fal.fal;
        if !view.can(fal, "read")? || !view.can(fal, "move")? || self.clip_obj.current != "normal" {
            return Ok(None);
        }
        let selected = self.clip_obj.is_selected("_FILE", &md5(&view.identifier())) == "cut";
        Ok(Some(Button::Link(LinkButton {
            title: self.sl(&format!(
                "{CORE}cm.{}",
                if selected { "cutrelease" } else { "cut" }
            ))?,
            href: self
                .clip_obj
                .sel_url_file(self.shell, &view.identifier(), false, selected)?,
            icon: Some(self.icon(if selected {
                "actions-edit-cut-release"
            } else {
                "actions-edit-cut"
            })?),
            ..Default::default()
        })))
    }

    fn control_paste(&self, view: &ResourceView) -> Result<Option<Button>, Error> {
        let fal = &self.fal.fal;
        let permission = if self.clip_obj.current_mode() == "copy" {
            "copy"
        } else {
            "move"
        };
        let allowed = self
            .folder
            .check_action_permission(fal, permission)
            .map_err(fal_error)?;
        let elements = self.clip_obj.el_from_table("_FILE");
        let Resource::Folder(target) = &view.resource else {
            return Ok(None);
        };
        if elements.is_empty() || !allowed || !view.can(fal, "read")? || !view.can(fal, "write")? {
            return Ok(None);
        }
        for (_, element) in &elements {
            if let Some(typo3_resource::factory::FileOrFolder::Folder(folder)) =
                typo3_resource::factory::retrieve_file_or_folder_object(fal, &to_string(element))
                    .map_err(fal_error)?
                && folder
                    .storage()
                    .is_within_folder(fal, &folder, target.identifier(), &target.storage())
                    .map_err(fal_error)?
            {
                return Ok(None);
            }
        }
        let title = self.sl(&format!("{MOD_FILE_LIST}clip_pasteInto"))?;
        let content = self.clip_obj.confirm_msg_text_file(
            self.shell,
            &view.name(self.shell, fal)?,
            "into",
        )?;
        Ok(Some(Button::Link(LinkButton {
            title: title.clone(),
            href: self
                .clip_obj
                .paste_url(self.shell, "_FILE", &view.identifier(), true, None)?,
            attributes: Attributes::from([("data-title", title), ("data-bs-content", content)]),
            icon: Some(self.icon("actions-document-paste-into")?),
            ..Default::default()
        })))
    }
}

/// The resources of the breadcrumb of a folder (`ResourceBreadcrumbProvider`).
fn breadcrumb(
    shell: &Shell<'_, '_>,
    fal: &BackendFal<'_>,
    folder: &Folder,
) -> Result<Array, Error> {
    let registry = &shell.scope.backend.modules;
    let mut nodes = Array::new();
    let module = "media_management";
    if let Some(definition) = registry.module(module) {
        let parameters: Array = [("id", "")].into_iter().collect();
        nodes.push(crate::modules::node(
            module,
            &shell.sl(&definition.title)?,
            &registry.icon_identifier(module),
            None,
            Some(shell.uri(module, &parameters)?),
            true,
        ));
    }
    let mut hierarchy = vec![folder.clone()];
    let mut current = folder.clone();
    for _ in 0..100 {
        let parent = match current.parent_folder(&fal.fal) {
            Ok(parent) => parent,
            Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => break,
            Err(error) => return Err(fal_error(error)),
        };
        if parent.combined_identifier() == current.combined_identifier() {
            break;
        }
        hierarchy.push(parent.clone());
        current = parent;
    }
    hierarchy.reverse();
    for item in hierarchy {
        let identifiers = match crate::fal::folder_icon_identifiers(&fal.fal, &item, false, false) {
            Ok(identifiers) => identifiers,
            Err(Error::Exception { .. }) => continue,
            Err(error) => return Err(error),
        };
        let icon = crate::fal::icon(shell, &identifiers, IconSize::Small)?;
        let storage = item.storage();
        let label = if item.identifier() == storage.root_level_folder(true).identifier() {
            storage.name()
        } else {
            item.name().to_string()
        };
        let combined = format!("{}:{}", storage.uid(), item.identifier());
        let parameters: Array = [("id", combined.as_str())].into_iter().collect();
        nodes.push(crate::modules::node(
            &combined,
            &label,
            icon.identifier(),
            icon.overlay_icon()
                .map(|overlay| overlay.identifier().to_string()),
            Some(shell.uri(module, &parameters)?),
            false,
        ));
    }
    Ok(nodes)
}

fn parameter(request: &BackendRequest, name: &str) -> Option<Value> {
    request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(name)))
        .or_else(|| request.query.get(&Key::from(name)))
        .filter(|value| !value.is_null())
        .cloned()
}

/// `FileListController::handleRequest()`.
pub(crate) fn handle_request(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let mut module_data = crate::modules::module_data_of(request);
    let mut view = ModuleTemplate::new(&shell, "media_management")?;
    let title = shell
        .language()
        .translate("title", "filelist.module", &Array::new(), None)
        .map_err(crate::controller::localization_error)?
        .unwrap_or_default();
    view.set_title(&title, "");
    let id = parameter(request, "id")
        .map(|value| to_string(&value))
        .unwrap_or_default();
    let cmd = parameter(request, "cmd")
        .map(|value| to_string(&value))
        .unwrap_or_default();
    let search_term = parameter(request, "searchTerm")
        .map(|value| to_string(&value).trim().to_string())
        .unwrap_or_default();
    let current_page = parameter(request, "currentPage").map_or(1, |value| to_int(&value));
    let overwrite = parameter(request, "overwriteExistingFiles")
        .and_then(|value| typo3_resource::DuplicationBehavior::try_from_value(&to_string(&value)))
        .unwrap_or(typo3_resource::DuplicationBehavior::Cancel);
    let mut storage = None;
    let mut folder: Option<Folder> = None;
    let lang = |label: &str| shell.sl(&format!("{MOD_FILE_LIST}{label}"));
    let result = (|| -> Result<(), typo3_resource::Error> {
        if !id.is_empty() {
            fal.evaluate_user_specific_file_filter_settings();
            storage =
                typo3_resource::storage_repository::find_by_combined_identifier(&fal.fal, &id)?;
            if let Some(storage) = &storage {
                let mut identifier =
                    id[id.find(':').map_or(0, |position| position + 1)..].to_string();
                while !storage.has_folder(&fal.fal, &identifier)? {
                    let parent = storage.folder_identifier_from_file_identifier(&identifier)?;
                    if parent == identifier {
                        break;
                    }
                    identifier = parent;
                }
                let mut object = storage.get_folder(&fal.fal, &identifier, false)?;
                if storage.is_fallback_storage() {
                    return Err(typo3_resource::Error::exception(
                        class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS,
                        1434539815,
                        "You are not allowed to access files outside your storages",
                    ));
                }
                if storage.is_processing_folder(&fal.fal, &object)? {
                    object = storage.root_level_folder(true);
                }
                folder = Some(object);
            }
        } else {
            let storages = fal.storages()?;
            match storages
                .into_iter()
                .find(|storage| storage.is_browsable(&fal.fal))
            {
                Some(first) => {
                    folder = Some(first.root_level_folder(true));
                    storage = Some(first);
                }
                None => {
                    return Err(typo3_resource::Error::exception(
                        class::RUNTIME,
                        1349276894,
                        "Could not find any folder to be displayed.",
                    ));
                }
            }
        }
        if let Some(object) = &folder
            && !object.storage().is_within_file_mount_boundaries(
                &fal.fal,
                object.identifier(),
                false,
            )?
        {
            return Err(typo3_resource::Error::exception(
                class::RUNTIME,
                1430409089,
                "Folder not accessible.",
            ));
        }
        Ok(())
    })();
    if let Err(error) = result {
        folder = None;
        if error.is(class::FOLDER_DOES_NOT_EXIST)
            || error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS)
        {
            let Some(storage) = &storage else {
                return Err(Error::engine(
                    "Call to a member function getDriverType() on null",
                ));
            };
            if storage.driver_type() == "Local" && !storage.is_online(&fal.fal) {
                view.add_flash_message(
                    &typo3_backend_utility::php::sprintf(
                        &lang("localStorageOfflineMessage")?,
                        &[&storage.name()],
                    ),
                    &lang("localStorageOfflineTitle")?,
                    Severity::Error,
                    true,
                );
            } else {
                view.add_flash_message(
                    &typo3_backend_utility::php::sprintf(
                        &lang("missingFolderPermissionsMessage")?,
                        &[&id],
                    ),
                    &lang("missingFolderPermissionsTitle")?,
                    Severity::Error,
                    true,
                );
            }
        } else if error.is(class::RESOURCE) {
            let storages = fal.file_storages()?;
            if let Some(first) = storages.into_iter().next() {
                let root = first.root_level_folder(true);
                if first
                    .is_within_file_mount_boundaries(&fal.fal, root.identifier(), false)
                    .map_err(fal_error)?
                {
                    folder = Some(root);
                }
            }
            if folder.is_none() {
                view.add_flash_message(
                    &typo3_backend_utility::php::sprintf(&lang("folderNotFoundMessage")?, &[&id]),
                    &lang("folderNotFoundTitle")?,
                    Severity::Error,
                    true,
                );
            }
        } else if error.is(class::RUNTIME) {
            view.add_flash_message(
                &format!("{} ({})", error.message(), error.code()),
                &lang("folderNotFoundTitle")?,
                Severity::Error,
                true,
            );
        } else {
            return Err(fal_error(error));
        }
    }
    if let Some(object) = &folder
        && !object
            .storage()
            .check_folder_action_permission(&fal.fal, "read", Some(object))
            .map_err(fal_error)?
    {
        folder = None;
    }
    {
        let mut renderer = shell.renderer.borrow_mut();
        let mut instruction = typo3_page_renderer::JavaScriptModuleInstruction::create(
            "@typo3/filelist/file-list.js",
            None,
        );
        instruction.instance(Vec::new());
        renderer
            .add_java_script_module_instruction(instruction)
            .map_err(crate::page::page_renderer_error)?;
        let load = |renderer: &mut typo3_page_renderer::PageRenderer, module: &str| {
            renderer
                .load_java_script_module(module)
                .map_err(crate::page::page_renderer_error)
        };
        load(&mut renderer, "@typo3/filelist/file-list-dragdrop.js")?;
        load(
            &mut renderer,
            "@typo3/filelist/file-list-transfer-handler.js",
        )?;
        renderer.add_inline_language_label_file(
            "EXT:filelist/Resources/Private/Language/locallang_transfer_handler.xlf",
            "",
            "",
        );
        load(&mut renderer, "@typo3/filelist/file-list-actions.js")?;
        load(&mut renderer, "@typo3/filelist/file-list-rename-handler.js")?;
        renderer.add_inline_language_label_file(
            "EXT:core/Resources/Private/Language/locallang_core.xlf",
            "file_rename",
            "",
        );
        load(
            &mut renderer,
            "@typo3/filelist/file-list-replace-handler.js",
        )?;
        renderer.add_inline_language_label_file(
            "EXT:core/Resources/Private/Language/locallang_core.xlf",
            "file_replace",
            "",
        );
        for module in [
            "@typo3/filelist/file-delete.js",
            "@typo3/backend/context-menu.js",
            "@typo3/backend/clipboard-panel.js",
            "@typo3/backend/localization.js",
        ] {
            load(&mut renderer, module)?;
        }
        renderer.add_inline_language_label_file(
            "EXT:backend/Resources/Private/Language/Wizards/localization.xlf",
            "",
            "",
        );
        load(&mut renderer, "@typo3/backend/multi-record-selection.js")?;
        load(&mut renderer, "@typo3/backend/column-selector-button.js")?;
        renderer.add_inline_language_label_file(
            "EXT:backend/Resources/Private/Language/locallang_alt_doc.xlf",
            "buttons",
            "",
        );
    }
    // initializeModule()
    let ts_config = shell.ts_config()?;
    let file_list_ts = |name: &str| {
        path(&ts_config, &["options.", "file_list.", name])
            .map(to_string)
            .unwrap_or_default()
    };
    match file_list_ts("enableDisplayThumbnails").as_str() {
        "activated" => {
            module_data.insert("displayThumbs", true);
        }
        "deactivated" => {
            module_data.insert("displayThumbs", false);
        }
        _ => {}
    }
    let mut allow_clipboard = true;
    match file_list_ts("enableClipBoard").as_str() {
        "activated" => {
            module_data.insert("clipBoard", true);
            allow_clipboard = false;
        }
        "selectable" => allow_clipboard = true,
        "deactivated" => {
            module_data.insert("clipBoard", false);
            allow_clipboard = false;
        }
        _ => {}
    }
    let get = |data: &Array, name: &str| {
        data.get(&Key::from(name))
            .filter(|value| !value.is_null())
            .cloned()
    };
    let view_mode = get(&module_data, "viewMode")
        .and_then(|value| ViewMode::try_from(&to_string(&value)))
        .or_else(|| {
            path(&ts_config, &["options.", "defaultResourcesViewMode"])
                .and_then(|value| ViewMode::try_from(&to_string(value)))
        })
        .unwrap_or(ViewMode::Tiles);
    module_data.insert("viewMode", view_mode.value());
    let current_identifier = folder
        .as_ref()
        .map(Folder::combined_identifier)
        .unwrap_or_default();
    let Some(folder) = folder else {
        let variables: Array = [("currentIdentifier", Value::from(current_identifier))]
            .into_iter()
            .collect();
        return view.render_response(Some("File/List"), None, variables);
    };
    let mut variables: Array = [("currentIdentifier", Value::from(current_identifier))]
        .into_iter()
        .collect();
    // initializeFileList()
    let mut list = FileList {
        shell: &shell,
        fal: &fal,
        mode: ListMode::Manage,
        display_matcher: None,
        selectable_matcher: Some(Rc::new(|_, _| Ok(true))),
        selected_matcher: None,
        view_packages: None,
        view_mode: get(&module_data, "viewMode")
            .and_then(|value| ViewMode::try_from(&to_string(&value)))
            .unwrap_or(ViewMode::Tiles),
        items_per_page: path(&ts_config, &["options.", "file_list.", "filesPerPage"])
            .map_or(40, to_int)
            .max(1),
        current_page: 1,
        total_bytes: 0,
        total_items: 0,
        sort_field: String::new(),
        sort_direction: SortDirection::Descending,
        thumbs: path(&scope.backend.configuration.graphics, &["thumbnails"])
            .is_some_and(Value::to_bool)
            && get(&module_data, "displayThumbs").is_some_and(|value| value.to_bool()),
        max_title_length: shell
            .uc()
            .get(&Key::from("titleLen"))
            .map_or(1, to_int)
            .max(30),
        field_array: Vec::new(),
        folder: folder.clone(),
        clip_obj: Clipboard::initialize(&shell)?,
        search_term: None,
        ts_config: ts_config.clone(),
    };
    let query_cb = match request.query.get(&Key::from("CB")) {
        Some(Value::Array(command)) => command.clone(),
        _ => Array::new(),
    };
    let body_cb = match request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("CB")))
    {
        Some(Value::Array(command)) => command.clone(),
        _ => Array::new(),
    };
    let mut command = typo3_php::standard::array_replace_recursive(&query_cb, &body_cb);
    let cbc = match request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("CBC")))
    {
        Some(Value::Array(cbc)) => cbc.clone(),
        Some(Value::Null) | None => Array::new(),
        Some(other) => [other.clone()].into_iter().collect(),
    };
    if cmd == "copyMarked" || cmd == "removeMarked" {
        let mapped: Array = cbc
            .iter()
            .map(|(key, value)| {
                (
                    key.clone(),
                    if cmd == "copyMarked" {
                        value.clone()
                    } else {
                        Value::Bool(false)
                    },
                )
            })
            .collect();
        command.insert(
            "el",
            Value::Array(list.clip_obj.clean_up_cbc(&mapped, "_FILE", false)),
        );
    }
    if !get(&module_data, "clipBoard").is_some_and(|value| value.to_bool()) {
        command.insert("setP", "normal");
    }
    list.clip_obj.set_cmd(&command)?;
    list.clip_obj.clean_current(&shell)?;
    list.clip_obj.end_clipboard(&shell)?;
    if cmd == "delete" {
        let items = list.clip_obj.clean_up_cbc(&cbc, "_FILE", true);
        if !items.is_empty() {
            let mut deletes = Array::new();
            for (reference, identifier) in items.iter() {
                deletes.push(Value::Array(
                    [("data", identifier.clone())].into_iter().collect(),
                ));
                list.clip_obj
                    .remove_element(&crate::php::key_string(reference));
            }
            let commands: Array = [("delete", Value::Array(deletes))].into_iter().collect();
            crate::file_controller::process_data(&shell, &fal, commands, Vec::new(), overwrite)?;
            list.clip_obj.clean_current(&shell)?;
            list.clip_obj.end_clipboard(&shell)?;
        }
    }
    // start()
    list.current_page = current_page.clamp(1, 100000);
    list.sort_field = get(&module_data, "sortField")
        .filter(|value| value.to_bool())
        .map_or_else(|| "name".to_string(), |value| to_string(&value));
    list.sort_direction = get(&module_data, "sortDirection")
        .and_then(|value| SortDirection::try_from(&to_string(&value)))
        .unwrap_or(SortDirection::Ascending);
    list.field_array = [
        "_SELECTOR_",
        "icon",
        "name",
        "_CONTROL_",
        "record_type",
        "size",
        "rw",
        "_REF_",
    ]
    .iter()
    .map(|field| field.to_string())
    .collect();
    if path(
        &ts_config,
        &["options.", "file_list.", "displayColumnSelector"],
    )
    .is_none_or(Value::to_bool)
    {
        let fields: Vec<String> = {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            match user.module_data(&scope.auth(), "list/displayFields", "") {
                Some(Value::Array(fields)) => match fields.get(&Key::from("_FILE")) {
                    Some(Value::Array(fields)) => fields.values().map(to_string).collect(),
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            }
        };
        list.set_columns_to_render(&fields);
    }
    // generateFileList()
    if !search_term.is_empty() {
        list.search_term = Some(search_term.clone());
    }
    let storage = folder.storage();
    if storage.is_browsable(&fal.fal) {
        let html = list.render()?;
        let list_url = list.module_uri(Array::new())?;
        variables.insert("listHtml", html);
        variables.insert("listUrl", list_url.as_str());
        variables.insert(
            "formUrl",
            list.list_uri(Array::new(), list.base_params(&["searchTerm"]))?,
        );
        variables.insert("totalItems", list.total_items);
        if list.check_language_access(0) {
            let configuration: Array = [
                ("idField", Value::from("filelistMetaUid")),
                ("table", Value::from("sys_file_metadata")),
                ("returnUrl", Value::from(list_url.as_str())),
            ]
            .into_iter()
            .collect();
            variables.insert(
                "editActionConfiguration",
                json_for_html_attribute(&Value::Array(configuration)),
            );
            let allowed =
                crate::record_list::allowed_fields_for_table(&shell, "sys_file_metadata")?;
            let columns: Array = list
                .field_array
                .iter()
                .filter(|field| allowed.contains(field))
                .map(|field| Value::from(field.as_str()))
                .collect();
            if !columns.is_empty() {
                let configuration: Array = [
                    ("idField", Value::from("filelistMetaUid")),
                    ("table", Value::from("sys_file_metadata")),
                    ("columnsOnly", Value::Array(columns)),
                    ("returnUrl", Value::from(list_url.as_str())),
                ]
                .into_iter()
                .collect();
                variables.insert(
                    "editColumnsActionConfiguration",
                    json_for_html_attribute(&Value::Array(configuration)),
                );
            }
        }
        let configuration: Array = [
            ("ok", Value::from(shell.sl(&format!("{CORE}cm.delete"))?)),
            ("title", Value::from(lang("deleteMarked")?)),
            ("content", Value::from(lang("deleteMarkedWarning")?)),
        ]
        .into_iter()
        .collect();
        variables.insert(
            "deleteActionConfiguration",
            json_for_html_attribute(&Value::Array(configuration)),
        );
        if path(
            &ts_config,
            &["options.", "file_list.", "fileDownload.", "enabled"],
        )
        .is_none_or(Value::to_bool)
        {
            let configuration: Array = [(
                "downloadUrl",
                Value::from(shell.uri("file_download", &Array::new())?),
            )]
            .into_iter()
            .collect();
            variables.insert(
                "downloadActionConfiguration",
                json_for_html_attribute(&Value::Array(configuration)),
            );
        }
    } else {
        view.add_flash_message(
            &lang("storageNotBrowsableMessage")?,
            &lang("storageNotBrowsableTitle")?,
            Severity::Info,
            true,
        );
    }
    variables.insert(
        "showClipboardPanel",
        get(&module_data, "clipBoard").is_some_and(|value| value.to_bool()),
    );
    // registerDragUploader()
    if folder
        .check_action_permission(&fal.fal, "write")
        .map_err(fal_error)?
        && storage.check_user_action_permission("add", "File")
    {
        let mut renderer = shell.renderer.borrow_mut();
        renderer
            .load_java_script_module("@typo3/backend/drag-uploader.js")
            .map_err(crate::page::page_renderer_error)?;
        renderer.add_inline_language_label_file(
            "EXT:core/Resources/Private/Language/locallang_core.xlf",
            "file_upload",
            "",
        );
        renderer.add_inline_language_label_file(
            "EXT:core/Resources/Private/Language/locallang_core.xlf",
            "file_download",
            "",
        );
        let labels: Array = [
            ("type.file", shell.sl(&format!("{COMMON}file"))?),
            ("permissions.read", lang("read")?),
            ("permissions.write", lang("write")?),
            (
                "online_media.update.success",
                shell.sl(&format!("{CORE}online_media.update.success"))?,
            ),
            (
                "online_media.update.error",
                shell.sl(&format!("{CORE}online_media.update.error"))?,
            ),
            (
                "labels.contextMenu.open",
                shell.sl(&format!("{CORE}labels.contextMenu.open"))?,
            ),
        ]
        .into_iter()
        .map(|(key, value)| (key, Value::from(value)))
        .collect();
        renderer.add_inline_language_label_array(&labels);
        drop(renderer);
        let default_action = path(
            &ts_config,
            &["options.", "file_list.", "uploader.", "defaultAction"],
        )
        .map(to_string)
        .and_then(|action| typo3_resource::DuplicationBehavior::try_from_value(&action))
        .unwrap_or(typo3_resource::DuplicationBehavior::Cancel);
        let uploader: Array = [
            (
                "fileDenyPattern",
                scope
                    .backend
                    .be(&["fileDenyPattern"])
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            (
                "maxFileSize",
                Value::Int(scope.backend.configuration.max_upload_file_size * 1024),
            ),
            (
                "defaultDuplicationBehaviourAction",
                Value::from(default_action.value()),
            ),
        ]
        .into_iter()
        .collect();
        variables.insert("dragUploader", uploader);
    }
    // registerFileListCheckboxes()
    let enable_clipboard = file_list_ts("enableClipBoard");
    let clipboard: Array = [
        (
            "enabled",
            Value::Bool(enable_clipboard == "activated" || enable_clipboard == "selectable"),
        ),
        ("label", Value::from(htmlspecialchars(&lang("clipBoard")?))),
        ("mode", Value::from(list.clip_obj.current.as_str())),
    ]
    .into_iter()
    .collect();
    variables.insert("enableClipBoard", clipboard);
    register_doc_header_buttons(&mut view, &list, &module_data, allow_clipboard)?;
    let headline = module_headline(&shell, &fal, &folder)?;
    variables.insert("headline", headline.as_str());
    variables.insert("folderIdentifier", folder.combined_identifier());
    variables.insert("searchTerm", search_term.as_str());
    view.set_title(&title, &headline);
    view.doc_header.breadcrumb = Breadcrumb::Nodes(breadcrumb(&shell, &fal, &folder)?);
    view.render_response(Some("File/List"), None, variables)
}

/// `GeneralUtility::jsonEncodeForHtmlAttribute($value)`.
fn json_for_html_attribute(value: &Value) -> String {
    htmlspecialchars(&crate::shell::json_for_html_attribute(value))
}

/// `getModuleHeadline()`.
fn module_headline(
    shell: &Shell<'_, '_>,
    fal: &BackendFal<'_>,
    folder: &Folder,
) -> Result<String, Error> {
    if folder.name().is_empty() {
        if folder.identifier() == "/" {
            return Ok(folder.storage().name());
        }
        return Ok(String::new());
    }
    crate::file_tree::resolve_special_folder_name(shell, &fal.fal, folder)
}

/// `registerAdditionalDocHeaderButtons()`.
fn register_doc_header_buttons(
    view: &mut ModuleTemplate<'_, '_, '_>,
    list: &FileList<'_, '_, '_>,
    module_data: &Array,
    allow_clipboard: bool,
) -> Result<(), Error> {
    let shell = list.shell;
    let fal = &list.fal.fal;
    let get = |name: &str| {
        module_data
            .get(&Key::from(name))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let view_mode = to_string(&get("viewMode"));
    let mut view_items = vec![
        DropDownItem::new(DropDownKind::Radio)
            .with_active(view_mode == "tiles")
            .with_href(list.module_uri([("viewMode", "tiles")].into_iter().collect())?)
            .with_label(shell.sl(&format!("{CORE}labels.view.tiles"))?)
            .with_icon(view.icon("actions-viewmode-tiles", IconSize::Small)?),
        DropDownItem::new(DropDownKind::Radio)
            .with_active(view_mode == "list")
            .with_href(list.module_uri([("viewMode", "list")].into_iter().collect())?)
            .with_label(shell.sl(&format!("{CORE}labels.view.list"))?)
            .with_icon(view.icon("actions-viewmode-list", IconSize::Small)?),
        DropDownItem::new(DropDownKind::Divider),
    ];
    let thumbnails = path(&shell.scope.backend.configuration.graphics, &["thumbnails"])
        .is_some_and(Value::to_bool);
    if thumbnails
        && list
            .file_list_ts(&["enableDisplayThumbnails"])
            .map(to_string)
            .as_deref()
            == Some("selectable")
    {
        let active = get("displayThumbs").to_bool();
        view_items.push(
            DropDownItem::new(DropDownKind::Toggle)
                .with_active(active)
                .with_href(
                    list.module_uri(
                        [("displayThumbs", if active { 0 } else { 1 })]
                            .into_iter()
                            .collect(),
                    )?,
                )
                .with_label(shell.sl(&format!("{CORE}labels.view.showThumbnails"))?)
                .with_icon(view.icon("actions-image", IconSize::Small)?),
        );
    }
    if allow_clipboard {
        let active = get("clipBoard").to_bool();
        view_items.push(
            DropDownItem::new(DropDownKind::Toggle)
                .with_active(active)
                .with_href(
                    list.module_uri(
                        [("clipBoard", if active { 0 } else { 1 })]
                            .into_iter()
                            .collect(),
                    )?,
                )
                .with_label(shell.sl(&format!("{CORE}labels.view.showClipboard"))?)
                .with_icon(view.icon("actions-clipboard", IconSize::Small)?),
        );
    }
    if list
        .file_list_ts(&["displayColumnSelector"])
        .is_none_or(Value::to_bool)
        && view_mode == "list"
    {
        view_items.push(DropDownItem::new(DropDownKind::Divider));
        let column_selector =
            "LLL:EXT:backend/Resources/Private/Language/locallang_column_selector.xlf:";
        let table_title = shell
            .utility()
            .schema("sys_file")
            .map(|schema| schema.title())
            .unwrap_or_default();
        let mut item = DropDownItem::new(DropDownKind::Item)
            .with_label(shell.sl(&format!("{CORE}labels.view.selectColumns"))?)
            .with_icon(view.icon("actions-options", IconSize::Small)?);
        item.tag = "typo3-backend-column-selector-button".into();
        item.attributes = Attributes::from([
            (
                "data-url",
                shell.uri(
                    "ajax_show_columns_selector",
                    &[("table", "_FILE")].into_iter().collect(),
                )?,
            ),
            ("data-target", list.module_uri(Array::new())?),
            (
                "data-title",
                typo3_backend_utility::php::sprintf(
                    &shell.sl(&format!("{column_selector}showColumnsSelection"))?,
                    &[&shell.sl(&table_title)?],
                ),
            ),
            (
                "data-button-ok",
                shell.sl(&format!("{column_selector}updateColumnView"))?,
            ),
            (
                "data-button-close",
                shell.sl(&format!("{CORE}labels.cancel"))?,
            ),
            (
                "data-error-message",
                shell.sl(&format!("{column_selector}updateColumnView.error"))?,
            ),
        ]);
        view_items.push(item);
    }
    let mut sorting_items = Vec::new();
    let sortable = list.sortable_fields();
    if sortable.len() > 1 {
        for field in &sortable {
            sorting_items.push(
                DropDownItem::new(DropDownKind::Radio)
                    .with_active(&list.sort_field == field)
                    .with_href(
                        list.module_uri(
                            [
                                ("sortField", Value::from(field.as_str())),
                                ("currentPage", Value::Int(0)),
                                ("sortDirection", Value::from(list.sort_direction.value())),
                            ]
                            .into_iter()
                            .collect(),
                        )?,
                    )
                    .with_label(list.field_label(field)?),
            );
        }
        sorting_items.push(DropDownItem::new(DropDownKind::Divider));
    }
    for direction in [SortDirection::Ascending, SortDirection::Descending] {
        sorting_items.push(
            DropDownItem::new(DropDownKind::Radio)
                .with_active(list.sort_direction == direction)
                .with_href(
                    list.module_uri(
                        [
                            ("sortField", Value::from(list.sort_field.as_str())),
                            ("currentPage", Value::Int(0)),
                            ("sortDirection", Value::from(direction.value())),
                        ]
                        .into_iter()
                        .collect(),
                    )?,
                )
                .with_label(shell.sl(&format!(
                    "{CORE}labels.sorting.{}",
                    if direction == SortDirection::Ascending {
                        "asc"
                    } else {
                        "desc"
                    }
                ))?),
        );
    }
    view.doc_header.add_button(
        Button::DropDown(
            DropDownButton {
                label: shell.sl(&format!("{CORE}labels.sorting"))?,
                show_label_text: true,
                items: sorting_items,
                ..Default::default()
            }
            .with_icon(view.icon(list.sort_direction.icon_identifier(), IconSize::Small)?),
        ),
        "right",
        2,
    );
    view.doc_header.add_button(
        Button::DropDown(
            DropDownButton {
                label: shell.sl(&format!("{CORE}labels.view"))?,
                show_label_text: true,
                items: view_items,
                ..Default::default()
            }
            .with_icon(view.icon("actions-cog", IconSize::Small)?),
        ),
        "right",
        3,
    );
    // level up
    let folder = &list.folder;
    if let Ok(parent) = folder.parent_folder(fal) {
        let storage = folder.storage();
        if storage
            .is_within_file_mount_boundaries(fal, parent.identifier(), false)
            .map_err(fal_error)?
            && parent.identifier() != folder.identifier()
        {
            let parameters: Array = [("id", Value::from(parent.combined_identifier()))]
                .into_iter()
                .collect();
            view.doc_header.add_button(
                Button::Link(LinkButton {
                    attributes: Attributes::from([(
                        "data-tree-update-request",
                        htmlspecialchars(&format!(
                            "folder{}",
                            md5int(&parent.combined_identifier())
                        )),
                    )]),
                    href: shell.uri("media_management", &parameters)?,
                    show_label_text: true,
                    title: shell.sl(&format!("{CORE}labels.upOneLevel"))?,
                    icon: Some(view.icon("actions-view-go-up", IconSize::Small)?),
                    ..Default::default()
                }),
                "left",
                1,
            );
        }
    }
    let title = shell
        .language()
        .translate("title", "filelist.module", &Array::new(), None)
        .map_err(crate::controller::localization_error)?
        .unwrap_or_default();
    let name = if folder.name().is_empty() || folder.name() == "0" {
        folder.identifier().to_string()
    } else {
        folder.name().to_string()
    };
    let mut arguments: Array = [("id", Value::from(folder.combined_identifier()))]
        .into_iter()
        .collect();
    if let Some(term) = list
        .search_term
        .as_ref()
        .filter(|term| !term.is_empty() && *term != "0")
    {
        arguments.insert("searchTerm", term.as_str());
    }
    view.set_shortcut_context("media_management", &format!("{title}: {name}"), &arguments)?;
    let write = folder
        .check_action_permission(fal, "write")
        .map_err(fal_error)?;
    if write && folder.storage().check_user_action_permission("add", "File") {
        view.doc_header.add_button(
            Button::Link(LinkButton {
                classes: "t3js-element-browser".into(),
                href: shell.uri("wizard_element_browser", &Array::new())?,
                attributes: Attributes::from([
                    ("data-identifier", folder.combined_identifier()),
                    ("data-mode", "create_file".to_string()),
                ]),
                show_label_text: true,
                title: shell.sl(&format!("{FILELIST}actions.new_file"))?,
                icon: Some(view.icon("actions-file-add", IconSize::Small)?),
                ..Default::default()
            }),
            "left",
            2,
        );
    }
    if write
        && folder
            .check_action_permission(fal, "add")
            .map_err(fal_error)?
    {
        view.doc_header.add_button(
            Button::Link(LinkButton {
                classes: "t3js-element-browser".into(),
                href: shell.uri("wizard_element_browser", &Array::new())?,
                attributes: Attributes::from([
                    ("data-identifier", folder.combined_identifier()),
                    ("data-mode", "create_folder".to_string()),
                ]),
                show_label_text: true,
                title: shell.sl(&format!("{FILELIST}actions.new_folder"))?,
                icon: Some(view.icon("actions-folder-add", IconSize::Small)?),
                ..Default::default()
            }),
            "left",
            3,
        );
    }
    if write {
        let elements = list.clip_obj.el_from_table("_FILE");
        if !elements.is_empty() {
            let mut add = true;
            for (_, element) in &elements {
                if let Some(typo3_resource::factory::FileOrFolder::Folder(element)) =
                    typo3_resource::factory::retrieve_file_or_folder_object(
                        fal,
                        &to_string(element),
                    )
                    .map_err(fal_error)?
                    && element
                        .storage()
                        .is_within_folder(fal, &element, folder.identifier(), &folder.storage())
                        .map_err(fal_error)?
                {
                    add = false;
                }
            }
            if add {
                let readable = folder.readable_path(fal, None).map_err(fal_error)?;
                let confirm = list
                    .clip_obj
                    .confirm_msg_text_file(shell, &readable, "into")?;
                let language = shell.language();
                let translate = |key: &str, domain: &str| -> Result<String, Error> {
                    Ok(language
                        .translate(key, domain, &Array::new(), None)
                        .map_err(crate::controller::localization_error)?
                        .unwrap_or_default())
                };
                let paste_title = translate("paste_clipboard", "core.components.clipboard")?;
                let close = translate("cancel", "core.action")?;
                let ok = translate(
                    if list.clip_obj.current_mode() == "copy" {
                        "copy"
                    } else {
                        "move"
                    },
                    "core.action",
                )?;
                view.doc_header.add_button(
                    Button::Link(LinkButton {
                        href: list.clip_obj.paste_url(
                            shell,
                            "_FILE",
                            &folder.combined_identifier(),
                            true,
                            None,
                        )?,
                        classes: "t3js-modal-trigger".into(),
                        attributes: Attributes::from([
                            ("data-severity", "warning".to_string()),
                            ("data-content", confirm),
                            ("data-title", paste_title.clone()),
                            ("data-button-close-text", close),
                            ("data-button-ok-text", ok),
                        ]),
                        show_label_text: true,
                        title: paste_title,
                        icon: Some(view.icon("actions-document-paste-into", IconSize::Small)?),
                        ..Default::default()
                    }),
                    "left",
                    10,
                );
            }
        }
    }
    Ok(())
}
