//! The resources of `LinkService` in the frontend: FAL for file and folder links, the file
//! system check of legacy links (`@is_file(Environment::getPublicPath() . '/' . $path)`).
//! Without FAL settings of the instance, file and folder links are not supported.

use std::rc::Rc;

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
