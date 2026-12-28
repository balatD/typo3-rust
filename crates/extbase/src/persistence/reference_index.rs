//! `ReferenceIndex::updateRefIndexTable()` with what it needs of the host.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use typo3_authentication::BackendUser;
use typo3_authentication::user::GroupData;
use typo3_database::Row;
use typo3_datahandler::context::{
    Ctx, Environment, NoContentRestrictions, NoItemsProcessors, NoLabels, NoRichtextProcessor,
    PageTsConfigProvider,
};
use typo3_datahandler::php::{int_at, string_at};
use typo3_datahandler::records::Db;
use typo3_datahandler::schema::SchemaFactory;
use typo3_datahandler::{Error as DataHandlerError, FileResolver, FileStorages, StoredFile};
use typo3_php::Array;
use typo3_resource::datahandler::DataHandlerStorages;
use typo3_resource::user::BackendUserData;

use crate::{Error, Extbase, Result};

/// Resolves the files and FAL objects that soft references and flex forms name.
struct Files<'a>(&'a Extbase);

impl FileResolver for Files<'_> {
    fn resolve(&self, path: &str) -> Option<PathBuf> {
        let fluid = self.0.services().fluid();
        let services = fluid.services();
        let environment = &services.environment;
        let file = typo3_core::path::get_file_abs_file_name(environment, &services.packages, path);
        (!file.is_empty() && environment.is_file(&file)).then(|| environment.real_path(&file))
    }

    fn storages(&self) -> Option<&dyn FileStorages> {
        Some(self)
    }
}

impl Files<'_> {
    fn with<T>(
        &self,
        call: impl FnOnce(&DataHandlerStorages) -> Result<T, DataHandlerError>,
    ) -> Result<T, DataHandlerError> {
        let files = self
            .0
            .services()
            .files()
            .map_err(|error| DataHandlerError::unsupported(error.to_string()))?;
        call(&DataHandlerStorages {
            fal: &files.fal(),
            user: &BackendUserData::default(),
        })
    }
}

impl FileStorages for Files<'_> {
    fn retrieve_file_or_folder(&self, input: &str) -> Result<Option<StoredFile>, DataHandlerError> {
        self.with(|storages| storages.retrieve_file_or_folder(input))
    }

    fn file_by_combined_identifier(
        &self,
        identifier: &str,
    ) -> Result<Option<StoredFile>, DataHandlerError> {
        self.with(|storages| storages.file_by_combined_identifier(identifier))
    }

    fn uses_disallowed_file_mount(&self, _: i64, _: &str) -> Result<bool, DataHandlerError> {
        Err(not_for_references())
    }

    fn check_file_action_permission(&self, _: i64, _: &str) -> Result<bool, DataHandlerError> {
        Err(not_for_references())
    }

    fn update_index_entry(&self, _: i64) -> Result<(), DataHandlerError> {
        Err(not_for_references())
    }
}

/// Parts of the DataHandler that compiling references does not call.
fn not_for_references() -> DataHandlerError {
    DataHandlerError::unsupported("the DataHandler in Extbase")
}

struct NoPageTsConfig;

impl PageTsConfigProvider for NoPageTsConfig {
    fn page_ts_config(&self, _: i64, _: &Db<'_>) -> Result<Array, DataHandlerError> {
        Err(not_for_references())
    }
}

pub(super) fn update(
    extbase: &Extbase,
    schema: Rc<SchemaFactory>,
    table: &str,
    uid: i64,
) -> Result<()> {
    let services = extbase.services();
    let (connection, tca) = (services.connection(), services.tca());
    let files = Files(extbase);
    let environment = Environment {
        connection: &connection,
        tca: &tca,
        exec_time: services.exec_time(),
        workspaces_loaded: false,
        page_ts_config: &NoPageTsConfig,
        labels: &NoLabels,
        files: &files,
        items_processor: &NoItemsProcessors,
        content_restrictions: &NoContentRestrictions,
        richtext: &NoRichtextProcessor,
        password_hashing: Array::new(),
        password_policies: Array::new(),
        system_maintainers: Vec::new(),
        sites: RefCell::new(Vec::new()),
        default_permissions: Array::new(),
        timezone: services.timezone().name(),
        page_caches: None,
        security: None,
        hooks: None,
        hook_host: None,
        events: Default::default(),
    };
    let user = BackendUser::from_state(
        Array::new(),
        GroupData::default(),
        Vec::new(),
        0,
        0,
        Array::new(),
        Array::new(),
    );
    let ctx = Ctx::with_schema(&environment, &user, schema);
    typo3_datahandler::refindex::update_ref_index_table(&ctx, table, uid, 0).map_err(|error| {
        match error {
            DataHandlerError::Exception {
                class,
                code,
                message,
            } => Error::new(class, code, message),
            DataHandlerError::Database(message) => {
                Error::new("Doctrine\\DBAL\\Exception", 0, message)
            }
            DataHandlerError::Unsupported(what) => Error::Unsupported(what),
        }
    })
}

/// `FileReference::delete()` of the core.
pub(crate) fn delete_file_reference(
    extbase: &Rc<Extbase>,
    reference: &typo3_resource::FileReference,
) -> Result<()> {
    const TABLE: &str = "sys_file_reference";
    let services = extbase.services();
    let error =
        |error: typo3_database::Error| Error::new("Doctrine\\DBAL\\Exception", 0, error.message);
    let uid: Row = [("uid".to_owned(), reference.uid().into())]
        .into_iter()
        .collect();
    let affected = match services.tca().soft_delete_field(TABLE) {
        Some(field) => {
            let deleted: Row = [(field, 1.into())].into_iter().collect();
            services.connection().update(TABLE, &deleted, &uid)
        }
        None => services.connection().delete(TABLE, &uid),
    }
    .map_err(error)?;
    if affected != 1 {
        return Ok(());
    }
    let schema = extbase
        .persistence_manager()
        .schema_factory(extbase)
        .clone();
    let properties = reference.reference_properties();
    let table = string_at(&properties, "tablenames");
    let record = int_at(&properties, "uid_foreign");
    update(extbase, schema.clone(), &table, record)?;
    update(extbase, schema, TABLE, reference.uid())
}
