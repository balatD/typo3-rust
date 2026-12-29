//! FAL for the file and folder link handlers of `typo3-html` ([`typo3_html::link_service::Resources`]).

use std::rc::Rc;

use typo3_core::{Environment, Tca};
use typo3_database::Connection;
use typo3_html::link_service::{Resource, Resources};

use crate::factory::{self, FileOrFolder};
use crate::file::AnyFile;
use crate::folder::Folder;
use crate::user::BackendUserData;
use crate::{Configuration, Error, Fal, Request, class};

/// The tables FAL reads.
const TABLES: [&str; 6] = [
    "sys_file",
    "sys_file_metadata",
    "sys_file_reference",
    "sys_file_storage",
    "sys_filemounts",
    "sys_file_processedfile",
];

/// What a `Fal` of a link resolution is made of; every lookup works on a fresh `Fal` (the link
/// service outlives the borrows of a request).
pub struct LinkResources {
    connection: Rc<Connection>,
    tca: Tca,
    environment: Environment,
    configuration: Configuration,
    exec_time: i64,
    /// The backend user whose file mounts restrict folder lookups.
    pub user: Option<BackendUserData>,
    pub request: Option<Request>,
    /// `time()`.
    pub clock: fn() -> i64,
    pub case_sensitive_file_system: bool,
    pub extension_url: Option<crate::ExtensionUrl>,
}

impl LinkResources {
    pub fn new(
        connection: Rc<Connection>,
        tca: &Tca,
        environment: Environment,
        configuration: Configuration,
        exec_time: i64,
    ) -> Self {
        let tables = TABLES
            .iter()
            .filter_map(|table| Some((table.to_string(), tca.table(table)?.clone())))
            .collect();
        Self {
            connection,
            tca: Tca::new(tables),
            environment,
            configuration,
            exec_time,
            user: None,
            request: None,
            clock: crate::context::system_time,
            case_sensitive_file_system: false,
            extension_url: None,
        }
    }

    fn fal(&self) -> Result<Fal<'_>, typo3_html::Error> {
        let mut fal = Fal::new(
            &self.connection,
            &self.tca,
            &self.environment,
            self.configuration.clone(),
            self.exec_time,
        );
        fal.request = self.request.clone();
        fal.clock = self.clock;
        fal.extension_url = self.extension_url.clone();
        fal.case_sensitive_file_system = self.case_sensitive_file_system;
        if let Some(user) = &self.user {
            fal.user = Some(crate::user::user(&fal, user).map_err(convert)?);
        }
        Ok(fal)
    }
}

fn convert(error: Error) -> typo3_html::Error {
    match error {
        Error::Exception {
            class,
            code,
            message,
        } => typo3_html::Error::exception(&class, code, message),
        Error::Result { code, message, .. } => {
            typo3_html::Error::exception(class::RESULT, code, message)
        }
        Error::Database(message) => {
            typo3_html::Error::exception("Doctrine\\DBAL\\Exception", 0, message)
        }
        Error::Unsupported(what) => typo3_html::Error::unsupported(what),
    }
}

fn file_resource(file: &AnyFile) -> Resource {
    Resource::File {
        uid: file.uid(),
        identifier: file.identifier().into_bytes(),
        name: file.name().into_bytes(),
        fallback_storage: file.storage().uid() == 0,
    }
}

fn folder_resource(folder: &Folder) -> Resource {
    Resource::Folder {
        storage: folder.storage().uid(),
        identifier: folder.identifier().as_bytes().to_vec(),
        fallback_storage: folder.storage().uid() == 0,
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The files and folders of an open [`Fal`] for the link handlers.
pub mod lookup {
    use super::*;

    type Found = Result<Option<Resource>, typo3_html::Error>;

    /// `FileLinkHandler`: a file that does not exist resolves to `null`.
    pub fn file(fal: &Fal, uid: &[u8]) -> Found {
        let uid = crate::values::int(&typo3_php::Value::String(uid.to_vec()));
        match factory::get_file_object(fal, uid, None) {
            Ok(file) => Ok(Some(file_resource(&AnyFile::File(file)))),
            Err(error) if error.is(class::FILE_DOES_NOT_EXIST) => Ok(None),
            Err(error) => Err(convert(error)),
        }
    }

    pub fn file_by_identifier(fal: &Fal, identifier: &[u8]) -> Found {
        match factory::get_file_object_from_combined_identifier(fal, &text(identifier)) {
            Ok(file) => Ok(file.as_ref().map(file_resource)),
            Err(error) if error.is(class::FILE_DOES_NOT_EXIST) => Ok(None),
            Err(error) => Err(convert(error)),
        }
    }

    /// `FolderLinkHandler`: missing and inaccessible folders resolve to `null`.
    pub fn folder(fal: &Fal, combined_identifier: &[u8]) -> Found {
        let identifier = text(combined_identifier);
        match factory::get_folder_object_from_combined_identifier(fal, &identifier) {
            Ok(folder) => Ok(Some(folder_resource(&folder))),
            Err(error)
                if error.is(class::FOLDER_DOES_NOT_EXIST)
                    || error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) =>
            {
                Ok(None)
            }
            Err(error) => Err(convert(error)),
        }
    }

    /// `LegacyLinkNotationConverter`: a `ResourceException` resolves to `null`; other runtime
    /// exceptions make the link unknown, which the link service cannot express.
    pub fn file_or_folder(fal: &Fal, input: &[u8]) -> Found {
        match factory::retrieve_file_or_folder_object(fal, &text(input)) {
            Ok(Some(FileOrFolder::File(file))) => Ok(Some(file_resource(&file))),
            Ok(Some(FileOrFolder::Folder(folder))) => Ok(Some(folder_resource(&folder))),
            Ok(None) => Ok(None),
            Err(error) if error.is(class::RESOURCE) => Ok(None),
            Err(error) if error.is(class::RUNTIME) => Err(typo3_html::Error::unsupported(format!(
                "legacy links to resources that fail with {} ({})",
                error.class().unwrap_or_default(),
                error.message()
            ))),
            Err(error) => Err(convert(error)),
        }
    }

    pub fn public_file_exists(fal: &Fal, path: &[u8]) -> bool {
        let path = format!("{}/{}", fal.public_path(), text(path));
        fal.fs().is_file(&path)
    }
}

impl Resources for LinkResources {
    fn file(&self, uid: &[u8]) -> Result<Option<Resource>, typo3_html::Error> {
        lookup::file(&self.fal()?, uid)
    }

    fn file_by_identifier(&self, identifier: &[u8]) -> Result<Option<Resource>, typo3_html::Error> {
        lookup::file_by_identifier(&self.fal()?, identifier)
    }

    fn folder(&self, combined_identifier: &[u8]) -> Result<Option<Resource>, typo3_html::Error> {
        lookup::folder(&self.fal()?, combined_identifier)
    }

    fn file_or_folder(&self, input: &[u8]) -> Result<Option<Resource>, typo3_html::Error> {
        lookup::file_or_folder(&self.fal()?, input)
    }

    fn public_file_exists(&self, path: &[u8]) -> Result<bool, typo3_html::Error> {
        Ok(lookup::public_file_exists(&self.fal()?, path))
    }
}
