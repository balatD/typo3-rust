//! The plugin `__Element__`: a list of records and a page for each of them.

use typo3_extbase::mvc::{ActionArguments, ActionContext, Controller, Response};
use typo3_extbase::persistence::RepositoryDefinition;
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Property, Type};
use typo3_extbase::{Extension, Result};
use typo3_server::Registration;

const MODEL: &str = "__Vendor__\\__Name__\\Domain\\Model\\__Record__";
const REPOSITORY: &str = "__Vendor__\\__Name__\\Domain\\Repository\\__Record__Repository";
const CONTROLLER: &str = "__Vendor__\\__Name__\\Controller\\__Record__Controller";

pub fn register(registration: &mut Registration) {
    registration.extensions.push(
        Extension::new("__key__")
            .class(model())
            .repository(RepositoryDefinition::new(REPOSITORY))
            .controller(RecordController),
    );
}

/// A record of the table `tx___name___domain_model___record__`.
fn model() -> ClassSchema {
    ClassSchema::entity(MODEL)
        .property(Property::new("title", Type::string()).default(""))
        .property(Property::new("description", Type::string()).default(""))
        .accessors("title")
        .accessors("description")
}

struct RecordController;

impl Controller for RecordController {
    fn schema(&self) -> ClassSchema {
        ClassSchema::controller(CONTROLLER)
            .method(Method::action("listAction"))
            .method(
                Method::action("showAction")
                    .parameter(Parameter::new("record", Type::object(MODEL))),
            )
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        match method {
            "listAction" => {
                let extbase = context.extbase.clone();
                let records = extbase.persistence_manager().repository(REPOSITORY)?;
                context.assign("records", records.find_all()?.to_value()?)?;
                context.html_response(None)
            }
            "showAction" => {
                context.assign("record", arguments.value("record"))?;
                context.html_response(None)
            }
            _ => context.unknown_action(method),
        }
    }
}
