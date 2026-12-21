//! `FileReference`: a `sys_file_reference` record with the file it points to.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_database::Row;
use typo3_php::{Array, Value};

use crate::file::{File, FileType};
use crate::folder::Folder;
use crate::values::{self, get, string};
use crate::{Error, Fal, class, factory};

#[derive(Debug)]
pub struct FileReference {
    reference: Array,
    original: Rc<File>,
    merged: RefCell<Option<(String, Array)>>,
}

/// `ArrayUtility::mergeRecursiveWithOverrule($original, $overrule, true, true, false)`.
fn merge_recursive_with_overrule(original: &mut Array, overrule: &Array) {
    for (key, value) in overrule.iter() {
        if let Some(Value::Array(existing)) =
            original.get(key).filter(|value| !value.is_null()).cloned()
        {
            if let Value::Array(overrule) = value {
                let mut merged = existing;
                merge_recursive_with_overrule(&mut merged, overrule);
                original.insert(key.clone(), merged);
            }
        } else {
            original.insert(key.clone(), value.clone());
        }
    }
}

impl FileReference {
    /// `new FileReference($fileReferenceData)`.
    pub fn new(fal: &Fal, data: Array) -> Result<Self, Error> {
        if !values::truthy_at(&data, "uid_local") {
            return Err(Error::exception(
                class::INVALID_ARGUMENT,
                1300098528,
                "Incorrect reference to original file given for FileReference.",
            ));
        }
        let original = factory::get_file_object(fal, values::int_at(&data, "uid_local"), None)?;
        Ok(Self {
            reference: data,
            original,
            merged: RefCell::new(None),
        })
    }

    /// `getProperties()`: the reference properties over the properties of the file, values of
    /// the reference win unless they are null.
    pub fn properties(&self, fal: &Fal) -> Result<Array, Error> {
        let context = fal.context_identifier();
        if let Some((cached_context, merged)) = self.merged.borrow().as_ref()
            && !merged.is_empty()
            && *cached_context == context
        {
            return Ok(merged.clone());
        }
        let mut merged = self.reference.clone();
        merge_recursive_with_overrule(&mut merged, &self.original.properties(fal)?);
        let keys: Vec<_> = merged.keys().cloned().collect();
        for key in keys {
            if let Some(value) = self.reference.get(&key).filter(|value| !value.is_null()) {
                merged.insert(key, value.clone());
            }
        }
        *self.merged.borrow_mut() = Some((context, merged.clone()));
        Ok(merged)
    }

    pub fn has_property(&self, fal: &Fal, name: &str) -> Result<bool, Error> {
        Ok(self.properties(fal)?.contains_key(&values::key(name)))
    }

    /// `getProperty()`.
    pub fn property(&self, fal: &Fal, name: &str) -> Result<Value, Error> {
        let properties = self.properties(fal)?;
        match get(&properties, name) {
            Some(value) => Ok(value.clone()),
            None => Err(Error::exception(
                class::INVALID_ARGUMENT,
                1314226805,
                format!("Property \"{name}\" was not found in file reference or original file."),
            )),
        }
    }

    /// `getReferenceProperty()`.
    pub fn reference_property(&self, name: &str) -> Result<Value, Error> {
        match get(&self.reference, name) {
            Some(value) => Ok(value.clone()),
            None => Err(Error::exception(
                class::INVALID_ARGUMENT,
                1360684914,
                format!("Property \"{name}\" of file reference was not found."),
            )),
        }
    }

    pub fn reference_properties(&self) -> Array {
        self.reference.clone()
    }

    pub fn original_file(&self) -> Rc<File> {
        self.original.clone()
    }

    pub fn uid(&self) -> i64 {
        values::int_at(&self.reference, "uid")
    }

    pub fn name(&self) -> String {
        self.original.name()
    }

    pub fn title(&self, fal: &Fal) -> Result<String, Error> {
        Ok(string(&self.property(fal, "title")?))
    }

    pub fn alternative(&self, fal: &Fal) -> Result<String, Error> {
        Ok(string(&self.property(fal, "alternative")?))
    }

    pub fn description(&self, fal: &Fal) -> Result<String, Error> {
        Ok(string(&self.property(fal, "description")?))
    }

    pub fn link(&self) -> String {
        values::string_at(&self.reference, "link")
    }

    pub fn identifier(&self) -> String {
        self.original.identifier()
    }

    pub fn combined_identifier(&self) -> String {
        self.original.combined_identifier()
    }

    pub fn extension(&self) -> String {
        self.original.extension()
    }

    pub fn mime_type(&self, fal: &Fal) -> Result<String, Error> {
        self.original.mime_type(fal)
    }

    pub fn size(&self, fal: &Fal) -> Result<i64, Error> {
        self.original.size(fal)
    }

    pub fn file_type(&self, fal: &Fal) -> Result<FileType, Error> {
        self.original.file_type(fal)
    }

    pub fn is_missing(&self, fal: &Fal) -> Result<bool, Error> {
        Ok(self.original.property(fal, "missing")?.to_bool())
    }

    pub fn public_url(&self, fal: &Fal) -> Result<Option<String>, Error> {
        self.original.public_url(fal)
    }

    pub fn parent_folder(&self, fal: &Fal) -> Result<Folder, Error> {
        self.original.parent_folder(fal)
    }

    /// `delete()`: soft deletes the reference row (with `delete` in the TCA) or removes it.
    pub fn delete(&self, fal: &Fal) -> Result<bool, Error> {
        if !self.reference.is_empty() {
            return Err(Error::unsupported(
                "deleting file references (the reference index of the referencing record)",
            ));
        }
        let mut identifiers = Row::new();
        identifiers.insert("uid".into(), self.uid().into());
        let affected = match fal.tca.soft_delete_field("sys_file_reference") {
            Some(field) => {
                let mut data = Row::new();
                data.insert(field, 1.into());
                fal.connection
                    .update("sys_file_reference", &data, &identifiers)?
            }
            None => fal.connection.delete("sys_file_reference", &identifiers)?,
        };
        if affected == 1 {
            return Err(Error::unsupported(
                "updating the reference index after deleting a file reference",
            ));
        }
        Ok(affected == 1)
    }
}
