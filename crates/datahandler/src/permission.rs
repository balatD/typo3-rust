//! Access checks of the DataHandler and the parts of `BackendUserAuthentication` they use:
//! page permissions, web mounts, table and language access, `authMode` and editlock.

use typo3_php::{Array, Value};

use crate::Error;
use crate::handler::Instance;
use crate::php::{self, get, int_at, string_at};
use crate::records::Fields;
use crate::schema::RootLevelCapability;

/// `Permission` bits.
#[allow(clippy::module_inception)]
pub mod permission {
    pub const PAGE_SHOW: i64 = 1;
    pub const PAGE_EDIT: i64 = 2;
    pub const PAGE_DELETE: i64 = 4;
    pub const PAGE_NEW: i64 = 8;
    pub const CONTENT_EDIT: i64 = 16;
    pub const ALL: i64 = 31;
}

/// The page a record lives on: a page record or `VirtualRecord::RootPage`.
#[derive(Debug, Clone)]
pub(crate) enum PageContext {
    Row(Array),
    RootPage,
}

/// `AccessCheckResult`.
#[derive(Debug, Clone)]
pub(crate) struct AccessCheckResult {
    pub is_allowed: bool,
    pub error_message: String,
}

impl AccessCheckResult {
    fn allowed() -> Self {
        Self {
            is_allowed: true,
            error_message: String::new(),
        }
    }

    fn denied(message: &str) -> Self {
        Self {
            is_allowed: false,
            error_message: message.to_string(),
        }
    }
}

impl Instance<'_, '_> {
    /// `checkModifyAccessList()`.
    pub fn check_modify_access_list(&self, table: &str) -> Result<bool, Error> {
        let admin_only = self
            .schema(table)
            .is_some_and(|schema| schema.is_admin_only());
        let allowed = self.is_admin()
            || (!admin_only
                && self
                    .ctx
                    .user
                    .group_data
                    .get("tables_modify")
                    .is_some_and(|list| php::in_list(list, table)));
        let mut allowed = self.check_modify_access_list_hooks(table, allowed)?;
        let context = crate::hook::AccessListContext {
            user: self.ctx.user,
            connection: self.ctx.env.connection,
            tca: self.ctx.env.tca,
            state: &self.s,
        };
        for hook in self
            .ctx
            .env
            .hooks
            .iter()
            .flat_map(|hooks| &hooks.access_list)
        {
            hook.check_modify_access_list(&mut allowed, table, &context)?;
        }
        Ok(allowed)
    }

    /// `hasPermissionToUpdate()`.
    pub fn has_permission_to_update(&self, table: &str, page: &PageContext) -> Result<bool, Error> {
        if !self.ctx.db.schema.has(table) {
            return Ok(false);
        }
        let perms = if table == "pages"
            || (table == "sys_file_reference" && php::get(&self.s.datamap, "pages").is_some())
        {
            permission::PAGE_EDIT
        } else {
            permission::CONTENT_EDIT
        };
        self.has_page_context_permission(table, perms, page, true)
    }

    /// `hasPermissionToInsert()`.
    pub fn has_permission_to_insert(
        &self,
        table: &str,
        pid: i64,
        page_record: &Array,
        language: i64,
    ) -> Result<bool, Error> {
        let perms = if table == "pages" && language > 0 {
            permission::PAGE_EDIT
        } else if table == "pages" {
            permission::PAGE_NEW
        } else if table == "sys_file_reference" && php::get(&self.s.datamap, "pages").is_some() {
            permission::PAGE_EDIT
        } else {
            permission::CONTENT_EDIT
        };
        let page = if pid != 0 {
            PageContext::Row(page_record.clone())
        } else {
            PageContext::RootPage
        };
        if !self.has_page_context_permission(table, perms, &page, true)? {
            return Ok(false);
        }
        Ok(self.is_table_allowed_for_this_page(pid, table, page_record))
    }

    /// `isTableAllowedForThisPage()`.
    pub fn is_table_allowed_for_this_page(
        &self,
        page_uid: i64,
        table: &str,
        page_record: &Array,
    ) -> bool {
        let Some(schema) = self.schema(table) else {
            return false;
        };
        let root_level = schema.root_level();
        if table != "pages"
            && root_level.root_level_type != RootLevelCapability::TYPE_BOTH
            && ((root_level.root_level_type != 0) ^ (page_uid == 0))
        {
            return false;
        }
        if page_uid == 0 {
            return self.is_admin() || root_level.ignore_root_level_restriction;
        }
        self.is_record_type_allowed_for_doktype(table, int_at(page_record, "doktype"))
    }

