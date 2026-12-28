//! `FormPersistenceManager`: form definitions from all storages, with listeners and the
//! overrides of TypoScript.

use typo3_database::{QueryBuilder, Restrictions};
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::context::Request;
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_page_renderer::util::merge_recursive_with_overrule;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::Forms;
use crate::array::isset;
use crate::class;
use crate::configuration::resolve_typoscript;
use crate::data::{FormData, FormMetadata, SearchCriteria};
use crate::event::AfterFormDefinitionLoadedEvent;
use crate::storage::{
    DatabaseStorage, ExtensionStorage, FileMountStorage, StorageAdapter, TABLE, caught, is_integer,
    persistence_error,
};

pub struct FormPersistenceManager<'a> {
    pub(crate) forms: &'a Forms<'a>,
}

impl<'a> FormPersistenceManager<'a> {
    /// `StorageAdapterFactory::getAllAdapters()`, by descending priority.
    pub fn storages(&self) -> Vec<Box<dyn StorageAdapter + 'a>> {
        let forms = self.forms;
        let mut storages: Vec<Box<dyn StorageAdapter + 'a>> = vec![
            Box::new(DatabaseStorage { forms }),
            Box::new(ExtensionStorage { forms }),
            Box::new(FileMountStorage { forms }),
        ];
        storages.sort_by_key(|storage| -storage.priority());
        storages
    }

    /// `getAdapterForIdentifier()`.
    pub fn storage_for(&self, identifier: &str) -> Result<Box<dyn StorageAdapter + 'a>> {
        let mut storages = self.storages();
        if let Some(position) = storages.iter().position(|s| s.supports(identifier)) {
            return Ok(storages.swap_remove(position));
        }
        Err(Error::new(
            "RuntimeException",
            1731672000,
            format!(
                "No storage adapter found that can handle identifier \"{identifier}\". Registered adapters: {}",
                types(&storages)
            ),
        ))
    }

    /// `getAdapterByType()`.
    pub fn storage_by_type(&self, r#type: &str) -> Result<Box<dyn StorageAdapter + 'a>> {
        let mut storages = self.storages();
        if let Some(position) = storages.iter().position(|s| s.type_identifier() == r#type) {
            return Ok(storages.swap_remove(position));
        }
        Err(Error::new(
            "InvalidArgumentException",
            1731672002,
            format!(
                "No storage adapter found with type identifier \"{type}\". Available types: {}",
                types(&storages)
            ),
        ))
    }

    /// `load()`. A form that cannot be read is one with "invalid" and the message as label.
    pub fn load(
        &self,
        identifier: &str,
        typoscript_settings: Option<&Array>,
        request: Option<&Request>,
    ) -> Result<Array> {
        let definition = match self.read(identifier, request) {
            Ok(definition) => definition,
            Err(error) => {
                let entries: [(&str, Value); 4] = [
                    ("type", "Form".into()),
                    ("identifier", identifier.into()),
                    ("label", caught(error)?.into()),
                    ("invalid", true.into()),
                ];
                entries.into_iter().collect()
            }
        };
        let event = self
            .forms
            .extbase
            .dispatch(|| AfterFormDefinitionLoadedEvent {
                form_definition: definition.clone(),
                persistence_identifier: identifier.to_owned(),
                cache_key: format!(
                    "ext-form-load-{}",
                    typo3_fluid::template_paths::xxh3(identifier.as_bytes())
                ),
            })?;
        let mut definition = event.map_or(definition, |event| event.form_definition);

        let form_identifier = isset(&definition, "identifier").map(value_to_string);
        let form_identifier = form_identifier.transpose()?.unwrap_or_default();
        let overrides = typoscript_settings
            .and_then(|settings| settings.at(&["formDefinitionOverrides", &form_identifier]));
        if request.is_some()
            && let Some(Value::Array(overrides)) = overrides
            && !overrides.is_empty()
        {
            let overrides = resolve_typoscript(&self.forms.extbase, overrides)?;
            merge_recursive_with_overrule(&mut definition, &overrides);
        }
        Ok(definition)
    }

    fn read(&self, identifier: &str, request: Option<&Request>) -> Result<Array> {
        if typo3_fluid_typo3::php::php_empty(identifier) {
            return Err(Error::new(
                "InvalidArgumentException",
                1764502814,
                "Identifier cannot be empty",
            ));
        }
        let storage = self.storage_for(identifier)?;
        Ok(storage.read(identifier, request)?.to_array())
    }

    /// `listForms()`; storages that fail are left out. The original also takes the settings for the
    /// order, which the criteria always have.
    pub fn list_forms(&self, criteria: &SearchCriteria) -> Result<Vec<FormMetadata>> {
        let mut forms = Vec::new();
        for storage in self.storages() {
            match storage.find_all(criteria) {
                Ok(found) => forms.extend(found.into_iter().map(|form| FormMetadata {
                    storage_type: Some(storage.type_identifier().to_owned()),
                    ..form
                })),
                Err(error) => drop(caught(error)?),
            }
        }
        let identifiers: Vec<String> = forms.iter().map(|form| form.identifier.clone()).collect();
        let by_file = self.references("ref_uid", None)?;
        let by_identifier = self.references("ref_string", None)?;
        let by_record = self.references("ref_uid", Some(TABLE))?;
        let count = |references: &Array, key: &str| isset(references, key).map(to_int);
        for form in &mut forms {
            let same = identifiers.iter().filter(|name| **name == form.identifier);
            form.duplicate_identifier = same.count() > 1;
            let identifier = form.persistence_identifier.as_deref().unwrap_or_default();
            let file = form.file_uid.map(|uid| uid.to_string());
            form.reference_count = file
                .and_then(|uid| count(&by_file, &uid))
                .or_else(|| count(&by_record, identifier))
                .or_else(|| count(&by_identifier, identifier))
                .unwrap_or(0);
        }
        let direction = match criteria.order_direction() {
            "asc" => 1,
            _ => -1,
        };
        Ok(typo3_php::sort::stable_sort(&forms, &mut |a, b| {
            a.compare(b, criteria.order_field()) * direction
        }))
    }

    /// `hasForms()`.
    pub fn has_forms(&self) -> Result<bool> {
        let criteria = SearchCriteria::new(None, None, None, Some(1));
        for storage in self.storages() {
            match storage.find_all(&criteria) {
                Ok(forms) if !forms.is_empty() => return Ok(true),
                Ok(_) => {}
                Err(error) => drop(caught(error)?),
            }
        }
        Ok(false)
    }

    /// `save()`: the identifier of the stored form.
    pub fn save(
        &self,
        identifier: &str,
        definition: &Array,
        storage_location: Option<&str>,
    ) -> Result<String> {
        if !self.is_allowed_persistence_identifier(identifier)? {
            return Err(persistence_error(
                1477680881,
                format!("Save to path \"{identifier}\" is not allowed."),
            ));
        }
        let storage = self.storage_for(identifier)?;
        let location = storage_location.filter(|location| is_integer(location));
        let location = location.map(|location| to_int(&location.into()));
        storage.write(identifier, &FormData::from_array(definition)?, location)
    }

    /// `delete()`.
    pub fn delete(&self, identifier: &str) -> Result<()> {
        let storage = self.storage_for(identifier)?;
        if !storage.exists(identifier)? {
            return Err(persistence_error(
                1472239535,
                format!("The form \"{identifier}\" does not exist."),
            ));
        }
        storage.delete(identifier)
    }

    /// `getUniquePersistenceIdentifier()`.
    pub fn unique_persistence_identifier(
        &self,
        r#type: &str,
        form_identifier: &str,
        location: &str,
    ) -> Result<String> {
        let storage = self.storage_by_type(r#type)?;
        storage.unique_persistence_identifier(form_identifier, location)
    }

    /// `getUniqueIdentifier()`: an identifier no form of any storage has.
    pub fn unique_identifier(&self, identifier: &str) -> Result<String> {
        let now = self.forms.extbase.services().now();
        let numbers = (1..100).chain([now]).map(|number| format!("_{number}"));
        for number in std::iter::once(String::new()).chain(numbers) {
            let candidate = format!("{identifier}{number}");
            if !self.is_used(&candidate)? {
                return Ok(candidate);
            }
        }
        Err(Error::new(
            class!("Mvc\\Persistence\\Exception\\NoUniqueIdentifierException"),
            1477688567,
            format!(
                "Could not find a unique identifier for form identifier \"{identifier}_{now}\" after 100 attempts"
            ),
        ))
    }

    /// `checkForDuplicateIdentifier()`.
    fn is_used(&self, form_identifier: &str) -> Result<bool> {
        for storage in self.storages() {
            if or_false(storage.exists_by_form_identifier(form_identifier))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `isAllowedStorageLocation()`.
    pub fn is_allowed_storage_location(&self, location: &str) -> Result<bool> {
        let storage = self.storage_for(location);
        or_false(storage.and_then(|storage| storage.is_allowed_storage_location(location)))
    }

    /// `isAllowedPersistenceIdentifier()`.
    pub fn is_allowed_persistence_identifier(&self, identifier: &str) -> Result<bool> {
        let storage = self.storage_for(identifier);
        or_false(storage.and_then(|storage| storage.is_allowed_persistence_identifier(identifier)))
    }

    /// `getAccessibleStorageAdapters()`.
    pub fn accessible_storage_adapters(&self) -> Result<Array> {
        let mut adapters = Array::new();
        for storage in self.storages() {
            if !storage.is_accessible()? {
                continue;
            }
            let entries: [(&str, Value); 5] = [
                ("typeIdentifier", storage.type_identifier().into()),
                ("label", storage.label().into()),
                ("description", storage.description().into()),
                ("iconIdentifier", storage.icon_identifier().into()),
                ("options", storage.form_manager_options()?.into()),
            ];
            adapters.push(entries.into_iter().collect::<Array>());
        }
        Ok(adapters)
    }

    /// `DatabaseService::getAllReferencesFor…()`: the number of references by `column`.
    fn references(&self, column: &str, table: Option<&str>) -> Result<Array> {
        let services = self.forms.extbase.services();
        let (connection, tca) = (services.connection(), services.tca());
        let restrictions = Restrictions::default_container(services.globals().sim_access_time);
        let mut query = QueryBuilder::new(&connection, &tca, restrictions);
        let key = query.create_named_parameter("formPersistenceIdentifier");
        let expr = query.expr();
        let mut conditions = vec![expr.eq("softref_key", key)];
        if let Some(table) = table {
            let table = query.create_named_parameter(table);
            conditions.push(expr.eq("ref_table", table));
        }
        conditions.push(if column == "ref_string" {
            let empty = query.create_named_parameter("");
            expr.neq(column, empty)
        } else {
            let zero = query.create_named_parameter(0);
            expr.gt(column, zero)
        });
        query
            .select(&[&format!("{column} AS identifier")])
            .from("sys_refindex", None)
            .group_by(&[column]);
        let items = expr.count(column, Some("items"));
        let mut parts = query.select_parts().to_vec();
        parts.push(items);
        query.select_literal(parts);
        for condition in conditions {
            query.and_where(condition);
        }
        let mut references = Array::new();
        for row in query.fetch_all()? {
            let row = typo3_authentication::row_to_array(&row);
            let identifier = isset(&row, "identifier").map(value_to_string);
            let items = isset(&row, "items").map_or(0, to_int);
            references.insert(identifier.transpose()?.unwrap_or_default(), items);
        }
        Ok(references)
    }
}

fn types(storages: &[Box<dyn StorageAdapter + '_>]) -> String {
    let types: Vec<&str> = storages.iter().map(|s| s.type_identifier()).collect();
    types.join(", ")
}

/// `catch (\Exception) { return false; }`
fn or_false(result: Result<bool>) -> Result<bool> {
    result.or_else(|error| caught(error).map(|_| false))
}
