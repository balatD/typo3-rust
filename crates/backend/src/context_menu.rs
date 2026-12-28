//! The context menu of pages and records (files: [`crate::file_context_menu`]):
//! `ContextMenuController::getContextMenuAction()`, `ContextMenu`
//! with `cleanItems()` and the `PageProvider` with its access checks; the view link comes
//! from `PreviewUriBuilder`.

use typo3_authentication::{Permission, row_to_array};
use typo3_database::{Restriction, Restrictions};
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::{htmlspecialchars, path, to_int, to_string};
use crate::shell::{Shell, trim_explode};

/// One configured item: name, type, label, icon, callback, children.
pub(crate) struct ItemConfiguration {
    pub(crate) name: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) label: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) callback: &'static str,
    pub(crate) children: &'static [ItemConfiguration],
}

pub(crate) const fn item(
    name: &'static str,
    label: &'static str,
    icon: &'static str,
    callback: &'static str,
) -> ItemConfiguration {
    ItemConfiguration {
        name,
        kind: "item",
        label,
        icon,
        callback,
        children: &[],
    }
}

pub(crate) const fn divider(name: &'static str) -> ItemConfiguration {
    ItemConfiguration {
        name,
        kind: "divider",
        label: "",
        icon: "",
        callback: "",
        children: &[],
    }
}

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

/// `SiteSettingsProvider::ITEMS_CONFIGURATION`: for administrators, after "edit".
static SITE_ITEMS: &[ItemConfiguration] = &[
    item(
        "editSiteConfiguration",
        "backend.siteconfiguration:contextMenu.editSiteConfiguration",
        "actions-window",
        "openSiteConfiguration",
    ),
    item(
        "editSiteSettings",
        "backend.siteconfiguration:contextMenu.editSiteSettings",
        "actions-window-cog",
        "openSiteSettings",
    ),
];

/// `PageProvider::$itemsConfiguration`.
static PAGE_ITEMS: &[ItemConfiguration] = &[
    item(
        "view",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.view",
        "actions-view-page",
        "viewRecord",
    ),
    item(
        "edit",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.edit",
        "actions-page-open",
        "editRecord",
    ),
    item(
        "new",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.newSubpage",
        "actions-page-new",
        "newRecord",
    ),
    item(
        "info",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.info",
        "actions-document-info",
        "openInfoPopUp",
    ),
    item(
        "qrcode",
        "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:showPageQrCode",
        "actions-qrcode",
        "showQrCode",
    ),
    divider("divider1"),
    item(
        "copy",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.copy",
        "actions-edit-copy",
        "copy",
    ),
    item(
        "copyRelease",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.copy",
        "actions-edit-copy-release",
        "clipboardRelease",
    ),
    item(
        "cut",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.cut",
        "actions-edit-cut",
        "cut",
    ),
    item(
        "cutRelease",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.cutrelease",
        "actions-edit-cut-release",
        "clipboardRelease",
    ),
    item(
        "pasteAfter",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.pasteafter",
        "actions-document-paste-after",
        "pasteAfter",
    ),
    item(
        "pasteInto",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.pasteinto",
        "actions-document-paste-into",
        "pasteInto",
    ),
    divider("divider2"),
    ItemConfiguration {
        name: "more",
        kind: "submenu",
        label: "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.more",
        icon: "",
        callback: "openSubmenu",
        children: &[
            item(
                "pagesSort",
                "LLL:EXT:backend/Resources/Private/Language/locallang_pages_sort.xlf:title",
                "actions-page-move",
                "pagesSort",
            ),
            item(
                "pagesNewMultiple",
                "LLL:EXT:backend/Resources/Private/Language/locallang_pages_new.xlf:title",
                "apps-pagetree-drag-move-between",
                "pagesNewMultiple",
            ),
            item(
                "mountAsTreeRoot",
                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.tempMountPoint",
                "actions-pagetree-mountroot",
                "mountAsTreeRoot",
            ),
            item(
                "showInMenus",
                "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:CM_showInMenus",
                "actions-eye",
                "showInMenus",
            ),
            item(
                "hideInMenus",
                "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:CM_hideInMenus",
                "actions-eye-slash",
                "hideInMenus",
            ),
        ],
    },
    divider("divider3"),
    item(
        "enable",
        "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:enable",
        "actions-edit-unhide",
        "enableRecord",
    ),
    item(
        "disable",
        "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:disable",
        "actions-edit-hide",
        "disableRecord",
    ),
    item(
        "delete",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.delete",
        "actions-edit-delete",
        "deleteRecord",
    ),
    item(
        "history",
        "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:CM_history",
        "actions-document-history-open",
        "openHistoryPopUp",
    ),
    item(
        "clearCache",
        "core.cache:page.label",
        "actions-system-cache-clear",
        "clearCache",
    ),
];

/// `ContextMenuController::getContextMenuAction()`.
pub(crate) fn context_menu_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let parameter = |name: &str| {
        request
            .query
            .get(&Key::from(name))
            .map(to_string)
            .unwrap_or_default()
    };
    let table = parameter("table");
    let identifier = parameter("uid");
    let context = parameter("context");
    if table.is_empty() || identifier.is_empty() {
        let mut response = crate::tree::json_response(&Value::Array(Array::new()));
        response.status = 400;
        return Ok(response);
    }
    let shell = Shell::new(scope, request)?;
    let mut items = if table == "pages" {
        let provider = PageProvider::new(&shell, &identifier, &context)?;
        let mut items = provider.prepare_items(PAGE_ITEMS)?;
        let edit = items.iter().position(|(name, _)| name == "edit");
        let place = edit.map_or(items.len(), |edit| edit + 1);
        items.splice(place..place, provider.prepare_items(SITE_ITEMS)?);
        items
    } else if table == "sys_file" {
        if scope.instance.packages.is_active("filelist") {
            let provider =
                crate::file_context_menu::FileProvider::new(&shell, &identifier, &context)?;
            provider.prepare_items(crate::file_context_menu::FILE_ITEMS)?
        } else {
            Vec::new()
        }
    } else if scope.instance.tca.has(&table) {
        let provider = RecordProvider::new(&shell, &table, &identifier, &context)?;
        provider.prepare_items(RECORD_ITEMS)?
    } else {
        Vec::new()
    };
    let registry = &scope.instance.extbase().registry;
    items.retain(|(name, _)| !registry.hides_context_menu_item(&table, &identifier, name));
    Ok(crate::tree::json_response(&Value::Array(clean_items(
        items,
    ))))
}

