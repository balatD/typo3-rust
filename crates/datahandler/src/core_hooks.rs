//! The DataHandler hooks the core and backend register in every installation
//! (`ext_localconf.php`), in their registration order: `FileMetadataPermissionsAspect`,
//! `BackendUserPasswordCheck`, `SystemMaintainerAllowanceCheck`, `FilePermissionAspect`,
//! `DestroySessionHook`, `PagesTsConfigGuard`, `CreateSiteConfiguration`, `UpdateFileIndexEntry`,
//! `DataHandlerAuthenticationContext` and `DataHandlerContentElementRestrictionHook`.
//!
//! Sessions (`DestroySessionHook`) and step-up authentication (`DataHandlerAuthenticationContext`)
//! belong to the request, so the host handles them ([`crate::context::SecurityHooks`]). It also writes the site
//! configuration files (`CreateSiteConfiguration`, [`crate::SiteConfigurations`]).

use typo3_php::{Array, Value};

use crate::Error;
use crate::handler::{Instance, State, log_data};
use crate::log::{action, error as log_error};
use crate::php::{self, get, int_at, string_at};

const FILE_DOES_NOT_EXIST: &str =
    "TYPO3\\CMS\\Core\\Resource\\Exception\\FileDoesNotExistException";
const SECURITY_NOTICE: i64 = 3;
const FILE_EDIT: i64 = 9;
/// `SysLog\Type::SITE`.
const SITE: i64 = 6;

/// A file as FAL resolves it: the `sys_file` row and its storage.
struct FileInfo {
    uid: i64,
    storage: i64,
}

impl<'c, 'a> Instance<'c, 'a> {
    /// `ResourceFactory::getFileObject()`: the file, `Err` like the exceptions upstream throws for
    /// missing files or storages.
    fn file_object(&self, uid: i64) -> Result<FileInfo, Error> {
        let mut query = self.ctx.db.query_unrestricted();
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", &parameter);
        query
            .select(&["uid", "storage"])
            .from("sys_file", None)
            .and_where(condition);
        let Some(row) = self.ctx.db.fetch_one(&query)? else {
            return Err(Error::exception(
                FILE_DOES_NOT_EXIST,
                1317178604,
                format!("No file found for given UID: {uid}"),
            ));
        };
        let storage = int_at(&row, "storage");
        if storage > 0 {
            self.ensure_default_storage()?;
            let mut query = self.ctx.db.query_deleted();
            let parameter = query.create_named_parameter(storage);
            let condition = query.expr().eq("uid", &parameter);
            query
                .select(&["uid"])
                .from("sys_file_storage", None)
                .and_where(condition);
            if self.ctx.db.fetch_one(&query)?.is_none() {
                return Err(Error::exception(
                    "InvalidArgumentException",
                    1599235454,
                    format!("No storage found with uid \"{storage}\"."),
                ));
            }
        }
        Ok(FileInfo { uid, storage })
    }

    /// `StorageRepository::initializeLocalCache()`: without any storage the `fileadmin/` storage
    /// is created (the local file system is assumed to be case sensitive).
    fn ensure_default_storage(&self) -> Result<(), Error> {
        let mut query = self.ctx.db.query_unrestricted();
        query.count("uid").from("sys_file_storage", None);
        if self
            .ctx
            .db
            .fetch_value(&query)?
            .is_some_and(|count| php::int(&count) > 0)
        {
            return Ok(());
        }
        let mut fields = Array::new();
        fields.insert("basePath", vdef(Value::from("fileadmin/")));
        fields.insert("pathType", vdef(Value::from("relative")));
        fields.insert("caseSensitive", vdef(Value::Bool(true)));
        let mut language = Array::new();
        language.insert("lDEF", Value::Array(fields));
        let mut sheets = Array::new();
        sheets.insert("sDEF", Value::Array(language));
        let mut flex = Array::new();
        flex.insert("data", Value::Array(sheets));
        let mut row = typo3_database::Row::new();
        let mut set = |column: &str, value: typo3_database::Value| {
            row.insert(column.to_string(), value);
        };
        set("pid", 0.into());
        set("tstamp", self.ctx.exec_time.into());
        set("crdate", self.ctx.exec_time.into());
        set("name", "fileadmin".into());
        set(
            "description",
            "This is the local fileadmin/ directory. This storage mount has been created automatically by TYPO3.".into(),
        );
        set("driver", "Local".into());
        set(
            "configuration",
            crate::flexform::flex_array_to_xml(&flex).as_str().into(),
        );
        for flag in [
            "is_online",
            "auto_extract_metadata",
            "is_browsable",
            "is_public",
            "is_writable",
            "is_default",
        ] {
            set(flag, 1.into());
        }
        self.ctx
            .db
            .connection
            .insert_typed("sys_file_storage", &row)?;
        Ok(())
    }

