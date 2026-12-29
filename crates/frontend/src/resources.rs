//! The resources of `LinkService` in the frontend: FAL for file and folder links, the file
//! system check of legacy links (`@is_file(Environment::getPublicPath() . '/' . $path)`).
//! Without FAL settings of the instance, file and folder links are not supported.

use std::rc::Rc;

use typo3_page_renderer::{SystemResources, UriGenerationOptions};
use typo3_resource::factory::{self, FileOrFolder};
use typo3_resource::{AnyFile, File, class, storage_repository};
use typo3_site::uri::Uri;

use crate::Error;
use crate::fal::fal_error;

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
        if let Some(file) = self.stored_file(path)? {
            let fal = self.fal()?;
            let fal = fal.get();
            let Some(file) = file
                .filter(|file| !file.storage().is_fallback_storage() && file.storage().is_public())
            else {
                return Ok(None);
            };
            let Some(url) = file.public_url(&fal).map_err(fal_error)? else {
                return Ok(None);
            };
            let mut uri = Uri::parse(&url)
                .map_err(|error| Error::exception(error.code as u64, error.message))?;
            if cache_busting {
                let hash = file.sha1(&fal).map_err(fal_error)?;
                let separator = if uri.query.is_empty() { "" } else { "&" };
                uri = uri.with_query(&format!("{}{separator}{hash}", uri.query));
            }
            return Ok(Some(uri.to_string()));
        }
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

    /// The file of a `FAL:` identifier or, as `createFromLegacyFalPath()` finds it, of a path below
    /// `fileadmin/`. The outer `None` is for other resources, the inner one for a file that is missing.
    fn stored_file(&self, path: &str) -> Result<Option<Option<Rc<File>>>, Error> {
        let fal = self.fal()?;
        let fal = fal.get();
        let file = if let Some(identifier) = path.strip_prefix("FAL:") {
            match factory::retrieve_file_or_folder_object(&fal, identifier) {
                Ok(Some(FileOrFolder::File(file))) => Some(file),
                Ok(_) => None,
                Err(error) if error.is(class::CORE) => None,
                Err(error) => return Err(fal_error(error)),
            }
        } else {
            let mut path = path.trim_start_matches('/').to_string();
            if !path.starts_with(&fal.configuration.fileadmin_dir) {
                return Ok(None);
            }
            let uid = storage_repository::find_best_matching_storage_by_local_path(&fal, &mut path)
                .map_err(fal_error)?;
            let storage = match uid {
                0 => return Ok(None),
                uid => storage_repository::find_by_uid(&fal, uid).map_err(fal_error)?,
            };
            match storage.map(|storage| storage.get_file(&fal, &path)) {
                Some(Err(typo3_resource::Error::Unsupported(what))) => {
                    return Err(Error::Unsupported(what));
                }
                Some(Ok(file)) => file,
                _ => None,
            }
        };
        Ok(Some(match file {
            Some(AnyFile::File(file)) => Some(file),
            _ => None,
        }))
    }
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
