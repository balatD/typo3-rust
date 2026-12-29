//! The bridge from a backend request to `typo3-datahandler`: the DataHandler's environment
//! with the services of the request (page TSconfig, labels of the user's language, `EXT:` files,
//! the content element restrictions of backend layouts, the rich text transformation of
//! `typo3-html`, FAL of `typo3-resource`), `printLogErrorMessages()` into the flash
//! message queue of the session, the session part of `FlashMessageQueue` and
//! `BackendUtility::setUpdateSignal()`.

use std::any::Any;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use typo3_datahandler::records::Db;
use typo3_extbase::event::{
    AfterFlexFormDataStructureIdentifierInitializedEvent, AfterFlexFormDataStructureParsedEvent,
};

use typo3_datahandler::{
    ContentElementRestrictions, DataHandler, Environment, FileResolver, FileStorages,
    LabelProvider, PageTsConfigProvider, ResolvedLink, RichtextContext, RichtextProcessor, Site,
    SiteConfigurations, SiteLanguage, StoredFile,
};
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_html::rte_html_parser::{RteEnvironment, RteHtmlParser};
use typo3_php::{Array, Key, Value};
use typo3_resource::datahandler::DataHandlerStorages;

use crate::Error;
use crate::form_engine::render::rich_text;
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
    storages: Storages<'s, 'a>,
    links: OnceCell<typo3_html::link_service::LinkService>,
    /// For the hooks of extensions, created on first use.
    extbase: OnceCell<Rc<typo3_extbase::Extbase>>,
}

/// FAL of the request for the core hooks, created on first use.
struct Storages<'s, 'a> {
    shell: &'s Shell<'s, 'a>,
    fal: OnceCell<crate::fal::BackendFal<'s>>,
}

impl<'s> Storages<'s, '_> {
    fn with<T>(
        &self,
        action: impl FnOnce(&DataHandlerStorages<'_, 's>) -> Result<T, typo3_datahandler::Error>,
    ) -> Result<T, typo3_datahandler::Error> {
        if self.fal.get().is_none() {
            let fal = crate::fal::fal(self.shell).map_err(to_data_handler_error)?;
            let _ = self.fal.set(fal);
        }
        let fal = self.fal.get().expect("set");
        let user = fal.user.as_ref().ok_or_else(|| {
            typo3_datahandler::Error::Unsupported("FAL without backend user".into())
        })?;
        action(&DataHandlerStorages {
            fal: &fal.fal,
            user,
        })
    }
}

impl FileStorages for Storages<'_, '_> {
    fn retrieve_file_or_folder(
        &self,
        input: &str,
    ) -> Result<Option<StoredFile>, typo3_datahandler::Error> {
        self.with(|storages| storages.retrieve_file_or_folder(input))
    }

    fn file_by_combined_identifier(
        &self,
        identifier: &str,
    ) -> Result<Option<StoredFile>, typo3_datahandler::Error> {
        self.with(|storages| storages.file_by_combined_identifier(identifier))
    }

    fn uses_disallowed_file_mount(
        &self,
        file_uid: i64,
        action: &str,
    ) -> Result<bool, typo3_datahandler::Error> {
        self.with(|storages| storages.uses_disallowed_file_mount(file_uid, action))
    }

    fn check_file_action_permission(
        &self,
        file_uid: i64,
        action: &str,
    ) -> Result<bool, typo3_datahandler::Error> {
        self.with(|storages| storages.check_file_action_permission(file_uid, action))
    }

