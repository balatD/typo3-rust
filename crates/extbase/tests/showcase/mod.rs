//! The classes of `oracle/Showcase.php`.

use typo3_extbase::domain::FILE_REFERENCE;
use typo3_extbase::mvc::{ActionArguments, ActionContext, Controller, Response};
use typo3_extbase::reflection::{
    Authorize, AuthorizeCallback, ClassSchema, FileUpload, Method, Parameter, Property, RateLimit,
    Type, Types,
};
use typo3_extbase::{Extension, Result};
use typo3_php::{Array, Value};
use typo3_resource::DuplicationBehavior;

const SHOWCASE: &str = "TYPO3Rust\\ExtbaseOracle\\Showcase";

pub fn extension() -> Extension {
    let showcase = showcase();
    let extended = ClassSchema::extending("TYPO3Rust\\ExtbaseOracle\\ExtendedShowcase", &showcase)
        .property(Property::new("ratio", Type::float()).default(1.5))
        .property(Property::new("extra", Type::string()).default("extra"))
        .getter("extra");
    Extension::new("showcase")
        .class(showcase)
        .class(extended)
        .controller(ShowcaseController)
}

fn showcase() -> ClassSchema {
    let list = |name, types: Type| Property::new(name, types).default(Array::new());
    let validation: Array = [("required", Value::Bool(true)), ("maxFiles", 1.into())]
        .into_iter()
        .collect();
    ClassSchema::entity(SHOWCASE)
        .property(
            Property::new("open", Type::string())
                .default("open")
                .public(),
        )
        .property(
            Property::new("ratio", Type::float())
                .default(0.5)
                .transient(),
        )
        .property(
            Property::new("file", Type::object(FILE_REFERENCE).nullable())
                .default(Value::Null)
                .file_upload(FileUpload {
                    upload_folder: "1:/user_upload/".into(),
                    add_random_suffix: false,
                    duplication_behavior: DuplicationBehavior::Rename,
                    ..FileUpload::new(validation)
                }),
        )
        .property(list("words", Type::array_of(Type::string())))
        .property(list("children", Type::list_of(Type::object(SHOWCASE))))
        .property(list("list", Type::array()))
        .property(Property::new("anything", Type::mixed()).default(Value::Null))
        .property(list("items", Type::iterable()))
        .property(
            Property::new(
                "either",
                Types::union([Type::int(), Type::string()]).nullable(),
            )
            .default(Value::Null)
            .validate("int")
            .validate("\\TYPO3Tests\\BlogExample\\Domain\\Validator\\PostValidator"),
        )
        .property(
            Property::new("secret", Type::string())
                .default("secret")
                .private(),
        )
        .getter("ratio")
        .method(Method::new("isReady", |_, _| Ok(true.into())))
        .method(Method::new("hasFile", |showcase, _| {
            Ok((!showcase.read("file")?.is_null()).into())
        }))
        .getter("secret")
        .method(Method::new("getHidden", |_, _| Ok("hidden".into())).protected())
        .method(
            Method::new("setParent", |_, _| Ok(Value::Null))
                .parameter(Parameter::new("parent", Type::object(SHOWCASE)))
                .parameter(Parameter::new("deep", Type::bool()).default(false)),
        )
}

struct ShowcaseController;

impl Controller for ShowcaseController {
    fn schema(&self) -> ClassSchema {
        let filter: Array = [("a", 1)].into_iter().collect();
        ClassSchema::controller("TYPO3Rust\\ExtbaseOracle\\ShowcaseController")
            .method(
                Method::action("updateAction")
                    .parameter(
                        Parameter::new("title", Type::string())
                            .validate("NotEmpty")
                            .validate_with("StringLength", [("minimum", 3.into())]),
                    )
                    .parameter(
                        Parameter::new("showcase", Type::object(SHOWCASE).nullable())
                            .default(Value::Null)
                            .ignore_validation(),
                    )
                    .parameter(Parameter::new("page", Type::int()).default(1))
                    .parameter(Parameter::new("filter", Type::array()).default(filter)),
            )
            .method(
                Method::action("deleteAction")
                    .parameter(Parameter::new("showcase", Type::object(SHOWCASE)))
                    .authorize(Authorize {
                        require_login: true,
                        require_groups: vec![1.into(), "editors".into()],
                        ..Authorize::default()
                    })
                    .authorize(Authorize {
                        callback: Some(AuthorizeCallback::Method("checkAccess".into())),
                        ..Authorize::default()
                    })
                    .authorize(Authorize {
                        callback: Some(AuthorizeCallback::Class(SHOWCASE.into(), "isReady".into())),
                        ..Authorize::default()
                    })
                    .rate_limit(RateLimit {
                        limit: 3,
                        interval: "1 minute".into(),
                        ..RateLimit::default()
                    }),
            )
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        _: &ActionArguments,
    ) -> Result<Response> {
        context.unknown_action(method)
    }
}
