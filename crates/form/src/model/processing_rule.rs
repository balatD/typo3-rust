//! `ProcessingRule`: converts and validates the submitted value of an element.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_extbase::error::ErrorResult;
use typo3_extbase::persistence::ObjectStorage;
use typo3_extbase::property::PropertyMappingConfiguration;
use typo3_extbase::validation::ConfiguredValidator;
use typo3_extbase::{Extbase, Result};
use typo3_php::Value;

use crate::upload::UploadedFileReferenceConverter;
use crate::validation::validates_each_file;

pub struct ProcessingRule {
    pub data_type: RefCell<Option<String>>,
    pub configuration: RefCell<PropertyMappingConfiguration>,
    pub validators: RefCell<Vec<ConfiguredValidator>>,
    /// Of an element for uploads.
    pub(crate) uploads: RefCell<Option<Rc<UploadedFileReferenceConverter>>>,
    messages: Rc<ErrorResult>,
}

impl Default for ProcessingRule {
    fn default() -> Self {
        Self {
            data_type: RefCell::default(),
            configuration: RefCell::default(),
            validators: RefCell::default(),
            uploads: RefCell::default(),
            messages: ErrorResult::new(),
        }
    }
}

impl ProcessingRule {
    pub fn add_validator(&self, validator: ConfiguredValidator) {
        self.validators.borrow_mut().push(validator);
    }

    pub fn has_validator(&self, class: &str) -> bool {
        let validators = self.validators.borrow();
        validators
            .iter()
            .any(|validator| validator.class_name == class)
    }

    /// `getProcessingMessages()`.
    pub fn messages(&self) -> Rc<ErrorResult> {
        self.messages.clone()
    }

    /// `process()`: the converted value; what is wrong with it is in the messages.
    pub fn process(&self, value: &Value, extbase: &Extbase) -> Result<Value> {
        let mut value = value.clone();
        let mut messages = ErrorResult::new();
        if let Some(data_type) = &*self.data_type.borrow() {
            let mapper = extbase.property_mapper();
            let configuration = self.configuration.borrow();
            value = mapper.convert(&value, data_type, Some(&configuration))?;
            messages = mapper.messages();
            mapper.reset_messages();
        }
        if messages.has_errors() {
            self.messages.merge(&messages);
            return Ok(value);
        }
        let storage = ObjectStorage::from_value(&value);
        for validator in self.validators.borrow().iter() {
            let targets = match &storage {
                Some(files) if validates_each_file(&validator.class_name) => files.to_vec()?,
                _ => vec![value.clone()],
            };
            for target in targets {
                messages.merge(&*validator.validate(&target, extbase)?);
            }
        }
        self.messages.merge(&messages);
        Ok(value)
    }
}