    /// Whether the user's file mounts have to be evaluated for a file: non-admins with file
    /// mounts on its storage (`StoragePermissionsAspect`), which this port does not evaluate.
    fn evaluates_file_permissions(&self, file: &FileInfo) -> Result<bool, Error> {
        if self.is_admin() {
            return Ok(false);
        }
        let mounts = php::int_explode(
            ",",
            self.ctx
                .user
                .group_data
                .get("filemounts")
                .unwrap_or_default(),
            true,
        );
        if mounts.is_empty() {
            return Ok(false);
        }
        let mut query = self.ctx.db.query_deleted();
        let parameters = query.create_named_parameter_array(mounts.iter().copied());
        let condition = query.expr().in_list("uid", &parameters);
        query
            .select(&["identifier"])
            .from("sys_filemounts", None)
            .and_where(condition);
        for row in self.ctx.db.fetch_all(&query)? {
            let identifier = string_at(&row, "identifier");
            if let Some((base, _)) = identifier.split_once(':')
                && php::int(&Value::from(base.trim())) == file.storage
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `File::checkActionPermission('editMeta')`.
    fn may_edit_file_metadata(&self, file: &FileInfo) -> Result<bool, Error> {
        if !self.is_admin() && file.storage != 0 {
            return Err(Error::unsupported(
                "file mount permissions of non-admin users",
            ));
        }
        Ok(true)
    }

    /// `FileMetadataPermissionsAspect::checkFileWriteAccessForFileMetaData()`.
    fn check_file_write_access_for_file_metadata(&self, record: &Array) -> Result<bool, Error> {
        if php::empty(get(record, "file")) {
            return Ok(false);
        }
        let mut file = string_at(record, "file");
        if file.contains("sys_file_") {
            file = file
                .get("sys_file_".len()..)
                .unwrap_or_default()
                .to_string();
        }
        let file = self.file_object(php::int(&Value::from(file)))?;
        if let Some(storages) = self.ctx.env.files.storages() {
            return storages.check_file_action_permission(file.uid, "editMeta");
        }
        self.may_edit_file_metadata(&file)
    }

    /// The `checkModifyAccessList` hooks.
    pub(crate) fn check_modify_access_list_hooks(
        &self,
        table: &str,
        allowed: bool,
    ) -> Result<bool, Error> {
        let mut allowed = allowed;
        if table == "sys_file_metadata" {
            if let Some(Value::Array(commands)) = get(&self.s.cmdmap, "sys_file_metadata") {
                for (id, _) in commands.iter() {
                    let record = self
                        .ctx
                        .db
                        .record("sys_file_metadata", php::int(&id.to_value()))?
                        .unwrap_or_default();
                    allowed = self.check_file_write_access_for_file_metadata(&record)?;
                    if !allowed {
                        break;
                    }
                }
            }
            if let Some(Value::Array(records)) = get(&self.s.datamap, table) {
                for (id, data) in records.iter() {
                    let id = php::key_string(id);
                    let data = match data {
                        Value::Array(data) => data.clone(),
                        _ => Array::new(),
                    };
                    let record_allowed = if !id.contains("NEW") {
                        match self
                            .ctx
                            .db
                            .record("sys_file_metadata", php::int(&Value::from(id.as_str())))?
                        {
                            Some(record)
                                if self.s.is_importing && php::empty(get(&record, "file")) =>
                            {
                                true
                            }
                            Some(record) => {
                                self.check_file_write_access_for_file_metadata(&record)?
                            }
                            None => false,
                        }
                    } else {
                        true
                    };
                    let data_allowed = match get(&data, "file") {
                        Some(file) if !file.is_null() => {
                            if self.s.is_importing && php::empty(Some(file)) {
                                true
                            } else if php::empty(Some(file)) {
                                false
                            } else {
                                self.check_file_write_access_for_file_metadata(&data)?
                            }
                        }
                        _ => true,
                    };
                    if !record_allowed || !data_allowed {
                        allowed = false;
                        break;
                    }
                }
            }
        }
        if table == "sys_file" && !(self.s.is_importing || self.s.bypass_access_check_for_records) {
            allowed = false;
        }
        Ok(allowed)
    }

    /// The `processDatamap_preProcessFieldArray` hooks: the field array, `None` if a hook skips
    /// the record.
    pub(crate) fn pre_process_field_array_hooks(
        &mut self,
        incoming: Array,
        table: &str,
        id: &Value,
    ) -> Result<Option<Array>, Error> {
        let mut incoming = incoming;
        let is_new = !php::can_be_interpreted_as_integer(id);
        if table == "be_users" && is_new && !self.s.is_importing {
            if php::string(get(&incoming, "password").unwrap_or(&Value::Null)).is_empty() {
                incoming.insert("password", Value::from(random_password()));
            }
            if php::string(get(&incoming, "username").unwrap_or(&Value::Null)).is_empty() {
                incoming.insert(
                    "username",
                    Value::from(format!(
                        "autogenerated-{}",
                        php::md5(php::string(id).as_bytes())
                    )),
                );
            }
        }
        if !self.file_permission_pre_process(&incoming, table, id)? {
            return Ok(None);
        }
        if table == "pages" && !self.is_admin() {
            incoming.remove(&"TSconfig".into());
            incoming.remove(&"tsconfig_includes".into());
        }
        if !self.content_element_restriction_pre_process(&incoming, table, id)? {
            return Ok(None);
        }
        Ok(Some(incoming))
    }

    /// `FilePermissionAspect::processDatamap_preProcessFieldArray()`: whether the record stays.
    fn file_permission_pre_process(
        &mut self,
        incoming: &Array,
        table: &str,
        id: &Value,
    ) -> Result<bool, Error> {
        let is_internal = self.s.is_importing || self.s.bypass_access_check_for_records;
        let is_new = !php::can_be_interpreted_as_integer(id);
        let log_id = if is_new { 0 } else { php::int(id) };
        let resolve = |instance: &Self, uid: i64| instance.file_object(uid).ok();
        match table {
            "sys_file" => {
                let file = resolve(self, php::int(id));
                let storage = get(incoming, "storage").cloned().unwrap_or(Value::from(""));
                let valid_storage =
                    php::can_be_interpreted_as_integer(&storage) && php::int(&storage) > 0;
                if !valid_storage
                    || (!is_new && file.as_ref().is_some_and(|file| file.storage == 0))
                {
                    self.log_file_error(
                        table,
                        log_id,
                        "Attempt to set legacy storage directly is disallowed",
                    )?;
                    return Ok(false);
                }
            }
            "sys_file_reference" => {
                let mut keep = true;
                for item in php::trim_explode(
                    ",",
                    &php::string(get(incoming, "uid_local").unwrap_or(&Value::Null)),
                    true,
                ) {
                    let uid = if php::can_be_interpreted_as_integer(&Value::from(item.as_str())) {
                        Some(php::int(&Value::from(item.as_str())))
                    } else {
                        item.strip_prefix("sys_file_")
                            .filter(|rest| {
                                !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
                            })
                            .map(|rest| php::int(&Value::from(rest)))
                            .filter(|uid| *uid > 0)
                    };
                    match uid.and_then(|uid| resolve(self, uid)) {
                        None => {
                            keep = false;
                            self.log_file_error(
                                table,
                                log_id,
                                "Attempt to reference invalid file is disallowed",
                            )?;
                        }
                        Some(file) if file.storage == 0 => {
                            keep = false;
                            let message = format!(
                                "Attempt to reference file \"{}\" in legacy storage is disallowed",
                                file.uid
                            );
                            self.log_file_error(table, log_id, &message)?;
                        }
                        Some(file) if !is_internal && self.ctx.env.files.storages().is_some() => {
                            let storages = self.ctx.env.files.storages().expect("checked");
                            if storages.uses_disallowed_file_mount(file.uid, "read")? {
                                keep = false;
                                let message = format!(
                                    "Attempt to reference file \"{}\" without permission is disallowed",
                                    file.uid
                                );
                                self.log_file_error(table, log_id, &message)?;
                            }
                        }
                        Some(file) if !is_internal && self.evaluates_file_permissions(&file)? => {
                            return Err(Error::unsupported(
                                "file mount permissions of non-admin users",
                            ));
                        }
                        Some(_) => {}
                    }
                }
                return Ok(keep);
            }
            "sys_file_metadata" => {
                let file = get(incoming, "file")
                    .filter(|value| php::can_be_interpreted_as_integer(value))
                    .and_then(|value| resolve(self, php::int(value)));
                if let Some(file) = file {
                    if file.storage == 0 {
                        let message = format!(
                            "Attempt to alter metadata of file \"{}\" in legacy storage is disallowed",
                            file.uid
                        );
                        self.log_file_error(table, log_id, &message)?;
                        return Ok(false);
                    }
                    let disallowed = match self.ctx.env.files.storages() {
                        Some(storages) if !is_internal => {
                            storages.uses_disallowed_file_mount(file.uid, "editMeta")?
                        }
                        _ => !is_internal && !self.may_edit_file_metadata(&file)?,
                    };
                    if disallowed {
                        let message = format!(
                            "Attempt to alter metadata of file \"{}\" without permission is disallowed",
                            file.uid
                        );
                        self.log_file_error(table, log_id, &message)?;
                        return Ok(false);
                    }
                }
            }
            _ => {}
        }
        Ok(true)
    }

    fn log_file_error(&mut self, table: &str, id: i64, message: &str) -> Result<(), Error> {
        let mut data = Array::new();
        data.push(Value::from(table));
        self.log(
            table,
            id,
            action::UPDATE,
            log_error::USER_ERROR,
            message,
            data,
            -1,
        )?;
        Ok(())
    }

    /// `DataHandlerContentElementRestrictionHook::processDatamap_preProcessFieldArray()`.
    fn content_element_restriction_pre_process(
        &mut self,
        incoming: &Array,
        table: &str,
        id: &Value,
    ) -> Result<bool, Error> {
        if table != "tt_content" || self.s.bypass_access_check_for_records {
            return Ok(true);
        }
        let (record, page_id) = if php::can_be_interpreted_as_integer(id) {
            let Some(record) = self.ctx.db.record("tt_content", php::int(id))? else {
                return Ok(true);
            };
            let record = php::array_merge(&record, incoming);
            let page_id =
                self.restriction_page_id(get(&record, "pid").cloned().unwrap_or(Value::Int(0)))?;
            (record, page_id)
        } else {
            let page_id =
                self.restriction_page_id(get(incoming, "pid").cloned().unwrap_or(Value::Int(0)))?;
            let defaults = php::array_at(&self.s.default_values, "tt_content")
                .cloned()
                .unwrap_or_default();
            (php::array_merge(&defaults, incoming), page_id)
        };
        let Some(page_id) = page_id else {
            return Ok(true);
        };
        if php::empty(get(&record, "CType")) || get(&record, "colPos").is_none() {
            return Ok(true);
        }
        let col_pos = int_at(&record, "colPos");
        let ctype = string_at(&record, "CType");
        if self.is_content_type_disallowed(page_id, col_pos, &ctype)? {
            let data: Array = [
                match php::can_be_interpreted_as_integer(id) {
                    true => Value::Int(php::int(id)),
                    false => id.clone(),
                },
                Value::from(ctype.as_str()),
                Value::Int(col_pos),
            ]
            .into_iter()
            .collect();
            self.log(
                "tt_content",
                php::int(id),
                action::INSERT,
                log_error::USER_ERROR,
                "The record \"tt_content:%s\" with CType \"%s\" in colPos \"%s\" couldn't be saved due to disallowed value(s).",
                data,
                -1,
            )?;
            return Ok(false);
        }
        Ok(true)
    }

    fn is_content_type_disallowed(
        &self,
        page_id: i64,
        col_pos: i64,
        ctype: &str,
    ) -> Result<bool, Error> {
        let Some(column) = self.ctx.env.content_restrictions.column_configuration(
            page_id,
            col_pos,
            &self.ctx.db,
        )?
        else {
            return Ok(false);
        };
        let allowed = php::trim_explode(",", &string_at(&column, "allowedContentTypes"), true);
        let disallowed =
            php::trim_explode(",", &string_at(&column, "disallowedContentTypes"), true);
        Ok((!allowed.is_empty() && !allowed.iter().any(|t| t == ctype))
            || disallowed.iter().any(|t| t == ctype))
    }

    /// `DataHandlerContentElementRestrictionHook::resolvePageId()`.
    fn restriction_page_id(&self, pid: Value) -> Result<Option<i64>, Error> {
        let mut pid = php::string(&pid);
        if pid.contains("NEW") {
            let placeholder = pid.trim_start_matches('-');
            let Some(uid) = self.subst_new(placeholder) else {
                return Ok(None);
            };
            pid = format!(
                "{}{}",
                if pid.starts_with('-') { "-" } else { "" },
                php::string(&uid)
            );
        }
        let page_id = php::int(&Value::from(pid));
        if page_id < 0 {
            return Ok(self
                .ctx
                .db
                .record_fields("tt_content", page_id.abs(), &["pid"])?
                .map(|record| int_at(&record, "pid")));
        }
        Ok(Some(page_id))
    }

    /// `DataHandlerContentElementRestrictionHook::processCmdmap_beforeStart()`.
    pub(crate) fn cmdmap_before_start_hooks(&mut self) -> Result<(), Error> {
        let Some(Value::Array(commands)) = get(&self.s.cmdmap, "tt_content").cloned() else {
            return Ok(());
        };
        if commands.is_empty() || self.s.bypass_access_check_for_records {
            return Ok(());
        }
        for (id, record_commands) in commands.iter() {
            let id = php::int(&id.to_value());
            let Value::Array(record_commands) = record_commands else {
                continue;
            };
            for (command, value) in record_commands.iter() {
                let command = php::key_string(command);
                if command != "copy" && command != "move" {
                    continue;
                }
                let current = self.ctx.db.record("tt_content", id)?.unwrap_or_default();
                if php::empty(get(&current, "CType")) {
                    continue;
                }
                let (mut page_id, mut col_pos) = match value {
                    Value::Array(paste)
                        if string_at(paste, "action") == "paste"
                            && php::path(paste, &["update", "colPos"]).is_some() =>
                    {
                        (
                            get(paste, "target").map_or(0, php::int),
                            php::path(paste, &["update", "colPos"]).map_or(0, php::int),
                        )
                    }
                    other => (php::int(other), int_at(&current, "colPos")),
                };
                if page_id < 0 {
                    let target = self
                        .ctx
                        .db
                        .record("tt_content", page_id.abs())?
                        .unwrap_or_default();
                    page_id = int_at(&target, "pid");
                    col_pos = int_at(&target, "colPos");
                }
                let ctype = string_at(&current, "CType");
                if self.is_content_type_disallowed(page_id, col_pos, &ctype)? {
                    if let Some(Value::Array(content)) = get(&self.s.cmdmap, "tt_content").cloned()
                    {
                        let mut content = content;
                        content.remove(&typo3_php::Key::Int(id));
                        self.s.cmdmap.insert("tt_content", Value::Array(content));
                    }
                    let data: Array = [
                        Value::from(command.as_str()),
                        Value::Int(id),
                        Value::from(ctype.as_str()),
                        Value::Int(col_pos),
                    ]
                    .into_iter()
                    .collect();
                    self.log(
                        "tt_content",
                        id,
                        action::INSERT,
                        log_error::USER_ERROR,
                        "The command \"%s\" for record \"tt_content:%s\" with CType \"%s\" to colPos \"%s\" couldn't be executed due to disallowed value(s).",
                        data,
                        -1,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// `FileMetadataPermissionsAspect::checkRecordUpdateAccess()`: `None` leaves the decision to
    /// the page permissions.
    pub(crate) fn check_record_update_access_hooks(
        &self,
        table: &str,
        id: i64,
        incoming: &Array,
    ) -> Result<Option<bool>, Error> {
        if table != "sys_file_metadata" {
            return Ok(None);
        }
        let mut record = self.ctx.db.record("sys_file_metadata", id)?;
        if record.as_ref().is_none_or(|existing| {
            php::empty(get(existing, "file")) && !php::empty(get(incoming, "file"))
        }) {
            record = Some(incoming.clone());
        }
        Ok(Some(self.check_file_write_access_for_file_metadata(
            &record.unwrap_or_default(),
        )?))
    }

    /// The `processDatamap_postProcessFieldArray` hooks: `SystemMaintainerAllowanceCheck`,
    /// `DestroySessionHook` and `DataHandlerAuthenticationContext`.
    pub(crate) fn post_process_field_array_hooks(
        &mut self,
        status: &str,
        table: &str,
        id: &Value,
        field_array: &mut Array,
    ) -> Result<(), Error> {
        self.check_system_maintainer_allowance(status, table, id, field_array)?;
        let Some(security) = self.ctx.env.security else {
            return Ok(());
        };
        if status == "update"
            && matches!(table, "be_users" | "fe_users")
            && !string_at(field_array, "password").is_empty()
        {
            security.password_changed(table, php::int(id))?;
        }
        if self.s.is_importing || self.s.bypass_access_check_for_records {
            return Ok(());
        }
        security.before_write(table, &php::string(id), field_array)
    }

    /// `SystemMaintainerAllowanceCheck`.
    fn check_system_maintainer_allowance(
        &mut self,
        status: &str,
        table: &str,
        id: &Value,
        field_array: &mut Array,
    ) -> Result<(), Error> {
        if table != "be_users" || status != "update" || field_array.is_empty() {
            return Ok(());
        }
        let is_current_user_maintainer = self.is_admin()
            && self
                .ctx
                .user
                .original_user_id_when_in_switch_user_mode()
                .is_none()
            && (self.ctx.env.system_maintainers.is_empty()
                || self
                    .ctx
                    .user
                    .user_id()
                    .is_some_and(|uid| self.ctx.env.system_maintainers.contains(&uid)));
        if !is_current_user_maintainer && self.ctx.env.system_maintainers.contains(&php::int(id)) {
            *field_array = Array::new();
            self.log(
                table,
                php::int(id),
                action::UPDATE,
                SECURITY_NOTICE,
                "Only system maintainers can change details of other system maintainers. The values have not been updated.",
                Array::new(),
                -1,
            )?;
        }
        Ok(())
    }

    /// `CreateSiteConfiguration`: a site for new pages on the root level or with `is_siteroot`.
    fn create_site_configuration(&mut self, id: &str, field_array: &Array) -> Result<(), Error> {
        if self.workspace() > 0
            || int_at(field_array, "l10n_parent") != 0
            || (int_at(field_array, "pid") != 0 && !php::bool_at(field_array, "is_siteroot"))
            || int_at(field_array, "t3ver_oid") > 0
            || !matches!(int_at(field_array, "doktype"), 1 | 3 | 4)
            || self.s.is_importing
        {
            return Ok(());
        }
        let (Some(uid), Some(configurations)) =
            (self.subst_new(id), self.ctx.env.files.site_configurations())
        else {
            return Ok(());
        };
        let uid = php::int(&uid);
        let exists = self
            .ctx
            .env
            .sites
            .borrow()
            .iter()
            .any(|site| site.root_page_id == uid);
        if exists {
            return Ok(());
        }
        let entry_point = format!("autogenerated-{uid}");
        let identifier = format!("{entry_point}-{}", php::md5(uid.to_string().as_bytes()));
        let Some(sites) = configurations.create_basic_site(&identifier, uid, &entry_point)? else {
            return Ok(());
        };
        *self.ctx.env.sites.borrow_mut() = sites;
        let mut data = Array::new();
        data.push(identifier);
        data.push(uid);
        crate::log::write_log_entry(
            self.ctx,
            SITE,
            action::INSERT,
            0,
            "Site configuration '%s' was automatically created for new root page (%s).",
            &data,
            "site",
            0,
            -1,
        )?;
        // updateSlugForPage() with a DataHandler of its own
        let mut fields = Array::new();
        fields.insert("slug", "");
        let mut records = Array::new();
        records.insert(crate::Key::Int(uid), fields);
        let mut data_map = Array::new();
        data_map.insert("pages", records);
        let state = State {
            correlation_id: crate::CorrelationId::for_scope(crate::handler::random_scope()),
            ..State::default()
        };
        let mut handler = Instance::new(self.ctx, state, false);
        handler.start_local(data_map, Array::new());
        handler.process_datamap()
    }

    /// The `processDatamap_afterDatabaseOperations` hooks: `CreateSiteConfiguration`,
    /// `UpdateFileIndexEntry`.
    pub(crate) fn after_database_operations_hooks(
        &mut self,
        status: &str,
        table: &str,
        id: &str,
        field_array: &Array,
    ) -> Result<(), Error> {
        if status == "new" && table == "pages" {
            return self.create_site_configuration(id, field_array);
        }
        if status != "new"
            || table != "sys_file_metadata"
            || self.workspace() > 0
            || self.subst_new(id).is_none()
            || !get(field_array, "file").is_some_and(Value::to_bool)
            || int_at(field_array, "l10n_parent") != 0
            || int_at(field_array, "pid") != 0
            || int_at(field_array, "t3ver_oid") > 0
            || self.s.is_importing
        {
            return Ok(());
        }
        let uid = self.subst_new(id).map_or(0, |uid| php::int(&uid));
        let file_uid = get(field_array, "file").cloned().unwrap_or(Value::Null);
        match self.file_object(php::int(&file_uid)) {
            Err(Error::Exception { class, .. }) if class == FILE_DOES_NOT_EXIST => {
                self.log(
                    "sys_file_metadata",
                    uid,
                    FILE_EDIT,
                    log_error::SYSTEM_ERROR,
                    "The referenced file \"{fileUid}\" was not found.",
                    log_data(&[("fileUid", file_uid)]),
                    -1,
                )?;
                Ok(())
            }
            Err(error) => Err(error),
            Ok(file) => match self.ctx.env.files.storages() {
                Some(storages) => storages.update_index_entry(file.uid),
                None => Err(Error::unsupported(
                    "indexing files of new metadata records (UpdateFileIndexEntry)",
                )),
            },
        }
    }
}

/// `Random::generateRandomPassword()` with all character classes.
fn random_password() -> String {
    const CLASSES: [&[u8]; 4] = [
        b"abcdefghijklmnopqrstuvwxyz",
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        b"0123456789",
        b"!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~",
    ];
    let mut bytes = [0u8; 16];
    let _ = getrandom::fill(&mut bytes);
    bytes
        .iter()
        .enumerate()
        .map(|(index, byte)| {
            let class = CLASSES[index % CLASSES.len()];
            class[*byte as usize % class.len()] as char
        })
        .collect()
}

/// `['vDEF' => $value]`.
fn vdef(value: Value) -> Value {
    let mut field = Array::new();
    field.insert("vDEF", value);
    Value::Array(field)
}
