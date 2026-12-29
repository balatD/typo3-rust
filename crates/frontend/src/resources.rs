//! The resources of `LinkService` in the frontend: FAL for file and folder links, the file
//! system check of legacy links (`@is_file(Environment::getPublicPath() . '/' . $path)`).
//! Without FAL settings of the instance, file and folder links are not supported.

use std::rc::Rc;

use typo3_page_renderer::{StoredFile, StoredFiles, SystemResources, UriGenerationOptions};
use typo3_resource::factory::{self, FileOrFolder};
use typo3_resource::{AnyFile, Fal, File, storage_repository};

use crate::Error;
use crate::fal::FrontendFal;

/// `ResourceFactory::getSystemResourceUri()`.
pub fn extension_url(resources: Rc<SystemResources>) -> typo3_resource::ExtensionUrl {
    Rc::new(move |path| {
        let options = UriGenerationOptions {
            uri_prefix: Some("/".into()),
            cache_busting: false,
            ..UriGenerationOptions::default()
        };
        resources
            .create_public_resource(path)
            .and_then(|resource| resources.generate_uri(&resource, None, &options))
            .map_err(|error| error.message)
    })
}

pub(crate) struct LinkResources {
    pub files: Rc<dyn typo3_html::link_service::Resources>,
    pub environment: typo3_core::Environment,
}

impl typo3_html::link_service::Resources for LinkResources {
    fn file(
        &self,
        uid: &[u8],
    ) -> Result<Option<typo3_html::link_service::Resource>, typo3_html::Error> {
        self.files.file(uid)
    }

    fn file_by_identifier(
        &self,
        identifier: &[u8],
    ) -> Result<Option<typo3_html::link_service::Resource>, typo3_html::Error> {
        self.files.file_by_identifier(identifier)
    }

    fn folder(
        &self,
        combined_identifier: &[u8],
    ) -> Result<Option<typo3_html::link_service::Resource>, typo3_html::Error> {
        self.files.folder(combined_identifier)
    }

    fn file_or_folder(
        &self,
        input: &[u8],
    ) -> Result<Option<typo3_html::link_service::Resource>, typo3_html::Error> {
        self.files.file_or_folder(input)
    }

    fn public_file_exists(&self, path: &[u8]) -> Result<bool, typo3_html::Error> {
        let path = String::from_utf8_lossy(path);
        Ok(self
            .environment
            .is_file(&format!("{}/{path}", self.environment.public_path)))
    }
}

impl crate::ContentObjectRenderer<'_> {
    /// The URI of a public resource: `SystemResourceFactory::createPublicResource()` and
    /// `SystemResourcePublisher::generateUri()`; `None` if there is none.
    pub(crate) fn resource_uri(
        &mut self,
        path: &str,
        cache_busting: bool,
    ) -> Result<Option<String>, Error> {
        let options = UriGenerationOptions {
            cache_busting,
            ..UriGenerationOptions::default()
        };
        let request = self.resource_request();
        let resources = &self.services()?.resources;
        Ok(resources
            .create_public_resource(path)
            .and_then(|resource| resources.generate_uri(&resource, Some(&request), &options))
            .ok())
    }
}

impl StoredFiles for FrontendFal {
    fn by_identifier(&self, identifier: &str) -> Option<StoredFile> {
        let fal = self.get();
        match factory::retrieve_file_or_folder_object(&fal, identifier) {
            Ok(Some(FileOrFolder::File(AnyFile::File(file)))) => stored_file(&fal, &file),
            _ => None,
        }
    }

    fn by_path(&self, path: &str) -> Option<Option<StoredFile>> {
        let fal = self.get();
        let mut path = path.to_string();
        let uid = storage_repository::find_best_matching_storage_by_local_path(&fal, &mut path);
        let uid = uid.ok().filter(|uid| *uid > 0)?;
        let storage = storage_repository::find_by_uid(&fal, uid).ok().flatten();
        let file = storage.and_then(|storage| storage.get_file(&fal, &path).ok().flatten());
        Some(match file {
            Some(AnyFile::File(file)) => stored_file(&fal, &file),
            _ => None,
        })
    }

    fn public_url(&self, file: &StoredFile) -> Option<String> {
        let fal = self.get();
        let storage = storage_repository::find_by_uid(&fal, file.storage).ok()??;
        let file = storage.file_by_identifier(&fal, &file.identifier).ok()??;
        file.public_url(&fal).ok()?
    }
}

fn stored_file(fal: &Fal<'_>, file: &Rc<File>) -> Option<StoredFile> {
    let storage = file.storage();
    let identifier = file.identifier();
    let path = storage
        .file_for_local_processing(fal, &AnyFile::File(file.clone()), false)
        .ok()?;
    Some(StoredFile {
        storage: storage.uid(),
        is_public: storage.is_public(),
        path,
        sha1: file.sha1(fal).unwrap_or_default(),
        identifier,
    })
}

impl crate::services::Services {
    /// `LinkService` with the link handlers of the core.
    pub(crate) fn link_service(&self) -> typo3_html::link_service::LinkService {
        let files: Rc<dyn typo3_html::link_service::Resources> = match &self.fal_settings {
            Some(settings) => {
                let mut resources = typo3_resource::link_service::LinkResources::new(
                    self.connection.clone(),
                    &self.tca,
                    self.environment.clone(),
                    settings.configuration.clone(),
                    self.globals.sim_exec_time,
                );
                resources.case_sensitive_file_system = settings.case_sensitive_file_system;
                resources.clock = crate::fal::clock;
                resources.extension_url = Some(extension_url(self.resources.clone()));
                resources.request = Some(typo3_resource::Request {
                    application: match self.fal.get() {
                        Some(fal) if fal.is_of_host() => typo3_resource::ApplicationType::Backend,
                        _ => typo3_resource::ApplicationType::Frontend,
                    },
                    entry_script_url: String::new(),
                    eid: false,
                });
                Rc::new(resources)
            }
            None => Rc::new(typo3_html::link_service::NoResources),
        };
        typo3_html::link_service::LinkService::new(Rc::new(LinkResources {
            files,
            environment: self.environment.clone(),
        }))
    }
}