    fn update_index_entry(&self, file_uid: i64) -> Result<(), typo3_datahandler::Error> {
        self.with(|storages| storages.update_index_entry(file_uid))
    }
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

/// The registered handlers; those of the core are for select fields, whose items the DataHandler
/// does not need.
impl typo3_datahandler::ItemsProcessor for Services<'_, '_> {
    fn process_items(
        &self,
        items: &Array,
        context: &typo3_datahandler::context::ItemsContext<'_>,
    ) -> Option<Result<Array, String>> {
        let text = |name: &str| {
            context
                .config
                .get(&Key::from(name))
                .map(to_string)
                .unwrap_or_default()
        };
        if context
            .config
            .get(&Key::from("itemsProcessors"))
            .is_some_and(Value::to_bool)
        {
            return None;
        }
        let processor = self
            .shell
            .scope
            .backend
            .configuration
            .items_processors
            .get(&text("itemsProcFunc"))?;
        let context = crate::items_processor::ItemsProcessorContext {
            table: context.table,
            field: context.field,
            row: context.row,
            config: context.config,
        };
        match processor(&context, items.clone()) {
            Ok(items) => Some(Ok(crate::items_processor::normalize_items(
                &items,
                &text("type"),
            ))),
            Err(Error::Exception { message, .. }) => Some(Err(message)),
            Err(_) => None,
        }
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

    fn storages(&self) -> Option<&dyn FileStorages> {
        Some(&self.storages)
    }

    fn site_configurations(&self) -> Option<&dyn SiteConfigurations> {
        Some(self)
    }

    fn resolve_link(&self, link: &str) -> Result<Option<ResolvedLink>, typo3_datahandler::Error> {
        let links = match self.links.get() {
            Some(links) => links,
            None => {
                let links = link_service(self.shell).map_err(to_data_handler_error)?;
                self.links.get_or_init(|| links)
            }
        };
        match links.resolve(link.as_bytes()) {
            Ok(link) => {
                let part = |name: &str| path(&link, &[name]).map(to_string).unwrap_or_default();
                Ok(Some(ResolvedLink::Known {
                    kind: part("type"),
                    identifier: part("identifier"),
                }))
            }
            Err(typo3_html::Error::Exception { class, .. })
                if class == typo3_html::link_service::UNKNOWN_LINK_HANDLER_EXCEPTION =>
            {
                Ok(Some(ResolvedLink::Unknown))
            }
            Err(error) => Err(to_data_handler_error(rich_text::html_error(error))),
        }
    }

    fn modify_data_structure_identifier(
        &self,
        table: &str,
        field: &str,
        row: &Array,
        identifier: Array,
    ) -> Result<Array, typo3_datahandler::Error> {
        let event = || AfterFlexFormDataStructureIdentifierInitializedEvent {
            table_name: table.into(),
            field_name: field.into(),
            row: row.clone(),
            identifier: identifier.clone(),
        };
        let event = crate::extbase::dispatch(self.shell, event).map_err(to_data_handler_error)?;
        Ok(event.map_or(identifier, |event| event.identifier))
    }

    fn modify_data_structure(
        &self,
        data_structure: Array,
        identifier: &Array,
    ) -> Result<Array, typo3_datahandler::Error> {
        let event =
            crate::extbase::dispatch(self.shell, || AfterFlexFormDataStructureParsedEvent {
                data_structure: data_structure.clone(),
                identifier: identifier.clone(),
            })
            .map_err(to_data_handler_error)?;
        Ok(event.map_or(data_structure, |event| event.data_structure))
    }
}

impl typo3_datahandler::HookHost for Services<'_, '_> {
    fn services(&self) -> Result<Rc<dyn Any>, typo3_datahandler::Error> {
        if let Some(extbase) = self.extbase.get() {
            return Ok(extbase.clone());
        }
        let extbase = crate::extbase::for_hooks(self.shell).map_err(to_data_handler_error)?;
        Ok(self.extbase.get_or_init(|| extbase).clone())
    }

    fn enqueue_flash_message(
        &self,
        title: &str,
        message: &str,
        severity: i64,
    ) -> Result<(), typo3_datahandler::Error> {
        let message = FlashMessage {
            message: message.into(),
            title: title.into(),
            severity: Severity::try_from(severity).unwrap_or(Severity::Ok),
            store_in_session: true,
        };
        enqueue_in_session(self.shell, FLASH_MESSAGES, message).map_err(to_data_handler_error)
    }

    fn request_id(&self) -> String {
        self.shell.scope.globals.request_id.short.clone()
    }