    /// `PageDoktypeRegistry::getAllowedTypesForDoktype()`.
    pub fn allowed_types_for_doktype(&self, doktype: i64) -> Vec<String> {
        let Some(pages) = self.schema("pages") else {
            return Vec::new();
        };
        if let Some(sub) = pages.sub_schema(&doktype.to_string())
            && let Some(Value::Array(allowed)) = get(&sub.ctrl, "allowedRecordTypes")
            && !allowed.is_empty()
        {
            return allowed.values().map(php::string).collect();
        }
        let mut merged: Vec<String> = [
            "pages",
            "sys_category",
            "sys_file_reference",
            "sys_file_collection",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        merged.push(String::new());
        if let Some(Value::Array(defaults)) = get(&pages.ctrl, "defaultAllowedRecordTypes") {
            merged.extend(defaults.values().map(php::string));
        }
        php::unique(merged)
    }

    /// `PageDoktypeRegistry::isRecordTypeAllowedForDoktype()`.
    pub fn is_record_type_allowed_for_doktype(&self, table: &str, doktype: i64) -> bool {
        let allowed = self.allowed_types_for_doktype(doktype);
        allowed.iter().any(|t| t == "*") || allowed.iter().any(|t| t == table)
    }

    /// `hasPageContextPermission()`.
    pub fn has_page_context_permission(
        &self,
        table: &str,
        perms: i64,
        page: &PageContext,
        use_delete_clause: bool,
    ) -> Result<bool, Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(false);
        };
        if perms == 0 {
            return Err(Error::exception(
                crate::handler::RUNTIME,
                1270853920,
                format!("Invalid $perms bitset: \"{perms}\""),
            ));
        }
        if self.s.bypass_access_check_for_records || self.is_admin() {
            return Ok(true);
        }
        let page = match page {
            PageContext::RootPage => return Ok(schema.root_level().ignore_root_level_restriction),
            PageContext::Row(page) => page,
        };
        let pages = self.schema("pages");
        let ignores_mounts = pages
            .as_ref()
            .is_some_and(|pages| pages.ignores_web_mount_restriction());
        if !ignores_mounts {
            if get(page, "uid").is_none() {
                return Ok(false);
            }
            if self
                .is_in_web_mount(&WebMountTarget::Row(page.clone()), use_delete_clause)?
                .is_none()
            {
                return Ok(false);
            }
        }
        let user_id = self.ctx.user.user_id().unwrap_or(0);
        if user_id == 0 {
            return Ok(false);
        }
        let mut edit_lock_field = None;
        let mut edit_lock_check = false;
        if let Some(field) = pages.as_ref().and_then(|pages| pages.edit_lock_field()) {
            edit_lock_field = Some(field);
            if perms & permission::PAGE_EDIT != 0
                || perms & permission::PAGE_DELETE != 0
                || perms & permission::CONTENT_EDIT != 0
            {
                edit_lock_check = true;
            }
        }
        let groups = &self.ctx.user.user_groups_uid;
        let lock_ok =
            !edit_lock_check || int_at(page, edit_lock_field.as_deref().unwrap_or_default()) == 0;
        Ok(lock_ok
            && ((int_at(page, "perms_everybody") & perms) == perms
                || (int_at(page, "perms_userid") == user_id
                    && (int_at(page, "perms_user") & perms) == perms)
                || (!groups.is_empty()
                    && groups.contains(&int_at(page, "perms_groupid"))
                    && (int_at(page, "perms_group") & perms) == perms)))
    }

    /// `BackendUserAuthentication::isInWebMount()`.
    pub fn is_in_web_mount(
        &self,
        target: &WebMountTarget,
        use_delete_clause: bool,
    ) -> Result<Option<i64>, Error> {
        if self.is_admin() {
            return Ok(Some(1));
        }
        let pages = self.schema("pages");
        let language_field = pages
            .as_ref()
            .and_then(|p| p.language_field())
            .unwrap_or_else(|| "sys_language_uid".into());
        let pointer_field = pages
            .as_ref()
            .and_then(|p| p.trans_orig_pointer_field())
            .unwrap_or_else(|| "l10n_parent".into());
        let (mut id, record) = match target {
            WebMountTarget::Row(row) => {
                let id = int_at(row, "uid");
                if php::isset(get(row, "t3ver_oid"))
                    && php::isset(get(row, &language_field))
                    && php::isset(get(row, &pointer_field))
                {
                    (id, Some(row.clone()))
                } else {
                    (
                        id,
                        self.web_mount_record(
                            id,
                            &language_field,
                            &pointer_field,
                            use_delete_clause,
                        )?,
                    )
                }
            }
        };
        let Some(record) = record else {
            return Ok(None);
        };
        if int_at(&record, "t3ver_oid") > 0 {
            id = int_at(&record, "t3ver_oid");
        }
        if int_at(&record, &language_field) != 0 && int_at(&record, &pointer_field) != 0 {
            id = int_at(&record, &pointer_field);
        }
        if id > 0 {
            let mounts = self.ctx.user.webmounts();
            for uid in self.root_line_uids(id, use_delete_clause)? {
                if uid != 0 && mounts.contains(&uid) {
                    return Ok(Some(uid));
                }
            }
        }
        Ok(None)
    }

    fn web_mount_record(
        &self,
        id: i64,
        language_field: &str,
        pointer_field: &str,
        use_delete_clause: bool,
    ) -> Result<Option<Array>, Error> {
        self.ctx.db.get_record(
            "pages",
            &Value::Int(id),
            Fields::List(&["t3ver_oid", pointer_field, language_field]),
            use_delete_clause,
        )
    }

    /// The uids of `BackendUtility::BEgetRootLine()` with the read permission clause of the user.
    fn root_line_uids(&self, uid: i64, use_delete_clause: bool) -> Result<Vec<i64>, Error> {
        let mut uids = Vec::new();
        let mut current = uid;
        let mut loop_check = 100;
        let clause = self.ctx.user.page_perms_clause(permission::PAGE_SHOW);
        while current != 0 && loop_check > 0 {
            loop_check -= 1;
            let mut query = if use_delete_clause {
                self.ctx.db.query_deleted()
            } else {
                self.ctx.db.query_unrestricted()
            };
            let parameter = query.create_named_parameter(current);
            let condition = query.expr().eq("uid", &parameter);
            query
                .select(&["pid", "uid"])
                .from("pages", None)
                .and_where(condition)
                .and_where(clause.trim().to_string());
            let Some(row) = self.ctx.db.fetch_one(&query)? else {
                break;
            };
            uids.push(int_at(&row, "uid"));
            current = int_at(&row, "pid");
        }
        Ok(uids)
    }

    /// `BackendUserAuthentication::calcPerms()`.
    pub fn calc_perms(&self, row: &Array, use_delete_clause: bool) -> Result<i64, Error> {
        if self.is_admin() {
            return Ok(permission::ALL);
        }
        if self
            .is_in_web_mount(&WebMountTarget::Row(row.clone()), use_delete_clause)?
            .is_none()
        {
            return Ok(0);
        }
        let mut out = 0;
        let set = |name: &str| php::isset(get(row, name));
        if set("perms_userid")
            && set("perms_user")
            && set("perms_groupid")
            && set("perms_group")
            && set("perms_everybody")
            && !self.ctx.user.user_groups_uid.is_empty()
        {
            if self.ctx.user.user_id().unwrap_or(0) == int_at(row, "perms_userid") {
                out |= int_at(row, "perms_user");
            }
            if self
                .ctx
                .user
                .user_groups_uid
                .contains(&int_at(row, "perms_groupid"))
            {
                out |= int_at(row, "perms_group");
            }
            out |= int_at(row, "perms_everybody");
        }
        Ok(out)
    }

    /// `BackendUserAuthentication::doesUserHaveAccess()`.
    pub fn does_user_have_access(
        &self,
        row: &Array,
        perms: i64,
        use_delete_clause: bool,
    ) -> Result<bool, Error> {
        Ok(self.calc_perms(row, use_delete_clause)? & perms == perms)
    }

    /// `BackendUserAuthentication::checkAuthMode()`.
    pub fn check_auth_mode(&self, table: &str, field: &str, value: &Value) -> bool {
        if self.is_admin() {
            return true;
        }
        let value = php::string(value);
        if value.is_empty() || value == "--div--" {
            return true;
        }
        if value.contains([':', '|', ',']) {
            return false;
        }
        php::in_list(
            self.ctx
                .user
                .group_data
                .get("explicit_allowdeny")
                .unwrap_or_default(),
            &format!("{table}:{field}:{value}"),
        )
    }

    /// `BackendUserAuthentication::checkFullLanguagesAccess()`.
    pub fn check_full_languages_access(&self, table: &str, record: &Array) -> Result<bool, Error> {
        if !self.ctx.check_language_access(&Value::Int(0)) {
            return Ok(false);
        }
        let Some(schema) = self.schema(table) else {
            return Ok(true);
        };
        let Some(language) = schema.language() else {
            return Ok(true);
        };
        let pointer = get(record, &language.translation_origin_pointer_field)
            .cloned()
            .unwrap_or(Value::Null);
        let pointer_value = if php::compare(&pointer, &Value::Int(0)) > 0 {
            pointer
        } else {
            get(record, "uid").cloned().unwrap_or(Value::Null)
        };
        let mut query = self.ctx.db.query_deleted_workspace(self.workspace());
        let parameter = query.create_named_parameter(php::int(&pointer_value));
        let condition = query
            .expr()
            .eq(&language.translation_origin_pointer_field, &parameter);
        query.select(&["*"]).from(table, None).and_where(condition);
        for localization in self.ctx.db.fetch_all(&query)? {
            if !self.ctx.check_language_access(
                get(&localization, &language.language_field).unwrap_or(&Value::Null),
            ) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `BackendUserAuthentication::checkRecordEditAccess()`.
    pub fn check_record_edit_access(
        &self,
        table: &str,
        row: &Array,
        new_record: bool,
        check_full_language_access: bool,
    ) -> Result<AccessCheckResult, Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(AccessCheckResult::denied(""));
        };
        if self.is_admin() {
            return Ok(AccessCheckResult::allowed());
        }
        if table == "pages"
            && check_full_language_access
            && !self.check_full_languages_access(table, row)?
        {
            return Ok(AccessCheckResult::denied(""));
        }
        if let Some(language) = schema.language() {
            match get(row, &language.language_field).filter(|value| !value.is_null()) {
                Some(value) => {
                    if !self.ctx.check_language_access(value) {
                        return Ok(AccessCheckResult::denied(
                            "ERROR: Language was not allowed.",
                        ));
                    }
                    if check_full_language_access
                        && php::loose_equals(value, &Value::Int(0))
                        && !self.check_full_languages_access(table, row)?
                    {
                        return Ok(AccessCheckResult::denied(
                            "ERROR: Related/affected language was not allowed.",
                        ));
                    }
                }
                None => {
                    return Ok(AccessCheckResult::denied(&format!(
                        "ERROR: The \"languageField\" field named \"{}\" was not found in testing record!",
                        language.language_field
                    )));
                }
            }
        }
        for field in schema.fields() {
            if let Some(value) = get(row, &field.name).filter(|value| !value.is_null())
                && field.is_type(&["select"])
                && php::bool_at(&field.config, "authMode")
                && !self.check_auth_mode(table, &field.name, value)
            {
                return Ok(AccessCheckResult::denied(&format!(
                    "ERROR: authMode \"{}\" failed for field \"{}\" with value \"{}\" evaluated",
                    string_at(&field.config, "authMode"),
                    field.name,
                    php::string(value)
                )));
            }
        }
        if !new_record && let Some(edit_lock) = schema.edit_lock_field() {
            match get(row, &edit_lock).filter(|value| !value.is_null()) {
                Some(value) => {
                    if value.to_bool() {
                        return Ok(AccessCheckResult::denied(
                            "ERROR: Record was locked for editing. Only admin users can change this state.",
                        ));
                    }
                }
                None => {
                    return Ok(AccessCheckResult::denied(&format!(
                        "ERROR: The \"editLock\" field named \"{edit_lock}\" was not found in testing record!"
                    )));
                }
            }
        }
        Ok(AccessCheckResult::allowed())
    }

    /// `BackendUserAuthentication::workspaceAllowsLiveEditingInTable()`.
    pub fn workspace_allows_live_editing_in_table(&self, table: &str) -> bool {
        if self.workspace() == 0 {
            return true;
        }
        let schema = self.schema(table);
        schema.as_ref().is_some_and(|schema| {
            php::bool_at(&schema.ctrl, "versioningWS_alwaysAllowLiveEdit")
                && !schema.is_workspace_aware()
        })
    }

    /// `workspaceCannotEditRecord()`: an error message, `None` if editing is allowed.
    pub fn workspace_cannot_edit_record(
        &self,
        table: &str,
        record: &Array,
    ) -> Result<Option<String>, Error> {
        if self.workspace() == 0 {
            return Ok(None);
        }
        Err(Error::unsupported(format!(
            "editing {table}:{} in workspace {}",
            int_at(record, "uid"),
            self.workspace()
        )))
    }
}

/// The page of `isInWebMount()`: an id or a record.
#[derive(Debug, Clone)]
pub(crate) enum WebMountTarget {
    Row(Array),
}
