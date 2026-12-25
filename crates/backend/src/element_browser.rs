//! `ElementBrowserController` (`wizard_element_browser`) with the resource browsers of
//! `typo3/cms-filelist`: `FileBrowser` (files of file fields), `FolderBrowser` and
//! `CreateFolderBrowser` and `CreateFileBrowser` (the Filelist's "New Folder" and "New File"),
//! on top of `AbstractResourceBrowser` and `ResourceUtilityRenderer`, and the record browser
//! (`DatabaseBrowser`). The link browser shares the file and record lists.

use std::rc::Rc;

use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};
use typo3_resource::Folder;

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::event::IsFileSelectableEvent;
use crate::fal::{BackendFal, fal_error};
use crate::file_list::{FileList, Matcher, Resource};
use crate::record_list::list::DatabaseRecordList;
use crate::php::{htmlspecialchars, to_int, to_string};
use crate::shell::Shell;
use crate::template::{
    Attributes, Button, ButtonEnvironment, DropDownButton, DropDownItem, DropDownKind,
};
use crate::view::{fluid_error, value_string};

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
const BROWSE_LINKS: &str = "LLL:EXT:backend/Resources/Private/Language/locallang_browse_links.xlf:";

/// The browsers of the `ElementBrowserRegistry`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Browser {
    File,
    Folder,
    CreateFolder,
    CreateFile,
}

/// `ElementBrowserParameters::fromRequest()`.
struct Parameters {
    field_reference: String,
    rte_parameters: String,
    rte_configuration: String,
    allowed_types: String,
    disallowed_file_extensions: String,
    irre_object_id: String,
    use_events: bool,
}

/// A parameter of the parsed body, else of the query.
fn parameter(request: &BackendRequest, name: &str) -> Option<Value> {
    request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(name)))
        .or_else(|| request.query.get(&Key::from(name)))
        .cloned()
}

impl Parameters {
    fn from_request(request: &BackendRequest) -> Result<Self, Error> {
        if parameter(request, "bparams").is_some_and(|value| !to_string(&value).is_empty()) {
            return Err(Error::unsupported("bparams of element browsers"));
        }
        let text = |name: &str| parameter(request, name).map(|v| to_string(&v)).unwrap_or_default();
        Ok(Self {
            field_reference: text("fieldReference"),
            rte_parameters: text("rteParameters"),
            rte_configuration: text("rteConfiguration"),
            allowed_types: text("allowedTypes"),
            disallowed_file_extensions: text("disallowedFileExtensions"),
            irre_object_id: text("irreObjectId"),
            use_events: parameter(request, "useEvents").is_some_and(|v| to_int(&v) != 0),
        })
    }

    /// `toQueryParameters()`.
    fn query_parameters(&self) -> Vec<(&'static str, String)> {
        let mut parameters = Vec::new();
        for (name, value) in [
            ("fieldReference", &self.field_reference),
            ("rteParameters", &self.rte_parameters),
            ("rteConfiguration", &self.rte_configuration),
            ("allowedTypes", &self.allowed_types),
            ("disallowedFileExtensions", &self.disallowed_file_extensions),
            ("irreObjectId", &self.irre_object_id),
        ] {
            if !value.is_empty() {
                parameters.push((name, value.clone()));
            }
        }
        if self.use_events {
            parameters.push(("useEvents", "1".into()));
        }
        parameters
    }

    /// `toDataAttributes()` rendered with `implodeAttributes($attributes, true, true)`.
    fn body_attributes(&self) -> String {
        let attributes = [
            (
                "data-form-field-name",
                format!(
                    "data[{}][{}][{}]",
                    self.field_reference, self.rte_parameters, self.rte_configuration
                ),
            ),
            ("data-field-reference", self.field_reference.clone()),
            ("data-rte-parameters", self.rte_parameters.clone()),
            ("data-rte-configuration", self.rte_configuration.clone()),
            ("data-irre-object-id", self.irre_object_id.clone()),
            (
                "data-use-events",
                if self.use_events { "true".into() } else { String::new() },
            ),
        ];
        attributes
            .iter()
            .map(|(name, value)| format!("{name}=\"{}\"", htmlspecialchars(value)))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// `getFieldReferenceParts()`: table and field of "data[table][uid][field]".
    fn field_reference_parts(&self) -> (String, String) {
        if self.field_reference.is_empty() {
            return (String::new(), String::new());
        }
        let parts: Vec<&str> = self.field_reference.split('[').collect();
        if parts.len() >= 4 {
            (
                parts[1].trim_end_matches(']').to_string(),
                parts[3].trim_end_matches(']').to_string(),
            )
        } else {
            (String::new(), String::new())
        }
    }

    /// `getFileExtensions()`: the allowed and disallowed extensions.
    fn file_extensions(&self) -> (Vec<String>, Vec<String>) {
        let allowed = if self.allowed_types.is_empty()
            || self.allowed_types == "*"
            || self.allowed_types.contains("sys_file")
        {
            Vec::new()
        } else {
            typo3_backend_utility::php::trim_explode(",", &self.allowed_types, true)
        };
        let disallowed = if self.disallowed_file_extensions.is_empty() {
            Vec::new()
        } else {
            typo3_backend_utility::php::trim_explode(",", &self.disallowed_file_extensions, true)
        };
        (allowed, disallowed)
    }
}

/// The state of `AbstractResourceBrowser` after `initVariables()`.
pub(crate) struct ResourceBrowser<'s, 'h, 'a> {
    browser: Browser,
    /// `getUrlParameters()` of the link browser when the file or folder link handler browses.
    pub link_parameters: Option<Array>,
    shell: &'h Shell<'s, 'a>,
    fal: &'h BackendFal<'h>,
    parameters: Parameters,
    current_page: i64,
    pub expand_folder: Option<String>,
    sort_field: String,
    descending: bool,
    list_view: bool,
    display_thumbs: bool,
    pub search_word: String,
    /// `FileExtensionFilter` lists (lower case, `None` when not set).
    pub allowed: Option<Vec<String>>,
    disallowed: Option<Vec<String>>,
}