/// `RecordProvider::$itemsConfiguration`.
static RECORD_ITEMS: &[ItemConfiguration] = &[
    item(
        "view",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.view",
        "actions-view",
        "viewRecord",
    ),
    item(
        "edit",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.edit",
        "actions-open",
        "editRecord",
    ),
    item(
        "new",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.new",
        "actions-plus",
        "newRecord",
    ),
    item(
        "info",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.info",
        "actions-document-info",
        "openInfoPopUp",
    ),
    divider("divider1"),
    item(
        "copy",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.copy",
        "actions-edit-copy",
        "copy",
    ),
    item(
        "copyRelease",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.copy",
        "actions-edit-copy-release",
        "clipboardRelease",
    ),
    item(
        "cut",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.cut",
        "actions-edit-cut",
        "cut",
    ),
    item(
        "cutRelease",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.cutrelease",
        "actions-edit-cut-release",
        "clipboardRelease",
    ),
    item(
        "pasteAfter",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.pasteafter",
        "actions-document-paste-after",
        "pasteAfter",
    ),
    divider("divider2"),
    ItemConfiguration {
        name: "more",
        kind: "submenu",
        label: "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.more",
        icon: "",
        callback: "openSubmenu",
        children: &[item(
            "newWizard",
            "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:CM_newWizard",
            "actions-plus",
            "newContentWizard",
        )],
    },
    divider("divider3"),
    item(
        "enable",
        "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:enable",
        "actions-edit-unhide",
        "enableRecord",
    ),
    item(
        "disable",
        "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:disable",
        "actions-edit-hide",
        "disableRecord",
    ),
    item(
        "delete",
        "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:cm.delete",
        "actions-edit-delete",
        "deleteRecord",
    ),
    item(
        "history",
        "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:CM_history",
        "actions-document-history-open",
        "openHistoryPopUp",
    ),
];

/// `RecordProvider` for one record of a table other than pages and files.
struct RecordProvider<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    table: String,
    record: Array,
    page_record: Array,
    page_permissions: i64,
    disabled: Vec<String>,
    schema: std::rc::Rc<typo3_backend_utility::TcaSchema>,
    ts_config: Array,
    clipboard: crate::clipboard::Clipboard,
}

impl<'h, 's, 'a> RecordProvider<'h, 's, 'a> {
    fn new(
        shell: &'h Shell<'s, 'a>,
        table: &str,
        identifier: &str,
        context: &str,
    ) -> Result<Self, Error> {
        let scope = shell.scope;
        let ts_config = shell.ts_config()?;
        let clipboard = init_clipboard(shell)?;
        // initDisabledItems()
        let mut keys = vec![
            "options.".to_string(),
            "contextMenu.".into(),
            "table.".into(),
            format!("{table}."),
        ];
        if !context.is_empty() {
            keys.push(format!("{context}."));
        }
        keys.push("disableItems".into());
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        let disabled = path(&ts_config, &keys).map(to_string).unwrap_or_default();
        let utility = shell.utility();
        let schema = utility.schema(table).expect("table with TCA");
        let record = typo3_backend_utility::record::get_record_wsol(
            &utility,
            table,
            to_int(&Value::from(identifier)),
            "*",
        )?
        .unwrap_or_default();
        // initPermissions()
        let page_record = match record.get(&Key::from("pid")) {
            Some(pid) => {
                typo3_backend_utility::record::get_record(&utility, "pages", pid, "*", "", true)?
                    .unwrap_or_default()
            }
            None => Array::new(),
        };
        let page_permissions = {
            let user = scope.user.borrow();
            user.as_ref()
                .expect("logged-in user")
                .calc_perms(&scope.auth(), &page_record)?
        };
        Ok(Self {
            shell,
            table: table.to_string(),
            record,
            page_record,
            page_permissions,
            disabled: trim_explode(&disabled),
            schema,
            ts_config,
            clipboard,
        })
    }

    fn user<R>(&self, f: impl FnOnce(&typo3_authentication::BackendUser) -> R) -> R {
        let user = self.shell.scope.user.borrow();
        f(user.as_ref().expect("logged-in user"))
    }

    fn is_admin(&self) -> bool {
        self.user(|user| user.is_admin())
    }

    fn field(&self, name: &str) -> Option<&Value> {
        self.record
            .get(&Key::from(name))
            .filter(|value| !value.is_null())
    }

    fn has_page_permission(&self, permission: i64) -> bool {
        self.is_admin() || self.page_permissions & permission == permission
    }

    /// `isRecordLocked()`.
    fn is_record_locked(&self) -> bool {
        if self
            .page_record
            .get(&Key::from("editlock"))
            .is_some_and(Value::to_bool)
        {
            return true;
        }
        match self.schema.edit_lock_field() {
            Some(field) => self.field(&field).is_some_and(Value::to_bool),
            None => false,
        }
    }

    /// `isRecordATranslation()`.
    fn is_translation(&self) -> bool {
        match self.schema.translation_origin_pointer_field() {
            Some(field) => self.field(&field).map(to_int).unwrap_or(0) != 0,
            None => false,
        }
    }

    fn is_current_backend_user(&self) -> bool {
        self.table == "be_users"
            && self.field("uid").map(to_int).unwrap_or(0)
                == self.user(|user| user.user_id().unwrap_or(0))
    }

    /// `canBeEdited()`.
    fn can_be_edited(&self) -> Result<bool, Error> {
        if self.schema.is_read_only() {
            return Ok(false);
        }
        if self.is_admin() {
            return Ok(true);
        }
        if self.schema.is_admin_only() {
            return Ok(false);
        }
        let utility = self.shell.utility();
        Ok(!self.is_record_locked()
            && self.user(|user| user.check("tables_modify", &self.table))
            && self.has_page_permission(Permission::CONTENT_EDIT)
            && typo3_backend_utility::access::check_record_edit_access(
                &utility,
                &self.table,
                &self.record,
                false,
                false,
            )?
            .is_allowed)
    }

