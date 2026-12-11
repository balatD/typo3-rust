//! The bridge from the request scope of the backend to the [`typo3_datahandler::Environment`]:
//! the services the DataHandler reads of the instance (page TSconfig, labels, files of flex form
//! data structures, the content element restrictions of backend layouts, sites, the
//! configuration), backed by the ported helpers of the backend.

use typo3_datahandler::records::Db;
use typo3_datahandler::{
    ContentElementRestrictions, Environment, FileResolver, LabelProvider, NoItemsProcessors,
    NoRichtextProcessor, PageTsConfigProvider,
};
use typo3_php::{Array, Value};

use crate::Error;
use crate::php::path;
use crate::shell::Shell;

/// The services of an [`Environment`] for one request.
pub(crate) struct Services<'h, 's, 'a> {
    utility: typo3_backend_utility::Context<'h>,
    shell: &'h Shell<'s, 'a>,
}

impl<'h, 's, 'a> Services<'h, 's, 'a> {
    pub fn new(shell: &'h Shell<'s, 'a>) -> Self {
        Self {
            utility: shell.utility(),
            shell,
        }
    }

    /// The environment of a DataHandler run. The user TSconfig is computed beforehand: the
    /// DataHandler borrows the backend user while it runs.
    pub fn environment(&self) -> Result<Environment<'_>, Error> {
        self.shell.ts_config()?;
        let scope = self.shell.scope;
        let backend = &scope.backend.configuration.backend;
        let mut password_hashing = Array::new();
        if let Some(value) = path(backend, &["passwordHashing"]) {
            password_hashing.insert("BE", value.clone());
        }
        if let Some(value) = path(&scope.instance.frontend, &["passwordHashing"]) {
            password_hashing.insert("FE", value.clone());
        }
        let system_maintainers = match scope.sys(&["systemMaintainers"]) {
            Some(Value::Array(uids)) => uids.values().map(crate::php::to_int).collect(),
            _ => Vec::new(),
        };
        let sites = scope
            .instance
            .sites
            .sites
            .values()
            .map(|site| typo3_datahandler::Site {
                identifier: site.identifier.clone(),
                root_page_id: site.root_page_id,
                languages: site
                    .languages
                    .values()
                    .map(|language| typo3_datahandler::SiteLanguage {
                        language_id: language.language_id,
                        title: language.title.clone(),
                        enabled: language.enabled,
                    })
                    .collect(),
            })
            .collect();
        let default_permissions = match path(backend, &["defaultPermissions"]) {
            Some(Value::Array(permissions)) => permissions.clone(),
            _ => Array::new(),
        };
        Ok(Environment {
            connection: &scope.instance.connection,
            tca: &scope.instance.tca,
            exec_time: scope.globals.exec_time,
            workspaces_loaded: scope.instance.packages.get("workspaces").is_some(),
            page_ts_config: self,
            labels: self,
            files: self,
            items_processor: &NoItemsProcessors,
            content_restrictions: self,
            richtext: &NoRichtextProcessor,
            password_hashing,
            system_maintainers,
            sites,
            default_permissions,
            timezone: scope
                .backend
                .configuration
                .system_information
                .timezone
                .clone(),
            remote_address: scope.remote_address.clone(),
        })
    }
}

/// An error of the backend as error of the DataHandler.
pub(crate) fn to_data_handler_error(error: Error) -> typo3_datahandler::Error {
    match error {
        Error::Exception {
            class,
            code,
            message,
        } => typo3_datahandler::Error::Exception {
            class,
            code,
            message,
        },
        Error::Unsupported(what) => typo3_datahandler::Error::Unsupported(what),
        other => typo3_datahandler::Error::Database(other.to_string()),
    }
}

/// An error of the DataHandler as error of the backend.
pub(crate) fn from_data_handler_error(error: typo3_datahandler::Error) -> Error {
    match error {
        typo3_datahandler::Error::Exception {
            class,
            code,
            message,
        } => Error::exception(&class, code, message),
        typo3_datahandler::Error::Unsupported(what) => Error::unsupported(what),
        typo3_datahandler::Error::Database(message) => Error::engine(message),
    }
}

impl PageTsConfigProvider for Services<'_, '_, '_> {
    fn page_ts_config(
        &self,
        page_id: i64,
        _db: &Db<'_>,
    ) -> Result<Array, typo3_datahandler::Error> {
        typo3_backend_utility::tsconfig::pages_ts_config(&self.utility, page_id)
            .map(|ts_config| (*ts_config).clone())
            .map_err(to_data_handler_error)
    }
}

impl LabelProvider for Services<'_, '_, '_> {
    fn label(&self, reference: &str) -> String {
        self.utility.language.sl(reference).unwrap_or_default()
    }
}

impl FileResolver for Services<'_, '_, '_> {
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
        Some(std::path::PathBuf::from(
            instance.environment.real_path(&file),
        ))
    }
}

impl ContentElementRestrictions for Services<'_, '_, '_> {
    fn column_configuration(
        &self,
        page_id: i64,
        col_pos: i64,
        _db: &Db<'_>,
    ) -> Result<Option<Array>, typo3_datahandler::Error> {
        crate::page_layout::backend_layout::column_configuration_of_page(
            self.shell, page_id, col_pos,
        )
        .map_err(to_data_handler_error)
    }
}