impl<'s, 'a> ResourceBrowser<'s, '_, 'a> {
    fn identifier(&self) -> &'static str {
        match self.browser {
            Browser::File => "file",
            Browser::Folder => "folder",
            Browser::CreateFolder => "create_folder",
            Browser::CreateFile => "create_file",
        }
    }

    /// `getUrlParameters($values)`.
    pub fn url_parameters(&self, values: &[(&str, Value)]) -> Array {
        if let Some(parameters) = &self.link_parameters {
            let mut parameters = parameters.clone();
            let identifier = values.iter().find(|(name, _)| *name == "identifier");
            parameters.insert(
                "expandFolder",
                match identifier {
                    Some((_, value)) => value.clone(),
                    None => Value::from(self.expand_folder.as_deref()),
                },
            );
            for (name, value) in values {
                parameters.insert(*name, value.clone());
            }
            return parameters;
        }
        let mut parameters = Array::new();
        parameters.insert("mode", self.identifier());
        let identifier = values
            .iter()
            .find(|(name, _)| *name == "identifier")
            .map(|(_, value)| value.clone());
        parameters.insert(
            "expandFolder",
            identifier.unwrap_or_else(|| {
                self.expand_folder
                    .clone()
                    .map(Value::from)
                    .unwrap_or(Value::Null)
            }),
        );
        for (name, value) in self.parameters.query_parameters() {
            parameters.insert(name, value);
        }
        for (name, value) in values {
            parameters.insert(*name, value.clone());
        }
        parameters
            .iter()
            .filter(|(_, value)| !value.is_null() && !to_string(value).trim().is_empty())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }

    /// `createUri($parameters)`: `buildUriFromRequest()` of the element browser route.
    fn uri(&self, values: &[(&str, Value)]) -> Result<String, Error> {
        let route = match &self.link_parameters {
            Some(_) => request_route(self.shell),
            None => "wizard_element_browser".into(),
        };
        self.shell.uri(&route, &self.url_parameters(values))
    }

    /// `FileExtensionFilter::isAllowed()`.
    fn is_allowed_extension(&self, extension: &str) -> bool {
        let extension = extension.to_lowercase();
        if let Some(allowed) = self.allowed.as_ref().filter(|list| !list.is_empty())
            && !allowed.contains(&extension)
        {
            return false;
        }
        if let Some(disallowed) = self.disallowed.as_ref().filter(|list| !list.is_empty())
            && disallowed.contains(&extension)
        {
            return false;
        }
        true
    }

    /// The file list of the selected folder.
    pub fn file_list<'b>(&'b self, folder: &Folder) -> Result<FileList<'b, 's, 'a>, Error> {
        let thumbnails = crate::php::path(
            &self.shell.scope.backend.configuration.graphics,
            &["thumbnails"],
        )
        .is_some_and(Value::to_bool);
        FileList::for_browser(
            self.shell,
            self.fal,
            folder.clone(),
            self.current_page,
            &self.sort_field,
            self.descending,
            self.list_view,
            thumbnails && self.display_thumbs,
        )
    }

    fn sl(&self, label: &str) -> Result<String, Error> {
        self.shell.sl(label)
    }

    fn icon(&self, identifier: &str) -> Result<Rc<typo3_fluid_typo3::icon::Icon>, Error> {
        self.shell
            .scope
            .backend
            .icon_factory
            .get_icon(identifier, IconSize::Small, None, None)
            .map_err(fluid_error)
    }

    /// `getSortingModeButtons()`.
    fn sorting_buttons(&self, list: &FileList<'_, '_, '_>) -> Result<Button, Error> {
        let mut items = Vec::new();
        let sortable = list.sortable_field_labels()?;
        if sortable.len() > 1 {
            for (field, label) in sortable {
                items.push(
                    DropDownItem::new(DropDownKind::Radio)
                        .with_active(self.sort_field == field)
                        .with_href(self.uri(&[
                            ("sortField", Value::from(field.as_str())),
                            ("sortDirection", Value::from("asc")),
                            ("currentPage", Value::Int(1)),
                        ])?)
                        .with_label(label),
                );
            }
            items.push(DropDownItem::new(DropDownKind::Divider));
        }
        for (descending, direction, label) in [(false, "asc", "asc"), (true, "desc", "desc")] {
            items.push(
                DropDownItem::new(DropDownKind::Radio)
                    .with_active(self.descending == descending)
                    .with_href(self.uri(&[
                        ("sortField", Value::from(self.sort_field.as_str())),
                        ("currentPage", Value::Int(1)),
                        ("sortDirection", Value::from(direction)),
                    ])?)
                    .with_label(self.sl(&format!("{CORE}labels.sorting.{label}"))?),
            );
        }
        Ok(Button::DropDown(
            DropDownButton {
                label: self.sl(&format!("{CORE}labels.sorting"))?,
                items,
                ..Default::default()
            }
            .with_icon(self.icon(if self.descending {
                "actions-sort-amount-down"
            } else {
                "actions-sort-amount-up"
            })?),
        ))
    }

    /// `getViewModeButton()`.
    fn view_mode_button(&self, list: &FileList<'_, '_, '_>) -> Result<Button, Error> {
        let mut items = vec![
            DropDownItem::new(DropDownKind::Radio)
                .with_active(!self.list_view)
                .with_href(self.uri(&[("viewMode", Value::from("tiles"))])?)
                .with_label(self.sl(&format!("{CORE}labels.view.tiles"))?)
                .with_icon(self.icon("actions-viewmode-tiles")?),
            DropDownItem::new(DropDownKind::Radio)
                .with_active(self.list_view)
                .with_href(self.uri(&[("viewMode", Value::from("list"))])?)
                .with_label(self.sl(&format!("{CORE}labels.view.list"))?)
                .with_icon(self.icon("actions-viewmode-list")?),
        ];
        let ts_config = self.shell.ts_config()?;
        if !crate::php::path(&ts_config, &["options.", "noThumbsInEB"]).is_some_and(Value::to_bool) {
            items.push(DropDownItem::new(DropDownKind::Divider));
            items.push(
                DropDownItem::new(DropDownKind::Toggle)
                    .with_active(self.display_thumbs)
                    .with_href(self.uri(&[(
                        "displayThumbs",
                        Value::Int(if self.display_thumbs { 0 } else { 1 }),
                    )])?)
                    .with_label(self.sl(&format!("{CORE}labels.view.showThumbnails"))?)
                    .with_icon(self.icon("actions-image")?),
            );
        }
        if crate::php::path(&ts_config, &["options.", "file_list.", "displayColumnSelector"])
            .is_none_or(Value::to_bool)
            && self.list_view
            && self.browser == Browser::File
            && (self.link_parameters.is_none()
                || self
                    .shell
                    .request
                    .query
                    .get(&Key::from("act"))
                    .is_some_and(|act| to_string(act) == "file"))
        {
            self.shell
                .renderer
                .borrow_mut()
                .load_java_script_module("@typo3/backend/column-selector-button.js")
                .map_err(crate::page::page_renderer_error)?;
            items.push(DropDownItem::new(DropDownKind::Divider));
            let column_selector =
                "LLL:EXT:backend/Resources/Private/Language/locallang_column_selector.xlf:";
            let table_title = self
                .shell
                .utility()
                .schema("sys_file")
                .map(|schema| schema.title())
                .unwrap_or_default();
            let mut item = DropDownItem::new(DropDownKind::Item)
                .with_label(self.sl(&format!("{CORE}labels.view.selectColumns"))?)
                .with_icon(self.icon("actions-options")?);
            item.tag = "typo3-backend-column-selector-button".into();
            item.attributes = Attributes::from([
                (
                    "data-url",
                    self.shell.uri(
                        "ajax_show_columns_selector",
                        &[("table", "_FILE")].into_iter().collect(),
                    )?,
                ),
                ("data-target", list.browser_module_uri()?),
                (
                    "data-title",
                    typo3_backend_utility::php::sprintf(
                        &self.sl(&format!("{column_selector}showColumnsSelection"))?,
                        &[&self.sl(&table_title)?],
                    ),
                ),
                (
                    "data-button-ok",
                    self.sl(&format!("{column_selector}updateColumnView"))?,
                ),
                ("data-button-close", self.sl(&format!("{CORE}labels.cancel"))?),
                (
                    "data-error-message",
                    self.sl(&format!("{column_selector}updateColumnView.error"))?,
                ),
            ]);
            items.push(item);
        }
        Ok(Button::DropDown(
            DropDownButton {
                label: self.sl(&format!("{CORE}labels.view"))?,
                items,
                ..Default::default()
            }
            .with_icon(self.icon("actions-cog")?),
        ))
    }

    /// The header bar of the file list: selection actions, sorting and view mode.
    pub fn header_bar(&self, list: &FileList<'_, '_, '_>, with_selection: bool) -> Result<Vec<String>, Error> {
        let environment = ButtonEnvironment {
            icons: self.shell.scope.backend.icon_factory.clone(),
            renderer: self.shell.renderer.clone(),
        };
        let mut markup = vec!["<div class=\"row justify-content-between mb-2\">".to_string()];
        if with_selection {
            let import = htmlspecialchars(&self.sl(&format!("{BROWSE_LINKS}importSelection"))?);
            markup.extend([
                "    <div class=\"col-auto\">".to_string(),
                "        <div class=\"hidden t3js-multi-record-selection-actions\">".into(),
                format!(
                    "            <strong>{}</strong>",
                    htmlspecialchars(&self.sl(&format!("{CORE}labels.selection"))?)
                ),
                format!(
                    "            <button type=\"button\" class=\"btn btn-default btn-sm\" data-multi-record-selection-action=\"import\" title=\"{import}\">"
                ),
                format!(
                    "                {}",
                    self.icon("actions-document-import-t3d")?
                        .render(None)
                        .map_err(fluid_error)?
                ),
                format!("                {import}"),
                "            </button>".into(),
                "        </div>".into(),
                "    </div>".into(),
            ]);
        } else {
            markup.push("    <div class=\"col-auto\"></div>".into());
        }
        markup.push("    <div class=\"col-auto\">".into());
        markup.push(format!(
            "        {}",
            self.sorting_buttons(list)?.render(&environment)?
        ));
        markup.push(format!(
            "        {}",
            self.view_mode_button(list)?.render(&environment)?
        ));
        markup.push("    </div>".into());
        markup.push("</div>".into());
        Ok(markup)
    }

    /// `ResourceUtilityRenderer::createFolder()`.
    pub fn create_folder_form(&self, folder: &Folder) -> Result<String, Error> {
        if !folder
            .check_action_permission(&self.fal.fal, "write")
            .map_err(fal_error)?
        {
            return Ok(String::new());
        }
        let backend = "LLL:EXT:backend/Resources/Private/Language/locallang.xlf:";
        let action = self.shell.uri("tce_file", &Array::new())?;
        let redirect = self.uri(&[("identifier", Value::from(folder.combined_identifier()))])?;
        Ok([
            format!(
                "<form class=\"pt-3 pb-3\" action=\"{}\" method=\"post\" name=\"editform\" enctype=\"multipart/form-data\">",
                htmlspecialchars(&action)
            ),
            format!(
                "<h4>{}</h4>",
                htmlspecialchars(&self.sl(&format!("{backend}create_folder.title"))?)
            ),
            "<div class=\"input-group\">".into(),
            format!(
                "<input class=\"form-control\" type=\"text\" name=\"data[newfolder][0][data]\" placeholder=\"{}\" />",
                htmlspecialchars(&self.sl(&format!("{backend}create_folder.placeholder"))?)
            ),
            format!(
                "<input class=\"btn btn-default\" type=\"submit\" name=\"submit\" value=\"{}\" />",
                htmlspecialchars(&self.sl(&format!("{backend}create_folder.submit"))?)
            ),
            "</div>".into(),
            format!(
                "<input type=\"hidden\" name=\"data[newfolder][0][target]\" value=\"{}\" />",
                htmlspecialchars(&folder.combined_identifier())
            ),
            format!(
                "<input type=\"hidden\" name=\"redirect\" value=\"{}\" />",
                htmlspecialchars(&redirect)
            ),
            "</form>".into(),
        ]
        .join("\n"))
    }

    /// The extensions of `FileExtensionFilter::getFilteredFileExtensions()` for the upload form:
    /// the list and whether it is a deny list.
    fn upload_extensions(&self) -> (Vec<String>, bool) {
        match (&self.allowed, &self.disallowed) {
            (Some(allowed), None) if !allowed.is_empty() && allowed != &["*"] => {
                (allowed.clone(), false)
            }
            (None, Some(disallowed)) if !disallowed.is_empty() => (disallowed.clone(), true),
            (Some(allowed), Some(disallowed)) => {
                let filtered: Vec<String> = allowed
                    .iter()
                    .filter(|extension| !disallowed.contains(extension))
                    .cloned()
                    .collect();
                if filtered.is_empty() {
                    (vec!["*".into()], false)
                } else {
                    (filtered, false)
                }
            }
            _ => (vec!["*".into()], false),
        }
    }

    /// `ResourceUtilityRenderer::uploadForm()`.
    pub fn upload_form(&self, folder: &Folder) -> Result<String, Error> {
        if !folder
            .check_action_permission(&self.fal.fal, "write")
            .map_err(fal_error)?
        {
            return Ok(String::new());
        }
        let ts_config = self.shell.ts_config()?;
        if !crate::php::path(&ts_config, &["options.", "folderTree.", "uploadFieldsInLinkBrowser"])
            .is_none_or(Value::to_bool)
        {
            return Ok(String::new());
        }
        let validator = typo3_resource::file_name_validator(&self.fal.fal);
        let (list, deny) = self.upload_extensions();
        let mut badges = Vec::new();
        for extension in &list {
            if (extension == "*" && !deny) || validator.is_valid(&format!(".{extension}")) {
                badges.push(format!(
                    "<li><span class=\"badge {}\">{}</span></li>",
                    if deny { "badge-danger" } else { "badge-secondary" },
                    htmlspecialchars(&extension.to_lowercase())
                ));
            }
        }
        if badges.is_empty() {
            return Ok(String::new());
        }
        let action = self.shell.uri("tce_file", &Array::new())?;
        let combined = folder.combined_identifier();
        let redirect = self.uri(&[("identifier", Value::from(combined.as_str()))])?;
        let misc = "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:";
        let mut markup = vec![
            format!(
                "<form class=\"pt-3 pb-3\" action=\"{}\" method=\"post\" name=\"editform\" enctype=\"multipart/form-data\">",
                htmlspecialchars(&action)
            ),
            format!(
                "<input type=\"hidden\" name=\"data[upload][0][target]\" value=\"{}\" />",
                htmlspecialchars(&combined)
            ),
            "<input type=\"hidden\" name=\"data[upload][0][data]\" value=\"0\" />".into(),
            format!(
                "<input type=\"hidden\" name=\"redirect\" value=\"{}\" />",
                htmlspecialchars(&redirect)
            ),
            "<div class=\"row\">".into(),
            "<div class=\"col-auto me-auto\">".into(),
            format!(
                "   <h4>{}</h4>",
                htmlspecialchars(&self.sl(&format!("{CORE}file_upload.php.pagetitle"))?)
            ),
            "</div>".into(),
            "<div class=\"col-auto\">".into(),
            "<div class=\"form-check form-switch\">".into(),
            "    <input class=\"form-check-input\" type=\"checkbox\" name=\"overwriteExistingFiles\" id=\"overwriteExistingFiles\" value=\"replace\" />".into(),
            "    <label class=\"form-check-label\" for=\"overwriteExistingFiles\">".into(),
            htmlspecialchars(&self.sl(&format!("{misc}overwriteExistingFiles"))?),
            "    </label>".into(),
            "</div>".into(),
            "</div>".into(),
            "<div class=\"col-12\">".into(),
            "<div class=\"input-group\">".into(),
            "<input type=\"file\" multiple=\"multiple\" name=\"upload_0[]\" class=\"form-control\" />".into(),
            format!(
                "<input class=\"btn btn-default\" type=\"submit\" name=\"submit\" value=\"{}\" />",
                htmlspecialchars(&self.sl(&format!("{CORE}file_upload.php.submit"))?)
            ),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
        ];
        if list != ["*"] {
            markup.push("<div class=\"form-text mt-1\">".into());
            markup.push(htmlspecialchars(&self.sl(&format!(
                "{CORE}cm.{}",
                if deny {
                    "disallowedFileExtensions"
                } else {
                    "allowedFileExtensions"
                }
            ))?));
            markup.push(format!("<ul class=\"badge-list\">{}</ul>", badges.join(" ")));
            markup.push("</div>".into());
        }
        markup.push("</form>".into());
        Ok(markup.join("\n"))
    }

    /// `ResourceUtilityRenderer::addOnlineMedia()`.
    pub fn online_media_form(&self, folder: &Folder, filtered: bool) -> Result<String, Error> {
        if !folder
            .check_action_permission(&self.fal.fal, "write")
            .map_err(fal_error)?
            || !folder.storage().check_user_action_permission("add", "File")
        {
            return Ok(String::new());
        }
        let validator = typo3_resource::file_name_validator(&self.fal.fal);
        let mut badges = Vec::new();
        if let Some(Value::Array(helpers)) = self.shell.scope.sys(&["fal", "onlineMediaHelpers"]) {
            for extension in helpers.keys() {
                let extension = crate::php::key_string(extension);
                if validator.is_valid(&format!(".{extension}"))
                    && (!filtered || self.is_allowed_extension(&extension))
                {
                    badges.push(format!(
                        "<li><span class=\"badge badge-secondary\">{}</span></li>",
                        htmlspecialchars(&extension.to_lowercase())
                    ));
                }
            }
        }
        if badges.is_empty() {
            return Ok(String::new());
        }
        let combined = folder.combined_identifier();
        let redirect = self.uri(&[("identifier", Value::from(combined.as_str()))])?;
        Ok([
            format!(
                "<form class=\"pt-3 pb-3\" action=\"{}\" method=\"post\" name=\"newMediaForm\" enctype=\"multipart/form-data\">",
                htmlspecialchars(&self.shell.uri("online_media", &Array::new())?)
            ),
            format!(
                "<input type=\"hidden\" name=\"data[newMedia][0][target]\" value=\"{}\" />",
                htmlspecialchars(&combined)
            ),
            format!(
                "<input type=\"hidden\" name=\"redirect\" value=\"{}\" />",
                htmlspecialchars(&redirect)
            ),
            format!(
                "<h4>{}</h4>",
                htmlspecialchars(&self.sl(&format!("{CORE}online_media.new_media"))?)
            ),
            "<div class=\"input-group\">".into(),
            format!(
                "<input class=\"form-control\" type=\"url\" name=\"data[newMedia][0][url]\" placeholder=\"{}\" />",
                htmlspecialchars(&self.sl(&format!("{CORE}online_media.new_media.placeholder"))?)
            ),
            format!(
                "<button class=\"btn btn-default\" type=\"submit\">{}</button>",
                htmlspecialchars(&self.sl(&format!("{CORE}online_media.new_media.submit"))?)
            ),
            "</div>".into(),
            "<div class=\"form-text mt-1\">".into(),
            htmlspecialchars(&self.sl(&format!("{CORE}online_media.new_media.allowedProviders"))?),
            format!("<ul class=\"badge-list\">{}</ul>", badges.join(" ")),
            "</div>".into(),
            "</form>".into(),
        ]
        .join("\n"))
    }

    /// `ResourceUtilityRenderer::createDragUpload()` without extension filter.
    fn drag_upload(&self, folder: &Folder) -> Result<String, Error> {
        if !folder
            .check_action_permission(&self.fal.fal, "write")
            .map_err(fal_error)?
            || !folder.storage().check_user_action_permission("add", "File")
        {
            return Ok(String::new());
        }
        Ok([
            "<div class=\"pt-3 pb-3\">".to_string(),
            format!(
                "<h4>{}</h4>",
                htmlspecialchars(&self.sl(&format!("{CORE}file_upload.php.pagetitle"))?)
            ),
            "<button type=\"button\" class=\"btn btn-default t3js-drag-uploader-trigger\">".into(),
            htmlspecialchars(&self.sl(&format!("{CORE}file_upload.select-and-submit"))?),
            "</button>".into(),
            "</div>".into(),
        ]
        .join("\n"))
    }

    /// `ResourceUtilityRenderer::createRegularFile()`.
    fn regular_file_form(&self, folder: &Folder) -> Result<String, Error> {
        if !folder
            .check_action_permission(&self.fal.fal, "write")
            .map_err(fal_error)?
            || !folder.storage().check_user_action_permission("add", "File")
        {
            return Ok(String::new());
        }
        let combined = folder.combined_identifier();
        let redirect = self.uri(&[("identifier", Value::from(combined.as_str()))])?;
        let validator = typo3_resource::file_name_validator(&self.fal.fal);
        let extensions = self
            .shell
            .scope
            .sys(&["textfile_ext"])
            .map(to_string)
            .unwrap_or_default();
        let badges: Vec<String> = typo3_backend_utility::php::trim_explode(",", &extensions, true)
            .into_iter()
            .filter(|extension| validator.is_valid(&format!(".{extension}")))
            .map(|extension| {
                format!(
                    "<li><span class=\"badge badge-secondary\">{}</span></li>",
                    htmlspecialchars(&extension.to_lowercase())
                )
            })
            .collect();
        if badges.is_empty() {
            return Ok(String::new());
        }
        let filelist = "LLL:EXT:filelist/Resources/Private/Language/locallang.xlf:";
        Ok([
            format!(
                "<form class=\"pt-3 pb-3\" action=\"{}\" method=\"post\" name=\"newFileForm\" enctype=\"multipart/form-data\">",
                htmlspecialchars(&self.shell.uri("tce_file", &Array::new())?)
            ),
            format!(
                "<input type=\"hidden\" name=\"data[newfile][0][target]\" value=\"{}\" />",
                htmlspecialchars(&combined)
            ),
            format!(
                "<input type=\"hidden\" name=\"redirect\" value=\"{}\" />",
                htmlspecialchars(&redirect)
            ),
            "<input type=\"hidden\" name=\"edit\" value=\"true\" />".into(),
            format!(
                "<h4>{}</h4>",
                htmlspecialchars(&self.sl(&format!("{filelist}file_newfolder.php.newfile"))?)
            ),
            "<div class=\"input-group\">".into(),
            format!(
                "<input class=\"form-control\" type=\"text\" name=\"data[newfile][0][data]\" placeholder=\"{}\" />",
                htmlspecialchars(&self.sl(&format!("{filelist}file_newfolder.php.label_newfile"))?)
            ),
            format!(
                "<button class=\"btn btn-default\" type=\"submit\" name=\"submitCreateFileForm\" value=\"1\">{}</button>",
                htmlspecialchars(&self.sl(&format!("{filelist}file_newfolder.php.newfile_submit"))?)
            ),
            "</div>".into(),
            "<div class=\"form-text mt-1\">".into(),
            htmlspecialchars(&self.sl(&format!("{CORE}cm.allowedEditableTextFileExtensions"))?),
            format!("<ul class=\"badge-list\">{}</ul>", badges.join(" ")),
            "</div>".into(),
            "</form>".into(),
        ]
        .join("\n"))
    }

    /// `CreateFileBrowser::initializeDragUploader()`: the `{dragUploader}` variable.
    fn drag_uploader(&self) -> Result<Value, Error> {
        let shell = self.shell;
        let mut renderer = shell.renderer.borrow_mut();
        renderer
            .load_java_script_module("@typo3/backend/drag-uploader.js")
            .map_err(crate::page::page_renderer_error)?;
        for selection in ["file_upload", "file_download"] {
            renderer.add_inline_language_label_file(
                "EXT:core/Resources/Private/Language/locallang_core.xlf",
                selection,
                "",
            );
        }
        let file_list = "LLL:EXT:filelist/Resources/Private/Language/locallang_mod_file_list.xlf:";
        let labels: Array = [
            (
                "type.file",
                shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:file")?,
            ),
            ("permissions.read", shell.sl(&format!("{file_list}read"))?),
            ("permissions.write", shell.sl(&format!("{file_list}write"))?),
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
        let default_action = crate::php::path(
            &shell.ts_config()?,
            &["options.", "file_list.", "uploader.", "defaultAction"],
        )
        .map(to_string)
        .and_then(|action| typo3_resource::DuplicationBehavior::try_from_value(&action))
        .unwrap_or(typo3_resource::DuplicationBehavior::Cancel);
        let backend = &shell.scope.backend;
        let uploader: Array = [
            (
                "fileDenyPattern",
                backend.be(&["fileDenyPattern"]).cloned().unwrap_or(Value::Null),
            ),
            (
                "maxFileSize",
                Value::Int(backend.configuration.max_upload_file_size * 1024),
            ),
            (
                "defaultDuplicationBehaviourAction",
                Value::from(default_action.value()),
            ),
        ]
        .into_iter()
        .collect();
        Ok(Value::Array(uploader))
    }

    /// The folder for `{selectedFolder}`: identifiers, name, storage name and the markup of
    /// `<core:iconForResource>`.
    pub fn folder_variable(&self, folder: &Folder) -> Result<Value, Error> {
        let identifiers =
            crate::fal::folder_icon_identifiers(&self.fal.fal, folder, false, false)?;
        let icon = crate::fal::icon(self.shell, &identifiers, IconSize::Small)?
            .render(None)
            .map_err(fluid_error)?;
        let mut storage = Array::new();
        storage.insert("name", folder.storage().name());
        let mut array = Array::new();
        array.insert("combinedIdentifier", folder.combined_identifier());
        array.insert("identifier", folder.identifier());
        array.insert("name", folder.name().to_string());
        array.insert("storage", storage);
        array.insert(crate::view_helpers::icon_for_resource::MARKUP, icon);
        Ok(Value::Array(array))
    }

    /// The matchers of the browser: display, selectable.
    pub fn matchers(&self) -> (Option<Matcher>, Option<Matcher>) {
        let folder_type: Matcher = Rc::new(|_, resource| Ok(matches!(resource, Resource::Folder(_))));
        match self.browser {
            Browser::File => {
                let allowed = self.allowed.clone();
                let disallowed = self.disallowed.clone();
                let extension: Matcher = Rc::new(move |_, resource| {
                    let Resource::File(file) = resource else {
                        return Ok(false);
                    };
                    let extension = file.extension().to_lowercase();
                    let extensions = allowed.clone().unwrap_or_else(|| vec!["*".into()]);
                    if !extensions.contains(&"*".to_string()) && !extensions.contains(&extension) {
                        return Ok(false);
                    }
                    Ok(!disallowed.as_ref().is_some_and(|list| list.contains(&extension)))
                });
                let display_extension = extension.clone();
                let display: Matcher = Rc::new(move |fal, resource| {
                    let Resource::File(file) = resource else {
                        return Ok(matches!(resource, Resource::Folder(_)));
                    };
                    if !display_extension(fal, resource)? {
                        return Ok(false);
                    }
                    let event = fal.events.dispatch(|| IsFileSelectableEvent {
                        file: file.clone(),
                        is_file_selectable: true,
                    })?;
                    Ok(event.is_none_or(|event| event.is_file_selectable))
                });
                (Some(display), Some(extension))
            }
            Browser::Folder => (Some(folder_type.clone()), Some(folder_type)),
            Browser::CreateFolder => (Some(folder_type), None),
            Browser::CreateFile => (Some(Rc::new(|_, _| Ok(true))), None),
        }
    }
}

