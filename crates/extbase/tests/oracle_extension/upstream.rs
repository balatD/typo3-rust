//! `action_controller_test`, `action_controller_argument_test` and the validator of
//! `test_validators` they use.

use std::rc::Rc;

use typo3_extbase::error::{ErrorResult, Message};
use typo3_extbase::mvc::{ActionArguments, ActionContext, Controller, Response};
use typo3_extbase::property::{CREATION_ALLOWED, PERSISTENT_OBJECT_CONVERTER};
use typo3_extbase::reflection::{
    Authorize, AuthorizeCallback, ClassSchema, Method, Parameter, Property, RateLimit, Type,
};
use typo3_extbase::validation::Validator;
use typo3_extbase::{Extbase, Extension, Result};
use typo3_php::{Array, Value};

const MODEL: &str = "TYPO3Tests\\ActionControllerTest\\Domain\\Model\\Model";
const ACCESS_SERVICE: &str = "TYPO3Tests\\ActionControllerTest\\Service\\ActionAccessCheckService";
const CUSTOM_VALIDATOR: &str = "TYPO3Tests\\TestValidators\\Validation\\Validator\\CustomValidator";
pub const ARGUMENT_MODEL: &str = "TYPO3Tests\\ActionControllerArgumentTest\\Domain\\Model\\Model";
pub const ARGUMENT_DTO: &str = "TYPO3Tests\\ActionControllerArgumentTest\\Domain\\Model\\ModelDto";
const FAILING_VALIDATOR: &str =
    "TYPO3Tests\\ActionControllerArgumentTest\\Domain\\Validation\\Validator\\FailingValidator";

/// A validator without errors.
struct Accepting;

impl Validator for Accepting {
    fn validate(&self, _: &Value, _: &Array, _: &Extbase) -> Result<Rc<ErrorResult>> {
        Ok(ErrorResult::new())
    }
}

struct Failing;

impl Validator for Failing {
    fn validate(&self, _: &Value, _: &Array, _: &Extbase) -> Result<Rc<ErrorResult>> {
        let result = ErrorResult::new();
        result.add_error(Message::validation_error(
            "This will always fail",
            157882910,
        ));
        Ok(result)
    }
}

pub fn action_controller_test() -> Extension {
    let model = ClassSchema::entity(MODEL)
        .property(
            Property::new("value", Type::string())
                .default("")
                .validate("NotEmpty"),
        )
        .property(Property::untyped("model").documented(Type::object(MODEL)))
        .getter("value")
        .setter("value", Type::string())
        .getter("model")
        .setter("model", Type::object(MODEL));
    Extension::new("action_controller_test")
        .class(model)
        .controller(TestController)
        .controller(AccessCheckController)
        .validator(CUSTOM_VALIDATOR, Accepting)
        .authorization(
            ACCESS_SERVICE,
            "performAccessCheckForIntegerArgument",
            |_, arguments| {
                Ok(matches!(
                    arguments.value("accessCheckArgument"),
                    Value::Int(1)
                ))
            },
        )
}

struct TestController;

impl Controller for TestController {
    fn schema(&self) -> ClassSchema {
        let model = || Parameter::new("model", Type::object(MODEL));
        ClassSchema::controller("TYPO3Tests\\ActionControllerTest\\Controller\\TestController")
            .method(
                Method::action("fooAction")
                    .parameter(Parameter::new("fooParam", Type::object(MODEL))),
            )
            .method(
                Method::action("barAction").parameter(
                    Parameter::new("barParam", Type::string()).validate(CUSTOM_VALIDATOR),
                ),
            )
            .method(
                Method::action("bazAction")
                    .parameter(Parameter::new("bazParam", Type::array()).validate("NotEmpty")),
            )
            .method(Method::action("quxAction"))
            .method(
                Method::action("validateModelAction").parameter(model().validate("GenericObject")),
            )
            .method(
                Method::action("testRateLimitAction")
                    .parameter(model())
                    .rate_limit(RateLimit {
                        limit: 2,
                        interval: "10 minutes".into(),
                        ..RateLimit::default()
                    }),
            )
    }

    fn initialize_action(&self, method: &str, context: &mut ActionContext) -> Result<()> {
        let argument = match method {
            "fooAction" => "fooParam",
            "validateModelAction" | "testRateLimitAction" => "model",
            _ => return Ok(()),
        };
        let argument = &mut context.arguments[argument];
        let configuration = &mut argument.property_mapping_configuration;
        configuration
            .allow_all_properties()?
            .set_type_converter_option(
                PERSISTENT_OBJECT_CONVERTER,
                CREATION_ALLOWED,
                true.into(),
            )?;
        Ok(())
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let mut html = String::new();
        if matches!(method, "validateModelAction" | "testRateLimitAction") {
            let model = arguments.required_object("model")?;
            let value = model.call("getValue", Vec::new())?;
            html = format!("success:{}", value.as_str().unwrap_or_default());
        }
        context.html_response(Some(&html))
    }
}

