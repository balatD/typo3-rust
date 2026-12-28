//! `DatabaseStorageAdapter` with the queries of `FormDefinitionRepository`: records of the table
//! "form_definition", identified by their uid.

use std::sync::atomic::{AtomicU64, Ordering};

use typo3_authentication::row_to_array;
use typo3_database::{QueryBuilder, Restrictions, Value as DbValue};
use typo3_extbase::Result;
use typo3_fluid_typo3::context::Request;
use typo3_fluid_typo3::php::{json_to_value, to_int, value_to_string};
use typo3_php::{Array, Value};

use super::{
    DatabasePermissionChecker, StorageAdapter, persistence_error, restore, storage_locations,
    write_database,
};
use crate::Forms;
use crate::array::isset;
use crate::data::{FormData, FormMetadata, SearchCriteria};

/// `FormDefinitionRepository::TABLE_NAME`.
pub const TABLE: &str = "form_definition";

pub struct DatabaseStorage<'a> {
    pub(crate) forms: &'a Forms<'a>,
}

/// `MathUtility::canBeInterpretedAsInteger()` of a string.
pub(crate) fn is_integer(text: &str) -> bool {
    to_int(&text.into()).to_string() == text
}

impl DatabaseStorage<'_> {
    pub fn permissions(&self) -> DatabasePermissionChecker<'_> {
        DatabasePermissionChecker { forms: self.forms }
    }

    fn query<T>(&self, query: impl FnOnce(&mut QueryBuilder<'_>) -> Result<T>) -> Result<T> {
        let services = self.forms.extbase.services();
        let (connection, tca) = (services.connection(), services.tca());
        let restrictions = Restrictions::default_container(services.globals().sim_access_time);
        query(&mut QueryBuilder::new(&connection, &tca, restrictions))
    }

    /// `findByUid()`.
    pub fn find_by_uid(&self, uid: i64) -> Result<Option<Array>> {
        let row = self.query(|query| {
            let uid = query.create_named_parameter(uid);
            let condition = query.expr().eq("uid", uid);
            query.select(&["*"]).from(TABLE, None).and_where(condition);
            Ok(query.fetch_one()?)
        })?;
        Ok(row.map(|row| row_to_array(&row)))
    }

    /// `findAllForListing()`.
    fn find_all_for_listing(&self, criteria: &SearchCriteria) -> Result<Vec<Array>> {
        let rows = self.query(|query| {
            query
                .select(&["uid", "pid", "identifier", "label"])
                .from(TABLE, None);
            if let Some(term) = criteria.term() {
                let term = format!("%{}%", query.connection().escape_like_wildcards(term));
                let terms = [
                    query.create_named_parameter(term.as_str()),
                    query.create_named_parameter(term.as_str()),
                ];
                let expr = query.expr();
                query.and_where(expr.or(vec![
                    expr.like("identifier", &terms[0]),
                    expr.like("label", &terms[1]),
                ]));
            }
            if let Some(limit) = criteria.limit.and_then(|limit| u64::try_from(limit).ok())
                && limit > 0
            {
                query.set_max_results(limit);
            }
            Ok(query.fetch_all()?)
        })?;
        Ok(rows.iter().map(row_to_array).collect())
    }

    /// `extractUidFromIdentifier()`.
    pub(super) fn uid(&self, identifier: &str) -> Result<i64> {
        if is_integer(identifier) {
            return Ok(to_int(&identifier.into()));
        }
        Err(persistence_error(
            1767199428,
            format!("Invalid database identifier \"{identifier}\". Expected numeric UID."),
        ))
    }

    /// `getStorageLocationLabel()`; there is no `$GLOBALS['LANG']` in the frontend.
    fn storage_location_label(&self) -> Result<String> {
        let services = self.forms.extbase.services();
        if services.request().is_frontend() {
            return Ok("Database".into());
        }
        let fluid = services.fluid();
        let label = format!(
            "LLL:EXT:form/Resources/Private/Language/Database.xlf:{}",
            self.label()
        );
        let label = fluid.services().backend_language_service().sl(&label)?;
        Ok(match typo3_fluid_typo3::php::php_empty(&label) {
            true => "Database".into(),
            false => label,
        })
    }
}

