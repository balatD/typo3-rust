//! `TYPO3\CMS\Extbase\Domain\Model`: the models Extbase brings itself.

use typo3_php::Value;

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

/// The accessors of `originalResource`. The getters of files and file references load the FAL
/// object when it is not set, which is not ported yet.
fn original_resource(schema: ClassSchema, fal_class: &'static str) -> ClassSchema {
    let class = schema.class_name().to_owned();
    schema
        .method(Method::new("getOriginalResource", move |object, _| {
            let resource = object.read("originalResource")?;
            if resource.is_null() && class != FOLDER {
                return Err(Error::unsupported(format!(
                    "{class}::getOriginalResource() of an object from the database"
                )));
            }
            Ok(resource)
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
