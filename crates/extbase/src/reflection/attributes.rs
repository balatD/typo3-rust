//! `TYPO3\CMS\Extbase\Attribute`: the attributes of properties, actions and their parameters.

use std::fmt;
use std::rc::Rc;

use typo3_php::{Array, Value, string};
use typo3_resource::DuplicationBehavior;

use crate::validation::{CONSTRAINT_DECORATING_VALIDATOR, Constraint};

/// `#[Validate]` as `ClassSchema` reports it, or a constraint of symfony/validator.
#[derive(Clone)]
pub struct ValidatorDefinition {
    /// The validator as declared, e.g. "NotEmpty" or a class name.
    pub name: String,
    pub options: Array,
    pub class_name: String,
    pub constraint: Option<Rc<dyn Constraint>>,
}

impl fmt::Debug for ValidatorDefinition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidatorDefinition")
            .field("class_name", &self.class_name)
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl ValidatorDefinition {
    pub fn new(name: &str, options: Array) -> Self {
        Self {
            name: name.to_owned(),
            options,
            class_name: validator_class_name(name),
            constraint: None,
        }
    }

    /// A constraint of symfony/validator, checked by `ConstraintDecoratingValidator`.
    pub fn constraint(constraint: Rc<dyn Constraint>) -> Self {
        Self {
            name: String::new(),
            options: Array::new(),
            class_name: CONSTRAINT_DECORATING_VALIDATOR.to_owned(),
            constraint: Some(constraint),
        }
    }
}

/// `ValidatorClassNameResolver::resolve()`. Whether the class exists shows when the validator is
/// created.
pub(crate) fn validator_class_name(identifier: &str) -> String {
    let identifier = identifier.trim_start_matches('\\');
    let mut class = if identifier.contains('\\') {
        identifier.to_owned()
    } else {
        let name = match identifier {
            "int" => "Integer".to_owned(),
            "bool" => "Boolean".to_owned(),
            "double" => "Float".to_owned(),
            "numeric" => "Number".to_owned(),
            _ => ucfirst(identifier),
        };
        format!("TYPO3\\CMS\\Extbase\\Validation\\Validator\\{name}")
    };
    if !class.ends_with("Validator") {
        class.push_str("Validator");
    }
    class
}

/// `ucfirst()` of a PHP identifier.
pub(crate) fn ucfirst(name: &str) -> String {
    String::from_utf8_lossy(&string::ucfirst(name.as_bytes())).into_owned()
}

/// `#[FileUpload]` of a property.
#[derive(Debug, Clone)]
pub struct FileUpload {
    pub validation: Array,
    pub upload_folder: String,
    pub add_random_suffix: bool,
    pub create_upload_folder_if_not_exist: bool,
    pub duplication_behavior: DuplicationBehavior,
}

impl FileUpload {
    /// The attribute with the defaults of its constructor.
    pub fn new(validation: Array) -> Self {
        Self {
            validation,
            upload_folder: String::new(),
            add_random_suffix: true,
            create_upload_folder_if_not_exist: true,
            duplication_behavior: DuplicationBehavior::Replace,
        }
    }
}

/// The callback of `#[Authorize]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorizeCallback {
    /// A method of the controller.
    Method(String),
    /// `[Class::class, 'method']`.
    Class(String, String),
}

/// `#[Authorize]` of an action.
#[derive(Debug, Clone, Default)]
pub struct Authorize {
    pub callback: Option<AuthorizeCallback>,
    pub require_login: bool,
    /// Uids or titles of frontend user groups.
    pub require_groups: Vec<Value>,
}

/// `#[RateLimit]` of an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateLimit {
    pub limit: i64,
    pub interval: String,
    pub policy: String,
    pub message: String,
}

impl Default for RateLimit {
    fn default() -> Self {
        Self {
            limit: 5,
            interval: "15 minutes".into(),
            policy: "sliding_window".into(),
            message: String::new(),
        }
    }
}
