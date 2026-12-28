//! `typo3/cms-form`: forms that are described by YAML. Templates, labels, TypoScript and the
//! configuration of the form elements come from the files of the extension.
//!
//! [`Forms`] is the entrance: the configuration and the form definitions of all storages for the
//! user of the request.

mod array;
pub mod cleanup;
pub mod configuration;
mod controller;
mod conversion;
pub mod data;
mod editor;
mod elements;
pub mod event;
pub mod finisher;
mod flex_form;
mod form_value;
mod inheritance;
mod listeners;
mod lists;
mod manager;
pub mod model;
mod page_preview;
pub mod persistence;
mod preview;
mod references;
mod renderer;
pub mod runtime;
pub mod security;
mod signature;
pub mod state;
pub mod storage;
mod translation;
pub mod translation_frontend;
mod upload;
mod validation;
mod view_helpers;

use std::cell::OnceCell;
use std::rc::Rc;

use typo3_authentication::BackendUser;
use typo3_extbase::configuration::ConfigurationType;
use typo3_extbase::mvc::{ActionContext, ModuleHost};
use typo3_extbase::{Error, Extbase, Extension, Result};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

/// Prefixes a class with the namespace of the extension.
macro_rules! class {
    ($name:literal) => {
        concat!("TYPO3\\CMS\\Form\\", $name)
    };
}
use class;

pub use preview::render_preview;
pub use upload::upload_folder_name;

/// The classes of the extension.
pub fn extension() -> Extension {
    let guard = Rc::new(security::FormDefinitionPersistenceGuard::default());
    let hook = security::FormDefinitionDataHandlerHook(guard.clone());
    let slot = Rc::new(security::FilePersistenceSlot::default());
    let extension = view_helpers::register(editor::register(Extension::new("form")));
    security::listen_to_files(extension, &slot)
        .controller(controller::FormFrontendController)
        .provide(configuration::Cache::default())
        .provide(guard)
        .provide(slot)
        .data_handler_hook(security::HOOK, hook)
        .evaluation(flex_form::EVALUATION, flex_form::evaluate_email)
        .listen(flex_form::modify_identifier)
        .listen(flex_form::modify_data_structure)
        .listen_to_core(lists::modify_record_actions)
        .listen_to_core(lists::modify_table_actions)
        .listen_to_core(lists::modify_record_row)
        .listen_to_core(lists::modify_file_actions)
        .hide_context_menu_items(lists::hidden_context_menu_items)
        .controller(manager::FormManagerController)
        .preview_renderer(page_preview::RENDERER, page_preview::render)
        .listen(listeners::format_date)
        .listen(listeners::translate_default_value)
        .listen(listeners::validate_advanced_password)
        .validator(validation::EMPTY, validation::Empty)
        .validator(validation::COUNT, validation::Count)
        .validator(validation::DATE_RANGE, validation::DateRange)
        .validator(validation::FILE_SIZE, validation::FileSize)
        .validator(validation::MIME_TYPE, validation::MimeType)
        .command(cleanup::command())
}

/// The forms as a user sees them. A frontend request has no user: no permission of a backend user
/// is given then, and reading a form does not ask for one.
pub struct Forms<'h> {
    extbase: Rc<Extbase>,
    user: Option<BackendUser>,
    settings: OnceCell<Array>,
    host: Option<&'h dyn ModuleHost>,
}

impl<'h> Forms<'h> {
    /// `user` is `$GLOBALS['BE_USER']`. The access to files is that of the user of the request.
    pub fn new(extbase: &Rc<Extbase>, user: Option<BackendUser>) -> Self {
        Self {
            extbase: extbase.clone(),
            user,
            settings: OnceCell::new(),
            host: None,
        }
    }

    /// The forms for a backend module, which can change records.
    pub fn of_module(context: &ActionContext<'h>) -> Result<Self> {
        let user = context.extbase.services().backend_user()?;
        Ok(Self {
            host: Some(context.module_host()?),
            ..Self::new(&context.extbase, Some(user))
        })
    }

    pub(crate) fn host(&self) -> Result<&'h dyn ModuleHost> {
        self.host
            .ok_or_else(|| Error::unsupported("changing form records outside of a backend module"))
    }

    pub fn extbase(&self) -> &Rc<Extbase> {
        &self.extbase
    }

    pub fn user(&self) -> Option<&BackendUser> {
        self.user.as_ref()
    }

    /// `getFormSettings()`: the configuration for the current request.
    pub fn settings(&self) -> Result<Array> {
        if let Some(settings) = self.settings.get() {
            return Ok(settings.clone());
        }
        let request = self.extbase.services().request();
        let settings = configuration::yaml_configuration(
            &self.extbase,
            &self.typoscript_settings()?,
            request.is_frontend(),
            Some(&request).filter(|request| request.is_frontend()),
        )?;
        Ok(self.settings.get_or_init(|| settings).clone())
    }

    /// The TypoScript settings of "tx_form".
    pub fn typoscript_settings(&self) -> Result<Array> {
        self.extbase.configuration_manager().get_configuration(
            ConfigurationType::Settings,
            Some("form"),
            None,
        )
    }

    /// `ConfigurationService::getPrototypeConfiguration()`.
    pub fn prototype(&self, name: &str) -> Result<Array> {
        match self.settings()?.at(&["prototypes", name]) {
            Some(Value::Array(prototype)) => Ok(prototype.clone()),
            None | Some(Value::Null) => Err(Error::new(
                class!("Domain\\Configuration\\Exception\\PrototypeNotFoundException"),
                1475924277,
                format!("The Prototype \"{name}\" was not found."),
            )),
            Some(_) => Err(Error::unsupported(format!(
                "the prototype \"{name}\" that is no mapping"
            ))),
        }
    }

    pub fn persistence(&self) -> persistence::FormPersistenceManager<'_> {
        persistence::FormPersistenceManager { forms: self }
    }

    /// An array in the settings of the "persistenceManager".
    fn persistence_setting(&self, name: &str) -> Result<Array> {
        let settings = self.settings()?;
        let setting = settings.array_at(&["persistenceManager", name]);
        Ok(setting.cloned().unwrap_or_default())
    }

    fn persistence_flag(&self, name: &str) -> Result<bool> {
        let settings = self.settings()?;
        let flag = settings.at(&["persistenceManager", name]);
        Ok(flag.is_some_and(Value::to_bool))
    }
}
