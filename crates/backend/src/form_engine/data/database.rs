//! The data providers of the record and its environment: `ReturnUrl`, `InitializeProcessedTca`,
//! the `Database*` providers (edit row, parent page, permissions, effective pid, root line, new
//! rows with their defaults, site and languages, record type), `UserTsConfig`, `PageTsConfig`,
//! `PageTsConfigMerged` and `InlineOverrideChildTca`.

use std::rc::Rc;

use typo3_authentication::Permission;
use typo3_backend_utility::php::can_be_interpreted_as_integer;
use typo3_database::{Restriction, Restrictions};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::trim_explode;
use crate::Error;
use crate::event::ModifyEditFormUserAccessEvent;
use crate::form_engine::{
    FormData, FormEngine, array_of, exception, filled, int_of, key_string, string_of, unique_id,
};
use crate::page_context::BackendSite;
use crate::php::{to_int, to_string};

const LANGUAGE_DEFAULT: i64 = 0;

impl FormEngine<'_, '_, '_> {
    /// `ReturnUrl`.
    pub(super) fn return_url(&self, r: &mut FormData) -> Result<(), Error> {
        if !r.at(&["returnUrl"]).is_none_or(Value::is_null) {
            return Ok(());
        }
        let request = self.shell.request;
        let Some(route) = request.route.as_ref() else {
            return Ok(());
        };
        let mut parameters = Array::new();
        for (key, value) in request.query.iter() {
            if matches!(key_string(key).as_str(), "token" | "returnUrl") {
                continue;
            }
            parameters.insert(key.clone(), value.clone());
        }
        let uri = self.shell.uri(&route.route.identifier, &parameters)?;
        r.set(&["returnUrl"], uri);
        Ok(())
    }

    /// `InitializeProcessedTca`.
    pub(super) fn initialize_processed_tca(&self, r: &mut FormData) -> Result<(), Error> {
        let table = r.table();
        if !r.filled(&["processedTca"]) {
            let Some(tca) = self.tca(&table) else {
                return Err(Error::exception(
                    "UnexpectedValueException",
                    1437914223,
                    format!("TCA for table {table} not found"),
                ));
            };
            r.set(&["processedTca"], tca);
        }
        if r.data.array_at(&["processedTca", "columns"]).is_none() {
            return Err(Error::exception(
                "UnexpectedValueException",
                1438594406,
                format!("No columns definition in TCA table {table}"),
            ));
        }
        Ok(())
    }

    /// `AbstractDatabaseRecordProvider::getRecordFromDatabase()`.
    pub(crate) fn record_from_database(&self, table: &str, uid: i64) -> Result<Array, Error> {
        if uid <= 0 {
            return Err(Error::exception(
                "InvalidArgumentException",
                1437656456,
                format!("$uid must be positive integer, {uid} given"),
            ));
        }
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        let mut query = self.utility.auth.database.query_builder(restrictions);
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", &parameter);
        query.select(&["*"]).from(table, None).and_where(condition);
        let row = query
            .fetch_one()
            .map_err(typo3_backend_utility::database_error)?;
        let Some(row) = row else {
            return Err(Error::exception(
                exception::DATABASE_RECORD,
                1437656081,
                format!("Record with uid {uid} from table {table} not found"),
            ));
        };
        Ok(
            self.convert_database_row_values_to_php(
                table,
                typo3_authentication::row_to_array(&row),
            ),
        )
    }

    /// `BackendUtility::convertDatabaseRowValuesToPhp()`: JSON fields are decoded.
    pub(crate) fn convert_database_row_values_to_php(&self, table: &str, mut row: Array) -> Array {
        let Some(schema) = self.utility.schema(table) else {
            return row;
        };
        let json_fields: Vec<String> = schema
            .fields()
            .iter()
            .filter(|field| field.is_type("json"))
            .map(|field| field.name.clone())
            .collect();
        for field in json_fields {
            if let Some(value) = row.get(&Key::from(field.as_str())) {
                let decoded = match value {
                    Value::Null => Value::Null,
                    other => crate::shell::json_decode(&to_string(other)).unwrap_or(Value::Null),
                };
                row.insert(field.as_str(), decoded);
            }
        }
        row
    }

    /// `DatabaseEditRow`.
    pub(super) fn database_edit_row(&self, r: &mut FormData) -> Result<(), Error> {
        if r.command() != "edit" || r.filled(&["databaseRow"]) {
            return Ok(());
        }
        let table = r.table();
        let row = self.record_from_database(&table, r.int(&["vanillaUid"]))?;
        if !row.contains_key(&Key::from("pid")) {
            return Err(Error::exception(
                "UnexpectedValueException",
                1437663061,
                "Parent record does not have a pid field",
            ));
        }
        if self
            .utility
            .schema(&table)
            .is_some_and(|s| s.is_workspace_aware())
            && int_of(&row, "t3ver_state") == 2
        {
            return Err(Error::unsupported("editing workspace delete placeholders"));
        }
        r.set(&["databaseRow"], row);
        Ok(())
    }

    /// `DatabaseParentPageRow`.
    pub(super) fn database_parent_page_row(&self, r: &mut FormData) -> Result<(), Error> {
        let mut parent_page_row = Value::Null;
        if r.command() == "new" {
            let vanilla = r.at(&["vanillaUid"]).cloned().unwrap_or(Value::Null);
            if can_be_interpreted_as_integer(&vanilla) {
                let vanilla_uid = to_int(&vanilla);
                if vanilla_uid < 0 {
                    let table = r.table();
                    let mut neighbor = self.record_from_database(&table, vanilla_uid.abs())?;
                    if filled(&neighbor, "t3ver_oid") {
                        neighbor =
                            self.record_from_database(&table, int_of(&neighbor, "t3ver_oid"))?;
                    }
                    let neighbor_pid = int_of(&neighbor, "pid");
                    r.set(&["neighborRow"], neighbor);
                    if neighbor_pid != 0 {
                        parent_page_row =
                            Value::Array(self.record_from_database("pages", neighbor_pid)?);
                    }
                } else if vanilla_uid > 0 {
                    parent_page_row =
                        Value::Array(self.record_from_database("pages", vanilla_uid)?);
                }
            }
        } else if r.int(&["databaseRow", "pid"]) > 0 {
            parent_page_row =
                Value::Array(self.record_from_database("pages", r.int(&["databaseRow", "pid"]))?);
        }
        r.set(&["parentPageRow"], parent_page_row);
        Ok(())
    }

    /// `DatabaseDefaultLanguagePageRow`.
    pub(super) fn database_default_language_page_row(&self, r: &mut FormData) -> Result<(), Error> {
        if r.table() != "pages" {
            return Ok(());
        }
        let Some(pointer) = self
            .utility
            .schema("pages")
            .and_then(|schema| schema.translation_origin_pointer_field())
        else {
            return Ok(());
        };
        let parent = r.int(&["databaseRow", &pointer]);
        if parent > 0 {
            let row = self.record_from_database("pages", parent)?;
            r.set(&["defaultLanguagePageRow"], row);
        }
        Ok(())
    }

    /// `DatabaseUserPermissionCheck`.
    pub(super) fn database_user_permission_check(&self, r: &mut FormData) -> Result<(), Error> {
        if self.is_admin() {
            r.set(&["userPermissionOnPage"], Permission::ALL);
            return Ok(());
        }
        let table = r.table();
        let user_uid = self.user(|user| user.user_id().unwrap_or(0));
        if !self.user(|user| user.check("tables_modify", &table)) {
            return Err(Error::exception(
                &exception::access_denied("TableModify"),
                1437683248,
                format!("No table modify permission for user {user_uid} on table {table}"),
            ));
        }
        let auth = self.shell.scope.auth();
        let calc_perms =
            |row: &Array| -> Result<i64, Error> { self.user(|user| user.calc_perms(&auth, row)) };
        let ignore_root_level = self
            .utility
            .schema(&table)
            .is_some_and(|schema| schema.ignores_root_level_restriction());
        let mut exception: Option<Error> = None;
        let mut permission = Permission::NOTHING;
        let parent_page_row = r.data.array_at(&["parentPageRow"]).cloned();
        let denied = |kind: &str, code: i64, message: String| {
            Some(Error::exception(
                &exception::access_denied(kind),
                code,
                message,
            ))
        };
        if r.command() == "new" {
            if let Some(parent) = &parent_page_row {
                permission = calc_perms(parent)?;
                let parent_uid = string_of(parent, "uid");
                if table == "pages" {
                    if permission & Permission::PAGE_NEW == 0 {
                        exception = denied(
                            "PageNew",
                            1437745640,
                            format!(
                                "No page new permission for user {user_uid} on page {}",
                                r.string(&["databaseRow", "uid"])
                            ),
                        );
                    }
                } else if self.is_file_reference_of_page(r) {
                    if permission & Permission::PAGE_EDIT == 0 {
                        exception = denied(
                            "PageEdit",
                            1794231376,
                            format!(
                                "No page edit permission for user {user_uid} on page {parent_uid}"
                            ),
                        );
                    }
                } else if permission & Permission::CONTENT_EDIT == 0 {
                    exception = denied(
                        "ContentEdit",
                        1437745759,
                        format!(
                            "No content new permission for user {user_uid} on page {parent_uid}"
                        ),
                    );
                }
            } else if ignore_root_level {
                permission = Permission::ALL;
            } else {
                exception = denied(
                    "RootNode",
                    1437745221,
                    format!("No record creation permission for user {user_uid} on page root node"),
                );
            }
        } else {
            if table == "pages" {
                let row = r
                    .data
                    .array_at(&["defaultLanguagePageRow"])
                    .cloned()
                    .unwrap_or_else(|| r.array(&["databaseRow"]));
                permission = calc_perms(&row)?;
                let type_field = r.string(&["processedTca", "ctrl", "type"]);
                let doktype = r.string(&["databaseRow", &type_field]);
                if permission & Permission::PAGE_EDIT == 0
                    || !self.user(|user| user.check("pagetypes_select", &doktype))
                {
                    exception = denied(
                        "PageEdit",
                        1437679336,
                        format!(
                            "No page edit permission for user {user_uid} on page {}",
                            r.string(&["databaseRow", "uid"])
                        ),
                    );
                }
            } else if let Some(parent) = &parent_page_row {
                permission = calc_perms(parent)?;
                let parent_uid = string_of(parent, "uid");
                if self.is_file_reference_of_page(r) {
                    if permission & Permission::PAGE_EDIT == 0 {
                        exception = denied(
                            "PageEdit",
                            1794231377,
                            format!(
                                "No page edit permission for user {user_uid} on page {parent_uid}"
                            ),
                        );
                    }
                } else if permission & Permission::CONTENT_EDIT == 0 {
                    exception = denied(
                        "ContentEdit",
                        1437679657,
                        format!(
                            "No content edit permission for user {user_uid} on page {parent_uid}"
                        ),
                    );
                }
            } else if ignore_root_level {
                permission = Permission::ALL;
            } else {
                exception = denied(
                    "RootNode",
                    1437679856,
                    format!("No content edit permission for user {user_uid} on page root node"),
                );
            }
            if exception.is_none()
                && !r.filled(&["isInlineDefaultLanguageRecordInLocalizedParentContext"])
            {
                let access = typo3_backend_utility::access::check_record_edit_access(
                    &self.utility,
                    &table,
                    &r.array(&["databaseRow"]),
                    false,
                    false,
                )?;
                if !access.is_allowed {
                    exception = denied("EditInternals", 1437687404, access.error_message);
                }
            }
        }
        let events = &self.shell.scope.instance.events;
        let event = events.dispatch(|| ModifyEditFormUserAccessEvent {
            access_denied_exception: exception.clone(),
            table_name: table.clone(),
            command: r.command(),
            database_row: r.array(&["databaseRow"]),
            user_has_access: exception.is_none(),
        })?;
        let has_access = event.as_ref().map(|event| event.user_has_access);
        let event = crate::extbase::dispatch(self.shell, || ModifyEditFormUserAccessEvent {
            access_denied_exception: exception.clone(),
            table_name: table.clone(),
            command: r.command(),
            database_row: r.array(&["databaseRow"]),
            user_has_access: has_access.unwrap_or(exception.is_none()),
        })?
        .or(event);
        match (event.map(|event| event.user_has_access), exception) {
            (None | Some(false), Some(exception)) => return Err(exception),
            (Some(false), None) => {
                return Err(Error::exception(
                    &exception::access_denied("Listener"),
                    1662727149,
                    format!(
                        "Access to table {table} for user {user_uid} was denied by a ModifyRecordEditUserAccessEvent listener"
                    ),
                ));
            }
            _ => {}
        }
        r.set(&["userPermissionOnPage"], permission);
        Ok(())
    }

    fn is_file_reference_of_page(&self, r: &FormData) -> bool {
        r.table() == "sys_file_reference"
            && r.filled(&["isInlineChild"])
            && r.string(&["inlineParentTableName"]) == "pages"
    }

    /// `DatabaseEffectivePid`.
    pub(super) fn database_effective_pid(&self, r: &mut FormData) -> Result<(), Error> {
        let command = r.command();
        let effective_pid = if command == "edit" && r.table() == "pages" {
            if r.int(&["databaseRow", "l10n_parent"]) > 0 {
                r.int(&["databaseRow", "l10n_parent"])
            } else if r.int(&["databaseRow", "t3ver_oid"]) > 0 {
                r.int(&["databaseRow", "t3ver_oid"])
            } else {
                r.int(&["databaseRow", "uid"])
            }
        } else if command == "edit" {
            r.int(&["databaseRow", "pid"])
        } else if command == "new" && r.data.array_at(&["parentPageRow"]).is_some() {
            r.int(&["parentPageRow", "uid"])
        } else {
            0
        };
        r.set(&["effectivePid"], effective_pid);
        Ok(())
    }

    /// `DatabasePageRootline`: `BackendUtility::BEgetRootLine($effectivePid, '', true)`.
    pub(super) fn database_page_rootline(&self, r: &mut FormData) -> Result<(), Error> {
        let rows = typo3_authentication::user::be_root_line(
            &self.shell.scope.auth(),
            r.int(&["effectivePid"]),
            "",
            &[],
        )?;
        let mut rootline = Array::new();
        for (index, row) in rows.into_iter().enumerate() {
            rootline.insert(index as i64, row);
        }
        r.set(&["rootline"], rootline);
        Ok(())
    }

    /// `UserTsConfig`.
    pub(super) fn user_ts_config(&self, r: &mut FormData) -> Result<(), Error> {
        r.set(&["userTsConfig"], self.shell.ts_config()?);
        Ok(())
    }

    /// `PageTsConfig`.
    pub(super) fn page_ts_config(&self, r: &mut FormData) -> Result<(), Error> {
        let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(
            &self.utility,
            r.int(&["effectivePid"]),
        )?;
        r.set(&["pageTsConfig"], (*ts_config).clone());
        Ok(())
    }

    /// `InlineOverrideChildTca`.
    pub(super) fn inline_override_child_tca(&self, r: &mut FormData) -> Result<(), Error> {
        if let Some(Value::Array(types)) = r
            .at(&["inlineParentConfig", "overrideChildTca", "types"])
            .cloned()
        {
            let current = r.array(&["processedTca", "types"]);
            r.set(
                &["processedTca", "types"],
                typo3_php::standard::array_replace_recursive(&current, &types),
            );
        }
        let Some(Value::Array(columns)) = r
            .at(&["inlineParentConfig", "overrideChildTca", "columns"])
            .cloned()
        else {
            return Ok(());
        };
        let mut not_settable: Vec<String> = [
            "uid",
            "pid",
            "t3ver_oid",
            "t3ver_wsid",
            "t3ver_state",
            "t3ver_stage",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        for key in [
            "crdate",
            "delete",
            "origUid",
            "transOrigDiffSourceField",
            "transOrigPointerField",
            "tstamp",
        ] {
            if r.isset(&["processedTca", "ctrl", key]) {
                not_settable.push(r.string(&["processedTca", "ctrl", key]));
            }
        }
        for field in not_settable {
            if columns
                .get(&Key::from(field.as_str()))
                .is_some_and(|v| !v.is_null())
            {
                return Err(Error::exception(
                    "RuntimeException",
                    1490371322,
                    format!(
                        "System field '{field}' can not be overridden in inline config 'overrideChildTca' from parent TCA"
                    ),
                ));
            }
        }
        let current = r.array(&["processedTca", "columns"]);
        r.set(
            &["processedTca", "columns"],
            typo3_php::standard::array_replace_recursive(&current, &columns),
        );
        Ok(())
    }

    /// `DatabaseRowInitializeNew`.
    pub(super) fn database_row_initialize_new(&self, r: &mut FormData) -> Result<(), Error> {
        if r.command() != "new" {
            return Ok(());
        }
        if r.data.array_at(&["databaseRow"]).is_none() {
            return Err(Error::exception(
                "UnexpectedValueException",
                1444431128,
                format!("databaseRow of table {} is not an array", r.table()),
            ));
        }
        let table = r.table();
        let table_with_dot = format!("{table}.");
        for source in ["userTsConfig", "pageTsConfig"] {
            if let Some(Value::Array(defaults)) =
                r.at(&[source, "TCAdefaults.", &table_with_dot]).cloned()
            {
                let record_type = self.record_type_from_row(r);
                let merged = merge_type_specific_tca_defaults(&defaults, &record_type);
                for (field, value) in merged.iter() {
                    if r.isset(&["processedTca", "columns", &key_string(field)]) {
                        r.set(&["databaseRow", &key_string(field)], value.clone());
                    }
                }
            }
        }
        if let Some(Value::Array(neighbor)) = r.at(&["neighborRow"]).cloned()
            && r.filled(&["processedTca", "ctrl", "useColumnsForDefaultValues"])
        {
            let columns = r.string(&["processedTca", "ctrl", "useColumnsForDefaultValues"]);
            for field in trim_explode(",", &columns, true) {
                if r.isset(&["processedTca", "columns", &field])
                    && neighbor
                        .get(&Key::from(field.as_str()))
                        .is_some_and(|v| !v.is_null())
                {
                    r.set(
                        &["databaseRow", &field],
                        neighbor.get(&Key::from(field.as_str())).cloned().unwrap(),
                    );
                }
            }
        }
        if let Some(Value::Array(defaults)) = r.at(&["defaultValues", &table]).cloned() {
            for (field, value) in defaults.iter() {
                if r.isset(&["processedTca", "columns", &key_string(field)]) {
                    r.set(&["databaseRow", &key_string(field)], value.clone());
                }
            }
        }
        // setDefaultsFromInlineRelations()
        if let Some(child_child) = r.at(&["inlineChildChildUid"]).cloned()
            && !child_child.is_null()
        {
            if !matches!(child_child, Value::Int(_)) {
                return Err(Error::exception(
                    "UnexpectedValueException",
                    1444434103,
                    format!(
                        "An inlineChildChildUid is given for table {table}, but is not an integer"
                    ),
                ));
            }
            if !r.isset(&["inlineParentConfig", "foreign_selector"]) {
                return Err(Error::exception(
                    "UnexpectedValueException",
                    1444434102,
                    format!(
                        "An inlineChildChildUid is given for table {table}, but no foreign_selector in inlineParentConfig"
                    ),
                ));
            }
            let selector = r.string(&["inlineParentConfig", "foreign_selector"]);
            let field_type = r.string(&["processedTca", "columns", &selector, "config", "type"]);
            if !["select", "category", "group"].contains(&field_type.as_str()) {
                return Err(Error::exception(
                    "UnexpectedValueException",
                    1444434104,
                    format!(
                        "{selector} is target type of a foreign_selector field to table {table} and must be either a select, category or group type field"
                    ),
                ));
            }
            if child_child.to_bool() {
                r.set(&["databaseRow", &selector], child_child);
            }
        }
        // setDefaultsFromInlineParentLanguage()
        if r.isset(&["inlineParentConfig", "inline", "parentSysLanguageUid"])
            && r.filled(&["processedTca", "ctrl", "languageField"])
            && r.filled(&["processedTca", "ctrl", "transOrigPointerField"])
        {
            let language = r
                .at(&["inlineParentConfig", "inline", "parentSysLanguageUid"])
                .cloned()
                .unwrap_or(Value::Null);
            if !can_be_interpreted_as_integer(&language) {
                return Err(Error::exception(
                    "UnexpectedValueException",
                    1490360772,
                    "A sys_language_uid is set from inline parent config but the value is no integer",
                ));
            }
            let field = r.string(&["processedTca", "ctrl", "languageField"]);
            r.set(&["databaseRow", &field], to_int(&language));
        }
        // setDefaultsFromInlineParentUid()
        let parent_field = r.at(&["inlineParentConfig", "foreign_field"]).cloned();
        if r.filled(&["isInlineChild"])
            && parent_field.as_ref().is_some_and(Value::to_bool)
            && r.filled(&["inlineParentUid"])
        {
            let parent_uid = r.at(&["inlineParentUid"]).cloned().unwrap_or(Value::Null);
            r.set(
                &["databaseRow", &to_string(&parent_field.unwrap())],
                parent_uid,
            );
        }
        // setPid()
        let vanilla = r.at(&["vanillaUid"]).cloned().unwrap_or(Value::Null);
        r.set(&["databaseRow", "pid"], vanilla);
        if r.filled(&["isInlineChild"])
            && r.isset(&["pageTsConfig", "TCAdefaults.", &table_with_dot, "pid"])
        {
            let pid = r
                .at(&["pageTsConfig", "TCAdefaults.", &table_with_dot, "pid"])
                .cloned()
                .unwrap_or(Value::Null);
            if !can_be_interpreted_as_integer(&pid) {
                return Err(Error::exception(
                    "UnexpectedValueException",
                    1461598332,
                    format!(
                        "page TSconfig setting TCAdefaults.{table_with_dot}pid must be a number, but given string {} can not be interpreted as integer",
                        to_string(&pid)
                    ),
                ));
            }
            r.set(&["databaseRow", "pid"], to_int(&pid));
        }
        // setRecordTypeValueInRow()
        if let Some(Value::String(record_type)) = r.at(&["recordTypeValue"]).cloned()
            && !record_type.is_empty()
            && let Some(Value::String(type_field)) =
                r.at(&["processedTca", "ctrl", "type"]).cloned()
            && !type_field.is_empty()
            && !type_field.contains(&b':')
        {
            let type_field = String::from_utf8_lossy(&type_field).into_owned();
            r.set(&["databaseRow", &type_field], Value::String(record_type));
        }
        Ok(())
    }

    /// `DatabaseRowInitializeNew::getRecordTypeFromRow()`.
    fn record_type_from_row(&self, r: &FormData) -> String {
        if let Some(Value::String(value)) = r.at(&["recordTypeValue"])
            && !value.is_empty()
        {
            return String::from_utf8_lossy(value).into_owned();
        }
        let mut record_type = "0".to_string();
        if let Some(Value::String(type_field)) = r.at(&["processedTca", "ctrl", "type"])
            && !type_field.is_empty()
        {
            let type_field = String::from_utf8_lossy(type_field).into_owned();
            if !type_field.contains(':') {
                match r.at(&["databaseRow", &type_field]) {
                    Some(value) if !value.is_null() => record_type = to_string(value),
                    _ => {
                        let table = r.table();
                        if r.isset(&["defaultValues", &table, &type_field]) {
                            record_type = r.string(&["defaultValues", &table, &type_field]);
                        }
                    }
                }
            }
        }
        if !r.filled(&["processedTca", "types", &record_type]) {
            record_type = if r.filled(&["processedTca", "types", "0"]) {
                "0".into()
            } else {
                "1".into()
            };
        }
        record_type
    }

    /// `DatabaseUniqueUidNewRow`.
    pub(super) fn database_unique_uid_new_row(&self, r: &mut FormData) -> Result<(), Error> {
        if r.command() != "new" {
            return Ok(());
        }
        if r.isset(&["databaseRow", "uid"]) {
            let uid = r.string(&["databaseRow", "uid"]);
            if !uid.starts_with("NEW") {
                return Err(Error::exception(
                    "InvalidArgumentException",
                    1437991120,
                    format!(
                        "uid is already set to {uid} and does not start with NEW for a \"new\" command"
                    ),
                ));
            }
        } else {
            r.set(&["databaseRow", "uid"], unique_id("NEW"));
        }
        Ok(())
    }

    /// `DatabaseRowDefaultValues`.
    pub(super) fn database_row_default_values(&self, r: &mut FormData) -> Result<(), Error> {
        let row = r.array(&["databaseRow"]);
        let mut new_row = row.clone();
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let configuration = match configuration {
                Value::Array(configuration) => array_of(configuration, "config"),
                _ => Array::new(),
            };
            if row.get(field).is_some_and(|value| !value.is_null()) {
                continue;
            }
            let default = configuration.get(&Key::from("default"));
            let as_string = default.map(to_string).unwrap_or_default();
            if configuration
                .get(&Key::from("nullable"))
                .is_some_and(Value::to_bool)
            {
                if row.contains_key(field)
                    || (configuration.contains_key(&Key::from("default"))
                        && default.is_some_and(Value::is_null))
                {
                    new_row.insert(field.clone(), Value::Null);
                } else {
                    new_row.insert(field.clone(), as_string);
                }
            } else {
                new_row.insert(field.clone(), as_string);
            }
        }
        r.set(&["databaseRow"], new_row);
        Ok(())
    }

    /// `DatabaseRecordOverrideValues`.
    pub(super) fn database_record_override_values(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, value) in r.array(&["overrideValues"]).iter() {
            let field = key_string(field);
            if r.isset(&["processedTca", "columns", &field]) {
                r.set(&["databaseRow", &field], value.clone());
                let mut config = Array::new();
                config.insert("type", "hidden");
                config.insert("renderType", "hidden");
                r.set(&["processedTca", "columns", &field, "config"], config);
            }
        }
        Ok(())
    }

    /// `SiteResolving`.
    pub(super) fn site_resolving(&self, r: &mut FormData) -> Result<(), Error> {
        let page_id = if r.filled(&["defaultLanguagePageRow", "t3ver_oid"]) {
            r.int(&["defaultLanguagePageRow", "t3ver_oid"])
        } else if r.filled(&["defaultLanguagePageRow", "uid"]) {
            r.int(&["defaultLanguagePageRow", "uid"])
        } else if r.table() == "pages" {
            if r.filled(&["databaseRow", "t3ver_oid"]) {
                r.int(&["databaseRow", "t3ver_oid"])
            } else if can_be_interpreted_as_integer(
                r.at(&["databaseRow", "uid"]).unwrap_or(&Value::from("")),
            ) {
                r.int(&["databaseRow", "uid"])
            } else {
                r.int(&["effectivePid"])
            }
        } else {
            r.int(&["effectivePid"])
        };
        r.site = Rc::new(crate::page_context::site_of_page(
            self.shell.scope,
            page_id,
        )?);
        Ok(())
    }

    /// `DatabaseSystemLanguageRows`.
    pub(super) fn database_system_language_rows(&self, r: &mut FormData) -> Result<(), Error> {
        let page_id = match r.at(&["defaultLanguagePageRow", "uid"]) {
            Some(uid) if !uid.is_null() => to_int(uid),
            _ => r.int(&["effectivePid"]),
        };
        let languages = r.site.available_languages(self.shell, true, page_id)?;
        let mut rows = Array::new();
        for (language_id, language) in languages {
            let iso = if language_id > LANGUAGE_DEFAULT {
                match r.site.as_ref() {
                    BackendSite::Site(site) => site
                        .languages
                        .values()
                        .find(|l| l.language_id == language_id)
                        .map(|l| l.locale.language_code().to_string())
                        .unwrap_or_default(),
                    BackendSite::Null => String::new(),
                }
            } else {
                "DEF".to_string()
            };
            if iso.is_empty() {
                return Err(Error::unsupported(
                    "site languages without ISO code (FormEngine flash message)",
                ));
            }
            let mut row = Array::new();
            row.insert("uid", language_id);
            row.insert("title", language.title.as_str());
            row.insert("iso", iso);
            row.insert("flagIconIdentifier", language.flag_identifier.as_str());
            rows.insert(language_id, row);
        }
        r.set(&["systemLanguageRows"], rows);
        Ok(())
    }

    /// `DatabasePageLanguageOverlayRows`.
    pub(super) fn database_page_language_overlay_rows(
        &self,
        r: &mut FormData,
    ) -> Result<(), Error> {
        let pid = r.int(&["effectivePid"]);
        if pid == 0 && matches!(r.at(&["effectivePid"]), Some(Value::Int(0))) {
            return Ok(());
        }
        let pointer = self
            .utility
            .schema("pages")
            .and_then(|schema| schema.translation_origin_pointer_field())
            .unwrap_or_else(|| "l10n_parent".into());
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        restrictions.add(Restriction::Workspace {
            workspace_id: 0,
            include_all_versioned_records: false,
        });
        let mut query = self.utility.auth.database.query_builder(restrictions);
        let parameter = query.create_named_parameter(pid);
        let condition = query.expr().eq(&pointer, &parameter);
        query
            .select(&["*"])
            .from("pages", None)
            .and_where(condition);
        let rows: Array = query
            .fetch_all()
            .map_err(typo3_backend_utility::database_error)?
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect();
        r.set(&["pageLanguageOverlayRows"], rows);
        Ok(())
    }

    /// `DatabaseLanguageRows`.
    pub(super) fn database_language_rows(&self, r: &mut FormData) -> Result<(), Error> {
        if !r.filled(&["processedTca", "ctrl", "languageField"])
            || !r.filled(&["processedTca", "ctrl", "transOrigPointerField"])
        {
            return Ok(());
        }
        let language_field = r.string(&["processedTca", "ctrl", "languageField"]);
        let pointer_field = r.string(&["processedTca", "ctrl", "transOrigPointerField"]);
        if !(r.isset(&["databaseRow", &language_field])
            && r.int(&["databaseRow", &language_field]) > LANGUAGE_DEFAULT
            && r.isset(&["databaseRow", &pointer_field])
            && r.int(&["databaseRow", &pointer_field]) > 0)
        {
            return Ok(());
        }
        let table = r.table();
        let default_uid = r.int(&["databaseRow", &pointer_field]);
        let default_row = self.record_workspace_overlay(&table, default_uid)?;
        if default_row.is_empty() {
            return Err(Error::exception(
                exception::DATABASE_DEFAULT_LANGUAGE,
                1438249426,
                format!(
                    "Default language record with id {default_uid} not found in table {table} while editing record {}",
                    r.string(&["databaseRow", "uid"])
                ),
            ));
        }
        r.set(&["defaultLanguageRow"], default_row);
        let diff_field = r.string(&["processedTca", "ctrl", "transOrigDiffSourceField"]);
        if !diff_field.is_empty() && r.filled(&["databaseRow", &diff_field]) {
            let key = format!("{table}:{}", r.int(&["databaseRow", "uid"]));
            let decoded = crate::shell::json_decode(&r.string(&["databaseRow", &diff_field]))
                .unwrap_or(Value::Null);
            let mut diff = r.array(&["defaultLanguageDiffRow"]);
            diff.insert(key.as_str(), decoded);
            r.set(&["defaultLanguageDiffRow"], diff);
        }
        if r.filled(&["userTsConfig", "options.", "additionalPreviewLanguages"]) {
            return Err(Error::unsupported(
                "options.additionalPreviewLanguages in FormEngine",
            ));
        }
        if let Some(Value::String(source_field)) = r
            .at(&["processedTca", "ctrl", "translationSource"])
            .cloned()
            && !source_field.is_empty()
        {
            let source_field = String::from_utf8_lossy(&source_field).into_owned();
            if r.isset(&["databaseRow", &source_field])
                && r.int(&["databaseRow", &source_field]) > 0
            {
                let source = r.int(&["databaseRow", &source_field]);
                let row = self.record_workspace_overlay(&table, source)?;
                r.set(&["sourceLanguageRow"], row);
            }
        }
        Ok(())
    }

    /// `BackendUtility::getRecordWSOL($table, $uid) ?: []`.
    pub(crate) fn record_workspace_overlay(&self, table: &str, uid: i64) -> Result<Array, Error> {
        Ok(
            typo3_backend_utility::record::get_record_wsol(&self.utility, table, uid, "*")?
                .unwrap_or_default(),
        )
    }

    /// `DatabaseRowDefaultAsReadonly`.
    pub(super) fn database_row_default_as_readonly(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, _) in r.array(&["processedTca", "columns"]).iter() {
            let field = key_string(field);
            if !r.isset(&["defaultLanguageRow", &field]) {
                continue;
            }
            let display = r.string(&["processedTca", "columns", &field, "l10n_display"]);
            if !typo3_backend_utility::php::in_list(&display, "defaultAsReadonly") {
                continue;
            }
            let language_field = r.string(&["processedTca", "ctrl", "languageField"]);
            let pointer_field = r.string(&["processedTca", "ctrl", "transOrigPointerField"]);
            if language_field.is_empty()
                || pointer_field.is_empty()
                || !r.filled(&["databaseRow", &language_field])
                || !r.filled(&["databaseRow", &pointer_field])
            {
                continue;
            }
            if r.int(&["databaseRow", &pointer_field]) != r.int(&["defaultLanguageRow", "uid"]) {
                continue;
            }
            let value = r
                .at(&["defaultLanguageRow", &field])
                .cloned()
                .unwrap_or(Value::Null);
            r.set(&["databaseRow", &field], value);
            r.set(
                &["processedTca", "columns", &field, "config", "readOnly"],
                true,
            );
        }
        Ok(())
    }

    /// `DatabaseRecordTypeValue`.
    pub(super) fn database_record_type_value(&self, r: &mut FormData) -> Result<(), Error> {
        let table = r.table();
        if !r.filled(&["processedTca", "types"])
            || r.data.array_at(&["processedTca", "types"]).is_none()
        {
            return Err(Error::exception(
                "UnexpectedValueException",
                1438185331,
                format!(
                    "At least one \"types\" array must be defined for table {table}, preferred \"0\""
                ),
            ));
        }
        if !r.string(&["recordTypeValue"]).is_empty() {
            return Ok(());
        }
        let mut record_type = Value::from("0");
        if r.filled(&["processedTca", "ctrl", "type"]) {
            let type_field = r.string(&["processedTca", "ctrl", "type"]);
            if !type_field.contains(':') {
                if !r
                    .data
                    .array_at(&["databaseRow"])
                    .is_some_and(|row| row.contains_key(&Key::from(type_field.as_str())))
                {
                    return Err(Error::exception(
                        "UnexpectedValueException",
                        1438183881,
                        format!(
                            "TCA table {table} ctrl['type'] is set to {type_field}, but this field does not exist in the database of this table"
                        ),
                    ));
                }
                record_type = r
                    .at(&["databaseRow", &type_field])
                    .cloned()
                    .unwrap_or(Value::Null);
            } else {
                let (pointer_field, foreign_type_field) =
                    type_field.split_once(':').unwrap_or((&type_field, ""));
                let foreign_type_field = foreign_type_field
                    .split(':')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let relation_type =
                    r.string(&["processedTca", "columns", pointer_field, "config", "type"]);
                if !matches!(relation_type.as_str(), "select" | "category" | "group") {
                    return Err(Error::exception(
                        "UnexpectedValueException",
                        1325862241,
                        format!(
                            "TCA foreign field pointer fields are only allowed to be used with group, select or category field types. Handling field {pointer_field} with type configured as {type_field}"
                        ),
                    ));
                }
                let foreign_uid = r
                    .at(&["databaseRow", pointer_field])
                    .cloned()
                    .unwrap_or(Value::Null);
                if foreign_uid.to_bool() {
                    let foreign_table = if relation_type == "group" {
                        r.string(&[
                            "processedTca",
                            "columns",
                            pointer_field,
                            "config",
                            "allowed",
                        ])
                        .split(',')
                        .next()
                        .unwrap_or_default()
                        .to_string()
                    } else {
                        r.string(&[
                            "processedTca",
                            "columns",
                            pointer_field,
                            "config",
                            "foreign_table",
                        ])
                    };
                    if foreign_table.is_empty() {
                        return Err(Error::exception(
                            "UnexpectedValueException",
                            1438253614,
                            format!(
                                "No target table defined for type config field {pointer_field} of table {table}"
                            ),
                        ));
                    }
                    let mut foreign_uid = foreign_uid;
                    if !typo3_backend_utility::php::can_be_interpreted_as_integer(&foreign_uid)
                        && let Value::Array(items) = &foreign_uid
                        && let Some(Value::Array(first)) = items.get(&Key::Int(0))
                    {
                        foreign_uid = first.get(&Key::from("uid")).cloned().unwrap_or(Value::Null);
                    }
                    if typo3_backend_utility::php::can_be_interpreted_as_integer(&foreign_uid) {
                        let foreign_row = typo3_backend_utility::record::get_record(
                            &self.utility,
                            &foreign_table,
                            &Value::Int(to_int(&foreign_uid)),
                            &foreign_type_field,
                            "",
                            true,
                        )?
                        .unwrap_or_default();
                        if let Some(value) = foreign_row
                            .get(&Key::from(foreign_type_field.as_str()))
                            .filter(|value| value.to_bool())
                        {
                            record_type = value.clone();
                        }
                    }
                }
            }
        }
        let type_key = to_string(&record_type);
        if !r.filled(&["processedTca", "types", &type_key])
            && !r.filled(&["processedTca", "types", "0"])
            && !r.filled(&["processedTca", "types", "1"])
        {
            return Err(Error::exception(
                "UnexpectedValueException",
                1438185437,
                format!(
                    "Type value {type_key} from database record not defined in TCA of table {table} and neither 0 nor 1 are defined as fallback."
                ),
            ));
        }
        let record_type = if !r.filled(&["processedTca", "types", &type_key]) {
            if r.filled(&["processedTca", "types", "0"]) {
                "0".to_string()
            } else {
                "1".to_string()
            }
        } else {
            type_key
        };
        r.set(&["recordTypeValue"], record_type);
        Ok(())
    }

    /// `PageTsConfigMerged`.
    pub(super) fn page_ts_config_merged(&self, r: &mut FormData) -> Result<(), Error> {
        if !r.filled(&["pageTsConfig", "TCEFORM."])
            || r.data.array_at(&["pageTsConfig", "TCEFORM."]).is_none()
        {
            return Ok(());
        }
        let record_type = r.string(&["recordTypeValue"]);
        let table = format!("{}.", r.table());
        let Some(Value::Array(fields)) = r.at(&["pageTsConfig", "TCEFORM.", &table]).cloned()
        else {
            return Ok(());
        };
        if fields.is_empty() {
            return Ok(());
        }
        for (field, configuration) in fields.iter() {
            let mut new_configuration = configuration.clone();
            if let Value::Array(full) = configuration
                && let Some(Value::Array(types)) = full.get(&Key::from("types.")).cloned()
                && !types.is_empty()
            {
                let mut configuration = full.clone();
                configuration.remove(&Key::from("types."));
                if let Some(Value::Array(specific)) =
                    types.get(&Key::from(format!("{record_type}.").as_str()))
                    && !specific.is_empty()
                {
                    typo3_page_renderer::util::merge_recursive_with_overrule(
                        &mut configuration,
                        specific,
                    );
                }
                new_configuration = Value::Array(configuration);
            }
            r.set(
                &["pageTsConfig", "TCEFORM.", &table, &key_string(field)],
                new_configuration,
            );
        }
        Ok(())
    }

    /// `DatabaseRowDateTimeFields`.
    pub(super) fn database_row_date_time_fields(&self, r: &mut FormData) -> Result<(), Error> {
        for (column, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let config = match configuration {
                Value::Array(configuration) => array_of(configuration, "config"),
                _ => Array::new(),
            };
            if string_of(&config, "type") != "datetime" {
                continue;
            }
            let column = key_string(column);
            let value = r
                .at(&["databaseRow", &column])
                .cloned()
                .unwrap_or(Value::Null);
            let datetime = crate::form_engine::render::datetime::from_database(
                &value,
                &config,
                &self.timezone(),
            )?;
            r.set(&["databaseRow", &column], datetime);
        }
        Ok(())
    }

    /// The time zone of dates (`date_default_timezone_get()`).
    pub(crate) fn timezone(&self) -> String {
        self.shell
            .scope
            .backend
            .configuration
            .system_information
            .timezone
            .clone()
    }
}