struct AccessCheckController;

impl Controller for AccessCheckController {
    fn schema(&self) -> ClassSchema {
        let groups = |require_groups| Authorize {
            require_groups,
            ..Authorize::default()
        };
        let callback = |callback| Authorize {
            callback: Some(callback),
            ..Authorize::default()
        };
        [
            (
                "feUserRequiredAction",
                Authorize {
                    require_login: true,
                    ..Authorize::default()
                },
            ),
            ("feGroupUidRequiredAction", groups(vec![1.into()])),
            ("feGroupNameRequiredAction", groups(vec!["admin".into()])),
            (
                "oneOfMultipleFeGroupsRequiredAction",
                groups(vec![1.into(), "admin".into()]),
            ),
            (
                "authorizationWithSimpleCallbackAction",
                callback(AuthorizeCallback::Method(
                    "callbackForAuthorizationWithSimpleCallbackAction".into(),
                )),
            ),
            (
                "authorizationWithCustomServiceClassCallbackAction",
                callback(AuthorizeCallback::Class(
                    ACCESS_SERVICE.into(),
                    "performAccessCheckForIntegerArgument".into(),
                )),
            ),
        ]
        .into_iter()
        .fold(
            ClassSchema::controller(
                "TYPO3Tests\\ActionControllerTest\\Controller\\AccessCheckController",
            ),
            |schema, (name, authorize)| {
                schema.method(
                    Method::action(name)
                        .parameter(Parameter::new("accessCheckArgument", Type::int()))
                        .authorize(authorize),
                )
            },
        )
    }

    fn authorize(&self, _: &str, _: &ActionContext, arguments: &ActionArguments) -> Result<bool> {
        Ok(matches!(
            arguments.value("accessCheckArgument"),
            Value::Int(1)
        ))
    }

    fn call_action(
        &self,
        _: &str,
        context: &mut ActionContext,
        _: &ActionArguments,
    ) -> Result<Response> {
        context.html_response(Some("Success"))
    }
}

pub fn action_controller_argument_test() -> Extension {
    let model = |schema: ClassSchema| {
        let class = schema.class_name().to_owned();
        schema
            .property(Property::untyped("value").documented(Type::string()))
            .property(Property::untyped("model").documented(Type::object(&class)))
            .getter("value")
            .setter("value", Type::string())
            .getter("model")
            .setter("model", Type::object(&class))
    };
    Extension::new("action_controller_argument_test")
        .class(model(ClassSchema::entity(ARGUMENT_MODEL)))
        .class(model(ClassSchema::plain(ARGUMENT_DTO)))
        .controller(ArgumentTestController)
        .validator(FAILING_VALIDATOR, Failing)
}

struct ArgumentTestController;

impl Controller for ArgumentTestController {
    fn schema(&self) -> ClassSchema {
        let action = |name: &str, parameter: Parameter| Method::action(name).parameter(parameter);
        ClassSchema::controller(
            "TYPO3Tests\\ActionControllerArgumentTest\\Controller\\ArgumentTestController",
        )
        .method(action(
            "inputPresetModelAction",
            Parameter::new("preset", Type::object(ARGUMENT_MODEL)),
        ))
        .method(action(
            "inputPresetDtoAction",
            Parameter::new("preset", Type::object(ARGUMENT_DTO)),
        ))
        .method(action(
            "validateModelAction",
            Parameter::new("model", Type::object(ARGUMENT_MODEL)).validate(FAILING_VALIDATOR),
        ))
        .method(action(
            "validateDtoAction",
            Parameter::new("dto", Type::object(ARGUMENT_DTO)).validate(FAILING_VALIDATOR),
        ))
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let (name, class) = if method.ends_with("DtoAction") {
            ("dto", ARGUMENT_DTO)
        } else {
            ("model", ARGUMENT_MODEL)
        };
        let object = if method.starts_with("input") {
            let preset = arguments.required_object("preset")?;
            let object = context.extbase.create(class, Vec::new())?;
            object.call("setValue", vec![preset.call("getValue", Vec::new())?])?;
            object
        } else {
            arguments.required_object(name)?
        };
        context.assign(name, object.to_value())?;
        context.html_response(None)
    }

    /// `addErrorFlashMessage()` adds nothing.
    fn error_flash_message(&self, _: &ActionContext) -> Option<String> {
        None
    }
}