    fn ts_option(&self, name: &str, default: &str) -> String {
        path(
            &self.ts_config,
            &["options.", &format!("{name}."), &self.table],
        )
        .or_else(|| path(&self.ts_config, &["options.", name]))
        .map(to_string)
        .unwrap_or_else(|| default.to_string())
        .trim()
        .to_string()
    }

    /// `hasDisableColumnWithValue()`.
    fn has_disable_column_with_value(&self, value: i64) -> Result<bool, Error> {
        let Some(hidden) = self.schema.disabled_field() else {
            return Ok(false);
        };
        let Some(field) = self.schema.field(&hidden) else {
            return Err(Error::unsupported("a disabled field without TCA column"));
        };
        if typo3_backend_utility::schema::is_synchronized_translation_field(
            &self.schema,
            &hidden,
            &self.record,
        )? {
            return Ok(false);
        }
        if !field.supports_access_control()
            || self
                .user(|user| user.check("non_exclude_fields", &format!("{}:{hidden}", self.table)))
        {
            return Ok(self.field(&hidden).map(to_int).unwrap_or(0) == value);
        }
        Ok(false)
    }

    /// `getViewLink()`: `PreviewUriBuilder::createForRecordPreview()->buildUri()`.
    fn view_link(&self) -> Result<String, Error> {
        let utility = self.shell.utility();
        let page_id = self
            .page_record
            .get(&Key::from("uid"))
            .map(to_int)
            .unwrap_or(0);
        let root_page_id = page_id.max(0);
        let page_ts_config =
            typo3_backend_utility::tsconfig::pages_ts_config(&utility, root_page_id)?;
        let preview = path(
            &page_ts_config,
            &["TCEMAIN.", "preview.", &format!("{}.", self.table)],
        );
        if preview.is_some() {
            return Err(Error::unsupported("preview configuration of records"));
        }
        if self.table != "tt_content" {
            return Ok(String::new());
        }
        let root_line = typo3_authentication::user::be_root_line(
            &self.shell.scope.auth(),
            root_page_id,
            "",
            &[],
        )?;
        let current = root_line.first().cloned().unwrap_or_default();
        let number =
            |record: &Array, name: &str| record.get(&Key::from(name)).map(to_int).unwrap_or(0);
        let preview_root = if number(&current, "t3ver_state") != 2
            && self.is_previewable_doktype(number(&current, "uid"), number(&current, "doktype"))?
        {
            root_page_id
        } else {
            root_line
                .iter()
                .find(|page| {
                    page.get(&Key::from("is_siteroot"))
                        .is_some_and(Value::to_bool)
                })
                .map(|page| number(page, "uid"))
                .unwrap_or(root_page_id)
        };
        let Some(page) = typo3_backend_utility::record::get_record(
            &utility,
            "pages",
            &Value::Int(preview_root),
            "*",
            "",
            true,
        )?
        else {
            return Ok(String::new());
        };
        let preview_page_id = if number(&page, "l10n_parent") > 0 {
            number(&page, "l10n_parent")
        } else {
            number(&page, "uid")
        };
        let mut language_id = number(&page, "sys_language_uid");
        let record_language = self.field("sys_language_uid").map(to_int).unwrap_or(0);
        if record_language > 0 {
            language_id = record_language;
        }
        if preview_page_id == 0
            || page.get(&Key::from("doktype")).is_none()
            || number(&page, "t3ver_state") == 2
            || !self.is_previewable_doktype(preview_page_id, number(&page, "doktype"))?
        {
            return Ok(String::new());
        }
        let section = format!("#c{}", self.field("uid").map(to_int).unwrap_or(0));
        crate::preview::page_uri_with_section(
            self.shell.scope,
            preview_page_id,
            language_id,
            &section,
        )
    }

