//! The context menu of files and folders: `FileProvider` of EXT:filelist.

use typo3_php::{Array, Key, Value};
use typo3_resource::factory::FileOrFolder;
use typo3_resource::{AnyFile, class};

use crate::Error;
use crate::context_menu::{ItemConfiguration, divider, item};
use crate::fal::{BackendFal, fal_error};
use crate::php::{path, to_string};
use crate::shell::{Shell, trim_explode};

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
const ALT_DOC: &str = "LLL:EXT:backend/Resources/Private/Language/locallang_alt_doc.xlf:";
const WEB_LIST: &str = "LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:";

/// `JsConfirmation::COPY_MOVE_PASTE` and `JsConfirmation::DELETE`.
const COPY_MOVE_PASTE: i64 = 2;
const DELETE: i64 = 4;

/// `FileProvider::$itemsConfiguration`.
pub(crate) static FILE_ITEMS: &[ItemConfiguration] = &[
    item(
        "edit",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.editcontent",
        "actions-page-open",
        "editFile",
    ),
    item(
        "editMetadata",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.editMetadata",
        "actions-open",
        "editMetadata",
    ),
    item(
        "replaceFile",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.replace",
        "actions-edit-replace",
        "replaceFile",
    ),
    item(
        "rename",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.rename",
        "actions-edit-rename",
        "renameFile",
    ),
    item(
        "new",
        "LLL:EXT:filelist/Resources/Private/Language/locallang.xlf:actions.new_folder",
        "actions-folder-add",
        "createFolder",
    ),
    item(
        "newFile",
        "LLL:EXT:filelist/Resources/Private/Language/locallang.xlf:actions.new_file",
        "actions-file-add",
        "createFile",
    ),
    item(
        "downloadFile",
        "LLL:EXT:filelist/Resources/Private/Language/locallang.xlf:download",
        "actions-download",
        "downloadFile",
    ),
    item(
        "downloadFolder",
        "LLL:EXT:filelist/Resources/Private/Language/locallang.xlf:download",
        "actions-download",
        "downloadFolder",
    ),
    item(
        "newFileMount",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.newFilemount",
        "mimetypes-x-sys_filemounts",
        "createFilemount",
    ),
    item(
        "info",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.info",
        "actions-document-info",
        "openInfoPopUp",
    ),
    item(
        "updateOnlineMedia",
        "LLL:EXT:filelist/Resources/Private/Language/locallang_mod_file_list.xlf:reloadMetadata",
        "actions-refresh",
        "updateOnlineMedia",
    ),
    divider("divider"),
    item(
        "copy",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.copy",
        "actions-edit-copy",
        "copyFile",
    ),
    item(
        "copyRelease",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.copy",
        "actions-edit-copy-release",
        "copyReleaseFile",
    ),
    item(
        "cut",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.cut",
        "actions-edit-cut",
        "cutFile",
    ),
    item(
        "cutRelease",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.cutrelease",
        "actions-edit-cut-release",
        "cutReleaseFile",
    ),
    item(
        "pasteInto",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.pasteinto",
        "actions-document-paste-into",
        "pasteFileInto",
    ),
    divider("divider2"),
    item(
        "delete",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.delete",
        "actions-edit-delete",
        "deleteFile",
    ),
];

/// `FileProvider` after `setContext()` and `initialize()`.
pub(crate) struct FileProvider<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    fal: BackendFal<'h>,
    record: Option<FileOrFolder>,
    disabled: Vec<String>,
    clipboard: crate::clipboard::Clipboard,
    ts_config: Array,
}

/// The error PHP raises calling a method on the missing record.
fn null_record() -> Error {
    Error::exception(
        "Error",
        0,
        "Call to a member function checkActionPermission() on null",
    )
}

impl<'h, 's, 'a> FileProvider<'h, 's, 'a> {
    pub(crate) fn new(
        shell: &'h Shell<'s, 'a>,
        identifier: &str,
        context: &str,
    ) -> Result<Self, Error> {
        let ts_config = shell.ts_config()?;
        let clipboard = crate::context_menu::init_clipboard(shell)?;
        let context_key = format!("{context}.");
        let mut keys = vec!["options.", "contextMenu.", "table.", "sys_file."];
        if !context.is_empty() {
            keys.push(&context_key);
        }
        keys.push("disableItems");
        let disabled = path(&ts_config, &keys).map(to_string).unwrap_or_default();
        let fal = crate::fal::fal(shell)?;
        let record =
            match typo3_resource::factory::retrieve_file_or_folder_object(&fal.fal, identifier) {
                Ok(record) => record,
                Err(error) if error.is(class::RESOURCE_DOES_NOT_EXIST) => None,
                Err(error) => return Err(fal_error(error)),
            };
        Ok(Self {
            shell,
            fal,
            record,
            disabled: trim_explode(&disabled),
            clipboard,
            ts_config,
        })
    }

