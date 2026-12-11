//! The bridge from a backend request to `typo3-datahandler`: the DataHandler's environment
//! with the services of the request (page TSconfig, labels of the user's language, `EXT:` files,
//! the content element restrictions of backend layouts, the rich text transformation of
//! `typo3-html`), `printLogErrorMessages()` into the flash
//! message queue of the session, the session part of `FlashMessageQueue` and
//! `BackendUtility::setUpdateSignal()`.

use std::cell::RefCell;
use typo3_datahandler::records::Db;

use typo3_datahandler::{
    ContentElementRestrictions, DataHandler, Environment, FileResolver, LabelProvider,
    NoItemsProcessors, PageTsConfigProvider, RichtextContext, RichtextProcessor, Site,
    SiteLanguage,
};
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_html::rte_html_parser::{RteEnvironment, RteHtmlParser};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::page_layout::backend_layout::{
    BackendLayoutCache, backend_layout_for_page, col_pos_configuration,
};
use crate::php::{path, to_int, to_string};
use crate::shell::Shell;

/// The flash message queue of the backend (`FlashMessageQueue::NOTIFICATION_QUEUE` aside).
pub(crate) const FLASH_MESSAGES: &str = "core.template.flashMessages";

/// The services the DataHandler calls during a backend request.
struct Services<'s, 'a> {
    shell: &'s Shell<'s, 'a>,
    layouts: BackendLayoutCache,
}

impl PageTsConfigProvider for Services<'_, '_> {
    fn page_ts_config(
        &self,
        page_id: i64,
        _db: &Db<'_>,
    ) -> Result<Array, typo3_datahandler::Error> {
        let utility = self.shell.utility();
        typo3_backend_utility::tsconfig::pages_ts_config(&utility, page_id)
            .map(|ts_config| (*ts_config).clone())
            .map_err(to_data_handler_error)
    }
}

impl LabelProvider for Services<'_, '_> {
    fn label(&self, reference: &str) -> String {
        self.shell.sl(reference).unwrap_or_default()
    }
}

impl FileResolver for Services<'_, '_> {
    fn resolve(&self, path: &str) -> Option<std::path::PathBuf> {
        let instance = self.shell.scope.instance;
        let file = typo3_core::path::get_file_abs_file_name(
            &instance.environment,
            &instance.packages,
            path,
        );
        if file.is_empty() || !instance.environment.is_file(&file) {
            return None;
        }
        Some(instance.environment.real_path(&file))
    }
}

impl ContentElementRestrictions for Services<'_, '_> {
    fn column_configuration(
        &self,
        page_id: i64,
        col_pos: i64,
        _db: &Db<'_>,
    ) -> Result<Option<Array>, typo3_datahandler::Error> {
        let layout = backend_layout_for_page(self.shell, &self.layouts, page_id)
            .map_err(to_data_handler_error)?;
        Ok(Some(col_pos_configuration(&layout, col_pos)))
    }
}

/// `RteRichtextProcessor` of typo3-html with the services of the request: its provider traits
/// take services that outlive the request, these borrow it.
struct Richtext<'s, 'a> {
    shell: &'s Shell<'s, 'a>,
    parser: RefCell<RteHtmlParser>,
    /// `$GLOBALS['TYPO3_CONF_VARS']['RTE']['Presets']`: name and YAML file.
    presets: Vec<(String, String)>,
}

