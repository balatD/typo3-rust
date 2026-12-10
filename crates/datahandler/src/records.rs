//! Record access of `BackendUtility` (`getRecord()`, `getRealPageId()`, the workspace helpers)
//! and `LocalizationRepository`, on the connection of the DataHandler.

use std::rc::Rc;

use typo3_core::Tca;
use typo3_database::{Connection, QueryBuilder, Restriction, Restrictions};
use typo3_php::{Array, Value};

use crate::Error;
use crate::php::{self, get, int_at};
use crate::schema::{Schema, SchemaFactory};

/// `VersionState`.
pub mod version_state {
    pub const DEFAULT_STATE: i64 = 0;
    pub const NEW_PLACEHOLDER: i64 = 1;
    pub const DELETE_PLACEHOLDER: i64 = 2;
    pub const MOVE_POINTER: i64 = 4;
}

/// The database with the TCA and schemata the DataHandler works on.
#[derive(Clone)]
pub struct Db<'a> {
    pub connection: &'a Connection,
    pub tca: &'a Tca,
    pub schema: Rc<SchemaFactory>,
    /// `ExtensionManagementUtility::isLoaded('workspaces')`.
    pub workspaces_loaded: bool,
}

/// The fields to select: `*` or a list.
#[derive(Debug, Clone, Copy)]
pub enum Fields<'f> {
    All,
    List(&'f [&'f str]),
}

impl<'a> Db<'a> {
    /// The schema of a table.
    pub fn schema(&self, table: &str) -> Option<&Rc<Schema>> {
        self.schema.get(table)
    }