/// `ElementBrowserController::mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let mode = request
        .query
        .get(&Key::from("mode"))
        .map(to_string)
        .unwrap_or_default();
    let browser = match mode.as_str() {
        "file" => Some(Browser::File),
        "folder" => Some(Browser::Folder),
        "create_folder" => Some(Browser::CreateFolder),
        "db" => None,
        "create_file" => Some(Browser::CreateFile),
        _ => {
            return Err(Error::exception(
                "UnexpectedValueException",
                1647241086,
                format!("Element browser with identifier {mode} is not registered."),
            ));
        }
    };
    let shell = Shell::new(scope, request)?;
    // initialize(): setUpBasicPageRendererForBackend() and the modules of the browser
    {
        let mut renderer = shell.renderer.borrow_mut();
        crate::page::set_up_basic_page_renderer(scope, request, &mut renderer, shell.locale.name())?;
        for module in ["@typo3/backend/element-browser.js", "@typo3/backend/hotkeys.js"] {
            renderer
                .load_java_script_module(module)
                .map_err(crate::page::page_renderer_error)?;
        }
        renderer.add_inline_language_label_file(
            "EXT:core/Resources/Private/Language/locallang_misc.xlf",
            "",
            "",
        );
        renderer.add_inline_language_label_file(
            "EXT:core/Resources/Private/Language/locallang_core.xlf",
            "",
            "",
        );
    }
    let Some(browser) = browser else {
        return database_browser(&shell);
    };
    let fal = crate::fal::fal(&shell)?;
    let mut browser = init_variables(&shell, &fal, browser)?;
    {
        let mut renderer = shell.renderer.borrow_mut();
        for module in [
            "@typo3/backend/tree/file-storage-browser.js",
            "@typo3/filelist/file-list-actions.js",
            "@typo3/backend/multi-record-selection.js",
            "@typo3/backend/global-event-handler.js",
            match browser.browser {
                Browser::File => "@typo3/filelist/browse-files.js",
                Browser::Folder => "@typo3/filelist/browse-folders.js",
                Browser::CreateFolder | Browser::CreateFile => {
                    "@typo3/filelist/resource-creation.js"
                }
            },
        ] {
            renderer
                .load_java_script_module(module)
                .map_err(crate::page::page_renderer_error)?;
        }
    }
    // the session data of browse_links.php: the folder last browsed
    {
        let ctx = scope.auth();
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        let mut data = user
            .module_data(&ctx, "browse_links.php", "ses")
            .unwrap_or(Value::Null);
        match &browser.expand_folder {
            Some(folder) => {
                let mut array = match data {
                    Value::Array(array) => array,
                    Value::Null => Array::new(),
                    _ => return Err(Error::engine("module data that is no array")),
                };
                array.insert("expandFolder", folder.as_str());
                data = Value::Array(array);
            }
            None => {
                browser.expand_folder = match &data {
                    Value::Array(array) => array
                        .get(&Key::from("expandFolder"))
                        .filter(|value| !value.is_null())
                        .map(to_string),
                    _ => None,
                };
            }
        }
        user.push_module_data(&ctx, "browse_links.php", data, false)?;
    }
    render(&shell, &fal, &browser)
}

