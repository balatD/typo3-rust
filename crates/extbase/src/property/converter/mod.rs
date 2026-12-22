//! `TypeConverter\*`: the converters of Extbase with their registration in
//! `Configuration/Services.yaml`.

mod country;
mod date_time;
mod file;
mod object;
mod scalar;

use std::rc::Rc;

pub(crate) use country::COUNTRY;
pub(super) use object::class_name;
pub use object::{ObjectLoader, PersistentObjectConverter};

use super::TypeConverter;

/// The name of a converter of Extbase.
macro_rules! class {
    ($name:literal) => {
        concat!("TYPO3\\CMS\\Extbase\\Property\\TypeConverter\\", $name)
    };
}

pub const ARRAY_CONVERTER: &str = class!("ArrayConverter");
pub const COUNTRY_CONVERTER: &str = class!("CountryConverter");
pub const DATE_TIME_CONVERTER: &str = class!("DateTimeConverter");
pub const FLOAT_CONVERTER: &str = class!("FloatConverter");
pub const OBJECT_CONVERTER: &str = class!("ObjectConverter");
pub const PERSISTENT_OBJECT_CONVERTER: &str = class!("PersistentObjectConverter");
const ABSTRACT_TYPE_CONVERTER: &str = class!("AbstractTypeConverter");
const FILE_FOLDER_CONVERTER: &str = class!("AbstractFileFolderConverter");

/// `PersistentObjectConverter::CONFIGURATION_MODIFICATION_ALLOWED`.
pub const MODIFICATION_ALLOWED: &str = "1";
/// `PersistentObjectConverter::CONFIGURATION_CREATION_ALLOWED`.
pub const CREATION_ALLOWED: &str = "2";
/// `ObjectConverter::CONFIGURATION_TARGET_TYPE`.
pub const TARGET_TYPE: &str = "3";
/// `ObjectConverter::CONFIGURATION_OVERRIDE_TARGET_TYPE_ALLOWED`.
pub const OVERRIDE_TARGET_TYPE_ALLOWED: &str = "4";

/// All converters by class name.
pub(super) fn all() -> Vec<(&'static str, Rc<dyn TypeConverter>)> {
    vec![
        (ARRAY_CONVERTER, Rc::new(scalar::ArrayConverter)),
        (
            class!("BooleanConverter"),
            Rc::new(scalar::BooleanConverter),
        ),
        (COUNTRY_CONVERTER, Rc::new(country::CountryConverter)),
        (DATE_TIME_CONVERTER, Rc::new(date_time::DateTimeConverter)),
        (class!("EnumConverter"), Rc::new(scalar::EnumConverter)),
        (class!("FileConverter"), Rc::new(file::FileConverter::File)),
        (
            class!("FileReferenceConverter"),
            Rc::new(file::FileConverter::FileReference),
        ),
        (FLOAT_CONVERTER, Rc::new(scalar::FloatConverter)),
        (
            class!("FolderConverter"),
            Rc::new(file::FileConverter::Folder),
        ),
        (
            class!("IntegerConverter"),
            Rc::new(scalar::IntegerConverter),
        ),
        (OBJECT_CONVERTER, Rc::new(object::ObjectConverter)),
        (
            class!("ObjectStorageConverter"),
            Rc::new(object::ObjectStorageConverter),
        ),
        (
            PERSISTENT_OBJECT_CONVERTER,
            Rc::new(PersistentObjectConverter::default()),
        ),
        (class!("StringConverter"), Rc::new(scalar::StringConverter)),
    ]
}

/// `PropertyMappingConfiguration::getTypeConvertersWithParentClasses()`.
pub(super) fn converter_with_parents(converter: &str) -> Vec<&str> {
    match converter {
        PERSISTENT_OBJECT_CONVERTER => {
            vec![OBJECT_CONVERTER, ABSTRACT_TYPE_CONVERTER, converter]
        }
        class!("FileConverter") | class!("FileReferenceConverter") | class!("FolderConverter") => {
            vec![FILE_FOLDER_CONVERTER, ABSTRACT_TYPE_CONVERTER, converter]
        }
        _ if all().iter().any(|(class, _)| *class == converter) => {
            vec![ABSTRACT_TYPE_CONVERTER, converter]
        }
        _ => vec![converter],
    }
}