    fn set_update_signal(
        &self,
        name: &str,
        parameter: Value,
    ) -> Result<(), typo3_datahandler::Error> {
        set_update_signal(self.shell, name, parameter).map_err(to_data_handler_error)
    }
}

impl SiteConfigurations for Services<'_, '_> {
    fn create_basic_site(
        &self,
        identifier: &str,
        root_page_id: i64,
        entry_point: &str,
    ) -> Result<Option<Vec<Site>>, typo3_datahandler::Error> {
        crate::site_writer::create_basic_site(self.shell, identifier, root_page_id, entry_point)
            .map(|created| created.then(|| sites(self.shell)))
            .map_err(to_data_handler_error)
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
}

/// `SanitizerBuilderFactory` with the presets of `SYS/htmlSanitizer`.
pub(crate) fn sanitizer_builders(
    shell: &Shell<'_, '_>,
) -> (
    typo3_html::SanitizerBuilderFactory,
    typo3_html::RequestContext,
) {
    let scope = shell.scope;
    let lock_root_paths = match path(&scope.instance.backend, &["lockRootPath"]) {
        Some(Value::Array(paths)) => paths
            .values()
            .map(|path| to_string(path).into_bytes())
            .collect(),
        Some(path) if !to_string(path).is_empty() => vec![to_string(path).into_bytes()],
        _ => Vec::new(),
    };
    let params = &shell.request.normalized_params;
    let context = typo3_html::RequestContext {
        request_host: Some(params.request_host.clone().into_bytes()),
        project_path: scope.instance.environment.project_path.clone().into_bytes(),
        lock_root_paths,
    };
    let mut factory = typo3_html::SanitizerBuilderFactory::with_default_presets(context.clone());
    if let Some(Value::Array(presets)) = scope.sys(&["htmlSanitizer"]) {
        factory.presets = presets
            .iter()
            .map(|(key, class)| (crate::php::key_string(key), to_string(class)))
            .collect();
    }
    (factory, context)
}

/// The environment of the `RteHtmlParser` of a backend request: the sanitizers, the link handlers of `SYS/linkHandler` with the files and folders of FAL
/// as the user of the request sees them.
pub(crate) fn rte_environment(shell: &Shell<'_, '_>) -> Result<RteEnvironment, Error> {
    let scope = shell.scope;
    let (sanitizers, _) = sanitizer_builders(shell);
    let broken_link_analysis: Option<std::rc::Rc<typo3_html::rte_html_parser::BrokenLinkAnalysis>> =
        if scope.instance.packages.is_active("linkvalidator") {
            Some(std::rc::Rc::new(|_: &[u8], _: &Array| {
                Err(typo3_html::Error::unsupported(
                    "the broken link analysis of linkvalidator",
                ))
            }))
        } else {
            None
        };
    Ok(RteEnvironment {
        html_sanitize_rte: scope.feature("security.backend.htmlSanitizeRte"),
        sanitizers,
        link_service: link_service(shell)?,
        broken_link_analysis,
    })
}

/// `LinkService` with the handlers of `SYS/linkHandler` and the files the user may see.
fn link_service(shell: &Shell<'_, '_>) -> Result<typo3_html::link_service::LinkService, Error> {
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
    let instance = scope.instance;
    let mut resources = typo3_resource::link_service::LinkResources::new(
        instance.connection.clone(),
        &instance.tca,
        instance.environment.clone(),
        crate::fal::configuration(shell),
        scope.globals.exec_time,
    );
    resources.user = crate::fal::user_data(shell)?;
    resources.clock = crate::fal::clock;
    resources.case_sensitive_file_system = scope.backend.configuration.case_sensitive_file_system;
    resources.extension_url = Some(typo3_frontend::extension_url(
        scope.backend.resources.clone(),
    ));
    resources.request = Some(typo3_resource::Request {
        application: typo3_resource::ApplicationType::Backend,
        entry_script_url: format!("{}index.php", shell.request.normalized_params.site_url),
        eid: false,
    });
    let mut link_service = typo3_html::link_service::LinkService::new(std::rc::Rc::new(resources));
    if let Some(handlers) = pairs(system("linkHandler")) {
        link_service.handlers = handlers;
    }
    link_service.default_scheme = scope.sys_string(&["defaultScheme"]);
    Ok(link_service)
}

impl<'s, 'a> Richtext<'s, 'a> {
    fn new(shell: &'s Shell<'s, 'a>) -> Result<Self, Error> {
        Ok(Self {
            shell,
            parser: RefCell::new(RteHtmlParser::new(rte_environment(shell)?)),
        })
    }

