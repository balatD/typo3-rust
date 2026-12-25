//! The classes of the extension `__key__`. Everything else of it (TCA, plugin registration,
//! templates, labels) is in the usual TYPO3 files.

mod backend;

use typo3_extbase::mvc::{ActionArguments, ActionContext, Controller, Response};
use typo3_extbase::persistence::RepositoryDefinition;
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Property, Type};
use typo3_extbase::{Extension, Result};
use typo3_server::Registration;
use typo3_server::event::{AfterPageWithRootLineIsResolvedEvent, CoreEvent};

const ITEM: &str = "Vendor\\__Name__\\Domain\\Model\\Item";
const ITEM_REPOSITORY: &str = "Vendor\\__Name__\\Domain\\Repository\\ItemRepository";
const ITEM_CONTROLLER: &str = "Vendor\\__Name__\\Controller\\ItemController";
const OVERVIEW: &str = "Vendor\\__Name__\\Controller\\OverviewController::index";

/// Called by the server when it boots.
pub fn register(registration: &mut Registration) {
    registration.extensions.push(
        Extension::new("__key__")
            .class(item())
            .repository(RepositoryDefinition::new(ITEM_REPOSITORY))
            .controller(ItemController)
            .backend_route(OVERVIEW, backend::overview)
            .core_event_listener(
                AfterPageWithRootLineIsResolvedEvent::CLASS,
                backend::deny_closed_pages,
            )
            .expect("the class of the event"),
    );
}

/// The model of the table `tx___name___domain_model_item`.
fn item() -> ClassSchema {
    ClassSchema::entity(ITEM)
        .property(Property::new("title", Type::string()).default(""))
        .property(Property::new("description", Type::string()).default(""))
        .accessors("title")
        .accessors("description")
}

struct ItemController;

impl Controller for ItemController {
    fn schema(&self) -> ClassSchema {
        ClassSchema::controller(ITEM_CONTROLLER)
            .method(Method::action("listAction"))
            .method(
                Method::action("showAction").parameter(Parameter::new("item", Type::object(ITEM))),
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
                let items = extbase.persistence_manager().repository(ITEM_REPOSITORY)?;
                context.assign("items", items.find_all()?.to_value()?)?;
                context.html_response(None)
            }
            "showAction" => {
                context.assign("item", arguments.value("item"))?;
                context.html_response(None)
            }
            _ => context.unknown_action(method),
        }
    }
}