impl<'s, 'a> Richtext<'s, 'a> {
    fn new(shell: &'s Shell<'s, 'a>) -> Self {
        let scope = shell.scope;
        let system = |name: &str| scope.sys(&[name]).cloned();
        let pairs = |value: Option<Value>| -> Option<Vec<(String, String)>> {
            match value {
                Some(Value::Array(entries)) => Some(
                    entries
                        .iter()
                        .map(|(key, value)| (crate::php::key_string(key), to_string(value)))
                        .collect(),
                ),
                _ => None,
            }
        };
        let lock_root_paths = match path(&scope.instance.backend, &["lockRootPath"]) {
            Some(Value::Array(paths)) => paths
                .values()
                .map(|path| to_string(path).into_bytes())
                .collect(),
            Some(path) if !to_string(path).is_empty() => vec![to_string(path).into_bytes()],
            _ => Vec::new(),
        };
        let context = typo3_html::RequestContext {
            request_host: Some(
                shell
                    .request
                    .normalized_params
                    .request_host
                    .clone()
                    .into_bytes(),
            ),
            project_path: scope.instance.environment.project_path.clone().into_bytes(),
            lock_root_paths,
        };
        let mut sanitizers = typo3_html::SanitizerBuilderFactory::with_default_presets(context);
        if let Some(presets) = pairs(system("htmlSanitizer")) {
            sanitizers.presets = presets;
        }
        let mut link_service = typo3_html::link_service::LinkService::new(std::rc::Rc::new(
            typo3_html::link_service::NoResources,
        ));
        if let Some(handlers) = pairs(system("linkHandler")) {
            link_service.handlers = handlers;
        }
        link_service.default_scheme = scope.sys_string(&["defaultScheme"]);
        let presets = if scope.instance.packages.is_active("rte_ckeditor") {
            ["default", "minimal", "full"]
                .iter()
                .map(|name| {
                    let file = format!(
                        "EXT:rte_ckeditor/Configuration/RTE/{}{}.yaml",
                        name[..1].to_uppercase(),
                        &name[1..]
                    );
                    (name.to_string(), file)
                })
                .collect()
        } else {
            Vec::new()
        };
        Self {
            shell,
            parser: RefCell::new(RteHtmlParser::new(RteEnvironment {
                html_sanitize_rte: scope.feature("security.backend.htmlSanitizeRte"),
                sanitizers,
                link_service,
                broken_link_analysis: None,
            })),
            presets,
        }
    }

    /// `RteRichtextProcessor::transform()`.
    fn transform(
        &self,
        context: &RichtextContext<'_>,
        value: &str,
    ) -> Result<String, typo3_html::Error> {
        let utility = self.shell.utility();
        let page_ts_config =
            typo3_backend_utility::tsconfig::pages_ts_config(&utility, context.real_pid).map_err(
                |error| match to_data_handler_error(error) {
                    typo3_datahandler::Error::Exception {
                        class,
                        code,
                        message,
                    } => typo3_html::Error::Exception {
                        class,
                        code,
                        message,
                    },
                    other => typo3_html::Error::Unsupported(other.to_string()),
                },
            )?;
        let rte = match page_ts_config.get(&Key::from("RTE.")) {
            Some(Value::Array(rte)) => rte.clone(),
            _ => Array::new(),
        };
        let configuration = typo3_html::richtext::get_configuration(
            context.table,
            context.field,
            context.record_type,
            context.config,
            &rte,
            self,
        )?;
        let proc = match configuration.get(&Key::from("proc.")) {
            Some(Value::Array(proc)) => proc.clone(),
            _ => Array::new(),
        };
        let transformed = self
            .parser
            .borrow_mut()
            .transform_text_for_persistence(value.as_bytes(), &proc)?;
        String::from_utf8(transformed).map_err(|_| {
            typo3_html::Error::Unsupported(
                "rich text that is not valid UTF-8 after the transformation".into(),
            )
        })
    }
}

impl typo3_html::richtext::PresetLoader for Richtext<'_, '_> {
    fn load(&self, name: &[u8]) -> Result<Option<Array>, typo3_html::Error> {
        let Some((_, file)) = self
            .presets
            .iter()
            .find(|(preset, _)| preset.as_bytes() == name)
        else {
            return Ok(None);
        };
        let instance = self.shell.scope.instance;
        let environment = &instance.environment;
        let config_path = if environment.project_path == environment.public_path {
            format!("{}/typo3conf", environment.public_path)
        } else {
            format!("{}/config", environment.project_path)
        };
        let context = typo3_site::Context {
            environment: environment.clone(),
            packages: instance.packages.clone(),
            sites_path: format!("{config_path}/sites"),
            env: instance.env.clone(),
        };
        let loader = typo3_site::yaml_loader::YamlFileLoader { context: &context };
        loader
            .load(
                file,
                typo3_site::yaml_loader::PROCESS_PLACEHOLDERS
                    | typo3_site::yaml_loader::PROCESS_IMPORTS,
            )
            .map(|array| Some(crate::routing::site_to_php(&array)))
            .map_err(|error| typo3_html::Error::Exception {
                class: error.class.to_string(),
                code: error.code,
                message: error.message,
            })
    }
}