/// `AbstractResourceBrowser::initVariables()` and those of the browsers.
pub(crate) fn init_variables<'s, 'h, 'a>(
    shell: &'h Shell<'s, 'a>,
    fal: &'h BackendFal<'h>,
    browser: Browser,
) -> Result<ResourceBrowser<'s, 'h, 'a>, Error> {
    let request = shell.request;
    let parameters = Parameters::from_request(request)?;
    let text = |name: &str| parameter(request, name).map(|value| to_string(&value));
    let scope = shell.scope;
    let ctx = scope.auth();
    let module_data = |user: &typo3_authentication::BackendUser| match user
        .module_data(&ctx, "media_management", "")
    {
        Some(Value::Array(data)) => data,
        _ => Array::new(),
    };
    let ts_config = shell.ts_config()?;
    let view_mode_parameter = text("viewMode").filter(|mode| mode == "tiles" || mode == "list");
    let list_view = {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        match view_mode_parameter {
            Some(mode) => {
                let mut data = module_data(user);
                data.insert("viewMode", mode.as_str());
                user.push_module_data(&ctx, "media_management", Value::Array(data), false)?;
                mode == "list"
            }
            None => {
                let stored = module_data(user)
                    .get(&Key::from("viewMode"))
                    .map(to_string)
                    .filter(|mode| mode == "tiles" || mode == "list");
                let configured = crate::php::path(&ts_config, &["options.", "defaultResourcesViewMode"])
                    .map(to_string)
                    .filter(|mode| mode == "tiles" || mode == "list");
                stored.or(configured).as_deref() == Some("list")
            }
        }
    };
    let display_thumbs = {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        match parameter(request, "displayThumbs") {
            Some(value) => {
                let display = value.to_bool();
                let mut data = module_data(user);
                data.insert("displayThumbs", display);
                user.push_module_data(&ctx, "media_management", Value::Array(data), false)?;
                display
            }
            None => module_data(user)
                .get(&Key::from("displayThumbs"))
                .is_none_or(Value::to_bool),
        }
    };
    let (allowed, disallowed) = parameters.file_extensions();
    let lower = |list: Vec<String>| -> Option<Vec<String>> {
        if list.is_empty() {
            None
        } else {
            Some(list.into_iter().map(|e| e.to_lowercase()).collect())
        }
    };
    Ok(ResourceBrowser {
        browser,
        link_parameters: None,
        shell,
        fal,
        current_page: parameter(request, "currentPage").map_or(1, |value| to_int(&value)),
        expand_folder: text("expandFolder"),
        sort_field: text("sortField").unwrap_or_else(|| "name".into()),
        descending: text("sortDirection").as_deref() == Some("desc"),
        list_view,
        display_thumbs,
        search_word: if browser == Browser::File {
            text("searchTerm").unwrap_or_default().trim().to_string()
        } else {
            String::new()
        },
        allowed: lower(allowed),
        disallowed: lower(disallowed),
        parameters,
    })
}

