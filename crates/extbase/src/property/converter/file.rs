//! `FileConverter`, `FileReferenceConverter` and `FolderConverter`.

use typo3_fluid_typo3::resource::{self, FILE_CLASS, FILE_REFERENCE_CLASS, FOLDER_CLASS, Resource};
use typo3_php::operators::to_int;
use typo3_php::{Array, Value, Warnings};
use typo3_resource::factory::{self, FileOrFolder};
use typo3_resource::{AnyFile, Fal};

use crate::domain::{FILE, FILE_REFERENCE, FOLDER};
use crate::domain_object;
use crate::property::{Converted, PropertyMappingConfiguration, TypeConverter};
use crate::{Error, Extbase, Result};

pub(super) enum FileConverter {
    File,
    FileReference,
    Folder,
}

impl FileConverter {
    /// `getOriginalResource()`.
    fn original_resource(&self, fal: &Fal, source: &Value) -> Result<Option<Resource>> {
        let identifier = || -> Result<String> {
            Ok(String::from_utf8_lossy(&domain_object::string(source)?).into_owned())
        };
        Ok(match self {
            FileConverter::File => factory::retrieve_file_or_folder_object(fal, &identifier()?)?
                .map(|found| match found {
                    FileOrFolder::File(AnyFile::File(file)) => Resource::File(file),
                    FileOrFolder::File(AnyFile::Processed(file)) => Resource::Processed(file),
                    FileOrFolder::Folder(folder) => Resource::Folder(folder),
                }),
            FileConverter::FileReference => {
                let uid = to_int(source, &mut Warnings(&mut Vec::new()));
                let reference = factory::get_file_reference_object(fal, uid, None, false)?;
                Some(Resource::Reference(reference))
            }
            FileConverter::Folder => Some(Resource::Folder(
                factory::get_folder_object_from_combined_identifier(fal, &identifier()?)?,
            )),
        })
    }

    fn expected_class(&self) -> &'static str {
        match self {
            FileConverter::File => FILE_CLASS,
            FileConverter::FileReference => FILE_REFERENCE_CLASS,
            FileConverter::Folder => FOLDER_CLASS,
        }
    }
}

impl TypeConverter for FileConverter {
    fn source_types(&self) -> &[&str] {
        match self {
            FileConverter::File => &["integer", "string"],
            FileConverter::FileReference => &["integer"],
            FileConverter::Folder => &["string"],
        }
    }

    fn target_type(&self) -> &str {
        match self {
            FileConverter::File => FILE,
            FileConverter::FileReference => FILE_REFERENCE,
            FileConverter::Folder => FOLDER,
        }
    }

    fn priority(&self) -> i64 {
        10
    }

    fn convert_from(
        &self,
        source: &Value,
        target_type: &str,
        _: &Array,
        _: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<Converted> {
        let files = extbase.services().files()?;
        let found = self.original_resource(&files.fal(), source)?;
        let expected = self.expected_class();
        let resource = match found {
            Some(resource) if resource.class_name() == expected => resource,
            other => {
                return Err(Error::new(
                    "TYPO3\\CMS\\Extbase\\Property\\Exception",
                    1342895975,
                    format!(
                        "Expected object of type \"{expected}\" but got {}",
                        other.map_or("null", |resource| resource.class_name())
                    ),
                ));
            }
        };
        let object = extbase.create(
            &super::object::class_name(target_type, extbase)?,
            Vec::new(),
        )?;
        object.call(
            "setOriginalResource",
            vec![resource::value(resource, files.clone())],
        )?;
        Ok(Converted::Value(object.to_value()))
    }
}