impl RichtextProcessor for Richtext<'_, '_> {
    fn transform_for_persistence(
        &self,
        context: &RichtextContext<'_>,
        value: &str,
    ) -> Option<Result<String, typo3_datahandler::Error>> {
        Some(self.transform(context, value).map_err(|error| match error {
            typo3_html::Error::Exception {
                class,
                code,
                message,
            } => typo3_datahandler::Error::Exception {
                class,
                code,
                message,
            },
            typo3_html::Error::Unsupported(what) => typo3_datahandler::Error::Unsupported(what),
        }))
    }
}

/// A failure of the backend helpers as DataHandler error.
fn to_data_handler_error(error: Error) -> typo3_datahandler::Error {
    match error {
        Error::Exception {
            class,
            code,
            message,
        }
        | Error::Status {
            class,
            code,
            message,
            ..
        } => typo3_datahandler::Error::Exception {
            class,
            code,
            message,
        },
        Error::Engine(message) => typo3_datahandler::Error::exception("Error", 0, message),
        Error::Unsupported(what) => typo3_datahandler::Error::Unsupported(what),
    }
}

/// A DataHandler failure as backend error.
pub(crate) fn data_handler_error(error: typo3_datahandler::Error) -> Error {
    match error {
        typo3_datahandler::Error::Exception {
            class,
            code,
            message,
        } => Error::Exception {
            class,
            code,
            message,
        },
        typo3_datahandler::Error::Database(message) => Error::engine(message),
        typo3_datahandler::Error::Unsupported(what) => Error::Unsupported(what),
    }
}

/// The sites of the instance as the DataHandler sees them (`getAllLanguages()`).
fn sites(shell: &Shell<'_, '_>) -> Vec<Site> {
    shell
        .scope
        .instance
        .sites
        .sites
        .values()
        .map(|site| Site {
            identifier: site.identifier.clone(),
            root_page_id: site.root_page_id,
            languages: site
                .languages
                .values()
                .map(|language| SiteLanguage {
                    language_id: language.language_id,
                    title: language.title.clone(),
                    enabled: language.enabled,
                })
                .collect(),
        })
        .collect()
}