impl StorageAdapter for DatabaseStorage<'_> {
    fn type_identifier(&self) -> &str {
        "database"
    }

    fn label(&self) -> &str {
        "formManager.storage.database.label"
    }

    fn description(&self) -> &str {
        "formManager.storage.database.description"
    }

    fn icon_identifier(&self) -> &str {
        "content-database"
    }

    fn priority(&self) -> i64 {
        100
    }

    fn supports(&self, identifier: &str) -> bool {
        identifier.starts_with("NEW") || is_integer(identifier)
    }

    fn form_manager_options(&self) -> Result<Array> {
        if !self.is_accessible()? {
            return Ok(Array::new());
        }
        Ok(storage_locations(
            &["value", "label"],
            vec![["0".into(), self.storage_location_label()?]],
        ))
    }

    fn is_accessible(&self) -> Result<bool> {
        self.permissions().has_write_permission(0)
    }

    fn read(&self, identifier: &str, request: Option<&Request>) -> Result<FormData> {
        let uid = self.uid(identifier)?;
        let record = self.find_by_uid(uid)?.ok_or_else(|| {
            persistence_error(
                1767199422,
                format!("The form with uid \"{uid}\" could not be loaded."),
            )
        })?;
        if !request.is_some_and(Request::is_frontend) {
            self.permissions()
                .assert_read_access_for_record(uid, &record)?;
        }
        let json = isset(&record, "configuration").map(value_to_string);
        let json = json.transpose()?.unwrap_or_default();
        let definition: serde_json::Value = serde_json::from_str(&json).map_err(|_| {
            persistence_error(
                1767199423,
                format!("The form definition for uid \"{uid}\" is invalid: Syntax error"),
            )
        })?;
        let Value::Array(definition) = json_to_value(&definition) else {
            return Err(persistence_error(
                1767199444,
                format!("The form definition for uid \"{uid}\" is invalid."),
            ));
        };
        let mut definition = restore(&definition);
        let form_identifier = record.get(&"identifier".into()).cloned();
        definition.insert("identifier", form_identifier.unwrap_or(Value::Null));
        FormData::from_array(&definition)
    }

    fn write(
        &self,
        identifier: &str,
        data: &FormData,
        storage_location: Option<i64>,
    ) -> Result<String> {
        write_database::write(self, identifier, data, storage_location)
    }

    fn delete(&self, identifier: &str) -> Result<()> {
        write_database::delete(self, identifier)
    }

    fn exists(&self, identifier: &str) -> Result<bool> {
        if identifier.starts_with("NEW") {
            return Ok(false);
        }
        match self.find_by_uid(self.uid(identifier)?)? {
            Some(record) => {
                let page = isset(&record, "pid").map_or(-1, to_int);
                self.permissions().has_read_permission(page)
            }
            None => Ok(false),
        }
    }

    fn exists_by_form_identifier(&self, form_identifier: &str) -> Result<bool> {
        self.query(|query| {
            let identifier = query.create_named_parameter(form_identifier);
            let condition = query.expr().eq("identifier", identifier);
            query.count("uid").from(TABLE, None).and_where(condition);
            Ok(matches!(query.fetch_one_value()?, Some(DbValue::Int(count)) if count > 0))
        })
    }

    fn find_all(&self, criteria: &SearchCriteria) -> Result<Vec<FormMetadata>> {
        let mut forms = Vec::new();
        for row in self.find_all_for_listing(criteria)? {
            let Some(uid) = isset(&row, "uid").map(to_int) else {
                continue;
            };
            let page = isset(&row, "pid").map_or(0, to_int);
            if !self.permissions().has_read_permission(page)? {
                continue;
            }
            let text = |name| isset(&row, name).map(value_to_string).transpose();
            let identifier = text("identifier")?.unwrap_or_default();
            let name = text("label")?.unwrap_or_else(|| identifier.clone());
            let is_writable = self.permissions().has_write_permission(page)?;
            forms.push(FormMetadata {
                read_only: !is_writable,
                removable: is_writable,
                storage_location: Some(self.storage_location_label()?),
                ..FormMetadata::new(&identifier, &name, &uid.to_string())
            });
        }
        Ok(forms)
    }

    fn unique_persistence_identifier(&self, _: &str, _: &str) -> Result<String> {
        // StringUtility::getUniqueId(): 13 hexadecimal and 9 decimal digits
        static UNIQUE: AtomicU64 = AtomicU64::new(0);
        let number = UNIQUE.fetch_add(1, Ordering::Relaxed) + 1;
        let now = self.forms.extbase.services().now();
        Ok(format!("NEW{:013x}{number:09}", now * 1_000_000))
    }

    fn is_allowed_storage_location(&self, location: &str) -> Result<bool> {
        Ok(is_integer(location) && to_int(&location.into()) == 0)
    }

    fn is_allowed_persistence_identifier(&self, identifier: &str) -> Result<bool> {
        if identifier.starts_with("NEW") {
            return Ok(true);
        }
        if !is_integer(identifier) || !self.is_accessible()? {
            return Ok(false);
        }
        Ok(self.find_by_uid(to_int(&identifier.into()))?.is_some())
    }
}