/// `render()` of the browsers.
fn render(
    shell: &Shell<'_, '_>,
    fal: &BackendFal<'_>,
    browser: &ResourceBrowser<'_, '_, '_>,
) -> Result<Response, Error> {
    // initSelectedFolder()
    let selected = match &browser.expand_folder {
        Some(identifier) if !identifier.is_empty() && identifier != "0" => {
            match typo3_resource::factory::get_folder_object_from_combined_identifier(&fal.fal, identifier) {
                Ok(folder) => Some(folder),
                Err(error)
                    if error.is(typo3_resource::class::FOLDER_DOES_NOT_EXIST)
                        || error.is(typo3_resource::class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) =>
                {
                    None
                }
                Err(error) => return Err(fal_error(error)),
            }
        }
        _ => None,
    };
    let drag_uploader = match browser.browser {
        Browser::CreateFile => Some(browser.drag_uploader()?),
        _ => None,
    };
    let mut content = String::new();
    if let Some(folder) = &selected {
        let mut list = browser.file_list(folder)?;
        let (display, selectable) = browser.matchers();
        let mut markup = Vec::new();
        match browser.browser {
            Browser::File => {
                let ts_config = shell.ts_config()?;
                markup.push("<div class=\"mb-4\">".to_string());
                markup.push(search_box(shell, &browser.uri(&[])?, &browser.search_word)?);
                markup.push("</div>".into());
                if crate::php::path(&ts_config, &["options.", "file_list.", "displayColumnSelector"])
                    .is_none_or(Value::to_bool)
                {
                    list.set_selected_columns();
                }
                markup.extend(browser.header_bar(&list, true)?);
                list.set_matchers(display, selectable);
                let search = (!browser.search_word.is_empty()).then(|| browser.search_word.clone());
                markup.push(list.render_browser(search)?);
                markup.push(browser.upload_form(folder)?);
                markup.push(browser.online_media_form(folder, true)?);
                markup.push(browser.create_folder_form(folder)?);
                content = markup.join("");
            }
            Browser::Folder => {
                markup.extend(browser.header_bar(&list, true)?);
                list.set_matchers(display, selectable);
                markup.push(list.render_browser(None)?);
                markup.push(browser.create_folder_form(folder)?);
                content = markup.join("");
            }
            Browser::CreateFolder => {
                markup.push(browser.create_folder_form(folder)?);
                markup.extend(browser.header_bar(&list, false)?);
                list.set_matchers(display, selectable);
                markup.push(list.render_browser(None)?);
                content = markup.join("\n");
            }
            Browser::CreateFile => {
                markup.push(browser.drag_upload(folder)?);
                markup.push(browser.online_media_form(folder, false)?);
                markup.push(browser.regular_file_form(folder)?);
                markup.extend(browser.header_bar(&list, false)?);
                list.set_matchers(display, selectable);
                markup.push(list.render_browser(None)?);
                content = markup.join("\n");
            }
        }
    }
    let content_only = shell
        .request
        .query
        .get(&Key::from("contentOnly"))
        .is_some_and(Value::to_bool);
    let (title, template) = match browser.browser {
        Browser::File => (format!("{BROWSE_LINKS}fileSelector"), "ElementBrowser/Files"),
        Browser::Folder => (format!("{BROWSE_LINKS}folderSelector"), "ElementBrowser/Folder"),
        Browser::CreateFolder => (format!("{BROWSE_LINKS}createFolder"), "ElementBrowser/ResourceCreation"),
        Browser::CreateFile => (
            "LLL:EXT:filelist/Resources/Private/Language/locallang.xlf:actions.new_file".into(),
            "ElementBrowser/ResourceCreation",
        ),
    };
    shell.renderer.borrow_mut().set_title(&shell.sl(&title)?);
    let view = crate::view::create_backend_view_keeping_icons(
        shell,
        shell.renderer.clone(),
        &["typo3/cms-backend".to_string(), "typo3/cms-filelist".to_string()],
    )?;
    crate::view_helpers::icon_for_resource::register(view.rendering_context().view_helper_resolver().registry());
    let navigation_width = navigation_width(shell);
    let mut variables = Array::new();
    variables.insert("initialNavigationWidth", navigation_width);
    variables.insert(
        "selectedFolder",
        match &selected {
            Some(folder) => browser.folder_variable(folder)?,
            None => Value::Null,
        },
    );
    variables.insert("content", content);
    variables.insert("contentOnly", content_only);
    if let Some(drag_uploader) = drag_uploader {
        variables.insert("dragUploader", drag_uploader);
    }
    let content = render_template(shell, &view, template, &variables, true)?;
    respond(shell, &browser.parameters.body_attributes(), &content, content_only)
}