/// Runs `f` with a `DataHandler` acting for the backend user of the request
/// (`GeneralUtility::makeInstance(DataHandler::class)`).
pub(crate) fn with_data_handler<R>(
    shell: &Shell<'_, '_>,
    f: impl FnOnce(&mut DataHandler<'_>) -> Result<R, Error>,
) -> Result<R, Error> {
    let scope = shell.scope;
    let user = scope
        .user
        .borrow()
        .as_ref()
        .cloned()
        .ok_or_else(|| Error::unsupported("the DataHandler without backend user"))?;
    let services = Services {
        shell,
        layouts: BackendLayoutCache::default(),
    };
    let richtext = Richtext::new(shell);
    let configuration = |mode: &str| -> Value {
        let source = if mode == "BE" {
            &scope.instance.backend
        } else {
            &scope.instance.frontend
        };
        path(source, &["passwordHashing"])
            .cloned()
            .unwrap_or(Value::Null)
    };
    let password_hashing: Array = [("BE", configuration("BE")), ("FE", configuration("FE"))]
        .into_iter()
        .collect();
    let system_maintainers = match scope.sys(&["systemMaintainers"]) {
        Some(Value::Array(maintainers)) => maintainers.values().map(to_int).collect(),
        _ => Vec::new(),
    };
    let default_permissions = match path(&scope.instance.backend, &["defaultPermissions"]) {
        Some(Value::Array(permissions)) => permissions.clone(),
        _ => Array::new(),
    };
    let environment = Environment {
        connection: &scope.instance.connection,
        tca: &scope.instance.tca,
        exec_time: scope.globals.exec_time,
        workspaces_loaded: scope.instance.packages.is_active("workspaces"),
        page_ts_config: &services,
        labels: &services,
        files: &services,
        items_processor: &NoItemsProcessors,
        content_restrictions: &services,
        richtext: &richtext,
        password_hashing,
        system_maintainers,
        sites: sites(shell),
        default_permissions,
        timezone: scope
            .backend
            .configuration
            .system_information
            .timezone
            .clone(),
    };
    let mut data_handler = DataHandler::new(&environment, &user);
    data_handler.set_log_ip(&scope.log_ip());
    f(&mut data_handler)
}

/// `DataHandler::printLogErrorMessages()`: the errors the user caused in this second, as flash
/// messages stored in the session.
pub(crate) fn print_log_error_messages(shell: &Shell<'_, '_>) -> Result<(), Error> {
    let scope = shell.scope;
    let user_id = scope
        .user
        .borrow()
        .as_ref()
        .and_then(|user| user.user_id())
        .unwrap_or(0);
    let rows = scope
        .instance
        .connection
        .fetch_all(
            "SELECT * FROM sys_log WHERE type = :type AND userid = :userid AND tstamp = :tstamp AND error <> :error",
            &[
                (":type".to_string(), typo3_database::Value::Int(1)),
                (":userid".to_string(), typo3_database::Value::Int(user_id)),
                (
                    ":tstamp".to_string(),
                    typo3_database::Value::Int(scope.globals.exec_time),
                ),
                (":error".to_string(), typo3_database::Value::Int(0)),
            ],
        )
        .map_err(typo3_backend_utility::database_error)?;
    for row in rows {
        let row = typo3_authentication::row_to_array(&row);
        let details = row
            .get(&Key::from("details"))
            .map(to_string)
            .unwrap_or_default();
        let log_data = row
            .get(&Key::from("log_data"))
            .map(to_string)
            .unwrap_or_default();
        let substitutes = match crate::shell::json_decode(&log_data) {
            Some(Value::Array(substitutes)) => substitutes,
            _ => Array::new(),
        };
        let error = row.get(&Key::from("error")).map(to_int).unwrap_or(0);
        let message = format!(
            "{error}: {}",
            typo3_datahandler::log::format_log_details(&details, &substitutes)
        );
        let arguments: Array = [Value::from(message.as_str())].into_iter().collect();
        let message = shell
            .language()
            .translate("error_during_saving", "core.data_handler", &arguments, None)
            .map_err(crate::controller::localization_error)?
            .unwrap_or(message);
        // `SystemLogErrorClassification::WARNING`
        let severity = if error == 4 {
            Severity::Warning
        } else {
            Severity::Error
        };
        enqueue_in_session(
            shell,
            FLASH_MESSAGES,
            FlashMessage {
                message,
                title: String::new(),
                severity,
                store_in_session: true,
            },
        )?;
    }
    Ok(())
}

/// `FlashMessage::jsonSerialize()`.
fn flash_message_json(message: &FlashMessage) -> String {
    let data: Array = [
        ("severity", Value::Int(message.severity.value())),
        ("title", Value::from(message.title.as_str())),
        ("message", Value::from(message.message.as_str())),
        ("storeInSession", Value::Bool(message.store_in_session)),
    ]
    .into_iter()
    .collect();
    crate::shell::json(&Value::Array(data), 0)
}

/// `FlashMessageQueue::getFlashMessagesFromSession()`.
pub(crate) fn session_flash_messages(shell: &Shell<'_, '_>, queue: &str) -> Vec<FlashMessage> {
    let stored = shell
        .scope
        .user
        .borrow()
        .as_ref()
        .and_then(|user| user.session_data(queue));
    let Some(Value::Array(stored)) = stored else {
        return Vec::new();
    };
    stored
        .values()
        .map(|json| {
            let data = match crate::shell::json_decode(&to_string(json)) {
                Some(Value::Array(data)) => data,
                _ => Array::new(),
            };
            let field = |name: &str| data.get(&Key::from(name)).cloned();
            FlashMessage {
                message: field("message").map(|v| to_string(&v)).unwrap_or_default(),
                title: field("title").map(|v| to_string(&v)).unwrap_or_default(),
                severity: field("severity")
                    .and_then(|severity| Severity::try_from(to_int(&severity)))
                    .unwrap_or(Severity::Ok),
                store_in_session: field("storeInSession").is_some_and(|v| v.to_bool()),
            }
        })
        .collect()
}

/// `FlashMessageQueue::storeFlashMessagesInSession()`; `None` removes the messages.
fn store_in_session(
    shell: &Shell<'_, '_>,
    queue: &str,
    messages: Option<&[FlashMessage]>,
) -> Result<(), Error> {
    let value = match messages {
        Some(messages) => Value::Array(
            messages
                .iter()
                .map(|message| Value::from(flash_message_json(message)))
                .collect(),
        ),
        None => Value::Null,
    };
    let scope = shell.scope;
    let ctx = scope.auth();
    let mut user = scope.user.borrow_mut();
    let user = user.as_mut().expect("backend user");
    user.set_and_save_session_data(&ctx, queue, value)
}

/// `FlashMessageQueue::enqueue()` of a message stored in the session.
pub(crate) fn enqueue_in_session(
    shell: &Shell<'_, '_>,
    queue: &str,
    message: FlashMessage,
) -> Result<(), Error> {
    let mut messages = session_flash_messages(shell, queue);
    messages.push(message);
    store_in_session(shell, queue, Some(&messages))
}

/// `FlashMessageQueue::getAllMessagesAndFlush()`: the messages of the session, then those of
/// the request.
pub(crate) fn take_all_flash_messages(
    shell: &Shell<'_, '_>,
    queue: &str,
) -> Result<Vec<FlashMessage>, Error> {
    let mut messages = session_flash_messages(shell, queue);
    messages.extend(shell.flash_messages.take_all(queue));
    store_in_session(shell, queue, None)?;
    Ok(messages)
}

/// The `messages` of the JSON responses: title, message and severity of each flash message, and
/// whether one is an error.
pub(crate) fn messages_json(messages: &[FlashMessage]) -> (Value, bool) {
    let mut has_errors = false;
    let list: Array = messages
        .iter()
        .map(|message| {
            if message.severity == Severity::Error {
                has_errors = true;
            }
            Value::Array(
                [
                    ("title", Value::from(message.title.as_str())),
                    ("message", Value::from(message.message.as_str())),
                    ("severity", Value::Int(message.severity.value())),
                ]
                .into_iter()
                .collect(),
            )
        })
        .collect();
    (Value::Array(list), has_errors)
}

const UPDATE_SIGNAL: &str = "TYPO3\\CMS\\Backend\\Utility\\BackendUtility::getUpdateSignal";

/// `BackendUtility::setUpdateSignal()`; an empty `set` removes all signals. On the command
/// line (where the oracles run) nothing is stored.
pub(crate) fn set_update_signal(
    shell: &Shell<'_, '_>,
    set: &str,
    parameter: Value,
) -> Result<(), Error> {
    let scope = shell.scope;
    if scope.backend.configuration.cli {
        return Ok(());
    }
    let ctx = scope.auth();
    let mut user = scope.user.borrow_mut();
    let user = user.as_mut().expect("backend user");
    let mut data = match user.module_data(&ctx, UPDATE_SIGNAL, "ses") {
        Some(Value::Array(data)) => data,
        _ => Array::new(),
    };
    if set.is_empty() {
        data = Array::new();
    } else {
        data.insert(
            set,
            Value::Array(
                [("set", Value::from(set)), ("parameter", parameter)]
                    .into_iter()
                    .collect(),
            ),
        );
    }
    user.push_module_data(&ctx, UPDATE_SIGNAL, Value::Array(data), false)
}

/// `ImmediateActionElement::dispatchCustomEvent($name, null, true)` as markup.
fn dispatch_custom_event(name: &str) -> String {
    let arguments: Array = [Value::from(name), Value::Null, Value::Bool(true)]
        .into_iter()
        .collect();
    format!(
        "<typo3-immediate-action {}></typo3-immediate-action>",
        typo3_backend_utility::php::implode_attributes(&[
            (
                "action".to_string(),
                "TYPO3.Backend.Event.EventDispatcher.dispatchCustomEvent".to_string()
            ),
            (
                "args".to_string(),
                crate::shell::json_for_html_attribute(&Value::Array(arguments))
            ),
        ])
    )
}

/// `BackendUtility::getUpdateSignalDetails()`: the markup of the pending update signals, which
/// are reset.
pub(crate) fn update_signal_details(shell: &Shell<'_, '_>) -> Result<Vec<String>, Error> {
    let data = {
        let scope = shell.scope;
        let ctx = scope.auth();
        let user = scope.user.borrow();
        user.as_ref()
            .and_then(|user| user.module_data(&ctx, UPDATE_SIGNAL, "ses"))
    };
    let Some(Value::Array(data)) = data.filter(|data| data.to_bool()) else {
        return Ok(Vec::new());
    };
    let mut html = Vec::new();
    for (set, _) in data.iter() {
        let set = crate::php::key_string(set);
        match set.as_str() {
            "updatePageTree" => html.push(dispatch_custom_event("typo3:pagetree:refresh")),
            "updateFolderTree" => html.push(dispatch_custom_event("typo3:filestoragetree:refresh")),
            "updateSystemInformationMenu" => html.push(dispatch_custom_event(
                "typo3:system-information-menu:update",
            )),
            other => {
                return Err(Error::unsupported(format!("the update signal {other}")));
            }
        }
    }
    set_update_signal(shell, "", Value::Null)?;
    Ok(html)
}
