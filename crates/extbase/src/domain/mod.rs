//! `TYPO3\CMS\Extbase\Domain\Model`: the models Extbase brings itself.

mod country;

use typo3_fluid_typo3::resource::{Resource, fluid_error};
use typo3_php::Value;
use typo3_resource::factory;

pub use country::{COUNTRY, Country};

use crate::domain_object::DomainObject;
use crate::persistence::LazyLoadingProxy;
use crate::reflection::{ClassSchema, Method, Parameter, Property, Type};
use crate::{Error, Extension, Result};

pub const CATEGORY: &str = "TYPO3\\CMS\\Extbase\\Domain\\Model\\Category";
pub const FILE: &str = "TYPO3\\CMS\\Extbase\\Domain\\Model\\File";
pub const FILE_REFERENCE: &str = "TYPO3\\CMS\\Extbase\\Domain\\Model\\FileReference";
pub const FOLDER: &str = "TYPO3\\CMS\\Extbase\\Domain\\Model\\Folder";

fn category() -> ClassSchema {
    ClassSchema::entity(CATEGORY)
        .property(
            Property::new("title", Type::string())
                .default("")
                .validate("NotEmpty"),
        )
        .property(Property::new("description", Type::string()).default(""))
        .property(
            Property::new("parent", Type::lazy(CATEGORY))
                .default(Value::Null)
                .lazy(),
        )
        .accessors("title")
        .accessors("description")
        .method(Method::new("getParent", |category, _| {
            LazyLoadingProxy::resolve(category.read("parent")?)
        }))
        .setter("parent", Type::object(CATEGORY))
}

fn call(object: &Value, method: &str) -> Result<Value> {
    match object {
        Value::Object(object) => Ok(object.call_method(method, Vec::new())?),
        _ => Err(Error::unsupported(format!("{method}() of no object"))),
    }
}

/// `ResourceFactory::getFileObject()` or `getFileReferenceObject()` of a mapped object.
fn load_resource(object: &DomainObject) -> Result<Value> {
    let files = object.extbase()?.services().files()?;
    let fal = files.fal();
    let uid = |name: &str| typo3_datahandler::php::int(&object.get_property(name));
    let resource = if object.schema().is_a(FILE_REFERENCE) {
        factory::get_file_reference_object(&fal, uid("_localizedUid"), None, false)
            .map(Resource::Reference)
    } else {
        factory::get_file_object(&fal, uid("uid"), None).map(Resource::File)
    };
    let resource = resource.map_err(|error| Error::from(fluid_error(error)))?;
    drop(fal);
    Ok(typo3_fluid_typo3::resource::value(resource, files))
}

/// The accessors of `originalResource`.
fn original_resource(schema: ClassSchema, fal_class: &'static str) -> ClassSchema {
    schema
        .method(Method::new("getOriginalResource", |object, _| {
            let resource = object.read("originalResource")?;
            if !resource.is_null() || object.schema().is_a(FOLDER) {
                return Ok(resource);
            }
            object.write("originalResource", load_resource(object)?)?;
            object.read("originalResource")
        }))
        .method(
            Method::new("setOriginalResource", |object, arguments| {
                let resource = &arguments[0];
                object.write("originalResource", resource.clone())?;
                if object.schema().has_property("uidLocal") {
                    let file = call(resource, "getOriginalFile")?;
                    object.write("uidLocal", call(&file, "getUid")?)?;
                }
                Ok(Value::Null)
            })
            .parameter(Parameter::new("originalResource", Type::object(fal_class))),
        )
}

/// Extbase's own classes; [`crate::Registry::new`] adds them.
pub(crate) fn extension() -> Extension {
    let resource = |class: &str| {
        Property::new("originalResource", Type::object(class).nullable()).default(Value::Null)
    };
    const FAL_FILE: &str = "TYPO3\\CMS\\Core\\Resource\\File";
    const FAL_FILE_REFERENCE: &str = "TYPO3\\CMS\\Core\\Resource\\FileReference";
    const FAL_FOLDER: &str = "TYPO3\\CMS\\Core\\Resource\\Folder";
    Extension::new("extbase")
        .class(category())
        .class(original_resource(
            ClassSchema::entity(FILE).property(resource(FAL_FILE).private()),
            FAL_FILE,
        ))
        .class(original_resource(
            ClassSchema::entity(FILE_REFERENCE)
                .property(Property::new("uidLocal", Type::int().nullable()).default(Value::Null))
                .property(resource(FAL_FILE_REFERENCE)),
            FAL_FILE_REFERENCE,
        ))
        .class(original_resource(
            ClassSchema::entity(FOLDER).property(resource(FAL_FOLDER).private()),
            FAL_FOLDER,
        ))
}