/// `DatabaseRowInitializeNew::mergeTypeSpecificTcaDefaults()`.
fn merge_type_specific_tca_defaults(defaults: &Array, record_type: &str) -> Array {
    let mut merged = Array::new();
    for (key, configuration) in defaults.iter() {
        let key = key_string(key);
        if let Some(field) = key.strip_suffix('.') {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let mut field_default = configuration.clone();
            if let Some(Value::Array(types)) = configuration.get(&Key::from("types.")).cloned()
                && !types.is_empty()
            {
                field_default.remove(&Key::from("types."));
                match types.get(&Key::from(format!("{record_type}.").as_str())) {
                    Some(Value::Array(specific)) if !specific.is_empty() => {
                        typo3_page_renderer::util::merge_recursive_with_overrule(
                            &mut field_default,
                            specific,
                        );
                    }
                    _ => {
                        if let Some(value) =
                            types.get(&Key::from(record_type)).filter(|v| !v.is_null())
                        {
                            merged.insert(field, value.clone());
                            continue;
                        }
                    }
                }
            }
            for (name, value) in field_default.iter() {
                if !key_string(name).ends_with('.') && !matches!(value, Value::Array(_)) {
                    merged.insert(field, value.clone());
                    break;
                }
            }
        } else {
            merged.insert(key.as_str(), configuration.clone());
        }
    }
    merged
}