/// Renders the template of a browser and flushes the flash messages its `f:flashMessages` shows.
pub(crate) fn render_template(
    shell: &Shell<'_, '_>,
    view: &typo3_fluid::TemplateView,
    template: &str,
    variables: &Array,
    shows_flash_messages: bool,
) -> Result<String, Error> {
    view.assign_multiple(variables).map_err(fluid_error)?;
    if !shows_flash_messages {
        return Ok(value_string(
            &view.render(Some(template)).map_err(fluid_error)?,
        ));
    }
    let queue = crate::data_handler::FLASH_MESSAGES;
    for message in crate::data_handler::session_flash_messages(shell, queue)
        .into_iter()
        .chain(shell.flash_messages.take_all(queue))
    {
        shell.flash_messages.enqueue(queue, message);
    }
    let content = value_string(&view.render(Some(template)).map_err(fluid_error)?);
    // f:flashMessages of the template flushes its queue
    let ctx = shell.scope.auth();
    let mut user = shell.scope.user.borrow_mut();
    let user = user.as_mut().expect("backend user");
    user.set_and_save_session_data(&ctx, queue, Value::Null)?;
    Ok(content)
}

/// The rendered template and, unless only the content is requested, the page around it.
pub(crate) fn respond(
    shell: &Shell<'_, '_>,
    body_attributes: &str,
    content: &str,
    content_only: bool,
) -> Result<Response, Error> {
    if content_only {
        return Ok(Response::html(content, 200, &[]));
    }
    let scope = shell.scope;
    let request = shell.request;
    let mut renderer = shell.renderer.borrow_mut();
    renderer.set_body_content(&format!("<body {body_attributes}>{content}"));
    renderer.set_backend(crate::page::backend_settings(scope, request, shell.locale.name())?);
    let html = renderer
        .render(&crate::page::resource_request(request))
        .map_err(crate::page::page_renderer_error)?;
    if let Some(nonce) = renderer.nonce() {
        *scope.nonce.borrow_mut() = nonce.clone();
    }
    Ok(Response::html(&html, 200, &[]))
}