    fn fal(&self) -> &typo3_resource::Fal<'h> {
        &self.fal.fal
    }

    fn file(&self) -> Option<&std::rc::Rc<typo3_resource::File>> {
        match &self.record {
            Some(FileOrFolder::File(AnyFile::File(file))) => Some(file),
            _ => None,
        }
    }

    fn folder(&self) -> Option<&typo3_resource::Folder> {
        match &self.record {
            Some(FileOrFolder::Folder(folder)) => Some(folder),
            _ => None,
        }
    }

    /// `$this->record->checkActionPermission()`.
    fn permission(&self, action: &str) -> Result<bool, Error> {
        match &self.record {
            Some(FileOrFolder::File(AnyFile::File(file))) => {
                file.check_action_permission(self.fal(), action)
            }
            Some(FileOrFolder::Folder(folder)) => {
                folder.check_action_permission(self.fal(), action)
            }
            Some(FileOrFolder::File(AnyFile::Processed(_))) => {
                return Err(Error::unsupported("the context menu of processed files"));
            }
            None => return Err(null_record()),
        }
        .map_err(fal_error)
    }

    fn name(&self) -> String {
        match &self.record {
            Some(FileOrFolder::File(file)) => file.name(),
            Some(FileOrFolder::Folder(folder)) => folder.name().to_string(),
            None => String::new(),
        }
    }

    fn combined_identifier(&self) -> String {
        match &self.record {
            Some(FileOrFolder::File(file)) => file.combined_identifier(),
            Some(FileOrFolder::Folder(folder)) => folder.combined_identifier(),
            None => String::new(),
        }
    }

    fn user<R>(&self, f: impl FnOnce(&typo3_authentication::BackendUser) -> R) -> R {
        let user = self.shell.scope.user.borrow();
        f(user.as_ref().expect("logged-in user"))
    }

    fn js_confirmation(&self, bitmask: i64) -> Result<bool, Error> {
        let scope = self.shell.scope;
        let mut user = scope.user.borrow_mut();
        user.as_mut()
            .expect("logged-in user")
            .js_confirmation(&scope.auth(), bitmask)
    }

    /// `canRender()`.
    fn can_render(&self, name: &str, kind: &str) -> Result<bool, Error> {
        if kind == "divider" || kind == "submenu" {
            return Ok(true);
        }
        if self.disabled.iter().any(|disabled| disabled == name) {
            return Ok(false);
        }
        Ok(match name {
            "edit" => match self.file() {
                Some(file) => self.permission("write")? && file.is_text_file(self.fal()),
                None => false,
            },
            "replaceFile" => self.file().is_some() && self.permission("replace")?,
            "editMetadata" => self.can_edit_metadata()?,
            "updateOnlineMedia" => {
                self.file().is_some_and(|file| {
                    typo3_resource::online_media::has_online_media_helper(
                        self.fal(),
                        &file.extension(),
                    )
                }) && self.can_edit_metadata()?
            }
            "new" | "newFile" => self.folder().is_some() && self.permission("write")?,
            "newFileMount" => {
                self.folder().is_some()
                    && self.permission("read")?
                    && self.user(|user| user.is_admin())
            }
            "pasteInto" => self.can_be_pasted_into()?,
            "info" => self.record.is_some(),
            "rename" => self.permission("rename")?,
            "copy" => {
                self.permission("read")?
                    && self.permission("copy")?
                    && !self.in_clipboard("copy")?
            }
            "copyRelease" => self.in_clipboard("copy")?,
            "cut" => self.permission("move")? && !self.in_clipboard("cut")?,
            "cutRelease" => self.in_clipboard("cut")?,
            "downloadFile" => self.file().is_some() && self.can_be_downloaded()?,
            "downloadFolder" => self.folder().is_some() && self.can_be_downloaded()?,
            "delete" => self.permission("delete")?,
            _ => false,
        })
    }

    /// `canEditMetadata()`.
    fn can_edit_metadata(&self) -> Result<bool, Error> {
        let Some(file) = self.file() else {
            return Ok(false);
        };
        Ok(self.permission("editMeta")?
            && file
                .metadata(self.fal())
                .map_err(fal_error)?
                .get(&Key::from("uid"))
                .is_some_and(|uid| !uid.is_null())
            && self.user(|user| {
                user.check("tables_modify", "sys_file_metadata") && user.check_language_access(0)
            }))
    }

    /// `canBePastedInto()`.
    fn can_be_pasted_into(&self) -> Result<bool, Error> {
        let elements = self.clipboard.el_from_table("_FILE");
        let Some((_, selected)) = elements.first() else {
            return Ok(false);
        };
        let in_clipboard = typo3_resource::factory::retrieve_file_or_folder_object(
            self.fal(),
            &to_string(selected),
        )
        .map_err(fal_error)?;
        let Some(folder) = self.folder() else {
            return Ok(false);
        };
        if !self.permission("write")? {
            return Ok(false);
        }
        let Some(FileOrFolder::Folder(selected)) = in_clipboard else {
            return Ok(true);
        };
        if selected
            .storage()
            .is_within_folder(
                self.fal(),
                &selected,
                folder.identifier(),
                &folder.storage(),
            )
            .map_err(fal_error)?
        {
            return Ok(false);
        }
        // isFoldersAreInTheSameRoot()
        Ok(folder
            .storage()
            .root_level_folder(true)
            .combined_identifier()
            == selected
                .storage()
                .root_level_folder(true)
                .combined_identifier())
    }

    /// `canBeDownloaded()`.
    fn can_be_downloaded(&self) -> Result<bool, Error> {
        if !self.permission("read")? {
            return Ok(false);
        }
        let configuration = match path(
            &self.ts_config,
            &["options.", "file_list.", "fileDownload."],
        ) {
            Some(Value::Array(configuration)) => configuration.clone(),
            _ => Array::new(),
        };
        if !configuration
            .get(&Key::from("enabled"))
            .is_none_or(Value::to_bool)
        {
            return Ok(false);
        }
        if configuration.is_empty() || self.folder().is_some() {
            return Ok(true);
        }
        let mut filter = typo3_resource::filter::FileExtensionFilter::default();
        let list = |name: &str| {
            configuration
                .get(&Key::from(name))
                .map(to_string)
                .unwrap_or_default()
        };
        filter.set_allowed_file_extensions(&list("allowedFileExtensions"));
        filter.set_disallowed_file_extensions(&list("disallowedFileExtensions"));
        Ok(filter.is_allowed(&self.file().map(|file| file.extension()).unwrap_or_default()))
    }

    /// `isRecordInClipboard()`.
    fn in_clipboard(&self, mode: &str) -> Result<bool, Error> {
        if !mode.is_empty() && !self.permission(mode)? {
            return Ok(false);
        }
        let mut selected = String::new();
        if self.clipboard.current == "normal" {
            selected = self
                .clipboard
                .is_selected("_FILE", &crate::file_list::md5(&self.combined_identifier()));
        }
        Ok(if mode.is_empty() {
            !selected.is_empty()
        } else {
            selected == mode
        })
    }

    /// `getAdditionalAttributes()`.
    fn additional_attributes(&self, name: &str) -> Result<Array, Error> {
        let shell = self.shell;
        let mut attributes = Array::new();
        attributes.insert(
            "data-callback-module",
            "@typo3/filelist/context-menu-actions",
        );
        if name == "delete" && self.js_confirmation(DELETE)? {
            let title = shell.sl(&format!("{CORE}cm.delete"))?;
            let kind = if self.folder().is_some() {
                "delete_folder"
            } else {
                "delete_file"
            };
            attributes.insert(
                "data-button-close-text",
                shell.sl(&format!("{ALT_DOC}buttons.confirm.{kind}.no"))?,
            );
            attributes.insert(
                "data-button-ok-text",
                shell.sl(&format!("{ALT_DOC}buttons.confirm.{kind}.yes"))?,
            );
            let utility = shell.utility();
            let mut info =
                typo3_backend_utility::record::crop_to_title_length(&utility, &self.name(), 0);
            let debug = utility.shall_display_debug_information();
            let message = match (self.folder(), self.file()) {
                (Some(folder), _) => {
                    if debug {
                        info.push_str(&format!(" [{}]", folder.identifier()));
                    }
                    typo3_backend_utility::php::sprintf(
                        &shell.sl(&format!("{CORE}mess.delete"))?,
                        &[info.trim()],
                    )
                }
                (None, Some(file)) => {
                    if debug {
                        info.push_str(&format!(" [sys_file:{}]", file.uid()));
                    }
                    let count = typo3_backend_utility::record::reference_count(
                        &utility,
                        "sys_file",
                        file.uid(),
                    )?;
                    let references = if count > 0 {
                        typo3_backend_utility::php::sprintf(
                            &format!("\n{}", shell.sl(&format!("{CORE}labels.referencesToFile"))?),
                            &[&count.to_string()],
                        )
                    } else {
                        String::new()
                    };
                    format!(
                        "{}{references}",
                        typo3_backend_utility::php::sprintf(
                            &shell.sl(&format!("{CORE}mess.delete"))?,
                            &[info.trim()]
                        )
                    )
                }
                (None, None) => return Err(null_record()),
            };
            attributes.insert("data-title", title);
            attributes.insert("data-message", message);
        }
        if let Some(folder) = self.folder() {
            if name == "new" {
                attributes.insert("data-identifier", folder.combined_identifier());
                attributes.insert("data-mode", "create_folder");
            }
            if name == "newFile" {
                attributes.insert("data-identifier", folder.combined_identifier());
                attributes.insert("data-mode", "create_file");
            }
        }
        if name == "pasteInto" && self.js_confirmation(COPY_MOVE_PASTE)? {
            let elements = self.clipboard.el_from_table("_FILE");
            let selected = elements
                .first()
                .map(|(_, value)| to_string(value))
                .unwrap_or_default();
            let selected_name = match typo3_resource::factory::retrieve_file_or_folder_object(
                self.fal(),
                &selected,
            )
            .map_err(fal_error)?
            {
                Some(FileOrFolder::File(file)) => file.name(),
                Some(FileOrFolder::Folder(folder)) => folder.name().to_string(),
                None => {
                    return Err(Error::exception(
                        "Error",
                        0,
                        "Call to a member function getName() on null",
                    ));
                }
            };
            let copy = self.clipboard.current_mode() == "copy";
            let message = typo3_backend_utility::php::sprintf(
                &shell.sl(&format!(
                    "{CORE}mess.{}_into",
                    if copy { "copy" } else { "move" }
                ))?,
                &[&selected_name, &self.name()],
            );
            attributes.insert("data-title", shell.sl(&format!("{WEB_LIST}clip_paste"))?);
            attributes.insert("data-message", message);
            attributes.insert(
                "data-button-close-text",
                shell.sl(&format!("{WEB_LIST}button.cancel"))?,
            );
            attributes.insert(
                "data-button-ok-text",
                shell.sl(&format!(
                    "{CORE}cm.{}",
                    if copy { "copy" } else { "pasteinto" }
                ))?,
            );
        }
        if name == "downloadFile"
            && let Some(file) = self.file()
        {
            attributes.insert(
                "data-url",
                file.public_url(self.fal())
                    .map_err(fal_error)?
                    .unwrap_or_default(),
            );
            attributes.insert("data-name", file.name());
        }
        attributes.insert(
            "data-filecontext-type",
            if self.file().is_some() {
                "file"
            } else {
                "folder"
            },
        );
        attributes.insert("data-filecontext-identifier", self.combined_identifier());
        attributes.insert("data-filecontext-name", self.name());
        match self.file() {
            Some(file) => {
                attributes.insert("data-filecontext-uid", file.uid());
                attributes.insert(
                    "data-filecontext-meta-uid",
                    file.metadata(self.fal())
                        .map_err(fal_error)?
                        .get(&Key::from("uid"))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            }
            None => {
                attributes.insert("data-filecontext-uid", "");
                attributes.insert("data-filecontext-meta-uid", "");
            }
        }
        let route = match name {
            "downloadFolder" => Some("file_download"),
            "edit" => Some("file_edit"),
            "new" | "newFile" => Some("wizard_element_browser"),
            "updateOnlineMedia" => Some("file_update_online_media"),
            _ => None,
        };
        if let Some(route) = route {
            attributes.insert("data-action-url", shell.uri(route, &Array::new())?);
        }
        Ok(attributes)
    }

    /// `prepareItems()`.
    pub(crate) fn prepare_items(
        &self,
        configuration: &[ItemConfiguration],
    ) -> Result<Vec<(String, Array)>, Error> {
        let mut items = Vec::new();
        for entry in configuration {
            if !self.can_render(entry.name, entry.kind)? {
                continue;
            }
            let item = crate::context_menu::render_item(
                self.shell,
                entry,
                self.additional_attributes(entry.name)?,
            )?;
            items.push((entry.name.to_string(), item));
        }
        Ok(items)
    }
}
