//! The seam to FAL (`ResourceFactory`, `FileRepository`, image processing): the frontend
//! decides when files are needed, the host provides them. Without FAL every access fails
//! with [`Error::Unsupported`], which the server answers with status 501.

use std::rc::Rc;

use crate::Error;

/// FAL as the frontend uses it. Files and file references are `typo3_php` objects, so that
/// Fluid templates and data processors can pass them on.
pub trait FileResources {
    /// `FileRepository::findByRelation($table, $field, $uid)`: the file references of a
    /// record's field, in their order. Only called when references exist.
    fn file_references(
        &self,
        table: &str,
        field: &str,
        uid: i64,
    ) -> Result<Vec<typo3_php::Value>, Error> {
        let _ = (table, field, uid);
        Err(Error::unsupported("file references (FAL)"))
    }

    /// `ResourceFactory::getFileObject()` of the given uids (`files` of `FilesProcessor` and
    /// `FILES`).
    fn files(&self, uids: &[i64]) -> Result<Vec<typo3_php::Value>, Error> {
        let _ = uids;
        Err(Error::unsupported("files (FAL)"))
    }

    /// The files of file collections (`collections` of `FilesProcessor` and `FILES`).
    fn collections(&self, uids: &[i64]) -> Result<Vec<typo3_php::Value>, Error> {
        let _ = uids;
        Err(Error::unsupported("file collections (FAL)"))
    }

    /// The files of folders (`folders` of `FilesProcessor` and `FILES`).
    fn folders(
        &self,
        identifiers: &[String],
        recursive: bool,
    ) -> Result<Vec<typo3_php::Value>, Error> {
        let _ = (identifiers, recursive);
        Err(Error::unsupported("folders (FAL)"))
    }

    /// `ResourceFactory` for the link handlers of `LinkService` (file and folder links).
    fn link_resources(&self) -> Rc<dyn typo3_html::link_service::Resources> {
        Rc::new(typo3_html::link_service::NoResources)
    }

    /// The public URL of a file or folder (as `LinkService::resolve()` describes it) for
    /// typolink (`FileOrFolderLinkBuilder`).
    fn public_url(&self, resource: &typo3_php::Array) -> Result<String, Error> {
        let _ = resource;
        Err(Error::unsupported("file links (FAL)"))
    }

    /// `IMAGE`, `IMG_RESOURCE` and `getImgResource()`: a processed image.
    fn image_resource(
        &self,
        file: &str,
        configuration: &typo3_php::Array,
    ) -> Result<typo3_php::Value, Error> {
        let _ = (file, configuration);
        Err(Error::unsupported("image processing (FAL)"))
    }
}

/// No FAL: every access fails loudly.
pub struct NoFileResources;

impl FileResources for NoFileResources {}

/// The resources of `LinkService` in the frontend: FAL from the host, the file system check of
/// legacy links (`@is_file(Environment::getPublicPath() . '/' . $path)`) here.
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

impl crate::services::Services {
    /// `LinkService` with the link handlers of the core.
    pub(crate) fn link_service(&self) -> typo3_html::link_service::LinkService {
        typo3_html::link_service::LinkService::new(Rc::new(LinkResources {
            files: self.files.link_resources(),
            environment: self.environment.clone(),
        }))
    }
}