    /// `RteRichtextProcessor::transform()`.
    fn transform(&self, context: &RichtextContext<'_>, value: &str) -> Result<String, Error> {
        let configuration = rich_text::richtext_configuration(
            self.shell,
            context.table,
            context.field,
            context.real_pid,
            context.record_type,
            context.config,
        )?;
        let proc = match configuration.get(&Key::from("proc.")) {
            Some(Value::Array(proc)) => proc.clone(),
            _ => Array::new(),
        };
        let transformed = self
            .parser
            .borrow_mut()
            .transform_text_for_persistence(value.as_bytes(), &proc)
            .map_err(rich_text::html_error)?;
        String::from_utf8(transformed).map_err(|_| {
            Error::unsupported("rich text that is not valid UTF-8 after the transformation")
        })
    }
}

impl RichtextProcessor for Richtext<'_, '_> {
    fn transform_for_persistence(
        &self,
        context: &RichtextContext<'_>,
        value: &str,
    ) -> Option<Result<String, typo3_datahandler::Error>> {
        Some(
            self.transform(context, value)
                .map_err(to_data_handler_error),
        )
    }
}

/// A failure of the backend helpers as DataHandler error.
pub(crate) fn to_data_handler_error(error: Error) -> typo3_datahandler::Error {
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
        .sites()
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

/// The page caches of the instance with `DataHandlerClearCachePostProcHook` of EXT:tstemplate: a
/// changed TypoScript record flushes all pages.
struct PageCaches<'a> {
    pages: &'a typo3_frontend::PageCache,
    has_template_hook: bool,
}

impl typo3_core::PageCaches for PageCaches<'_> {
    fn flush(&self) {
        self.pages.flush();
    }

    fn flush_by_tags(&self, tags: &[String]) {
        if self.has_template_hook && tags.iter().any(|tag| tag == "sys_template") {
            self.pages.flush();
        } else {
            self.pages.flush_by_tags(tags);
        }
    }
}

/// Runs `f` with a `DataHandler` acting for the backend user of the request
/// (`GeneralUtility::makeInstance(DataHandler::class)`).
pub(crate) fn with_data_handler<R>(
    shell: &Shell<'_, '_>,
    f: impl FnOnce(&mut DataHandler<'_>) -> Result<R, Error>,
) -> Result<R, Error> {
    let log_ip = shell.scope.log_ip();
    with_environment(shell, |environment, user| {
        let mut data_handler = DataHandler::new(environment, user);
        data_handler.set_log_ip(&log_ip);
        f(&mut data_handler)
    })
}

/// Runs `f` with the DataHandler environment of the request and the backend user.
pub(crate) fn with_environment<R>(
    shell: &Shell<'_, '_>,
    f: impl FnOnce(&Environment<'_>, &typo3_authentication::BackendUser) -> Result<R, Error>,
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
        storages: Storages {
            shell,
            fal: OnceCell::new(),
        },
        links: OnceCell::new(),
        extbase: OnceCell::new(),
    };
    let richtext = Richtext::new(shell)?;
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
    let page_caches = PageCaches {
        pages: &scope.instance.page_cache,
        has_template_hook: scope.instance.packages.is_active("tstemplate"),
    };
    let security = crate::sudo_mode::Hooks { shell };
    let hooks = scope.instance.extbase().data_handler_hooks.clone();
    let environment = Environment {
        connection: &scope.instance.connection,
        tca: &scope.instance.tca,
        exec_time: scope.globals.exec_time,
        workspaces_loaded: scope.instance.packages.is_active("workspaces"),
        page_ts_config: &services,
        labels: &services,
        files: &services,
        items_processor: &services,
        content_restrictions: &services,
        richtext: &richtext,
        password_hashing,
        password_policies: match scope.sys(&["passwordPolicies"]) {
            Some(Value::Array(policies)) => policies.clone(),
            _ => Array::new(),
        },
        system_maintainers,
        sites: RefCell::new(sites(shell)),
        default_permissions,
        timezone: scope
            .backend
            .configuration
            .system_information
            .timezone
            .clone(),
        page_caches: Some(&page_caches),
        security: Some(&security),
        hooks: Some(&hooks),
        hook_host: Some(&services),
        events: scope.instance.events.clone(),
    };
    f(&environment, &user)
}

/// `DataHandler::printLogErrorMessages()`: the errors the user caused in this second, as flash
/// messages stored in the session; the affected records (`table.uid`).
pub(crate) fn print_log_error_messages(shell: &Shell<'_, '_>) -> Result<Vec<String>, Error> {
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
    let mut affected = Vec::new();
    for row in rows {
        let row = typo3_authentication::row_to_array(&row);
        affected.push(format!(
            "{}.{}",
            row.get(&Key::from("tablename"))
                .map(to_string)
                .unwrap_or_default(),
            row.get(&Key::from("recuid"))
                .map(to_string)
                .unwrap_or_default()
        ));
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
    Ok(affected)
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
    dispatch_custom_event_with(name, Value::Null)
}

/// `ImmediateActionElement::dispatchCustomEvent($name, $details, true)` as markup.
fn dispatch_custom_event_with(name: &str, details: Value) -> String {
    let arguments: Array = [Value::from(name), details, Value::Bool(true)]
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
                crate::php::htmlspecialchars(&crate::shell::json_for_html_attribute(
                    &Value::Array(arguments)
                ))
            ),
        ])
    )
}

