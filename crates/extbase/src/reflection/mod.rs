//! `TYPO3\CMS\Extbase\Reflection`: class schemas, declared instead of reflected.

mod attributes;
mod class_schema;
mod inflector;
mod object_access;
mod types;

pub use attributes::{Authorize, AuthorizeCallback, FileUpload, RateLimit, ValidatorDefinition};
pub(crate) use attributes::{ucfirst, validator_class_name};
pub use class_schema::{ClassSchema, Method, MethodBody, Parameter, Property, Visibility};
pub use object_access::ObjectAccess;
pub(crate) use types::value_name;
pub use types::{Builtin, Collection, Type, Types};