    /// A query builder with the given restrictions.
    pub fn query(&self, restrictions: Restrictions) -> QueryBuilder<'a> {
        QueryBuilder::new(self.connection, self.tca, restrictions)
    }

    /// A query builder with only the deleted restriction.
    pub fn query_deleted(&self) -> QueryBuilder<'a> {
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        self.query(restrictions)
    }

    /// A query builder without restrictions.
    pub fn query_unrestricted(&self) -> QueryBuilder<'a> {
        self.query(Restrictions::default())
    }

    /// A query builder with the deleted and the workspace restriction.
    pub fn query_deleted_workspace(&self, workspace: i64) -> QueryBuilder<'a> {
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        restrictions.add(Restriction::Workspace {
            workspace_id: workspace,
            include_all_versioned_records: false,
        });
        self.query(restrictions)
    }

    /// Rows of a query as PHP arrays.
    pub fn fetch_all(&self, query: &QueryBuilder<'_>) -> Result<Vec<Array>, Error> {
        Ok(query.fetch_all()?.iter().map(php::row_to_array).collect())
    }

    pub fn fetch_one(&self, query: &QueryBuilder<'_>) -> Result<Option<Array>, Error> {
        Ok(query.fetch_one()?.map(|row| php::row_to_array(&row)))
    }

    /// `fetchOne()`: the first column of the first row.
    pub fn fetch_value(&self, query: &QueryBuilder<'_>) -> Result<Option<Value>, Error> {
        Ok(query.fetch_one_value()?.map(|value| php::from_db(&value)))
    }

    /// `BackendUtility::getRecord()`.
    pub fn get_record(
        &self,
        table: &str,
        uid: &Value,
        fields: Fields<'_>,
        use_delete_clause: bool,
    ) -> Result<Option<Array>, Error> {
        if !self.schema.has(table)
            || !php::can_be_interpreted_as_integer(uid)
            || php::int(uid) > 2147483647
            || php::int(uid) < 1
        {
            return Ok(None);
        }
        let mut query = if use_delete_clause {
            self.query_deleted()
        } else {
            self.query_unrestricted()
        };
        match fields {
            Fields::All => query.select(&["*"]),
            Fields::List(fields) => query.select(fields),
        };
        let parameter = query.create_named_parameter(php::int(uid));
        let condition = query.expr().eq("uid", &parameter);
        query.from(table, None).and_where(condition);
        self.fetch_one(&query)
    }

    /// `getRecord()` of all fields by integer uid, with the deleted restriction.
    pub fn record(&self, table: &str, uid: i64) -> Result<Option<Array>, Error> {
        self.get_record(table, &Value::Int(uid), Fields::All, true)
    }

    /// `getRecord($table, $uid, '*', '', false)`: all fields, deleted records included.
    pub fn record_raw(&self, table: &str, uid: i64) -> Result<Option<Array>, Error> {
        self.get_record(table, &Value::Int(uid), Fields::All, false)
    }

    /// `getRecord()` of some fields by integer uid, with the deleted restriction.
    pub fn record_fields(
        &self,
        table: &str,
        uid: i64,
        fields: &[&str],
    ) -> Result<Option<Array>, Error> {
        self.get_record(table, &Value::Int(uid), Fields::List(fields), true)
    }

    /// `BackendUtility::getTSconfig_pidValue()`: `None` stands for a non-integer result.
    pub fn tsconfig_pid_value(&self, table: &str, uid: &Value, pid: &Value) -> Result<i64, Error> {
        if php::can_be_interpreted_as_integer(pid) {
            let mut value = php::int(pid);
            if value < 0 {
                value = match self.get_record(
                    table,
                    &Value::Int(value.abs()),
                    Fields::List(&["pid"]),
                    true,
                )? {
                    Some(record) => int_at(&record, "pid"),
                    None => -2,
                };
            }
            return Ok(value);
        }
        let mut value = 0;
        if let Some(record) = self.get_record(table, uid, Fields::All, true)? {
            if int_at(&record, "t3ver_oid") > 0 {
                if let Some(live) = self.get_record(
                    table,
                    get(&record, "t3ver_oid").unwrap_or(&Value::Null),
                    Fields::List(&["pid"]),
                    true,
                )? {
                    value = int_at(&live, "pid");
                }
            } else {
                value = int_at(&record, "pid");
            }
        }
        Ok(if value == 0 { -1 } else { value })
    }

    /// `BackendUtility::getRealPageId()`.
    pub fn real_page_id(
        &self,
        table: &str,
        uid: &Value,
        pid: &Value,
    ) -> Result<Option<i64>, Error> {
        if table == "pages" && php::can_be_interpreted_as_integer(uid) {
            return Ok(Some(php::int(uid)));
        }
        let result = self.tsconfig_pid_value(table, uid, pid)?;
        Ok((result != -1 && result != -2).then_some(result))
    }

    /// `BackendUtility::workspaceOL()`; nothing happens in the live workspace.
    pub fn workspace_ol(
        &self,
        table: &str,
        row: &mut Option<Array>,
        workspace: i64,
    ) -> Result<(), Error> {
        if !self.workspaces_loaded
            || row.is_none()
            || !self
                .schema(table)
                .is_some_and(|schema| schema.is_workspace_aware())
            || workspace == 0
        {
            return Ok(());
        }
        let current = row.clone().unwrap_or_default();
        let Some(mut version) =
            self.workspace_version_of_record(workspace, table, int_at(&current, "uid"))?
        else {
            return Ok(());
        };
        let state = int_at(&version, "t3ver_state");
        if state == version_state::MOVE_POINTER {
            version.insert(
                "_ORIG_pid",
                get(&current, "pid").cloned().unwrap_or(Value::Null),
            );
        }
        if state != version_state::NEW_PLACEHOLDER {
            version.insert(
                "_ORIG_uid",
                get(&version, "uid").cloned().unwrap_or(Value::Null),
            );
            version.insert("uid", get(&current, "uid").cloned().unwrap_or(Value::Null));
        }
        *row = Some(version);
        Ok(())
    }

    /// `BackendUtility::getWorkspaceVersionOfRecord()` with all fields.
    pub fn workspace_version_of_record(
        &self,
        workspace: i64,
        table: &str,
        uid: i64,
    ) -> Result<Option<Array>, Error> {
        if workspace == 0
            || !self.workspaces_loaded
            || !self
                .schema(table)
                .is_some_and(|schema| schema.is_workspace_aware())
        {
            return Ok(None);
        }
        let mut query = self.query_deleted();
        let ws = query.create_named_parameter(workspace);
        let uid_parameter = query.create_named_parameter(uid);
        let state = query.create_named_parameter(version_state::NEW_PLACEHOLDER);
        let uid_parameter2 = query.create_named_parameter(uid);
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.eq("t3ver_wsid", &ws),
            expr.or(vec![
                expr.and(vec![
                    expr.eq("uid", &uid_parameter),
                    expr.eq("t3ver_state", &state),
                ]),
                expr.eq("t3ver_oid", &uid_parameter2),
            ]),
        ]);
        query.select(&["*"]).from(table, None).and_where(condition);
        self.fetch_one(&query)
    }

    /// `BackendUtility::getLiveVersionIdOfRecord()`.
    pub fn live_version_id_of_record(
        &self,
        table: &str,
        uid: &Value,
    ) -> Result<Option<i64>, Error> {
        if !self.workspaces_loaded
            || !self
                .schema(table)
                .is_some_and(|schema| schema.is_workspace_aware())
        {
            return Ok(None);
        }
        let Some(record) = self.get_record(
            table,
            uid,
            Fields::List(&["pid", "t3ver_oid", "t3ver_state"]),
            true,
        )?
        else {
            return Ok(None);
        };
        if int_at(&record, "t3ver_oid") > 0 {
            return Ok(Some(int_at(&record, "t3ver_oid")));
        }
        if int_at(&record, "t3ver_state") == version_state::NEW_PLACEHOLDER {
            return Ok(Some(php::int(uid)));
        }
        Ok(None)
    }

    /// `BackendUtility::wsMapId()`.
    pub fn ws_map_id(&self, workspace: i64, table: &str, uid: i64) -> Result<i64, Error> {
        Ok(
            match self.workspace_version_of_record(workspace, table, uid)? {
                Some(version) => int_at(&version, "uid"),
                None => uid,
            },
        )
    }

    /// `LocalizationRepository::getRecordTranslation()`: the translation of a record into a
    /// language, by uid or by record (then on the same page).
    pub fn record_translation(
        &self,
        table: &str,
        uid: i64,
        pid: Option<i64>,
        language: i64,
        workspace: i64,
    ) -> Result<Option<Array>, Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(None);
        };
        let Some(language_capability) = schema.language() else {
            return Ok(None);
        };
        if uid == 0 {
            return Ok(None);
        }
        let mut query = self.query_deleted_workspace(workspace);
        let parent = translation_parent_constraint(&mut query, &language_capability, uid);
        let language_parameter = query.create_named_parameter(language);
        let language_condition = query
            .expr()
            .eq(&language_capability.language_field, &language_parameter);
        query
            .select(&["*"])
            .from(table, None)
            .and_where(parent)
            .and_where(language_condition)
            .set_max_results(1);
        if let Some(pid) = pid {
            let parameter = query.create_named_parameter(pid);
            let condition = query.expr().eq("pid", &parameter);
            query.and_where(condition);
        }
        let mut row = self.fetch_one(&query)?;
        if row.is_none() {
            return Ok(None);
        }
        self.workspace_ol(table, &mut row, workspace)?;
        Ok(row.filter(|row| int_at(row, "t3ver_state") != version_state::DELETE_PLACEHOLDER))
    }

    /// `LocalizationRepository::getPageTranslations()`: translations by language id.
    pub fn page_translations(
        &self,
        page_uid: i64,
        workspace: i64,
    ) -> Result<Vec<(i64, Array)>, Error> {
        if page_uid == 0 {
            return Ok(Vec::new());
        }
        let Some(language) = self.schema("pages").and_then(|schema| schema.language()) else {
            return Ok(Vec::new());
        };
        let mut query = self.query_deleted_workspace(workspace);
        let parameter = query.create_named_parameter(page_uid);
        let condition = query
            .expr()
            .eq(&language.translation_origin_pointer_field, &parameter);
        query
            .select(&["*"])
            .from("pages", None)
            .and_where(condition);
        let mut translations: Vec<(i64, Array)> = Vec::new();
        for row in self.fetch_all(&query)? {
            let mut row = Some(row);
            self.workspace_ol("pages", &mut row, workspace)?;
            if let Some(row) = row
                && int_at(&row, "t3ver_state") != version_state::DELETE_PLACEHOLDER
            {
                let language_id = int_at(&row, &language.language_field);
                match translations.iter_mut().find(|(id, _)| *id == language_id) {
                    Some(entry) => entry.1 = row,
                    None => translations.push((language_id, row)),
                }
            }
        }
        Ok(translations)
    }
}

fn translation_parent_constraint(
    query: &mut QueryBuilder<'_>,
    language: &crate::schema::LanguageCapability,
    uid: i64,
) -> String {
    let uid_parameter = query.create_named_parameter(uid);
    let pointer = query
        .expr()
        .eq(&language.translation_origin_pointer_field, &uid_parameter);
    let Some(source) = &language.translation_source_field else {
        return pointer;
    };
    let zero = query.create_named_parameter(0);
    let expr = query.expr();
    expr.or(vec![
        expr.eq(source, &uid_parameter),
        expr.and(vec![expr.eq(source, &zero), pointer]),
    ])
}