/// `RecordSearchBoxComponent::render()`.
pub(crate) fn search_box(shell: &Shell<'_, '_>, form_url: &str, search_word: &str) -> Result<String, Error> {
    let view = crate::view::create_backend_view_keeping_icons(
        shell,
        shell.renderer.clone(),
        &["typo3/cms-backend".to_string()],
    )?;
    let variables: Array = [
        ("formUrl", Value::from(form_url)),
        ("availableSearchLevels", Value::Array(Array::new())),
        ("selectedSearchLevel", Value::Int(0)),
        ("searchString", Value::from(search_word)),
    ]
    .into_iter()
    .collect();
    view.assign_multiple(&variables).map_err(fluid_error)?;
    Ok(value_string(
        &view.render(Some("RecordSearchBox")).map_err(fluid_error)?,
    ))
}

/// `DatabaseBrowser` (mode `db`): the page tree and the records of the allowed tables of a page.
fn database_browser(shell: &Shell<'_, '_>) -> Result<Response, Error> {
    let scope = shell.scope;
    let request = shell.request;
    let parameters = Parameters::from_request(request)?;
    {
        let mut renderer = shell.renderer.borrow_mut();
        for module in [
            "@typo3/backend/browse-database.js",
            "@typo3/backend/tree/page-browser.js",
            "@typo3/backend/column-selector-button.js",
            "@typo3/backend/recordlist.js",
            "@typo3/backend/record-search.js",
        ] {
            renderer
                .load_java_script_module(module)
                .map_err(crate::page::page_renderer_error)?;
        }
    }
    // processSessionData(): the page last browsed
    let mut expand_page = parameter(request, "expandPage");
    {
        let ctx = scope.auth();
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        let mut data = user
            .module_data(&ctx, "browse_links.php", "ses")
            .unwrap_or(Value::Null);
        match &expand_page {
            Some(page) => {
                let mut array = match data {
                    Value::Array(array) => array,
                    Value::Null => Array::new(),
                    _ => return Err(Error::engine("module data that is no array")),
                };
                array.insert("expandPage", page.clone());
                data = Value::Array(array);
            }
            None => {
                expand_page = Some(Value::Int(match &data {
                    Value::Array(array) => array.get(&Key::from("expandPage")).map_or(0, to_int),
                    _ => 0,
                }));
            }
        }
        user.push_module_data(&ctx, "browse_links.php", data, false)?;
    }
    let mut expand_page = expand_page.expect("expandPage");
    initialize_web_mounts(shell)?;
    let allowed_tables = parameters.allowed_types.clone();
    let utility = shell.utility();
    let mut with_tree = true;
    if !allowed_tables.is_empty() && allowed_tables != "*" {
        let only_root_level = !typo3_backend_utility::php::trim_explode(",", &allowed_tables, true)
            .iter()
            .any(|table| utility.schema(table).is_some_and(|schema| schema.root_level() != 1));
        if only_root_level {
            with_tree = false;
            expand_page = Value::Int(0);
        }
    }
    let content_only = request
        .query
        .get(&Key::from("contentOnly"))
        .is_some_and(Value::to_bool);
    let content = render_table_records(shell, &parameters, &expand_page, &allowed_tables)?;
    shell.renderer.borrow_mut().set_title(
        &shell.sl(&format!("{BROWSE_LINKS}recordSelector"))?,
    );
    let view = crate::view::create_backend_view_keeping_icons(
        shell,
        shell.renderer.clone(),
        &["typo3/cms-backend".to_string()],
    )?;
    let navigation_width = navigation_width(shell);
    let tree_actions: Array = if allowed_tables == "pages" {
        [(Key::Int(0), Value::from("select"))].into_iter().collect()
    } else {
        Array::new()
    };
    let variables: Array = [
        ("treeEnabled", Value::Bool(with_tree)),
        ("treeActions", Value::Array(tree_actions)),
        ("activePage", expand_page),
        ("initialNavigationWidth", navigation_width),
        ("content", Value::from(content)),
        ("contentOnly", Value::Bool(content_only)),
    ]
    .into_iter()
    .collect();
    let content = render_template(shell, &view, "ElementBrowser/Page", &variables, true)?;
    respond(shell, &parameters.body_attributes(), &content, content_only)
}

/// `DatabaseBrowser::renderTableRecords()` with `ElementBrowserRecordList`.
fn render_table_records(
    shell: &Shell<'_, '_>,
    parameters: &Parameters,
    expand_page: &Value,
    tables: &str,
) -> Result<String, Error> {
    if tables.trim() == "*" {
        return Err(Error::unsupported("all tables in the record browser"));
    }
    let mut override_parameters = Array::new();
    override_parameters.insert("mode", "db");
    override_parameters.insert("expandPage", expand_page.clone());
    for (name, value) in parameters.query_parameters() {
        override_parameters.insert(name, value);
    }
    let reference = parameters.field_reference_parts();
    let markup = record_list(
        shell,
        &RecordListOptions {
            page_id: to_int(expand_page),
            tables: typo3_backend_utility::php::trim_explode(",", tables, true),
            url_parameters: override_parameters,
            relating_field: (!reference.0.is_empty() && !reference.1.is_empty()).then_some(reference),
            current_link: None,
        },
    )?;
    Ok(markup.concat())
}

/// What the record browser and the record link handler list.
pub(crate) struct RecordListOptions {
    pub page_id: i64,
    pub tables: Vec<String>,
    pub url_parameters: Array,
    pub relating_field: Option<(String, String)>,
    /// The uid of the record the current link points to.
    pub current_link: Option<i64>,
}