    /// `PreviewUriBuilder::isPreviewableDoktype()`.
    fn is_previewable_doktype(&self, page_id: i64, doktype: i64) -> Result<bool, Error> {
        if page_id <= 0 || doktype <= 0 {
            return Ok(false);
        }
        let utility = self.shell.utility();
        let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page_id)?;
        if let Some(disabled) = path(
            &ts_config,
            &["TCEMAIN.", "preview.", "disableButtonForDokType"],
        ) {
            let excluded = typo3_backend_utility::php::int_explode(&to_string(disabled), true);
            return Ok(!excluded.contains(&doktype));
        }
        Ok(is_page_type_viewable(self.shell.scope, doktype))
    }

    /// `canRender()`.
    fn can_render(&self, name: &str, kind: &str) -> Result<bool, Error> {
        if kind == "divider" || kind == "submenu" {
            return Ok(true);
        }
        if self.disabled.iter().any(|item| item == name) {
            return Ok(false);
        }
        Ok(match name {
            "view" => !self.view_link()?.is_empty(),
            "edit" => self.can_be_edited()?,
            "new" => self.can_be_edited()? && !self.is_translation(),
            "newWizard" => {
                self.table == "tt_content" && self.can_be_edited()? && !self.is_translation()
            }
            "info" => true,
            "enable" => self.has_disable_column_with_value(1)? && self.can_be_edited()?,
            "disable" => {
                self.has_disable_column_with_value(0)?
                    && !self.is_current_backend_user()
                    && self.can_be_edited()?
            }
            "delete" => {
                let disabled = self.ts_option("disableDelete", "");
                (disabled.is_empty() || disabled == "0")
                    && !self.is_current_backend_user()
                    && self.can_be_edited()?
            }
            "history" => {
                let value = self.ts_option("showHistory", "1");
                !value.is_empty() && value != "0"
            }
            "copy" => !self.is_record_in_clipboard("copy") && !self.is_translation(),
            "copyRelease" => self.is_record_in_clipboard("copy"),
            "cut" => {
                !self.is_record_in_clipboard("cut")
                    && self.can_be_edited()?
                    && !self.is_translation()
            }
            "cutRelease" => self.is_record_in_clipboard("cut"),
            "pasteAfter" => {
                !self.clipboard.el_from_table(&self.table).is_empty()
                    && self.user(|user| user.check("tables_modify", &self.table))
                    && self.has_page_permission(Permission::CONTENT_EDIT)
            }
            _ => false,
        })
    }

    /// `isRecordInClipboard()`.
    fn is_record_in_clipboard(&self, mode: &str) -> bool {
        record_in_clipboard(&self.clipboard, &self.table, &self.record, mode)
    }

    /// `getAdditionalAttributes()`.
    fn additional_attributes(&self, name: &str) -> Result<Array, Error> {
        let shell = self.shell;
        let mut attributes = Array::new();
        match name {
            "view" => {
                let link = self.view_link()?;
                if !link.is_empty() {
                    attributes.insert("data-preview-url", link);
                }
            }
            "enable" | "disable" => {
                attributes.insert(
                    "data-disable-field",
                    self.schema.disabled_field().unwrap_or_default(),
                );
            }
            "newWizard" if self.table == "tt_content" => {
                let mut parameters = Array::new();
                parameters.insert("id", self.field("pid").cloned().unwrap_or(Value::Null));
                parameters.insert(
                    "sys_language_uid",
                    self.schema
                        .language_field()
                        .and_then(|field| self.field(&field).cloned())
                        .unwrap_or(Value::Null),
                );
                parameters.insert(
                    "colPos",
                    self.field("colPos").cloned().unwrap_or(Value::Null),
                );
                parameters.insert("uid_pid", -self.field("uid").map(to_int).unwrap_or(0));
                attributes.insert(
                    "data-new-wizard-url",
                    shell.uri("new_content_element_wizard", &parameters)?,
                );
                attributes.insert(
                    "data-title",
                    shell.sl("LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:newContentElement")?,
                );
            }
            "delete" => {
                for (key, value) in self.delete_attributes()? {
                    attributes.insert(key, value);
                }
            }
            "pasteAfter" => {
                for (key, value) in
                    paste_attributes(shell, &self.clipboard, &self.table, &self.record, "after")?
                {
                    attributes.insert(key, value);
                }
            }
            _ => {}
        }
        Ok(attributes)
    }

    /// `getDeleteAdditionalAttributes()`.
    fn delete_attributes(&self) -> Result<Vec<(&'static str, String)>, Error> {
        let shell = self.shell;
        let close =
            shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:cancel")?;
        let ok = shell
            .sl("LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:delete")?;
        let confirm = {
            let mut user = shell.scope.user.borrow_mut();
            let user = user.as_mut().expect("logged-in user");
            user.js_confirmation(&shell.scope.auth(), 4)?
        };
        if !confirm {
            return Ok(Vec::new());
        }
        let utility = shell.utility();
        let title = typo3_backend_utility::record::get_record_title(
            &utility,
            &self.table,
            &self.record,
            false,
            true,
        )?;
        let mut info = typo3_backend_utility::record::crop_to_title_length(&utility, &title, 0);
        if utility.shall_display_debug_information() {
            info.push_str(&format!(
                " [{}:{}]",
                self.table,
                self.field("uid").map(to_string).unwrap_or_default()
            ));
        }
        let mut message = sprintf(&shell.sl(&format!("{CORE}mess.delete"))?, &[info.trim()]);
        let uid = self.field("uid").map(to_int).unwrap_or(0);
        let references =
            typo3_backend_utility::record::reference_count(&utility, &self.table, uid)?;
        if references > 0 {
            message.push_str(&sprintf(
                &format!(
                    "\n{}",
                    shell.sl(&format!("{CORE}labels.referencesToRecord"))?
                ),
                &[&references.to_string()],
            ));
        }
        let translations = typo3_backend_utility::record::record_translations(
            &utility,
            &self.table,
            &self.record,
        )?
        .len();
        if translations > 0 {
            message.push_str(&format!(
                "\n{}",
                sprintf(
                    &shell.sl(&format!("{CORE}labels.translationsOfRecord"))?,
                    &[&translations.to_string()]
                )
            ));
        }
        Ok(vec![
            ("data-title", shell.sl(&format!("{CORE}mess.delete.title"))?),
            ("data-message", message),
            ("data-button-close-text", close),
            ("data-button-ok-text", ok),
        ])
    }

    /// `prepareItems()`.
    fn prepare_items(
        &self,
        configuration: &[ItemConfiguration],
    ) -> Result<Vec<(String, Array)>, Error> {
        let mut items = Vec::new();
        for entry in configuration {
            if !self.can_render(entry.name, entry.kind)? {
                continue;
            }
            let mut item = render_item(self.shell, entry, self.additional_attributes(entry.name)?)?;
            if entry.kind == "submenu" {
                let children: Array = self
                    .prepare_items(entry.children)?
                    .into_iter()
                    .map(|(key, child)| (key, Value::Array(child)))
                    .collect();
                item.insert("childItems", Value::Array(children));
            }
            items.push((entry.name.to_string(), item));
        }
        Ok(items)
    }
}

/// One item of `prepareItems()` without its children.
pub(crate) fn render_item(
    shell: &Shell<'_, '_>,
    entry: &ItemConfiguration,
    attributes: Array,
) -> Result<Array, Error> {
    let label = if entry.label.is_empty() {
        String::new()
    } else {
        htmlspecialchars(&shell.sl(entry.label)?)
    };
    let icon = if entry.icon.is_empty() {
        String::new()
    } else {
        shell
            .scope
            .backend
            .icon_factory
            .get_icon(
                entry.icon,
                typo3_fluid_typo3::icon::IconSize::Small,
                None,
                None,
            )
            .and_then(|icon| icon.render(Some("inline")))
            .map_err(crate::view::fluid_error)?
    };
    Ok([
        ("type", Value::from(entry.kind)),
        ("label", Value::from(label)),
        ("icon", Value::from(icon)),
        ("additionalAttributes", Value::Array(attributes)),
        ("callbackAction", Value::from(entry.callback)),
    ]
    .into_iter()
    .collect())
}