impl FormEngine<'_, '_, '_> {
    /// `SystemMaintainerAsReadonly`: other users see the records of system maintainers read-only.
    pub(super) fn system_maintainer_as_readonly(&self, r: &mut FormData) -> Result<(), Error> {
        if r.table() != "be_users" || r.command() != "edit" {
            return Ok(());
        }
        let id = r.int(&["vanillaUid"]);
        let maintainers: Vec<i64> = match self.sys(&["systemMaintainers"]) {
            Some(Value::Array(uids)) => uids.values().map(to_int).collect(),
            _ => Vec::new(),
        };
        let scope = self.shell.scope;
        let is_maintainer = self.user(|user| user.is_system_maintainer(&scope.auth()));
        if is_maintainer || !maintainers.contains(&id) {
            return Ok(());
        }
        let message = self.sl(
            "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:formEngine.beUser.information.adminCanNotChangeSystemMaintainer",
        )?;
        self.shell.flash_messages.enqueue(
            crate::data_handler::FLASH_MESSAGES,
            typo3_fluid_typo3::messaging::FlashMessage {
                message,
                title: String::new(),
                severity: typo3_fluid_typo3::messaging::Severity::Info,
                store_in_session: false,
            },
        );
        let columns: Vec<String> = r
            .array(&["processedTca", "columns"])
            .keys()
            .map(crate::form_engine::key_string)
            .collect();
        for column in columns {
            r.set(
                &["processedTca", "columns", &column, "config", "readOnly"],
                true,
            );
        }
        Ok(())
    }
}
