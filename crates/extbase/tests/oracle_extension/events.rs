//! `EventListener\EventRecorder`: writes the events to a table and, in the mode "modify",
//! replaces what a listener may replace.

use typo3_database::Row;
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::event::*;
use typo3_extbase::mvc::Response;
use typo3_extbase::{Extbase, Extension, Result};
use typo3_php::array::ArrayPath;
use typo3_php::format::json_encode;
use typo3_php::{Array, Value};

/// Records an event; whether to modify it.
fn record(event: &str, detail: String, extbase: &Extbase) -> bool {
    let variables = extbase.services().configuration_variables();
    let mode = variables.at(&["EXTCONF", "rust_oracle_events"]).cloned();
    let Some(mode) = mode else { return false };
    let row: Row = [
        ("name".to_owned(), event.into()),
        ("detail".to_owned(), detail.into()),
    ]
    .into_iter()
    .collect();
    let connection = extbase.services().connection();
    connection
        .insert("tx_rustoracleextbase_event", &row)
        .unwrap();
    mode.as_str() == Some("modify")
}

fn describe(object: &DomainObject) -> String {
    let uid = object.uid().map(|uid| uid.to_string()).unwrap_or_default();
    format!("{}:{uid}", object.schema().class_name())
}

fn json(values: Array) -> String {
    String::from_utf8(json_encode(&values.into(), 0).unwrap()).unwrap()
}

fn html(text: &str) -> Response {
    Response::new("text/html; charset=utf-8", text)
}

pub fn listeners(extension: Extension) -> Result<Extension> {
    macro_rules! entities {
        ($extension:expr, $($name:ident),*) => {
            $extension$(.event_listener(
                concat!("TYPO3\\CMS\\Extbase\\Event\\Persistence\\", stringify!($name)),
                |event: &mut $name, extbase| {
                    record(stringify!($name), describe(&event.object), extbase);
                    Ok(())
                },
            )?)*
        };
    }
    let extension = entities!(
        extension,
        EntityAddedToPersistenceEvent,
        EntityFinalizedAfterPersistenceEvent,
        EntityPersistedEvent,
        EntityRemovedFromPersistenceEvent,
        EntityUpdatedInPersistenceEvent
    );
    extension
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Configuration\\BeforeFlexFormConfigurationOverrideEvent",
            |event: &mut BeforeFlexFormConfigurationOverrideEvent, extbase| {
                let settings = event.framework_configuration.get(&"settings".into());
                let detail: Array = [
                    settings.cloned().unwrap_or(Value::Null),
                    event.original_flex_form_configuration.clone().into(),
                    event.flex_form_configuration.clone().into(),
                ]
                .into_iter()
                .collect();
                let name = "BeforeFlexFormConfigurationOverrideEvent";
                if record(name, json(detail), extbase) {
                    let mut configuration = Array::new();
                    configuration.set_at(&["settings", "title"], "From the listener");
                    event.flex_form_configuration = configuration;
                }
                Ok(())
            },
        )?
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Mvc\\AfterRequestDispatchedEvent",
            |event: &mut AfterRequestDispatchedEvent, extbase| {
                let detail = format!("{} {}", event.request.action_name, event.response.status);
                record("AfterRequestDispatchedEvent", detail, extbase);
                Ok(())
            },
        )?
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionAuthorizationDeniedEvent",
            |event: &mut BeforeActionAuthorizationDeniedEvent, extbase| {
                let reason = match event.failure_reason {
                    AuthorizationFailureReason::NotLoggedIn => "NOT_LOGGED_IN",
                    AuthorizationFailureReason::MissingGroup => "MISSING_GROUP",
                    AuthorizationFailureReason::CallbackDenied => "CALLBACK_DENIED",
                };
                let authorize: Array = [
                    Value::from(event.authorize.require_login),
                    event
                        .authorize
                        .require_groups
                        .iter()
                        .cloned()
                        .collect::<Array>()
                        .into(),
                ]
                .into_iter()
                .collect();
                let detail = format!(
                    "{}::{} {reason} {}",
                    event.controller_class_name,
                    event.action_method_name,
                    json(authorize)
                );
                if record("BeforeActionAuthorizationDeniedEvent", detail, extbase) {
                    event.response = Some(html("denied by the listener"));
                }
                Ok(())
            },
        )?
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionCallEvent",
            |event: &mut BeforeActionCallEvent, extbase| {
                let detail = format!(
                    "{}::{} {}",
                    event.controller_class_name,
                    event.action_method_name,
                    event.prepared_arguments.0.len()
                );
                record("BeforeActionCallEvent", detail, extbase);
                Ok(())
            },
        )?
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Mvc\\BeforeActionRateLimitResponseEvent",
            |event: &mut BeforeActionRateLimitResponseEvent, extbase| {
                let detail = format!(
                    "{} {} {}",
                    event.action_method_name, event.rate_limit.limit, event.response.status
                );
                if record("BeforeActionRateLimitResponseEvent", detail, extbase) {
                    event.response = html("limited by the listener");
                }
                Ok(())
            },
        )?
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Persistence\\AfterObjectThawedEvent",
            |event: &mut AfterObjectThawedEvent, extbase| {
                let uid = event.record.get(&"uid".into()).cloned();
                let uid = typo3_fluid_typo3::php::value_to_string(&uid.unwrap()).unwrap();
                let detail = format!("{} {uid}", describe(&event.object));
                record("AfterObjectThawedEvent", detail, extbase);
                Ok(())
            },
        )?
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyQueryBeforeFetchingObjectCountEvent",
            |event: &mut ModifyQueryBeforeFetchingObjectCountEvent, extbase| {
                let detail = event.query.object_type().to_owned();
                if record("ModifyQueryBeforeFetchingObjectCountEvent", detail, extbase) {
                    event.query = event.query.clone().set_limit(2)?;
                }
                Ok(())
            },
        )?
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyQueryBeforeFetchingObjectDataEvent",
            |event: &mut ModifyQueryBeforeFetchingObjectDataEvent, extbase| {
                let detail = event.query.object_type().to_owned();
                if record("ModifyQueryBeforeFetchingObjectDataEvent", detail, extbase) {
                    event.query = event.query.clone().set_limit(2)?;
                }
                Ok(())
            },
        )?
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyResultAfterFetchingObjectCountEvent",
            |event: &mut ModifyResultAfterFetchingObjectCountEvent, extbase| {
                let detail = format!("{} {}", event.query.object_type(), event.result);
                if record("ModifyResultAfterFetchingObjectCountEvent", detail, extbase) {
                    event.result += 10;
                }
                Ok(())
            },
        )?
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Persistence\\ModifyResultAfterFetchingObjectDataEvent",
            |event: &mut ModifyResultAfterFetchingObjectDataEvent, extbase| {
                let detail = format!("{} {}", event.query.object_type(), event.result.len());
                if record("ModifyResultAfterFetchingObjectDataEvent", detail, extbase) {
                    event.result.truncate(1);
                }
                Ok(())
            },
        )?
        .event_listener(
            "TYPO3\\CMS\\Extbase\\Event\\Service\\ModifyUploadedFileTargetFilenameEvent",
            |event: &mut ModifyUploadedFileTargetFilenameEvent, extbase| {
                let property = &event.configuration.property_name;
                let detail = format!("{} {property}", event.target_filename);
                if record("ModifyUploadedFileTargetFilenameEvent", detail, extbase) {
                    event.target_filename = format!("listener-{}", event.target_filename);
                }
                Ok(())
            },
        )
}