/// `ContextMenu::cleanItems()`.
pub(crate) fn clean_items(items: Vec<(String, Array)>) -> Array {
    let mut cleaned: Vec<(String, Array)> = Vec::new();
    let mut can_render = false;
    let mut previous_was_divider = false;
    for (key, mut item) in items {
        item.insert("identifier", key.as_str());
        let kind = item
            .get(&Key::from("type"))
            .map(to_string)
            .unwrap_or_default();
        match kind.as_str() {
            "item" => {
                can_render = true;
                previous_was_divider = false;
                cleaned.push((key, item));
            }
            "divider" => {
                if !previous_was_divider {
                    previous_was_divider = true;
                    cleaned.push((key, item));
                }
            }
            "submenu" => {
                let children = match item.get(&Key::from("childItems")) {
                    Some(Value::Array(children)) => children
                        .iter()
                        .map(|(key, child)| {
                            let child = match child {
                                Value::Array(child) => child.clone(),
                                _ => Array::new(),
                            };
                            (crate::php::key_string(key), child)
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                // the children got their identifier in prepareItems() order already
                let children = clean_items(children);
                if !children.is_empty() {
                    item.insert("childItems", Value::Array(children));
                    can_render = true;
                    previous_was_divider = false;
                    cleaned.push((key, item));
                }
            }
            _ => cleaned.push((key, item)),
        }
    }
    if !can_render {
        return Array::new();
    }
    let kind = |item: &Array| {
        item.get(&Key::from("type"))
            .map(to_string)
            .unwrap_or_default()
    };
    if cleaned
        .first()
        .is_some_and(|(_, item)| kind(item) == "divider")
    {
        cleaned.remove(0);
    }
    if cleaned
        .last()
        .is_some_and(|(_, item)| kind(item) == "divider")
    {
        cleaned.pop();
    }
    cleaned
        .into_iter()
        .map(|(key, item)| (key, Value::Array(item)))
        .collect()
}

/// `PageProvider` for one page (`setContext()`, `initialize()`).
struct PageProvider<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    identifier: String,
    record: Array,
    disabled: Vec<String>,
    permissions: i64,
    language_access: bool,
    ts_config: Array,
    clipboard: crate::clipboard::Clipboard,
}

impl<'h, 's, 'a> PageProvider<'h, 's, 'a> {
    fn new(shell: &'h Shell<'s, 'a>, identifier: &str, context: &str) -> Result<Self, Error> {
        let scope = shell.scope;
        let ts_config = shell.ts_config()?;
        let clipboard = init_clipboard(shell)?;
        let disabled = if context.is_empty() {
            path(
                &ts_config,
                &[
                    "options.",
                    "contextMenu.",
                    "table.",
                    "pages.",
                    "disableItems",
                ],
            )
        } else {
            path(
                &ts_config,
                &[
                    "options.",
                    "contextMenu.",
                    "table.",
                    "pages.",
                    &format!("{context}."),
                    "disableItems",
                ],
            )
        }
        .map(to_string)
        .unwrap_or_default();
        let uid = to_int(&Value::from(identifier));
        let record = if crate::php::can_be_interpreted_as_integer(identifier) && uid >= 1 {
            page_record(scope, uid)?.unwrap_or_default()
        } else {
            Array::new()
        };
        let (permissions, language_access) = {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("logged-in user");
            let permissions = user.calc_perms(&scope.auth(), &record)?;
            let language_access = user.is_admin()
                || record
                    .get(&Key::from("sys_language_uid"))
                    .filter(|value| !value.is_null())
                    .is_none_or(|language| user.check_language_access(to_int(language)));
            (permissions, language_access)
        };
        Ok(Self {
            shell,
            identifier: identifier.to_string(),
            record,
            disabled: trim_explode(&disabled),
            permissions,
            language_access,
            ts_config,
            clipboard,
        })
    }

    fn user<R>(&self, f: impl FnOnce(&typo3_authentication::BackendUser) -> R) -> R {
        let user = self.shell.scope.user.borrow();
        f(user.as_ref().expect("logged-in user"))
    }

    fn is_admin(&self) -> bool {
        self.user(|user| user.is_admin())
    }

    fn check(&self, kind: &str, value: &str) -> bool {
        self.user(|user| user.check(kind, value))
    }

    fn has_permission(&self, permission: i64) -> bool {
        self.is_admin() || self.permissions & permission == permission
    }

    fn is_root(&self) -> bool {
        to_int(&Value::from(self.identifier.as_str())) == 0
    }

    fn field(&self, name: &str) -> Option<&Value> {
        self.record
            .get(&Key::from(name))
            .filter(|value| !value.is_null())
    }

    fn number(&self, name: &str) -> i64 {
        self.field(name).map(to_int).unwrap_or(0)
    }

    /// `in_array($this->record['sys_language_uid'] ?? false, [0, -1])` with loose comparison.
    fn is_default_or_all_languages(&self) -> bool {
        match self.field("sys_language_uid") {
            None => true,
            Some(language) => {
                matches!(to_int(language), 0 | -1)
                    && !matches!(language, Value::String(s) if s.is_empty())
            }
        }
    }

    fn is_delete_placeholder(&self) -> bool {
        self.number("t3ver_state") == 2
    }

    fn is_web_mount(&self) -> bool {
        let identifier = to_int(&Value::from(self.identifier.as_str()));
        self.user(|user| user.webmounts().contains(&identifier))
    }

    fn is_record_locked(&self) -> bool {
        self.field("editlock").is_some_and(Value::to_bool)
    }

    fn table_flag(&self, name: &str) -> bool {
        self.shell
            .scope
            .instance
            .tca
            .ctrl("pages")
            .and_then(|ctrl| ctrl.get(name))
            .is_some_and(typo3_core::tca::php_bool)
    }

    fn can_be_created(&self) -> bool {
        self.user(|user| user.check_language_access(0))
            && self.is_default_or_all_languages()
            && self.check("tables_modify", "pages")
            && self.has_permission(Permission::PAGE_NEW)
    }

    fn can_be_edited(&self) -> bool {
        if !self.language_access || self.is_root() || self.table_flag("readOnly") {
            return false;
        }
        if self.is_admin() {
            return true;
        }
        if self.table_flag("adminOnly") || !self.check("tables_modify", "pages") {
            return false;
        }
        !self.is_record_locked() && self.has_permission(Permission::PAGE_EDIT)
    }

    fn can_be_cut(&self) -> bool {
        self.language_access
            && self.is_default_or_all_languages()
            && self.check("tables_modify", "pages")
            && !self.is_web_mount()
            && self.can_be_edited()
            && !self.is_delete_placeholder()
    }

    fn can_be_copied(&self) -> bool {
        self.language_access
            && self.is_default_or_all_languages()
            && self.check("tables_select", "pages")
            && !self.is_root()
            && !self.is_web_mount()
            && !self.is_record_in_clipboard("copy")
            && self.has_permission(Permission::PAGE_SHOW)
            && !self.is_delete_placeholder()
    }

    /// `isRecordInClipboard()`.
    fn is_record_in_clipboard(&self, mode: &str) -> bool {
        record_in_clipboard(&self.clipboard, "pages", &self.record, mode)
    }

    /// `canBePastedInto()` and `canBePastedAfter()`.
    fn can_be_pasted(&self) -> bool {
        self.language_access
            && !self.clipboard.el_from_table("pages").is_empty()
            && self.can_be_created()
            && !self.is_delete_placeholder()
    }

    fn can_be_sorted(&self) -> bool {
        self.language_access
            && self.check("tables_modify", "pages")
            && self.has_permission(Permission::CONTENT_EDIT)
            && !self.is_delete_placeholder()
            && self.user(|user| user.workspace) == 0
    }

    fn deletion_disabled(&self) -> bool {
        let value = path(&self.ts_config, &["options.", "disableDelete.", "pages"])
            .or_else(|| path(&self.ts_config, &["options.", "disableDelete"]))
            .map(to_string)
            .unwrap_or_default();
        !value.trim().is_empty() && value.trim() != "0"
    }

    fn can_be_deleted(&self) -> bool {
        self.language_access
            && !self.is_root()
            && !self.is_delete_placeholder()
            && !self.is_record_locked()
            && !self.deletion_disabled()
            && self.has_permission(Permission::PAGE_DELETE)
    }

    fn can_be_viewed(&self) -> Result<bool, Error> {
        Ok(!self.is_root()
            && self.number("deleted") == 0
            && !self.is_delete_placeholder()
            && !self.view_link()?.is_empty())
    }

    fn can_show_history(&self) -> bool {
        let value = path(&self.ts_config, &["options.", "showHistory.", "pages"])
            .or_else(|| path(&self.ts_config, &["options.", "showHistory"]))
            .map(to_string)
            .unwrap_or_else(|| "1".into());
        let value = value.trim();
        !value.is_empty() && value != "0"
    }

    fn can_clear_cache(&self) -> bool {
        !self.is_root()
            && (self.is_admin()
                || path(&self.ts_config, &["options.", "clearCache.", "pages"])
                    .is_some_and(Value::to_bool))
    }

    /// `supportsAccessControl()` of a column: `exclude` in its TCA.
    fn excluded_column(&self, column: &str) -> bool {
        self.shell
            .scope
            .instance
            .tca
            .table("pages")
            .and_then(|table| table.get("columns"))
            .and_then(|columns| columns.get(column))
            .and_then(|column| column.get("exclude"))
            .is_some_and(typo3_core::tca::php_bool)
    }

    /// `canBeToggled()`.
    fn can_be_toggled(&self, field: &str, value: i64) -> bool {
        if !self.language_access || self.is_root() {
            return false;
        }
        if self.excluded_column(field)
            && self.is_viewable_doktype(self.number("doktype"))
            && self.check("non_exclude_fields", &format!("pages:{field}"))
            && self.check("tables_modify", "pages")
        {
            return self.number(field) == value;
        }
        false
    }

    /// `hasDisableColumnWithValue()`.
    fn has_disable_column_with_value(&self, value: i64) -> bool {
        if !self.excluded_column("hidden") || self.check("non_exclude_fields", "pages:hidden") {
            return self.number("hidden") == value;
        }
        false
    }

    /// `PageDoktypeRegistry::isPageTypeViewable()`.
    fn is_viewable_doktype(&self, doktype: i64) -> bool {
        let viewable = self
            .shell
            .scope
            .instance
            .tca
            .table("pages")
            .and_then(|table| table.get("types"))
            .and_then(|types| types.get(doktype.to_string()))
            .and_then(|configuration| configuration.get("isViewable"))
            .filter(|value| !value.is_null());
        viewable.is_none_or(typo3_core::tca::php_bool)
    }

    /// `canRender()`.
    fn can_render(&self, name: &str, kind: &str) -> Result<bool, Error> {
        if kind == "divider" || kind == "submenu" {
            return Ok(true);
        }
        if self.disabled.iter().any(|item| item == name) {
            return Ok(false);
        }
        Ok(match name {
            "view" | "qrcode" => self.can_be_viewed()?,
            "edit" => self.can_be_edited(),
            "new" | "pagesNewMultiple" => self.can_be_created(),
            "info" => !self.is_root(),
            "enable" => self.has_disable_column_with_value(1) && self.can_be_edited(),
            "disable" => self.has_disable_column_with_value(0) && self.can_be_edited(),
            "showInMenus" => self.can_be_toggled("nav_hide", 1),
            "hideInMenus" => self.can_be_toggled("nav_hide", 0),
            "delete" => self.can_be_deleted(),
            "history" => self.can_show_history(),
            "pagesSort" => self.can_be_sorted(),
            "mountAsTreeRoot" => !self.is_root(),
            "copy" => self.can_be_copied(),
            "copyRelease" => self.is_record_in_clipboard("copy"),
            "cut" => self.can_be_cut() && !self.is_record_in_clipboard("cut"),
            "cutRelease" => self.is_record_in_clipboard("cut"),
            "pasteAfter" | "pasteInto" => self.can_be_pasted(),
            "clearCache" => self.can_clear_cache(),
            "editSiteConfiguration" | "editSiteSettings" => self.site().is_some(),
            _ => false,
        })
    }

    /// The site with this page as root, for administrators.
    fn site(&self) -> Option<&typo3_site::Site> {
        let page = to_int(&Value::from(self.identifier.as_str()));
        let sites = self.shell.scope.instance.sites();
        let is_admin = self.user(|user| user.is_admin());
        sites.by_root_page_id(page).ok().filter(|_| is_admin)
    }

    /// `getAdditionalAttributes()`.
    fn additional_attributes(&self, name: &str) -> Result<Array, Error> {
        let mut attributes = Array::new();
        match name {
            "editSiteConfiguration" | "editSiteSettings" => {
                let (attribute, route) = match name {
                    "editSiteSettings" => {
                        ("data-site-settings-url", "site_configuration.editSettings")
                    }
                    _ => ("data-site-configuration-url", "site_configuration.edit"),
                };
                let site = self.site().map_or("", |site| site.identifier.as_str());
                let parameters: Array = [("site", site)].into_iter().collect();
                attributes.insert(attribute, self.shell.uri(route, &parameters)?);
            }
            "view" | "qrcode" => {
                let link = self.view_link()?;
                if !link.is_empty() {
                    attributes.insert("data-preview-url", link);
                }
            }
            "enable" | "disable" => {
                attributes.insert("data-disable-field", "hidden");
            }
            "delete" => {
                for (key, value) in self.delete_attributes()? {
                    attributes.insert(key, value);
                }
            }
            "pasteInto" | "pasteAfter" => {
                let kind = if name == "pasteInto" { "into" } else { "after" };
                for (key, value) in
                    paste_attributes(self.shell, &self.clipboard, "pages", &self.record, kind)?
                {
                    attributes.insert(key, value);
                }
            }
            "pagesSort" => {
                let id = self.field("uid").cloned().unwrap_or(Value::Null);
                let parameters: Array = [("id", id)].into_iter().collect();
                attributes.insert(
                    "data-pages-sort-url",
                    self.shell.uri("pages_sort", &parameters)?,
                );
            }
            "pagesNewMultiple" => {
                let id = self.field("uid").cloned().unwrap_or(Value::Int(0));
                let parameters: Array = [("id", id)].into_iter().collect();
                attributes.insert(
                    "data-pages-new-multiple-url",
                    self.shell.uri("pages_new", &parameters)?,
                );
            }
            "edit" => {
                attributes = [(
                    "data-pages-language-uid",
                    self.field("sys_language_uid")
                        .cloned()
                        .unwrap_or(Value::Null),
                )]
                .into_iter()
                .collect();
            }
            _ => {}
        }
        Ok(attributes)
    }

    /// `getDeleteAdditionalAttributes()`.
    fn delete_attributes(&self) -> Result<Vec<(&'static str, String)>, Error> {
        let shell = self.shell;
        let confirm = {
            let mut user = shell.scope.user.borrow_mut();
            let user = user.as_mut().expect("logged-in user");
            user.js_confirmation(&shell.scope.auth(), 4)?
        };
        if !confirm {
            return Ok(Vec::new());
        }
        let title = self.field("title").map(to_string).unwrap_or_default();
        let length = shell
            .uc()
            .get(&Key::from("titleLen"))
            .map(to_int)
            .unwrap_or(50);
        if typo3_php::string::mb_strlen(title.as_bytes()) as i64 > length || title.trim().is_empty()
        {
            return Err(Error::unsupported(
                "cropped or empty record titles in the delete confirmation",
            ));
        }
        let mut info = title;
        if shell
            .scope
            .backend
            .be(&["debug"])
            .is_some_and(Value::to_bool)
            && self.is_admin()
        {
            info.push_str(&format!(" [pages:{}]", self.number("uid")));
        }
        let mut message = sprintf(&shell.sl(&format!("{CORE}mess.delete"))?, &[info.trim()]);
        let references = shell
            .scope
            .instance
            .connection
            .fetch_all(
                "SELECT COUNT(*) AS count FROM sys_refindex WHERE ref_table = 'pages' AND ref_uid = :uid",
                &[(":uid".into(), typo3_database::Value::Int(self.number("uid")))],
            )
            .map_err(typo3_authentication::database::database_error)?
            .first()
            .and_then(|row| row.get("count"))
            .map(typo3_database::Value::as_int)
            .unwrap_or(0);
        if references > 0 {
            message.push_str(&sprintf(
                &format!(
                    "\n{}",
                    shell.sl(&format!("{CORE}labels.referencesToRecord"))?
                ),
                &[&references.to_string()],
            ));
        }
        let translations = shell
            .scope
            .instance
            .connection
            .fetch_all(
                "SELECT COUNT(*) AS count FROM pages WHERE l10n_parent = :uid AND sys_language_uid > 0 AND deleted = 0 AND t3ver_wsid = 0",
                &[(":uid".into(), typo3_database::Value::Int(self.number("uid")))],
            )
            .map_err(typo3_authentication::database::database_error)?
            .first()
            .and_then(|row| row.get("count"))
            .map(typo3_database::Value::as_int)
            .unwrap_or(0);
        if translations > 0 {
            message.push_str(&format!(
                "\n{}",
                sprintf(
                    &shell.sl(&format!("{CORE}labels.translationsOfRecord"))?,
                    &[&translations.to_string()]
                )
            ));
        }
        Ok(vec![
            ("data-title", shell.sl(&format!("{CORE}mess.delete.title"))?),
            ("data-message", message),
            (
                "data-button-close-text",
                shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:cancel")?,
            ),
            (
                "data-button-ok-text",
                shell.sl(
                    "LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:delete",
                )?,
            ),
        ])
    }

    /// `PreviewUriBuilder::create($this->record)->buildUri()`.
    fn view_link(&self) -> Result<String, Error> {
        if self.record.is_empty() {
            return Ok(String::new());
        }
        let page_id = if self.number("l10n_parent") > 0 {
            self.number("l10n_parent")
        } else {
            self.number("uid")
        };
        let doktype = self.number("doktype");
        if page_id <= 0
            || self.field("doktype").is_none()
            || self.is_delete_placeholder()
            || doktype <= 0
        {
            return Ok(String::new());
        }
        if !self.is_viewable_doktype(doktype) {
            return Ok(String::new());
        }
        crate::preview::page_uri(self.shell.scope, page_id, self.number("sys_language_uid"))
    }

    /// `prepareItems()`.
    fn prepare_items(
        &self,
        configuration: &[ItemConfiguration],
    ) -> Result<Vec<(String, Array)>, Error> {
        let mut items = Vec::new();
        for entry in configuration {
            if !self.can_render(entry.name, entry.kind)? {
                continue;
            }
            let label = if entry.label.is_empty() {
                String::new()
            } else {
                htmlspecialchars(&self.shell.sl(entry.label)?)
            };
            let icon = if entry.icon.is_empty() {
                String::new()
            } else {
                self.shell
                    .scope
                    .backend
                    .icon_factory
                    .get_icon(
                        entry.icon,
                        typo3_fluid_typo3::icon::IconSize::Small,
                        None,
                        None,
                    )
                    .and_then(|icon| icon.render(Some("inline")))
                    .map_err(crate::view::fluid_error)?
            };
            let mut item: Array = [
                ("type", Value::from(entry.kind)),
                ("label", Value::from(label)),
                ("icon", Value::from(icon)),
                (
                    "additionalAttributes",
                    Value::Array(self.additional_attributes(entry.name)?),
                ),
                ("callbackAction", Value::from(entry.callback)),
            ]
            .into_iter()
            .collect();
            if entry.kind == "submenu" {
                let children: Array = self
                    .prepare_items(entry.children)?
                    .into_iter()
                    .map(|(key, child)| (key, Value::Array(child)))
                    .collect();
                item.insert("childItems", Value::Array(children));
            }
            items.push((entry.name.to_string(), item));
        }
        Ok(items)
    }
}

fn sprintf(format: &str, arguments: &[&str]) -> String {
    let values: Vec<Value> = arguments
        .iter()
        .map(|argument| Value::from(*argument))
        .collect();
    typo3_php::format::sprintf(
        format.as_bytes(),
        &values,
        typo3_php::format::FormatArguments::Variadic,
        &mut typo3_php::Warnings(&mut Vec::new()),
    )
    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    .unwrap_or_default()
}

/// `AbstractProvider::initClipboard()`: the normal pad without inaccessible elements.
pub(crate) fn init_clipboard(shell: &Shell<'_, '_>) -> Result<crate::clipboard::Clipboard, Error> {
    let mut clipboard = crate::clipboard::Clipboard::initialize(shell)?;
    clipboard.lock_to_normal();
    clipboard.clean_current(shell)?;
    clipboard.end_clipboard(shell)?;
    Ok(clipboard)
}

/// `RecordProvider::isRecordInClipboard()`: whether the record is on the normal pad in the
/// mode ("copy", "cut", "" for any).
fn record_in_clipboard(
    clipboard: &crate::clipboard::Clipboard,
    table: &str,
    record: &Array,
    mode: &str,
) -> bool {
    let mut selected = String::new();
    if clipboard.current == "normal"
        && let Some(uid) = record.get(&Key::from("uid")).filter(|uid| !uid.is_null())
    {
        selected = clipboard.is_selected(table, &to_string(uid));
    }
    if mode.is_empty() {
        !selected.is_empty() && selected != "0"
    } else {
        selected == mode
    }
}

/// `RecordProvider::getPasteAdditionalAttributes()`: the confirmation of pasting.
fn paste_attributes(
    shell: &Shell<'_, '_>,
    clipboard: &crate::clipboard::Clipboard,
    table: &str,
    record: &Array,
    kind: &str,
) -> Result<Vec<(&'static str, String)>, Error> {
    let close = shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:cancel")?;
    let ok = shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:ok")?;
    let confirm = {
        let mut user = shell.scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        user.js_confirmation(&shell.scope.auth(), 2)?
    };
    if !confirm {
        return Ok(Vec::new());
    }
    let selected = clipboard.selected_record(shell)?;
    let title = shell
        .sl("LLL:EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf:clip_paste")?;
    let utility = shell.utility();
    let selected_title = selected
        .get(&Key::from("_RECORD_TITLE"))
        .map(to_string)
        .unwrap_or_default();
    let record_title =
        typo3_backend_utility::record::get_record_title(&utility, table, record, false, true)?;
    let message = sprintf(
        &shell.sl(&format!(
            "{CORE}mess.{}_{kind}",
            if clipboard.current_mode() == "copy" {
                "copy"
            } else {
                "move"
            }
        ))?,
        &[
            &typo3_backend_utility::record::crop_to_title_length(&utility, &selected_title, 0),
            &typo3_backend_utility::record::crop_to_title_length(&utility, &record_title, 0),
        ],
    );
    Ok(vec![
        ("data-title", title),
        ("data-message", message),
        ("data-button-close-text", close),
        ("data-button-ok-text", ok),
    ])
}

/// `PageDoktypeRegistry::isPageTypeViewable()`.
pub(crate) fn is_page_type_viewable(scope: &Scope<'_>, doktype: i64) -> bool {
    scope
        .instance
        .tca
        .table("pages")
        .and_then(|table| table.get("types"))
        .and_then(|types| types.get(doktype.to_string()))
        .and_then(|configuration| configuration.get("isViewable"))
        .filter(|value| !value.is_null())
        .is_none_or(typo3_core::tca::php_bool)
}

/// `BackendUtility::getRecordWSOL('pages', $uid)` in the live workspace.
fn page_record(scope: &Scope<'_>, uid: i64) -> Result<Option<Array>, Error> {
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query
        .select(&["*"])
        .from("pages", None)
        .and_where(condition);
    Ok(query
        .fetch_one()
        .map_err(typo3_authentication::database::database_error)?
        .map(|row| row_to_array(&row)))
}