/// `ImmediateActionElement::forAction($action)` as markup.
fn immediate_action(action: &str) -> String {
    format!(
        "<typo3-immediate-action {}></typo3-immediate-action>",
        typo3_backend_utility::php::implode_attributes(&[(
            "action".to_string(),
            action.to_string()
        )])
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
    let event = "typo3:system-information-menu:update";
    for (set, signal) in data.iter() {
        let set = crate::php::key_string(set);
        let parameter = match signal {
            Value::Array(signal) => signal.get(&Key::from("parameter")).cloned(),
            _ => None,
        }
        .unwrap_or(Value::Null);
        let detail = |entries: &[(&str, Value)]| {
            Value::Array(entries.iter().map(|(k, v)| (*k, v.clone())).collect())
        };
        let part = |name: &str| match &parameter {
            Value::Array(parameter) => parameter.get(&Key::from(name)).cloned(),
            _ => None,
        };
        match set.as_str() {
            "updatePageTree" => html.push(dispatch_custom_event("typo3:pagetree:refresh")),
            "updateFolderTree" => html.push(dispatch_custom_event("typo3:filestoragetree:refresh")),
            "updateSystemInformationMenu" => html.push(dispatch_custom_event(event)),
            "updateColorScheme" => html.push(dispatch_custom_event_with(
                "typo3:color-scheme:update",
                detail(&[("colorScheme", parameter)]),
            )),
            "updateTheme" => html.push(dispatch_custom_event_with(
                "typo3:theme:update",
                detail(&[("theme", parameter)]),
            )),
            "updateTitleFormat" => html.push(dispatch_custom_event_with(
                "typo3:title-format:update",
                detail(&[("format", parameter)]),
            )),
            "updateDateTimeFirstDayOfWeek" => html.push(dispatch_custom_event_with(
                "typo3:date-time-first-day-of-week:update",
                detail(&[("dow", parameter)]),
            )),
            "updateBackendLanguage" => html.push(dispatch_custom_event_with(
                "typo3:backend-language:update",
                detail(&[("language", part("language").unwrap_or(Value::Null))]),
            )),
            // upstream updates the system information as well
            "updatePersistent" => {
                let empty = || Value::from("");
                html.push(dispatch_custom_event_with(
                    "typo3:persistent:update",
                    detail(&[
                        ("fieldName", part("fieldName").unwrap_or_else(empty)),
                        ("value", part("value").unwrap_or_else(empty)),
                    ]),
                ));
                html.push(dispatch_custom_event(event));
            }
            "updateTopbar" => html.push(immediate_action("TYPO3.Backend.Topbar.refresh")),
            other => {
                let registry = &shell.scope.instance.extbase().registry;
                let Some(handler) = registry.update_signal(other) else {
                    return Err(Error::unsupported(format!("the update signal {other}")));
                };
                let mut renderer = shell.renderer.borrow_mut();
                renderer
                    .add_java_script_module_instruction(handler(&parameter))
                    .map_err(crate::page::page_renderer_error)?;
            }
        }
    }
    set_update_signal(shell, "", Value::Null)?;
    Ok(html)
}