/// The browsed page, the search box and the records of the tables as `ElementBrowserRecordList`
/// lists them: the parts of the markup, none for pages outside of the web mounts.
pub(crate) fn record_list(
    shell: &Shell<'_, '_>,
    options: &RecordListOptions,
) -> Result<Vec<String>, Error> {
    let scope = shell.scope;
    let request = shell.request;
    let utility = shell.utility();
    let page_id = options.page_id;
    if page_id < 0 || !is_in_web_mount(shell, page_id)? {
        return Ok(Vec::new());
    }
    let mut markup = Vec::new();
    if let Some(page) = typo3_backend_utility::record::get_record_wsol(&utility, "pages", page_id, "*")? {
        let title = to_string(page.get(&Key::from("title")).unwrap_or(&Value::Null));
        let cropped = htmlspecialchars(&typo3_backend_utility::record::crop_to_title_length(
            &utility, &title, 0,
        ));
        let icon = scope
            .backend
            .icon_factory
            .get_icon_for_record("pages", &page, IconSize::Small)
            .map_err(fluid_error)?
            .render(None)
            .map_err(fluid_error)?;
        markup.push(format!("<p>{icon}&nbsp;"));
        if options.tables.iter().any(|table| table == "pages") {
            let plus = scope
                .backend
                .icon_factory
                .get_icon("actions-plus", IconSize::Small, None, None)
                .and_then(|icon| icon.render(None))
                .map_err(fluid_error)?;
            markup.extend([
                format!(
                    "<span data-uid=\"{page_id}\" data-table=\"pages\" data-title=\"{}\">",
                    htmlspecialchars(&title)
                ),
                format!("<a href=\"#\" data-close=\"0\">{plus}</a>"),
                format!("<a href=\"#\" data-close=\"1\">{cropped}</a>"),
                "</span>".into(),
            ]);
        } else {
            markup.push(cropped);
        }
        markup.push("</p>".into());
    }
    let page_context = {
        let base = crate::page_context::create_with_languages(shell, page_id, &[0])?;
        let languages: Vec<i64> = base
            .site
            .available_languages(shell, false, page_id)?
            .keys()
            .copied()
            .collect();
        Rc::new(crate::page_context::create_with_languages(
            shell, page_id, &languages,
        )?)
    };
    let mod_ts_config = page_context.module_ts_config("web_list");
    let module_data = {
        let ctx = scope.auth();
        let user = scope.user.borrow();
        match user.as_ref().expect("logged-in user").module_data(&ctx, "records", "") {
            Some(Value::Array(data)) => data,
            _ => Array::new(),
        }
    };
    if parameter(request, "curUrl").is_some_and(|value| match value {
        Value::Array(current) => current.get(&Key::from("url")).is_some(),
        _ => false,
    }) {
        return Err(Error::unsupported("the current link of the record browser"));
    }
    let mut list = DatabaseRecordList::new(shell, page_context.clone());
    list.module_data = module_data;
    list.route = request_route(shell);
    list.override_url_parameters = options.url_parameters.clone();
    list.current_link = options.current_link;
    list.set_is_editable(false);
    list.calc_perms = page_context.page_permissions;
    list.no_control_panels = true;
    list.click_menu_enabled = false;
    list.display_record_download = false;
    list.table_list = options.tables.join(",");
    match &options.relating_field {
        Some((table, field)) => list.set_relating_table_and_field(table, field),
        None => list.element_browser = Some((String::new(), String::new())),
    }
    let text = |name: &str| parameter(request, name).map(|value| to_string(&value)).unwrap_or_default();
    let selected_table = text("table");
    let search_word = text("searchTerm");
    let search_levels = parameter(request, "search_levels")
        .or_else(|| crate::php::path(&mod_ts_config, &["searchLevel", "default"]).cloned())
        .map_or(0, |value| to_int(&value));
    let pointer = parameter(request, "pointer").map_or(0, |value| to_int(&value));
    list.start(
        page_id,
        &selected_table,
        pointer.clamp(0, 100_000),
        &search_word,
        search_levels,
        0,
    )?;
    let table_list = list.generate_list()?;
    let levels = match crate::php::path(&mod_ts_config, &["searchLevel", "items"]) {
        Some(Value::Array(items)) => items.clone(),
        Some(other) if !other.is_null() => [(Key::Int(0), other.clone())].into_iter().collect(),
        _ => Array::new(),
    };
    let view = crate::view::create_backend_view(
        shell,
        shell.renderer.clone(),
        &["typo3/cms-backend".to_string()],
    )?;
    let variables: Array = [
        (
            "formUrl",
            Value::from(list.list_url(Some(""), None, &["pointer", "searchTerm"])?),
        ),
        ("availableSearchLevels", Value::Array(levels)),
        ("selectedSearchLevel", Value::Int(search_levels)),
        ("searchString", Value::from(search_word.as_str())),
    ]
    .into_iter()
    .collect();
    view.assign_multiple(&variables).map_err(fluid_error)?;
    markup.push(value_string(
        &view.render(Some("RecordSearchBox")).map_err(fluid_error)?,
    ));
    markup.push(table_list);
    Ok(markup)
}

/// The route `buildUriFromRequest()` builds on.
pub(crate) fn request_route(shell: &Shell<'_, '_>) -> String {
    shell
        .request
        .route
        .as_ref()
        .map(|result| result.route.identifier.clone())
        .unwrap_or_default()
}

/// `$backendUser->uc['selector']['navigation']['width'] ?? 250`.
pub(crate) fn navigation_width(shell: &Shell<'_, '_>) -> Value {
    crate::php::path(&shell.uc(), &["selector", "navigation", "width"])
        .filter(|width| !width.is_null())
        .cloned()
        .unwrap_or(Value::Int(250))
}

/// `BackendUserAuthentication::isInWebMount($pageId)`.
pub(crate) fn is_in_web_mount(shell: &Shell<'_, '_>, page_id: i64) -> Result<bool, Error> {
    let user = shell.scope.user.borrow();
    Ok(user
        .as_ref()
        .expect("logged-in user")
        .is_in_web_mount(
            &shell.scope.auth(),
            typo3_authentication::user::PageReference::Id(page_id),
        )?
        .is_some())
}

/// `BackendUserAuthentication::initializeWebmountsForElementBrowser()`.
pub(crate) fn initialize_web_mounts(shell: &Shell<'_, '_>) -> Result<(), Error> {
    let ts_config = shell.ts_config()?;
    let mut user = shell.scope.user.borrow_mut();
    let user = user.as_mut().expect("logged-in user");
    let temporary = user
        .session_data("pageTree_temporaryMountPoint")
        .map_or(0, |value| to_int(&value));
    if temporary != 0 {
        user.group_data.set("webmounts", temporary.to_string());
        return Ok(());
    }
    let option = |keys: &[&str]| crate::php::path(&ts_config, keys).cloned();
    let alternative = option(&["options.", "pageTree.", "altElementBrowserMountPoints"])
        .map(|value| to_string(&value).trim().to_string())
        .unwrap_or_default();
    if alternative.is_empty() || alternative == "0" {
        return Ok(());
    }
    let append = option(&["options.", "pageTree.", "altElementBrowserMountPoints.", "append"])
        .is_some_and(|value| value.to_bool());
    let current = user.group_data.get("webmounts").unwrap_or_default().to_string();
    let mut mounts = if append {
        typo3_backend_utility::php::int_explode(&current, false)
    } else {
        Vec::new()
    };
    for mount in typo3_backend_utility::php::int_explode(&alternative, false) {
        if !mounts.contains(&mount) {
            mounts.push(mount);
        }
    }
    let mounts: Vec<String> = mounts.iter().map(i64::to_string).collect();
    user.group_data.set("webmounts", mounts.join(","));
    Ok(())
}
