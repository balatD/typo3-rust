//! Content of the Fluid views of the backend: records of the Record API
//! (`RecordFactory::createResolvedRecordFromDatabaseRow()`) and typolinks
//! (`ContentObjectRenderer::createUrl()` with a backend request).

use std::rc::Rc;

use typo3_fluid_typo3::context::LinkFactory;
use typo3_fluid_typo3::resource::FalProvider;
use typo3_page::Context;
use typo3_php::{Array, Value};
use typo3_site::Site;

use crate::fal::FrontendFal;
use crate::fluid::callbacks_on_request;
use crate::services::Services;
use crate::{Error, Instance, NormalizedParams, Request};

pub struct BackendContent {
    services: Rc<Services>,
    files: Rc<FrontendFal>,
    links: Rc<dyn LinkFactory>,
}

impl BackendContent {
    /// `site` is the "site" attribute of the backend request, `files` the FAL of the backend.
    pub fn new(
        instance: &Instance,
        context: Context,
        normalized_params: &NormalizedParams,
        site: Option<Site>,
        files: Rc<dyn FalProvider>,
    ) -> Result<Self, Error> {
        let mut services = Services::standalone(instance, context)?;
        let mut request = Request {
            exec_time: services.context.date.timestamp,
            now: services.context.date.timestamp,
            normalized_params: normalized_params.clone(),
            global_request: true,
            ..Request::default()
        };
        // Links to "current" lead to the root page of the site
        request.page.id = site.as_ref().map_or(0, |site| site.root_page_id);
        services.site = site.map(Rc::new);
        let services = Rc::new(services);
        let files = Rc::new(FrontendFal::of_host(&services, &request, files));
        // Links to files and folders
        let _ = services.fal.set(files.clone());
        request.services = Some(services.clone());
        Ok(Self {
            services,
            files,
            links: callbacks_on_request(request),
        })
    }

    pub fn record(&self, table: &str, row: Array) -> Result<Value, Error> {
        let files = Some(self.files.clone());
        crate::record::create_resolved_record(&self.services, table, row, files)
            .map(|record| Value::Object(record))
    }

    pub fn links(&self) -> Rc<dyn LinkFactory> {
        self.links.clone()
    }
}
