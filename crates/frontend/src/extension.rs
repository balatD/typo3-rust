//! What extensions add to pages in Rust, and what their content objects use beyond TypoScript.

use std::rc::Rc;

use typo3_csp::Mutation;
use typo3_extbase::{Extension, Propagation};
use typo3_fluid::TemplateView;
use typo3_fluid_typo3::TemplatePathsArray;
use typo3_fluid_typo3::resource::{FalProvider, Resource};
use typo3_page::Record;
use typo3_php::Array as PhpArray;
use typo3_typoscript::TypoScriptArray;

use crate::event::ModifyHrefLangTagsEvent;
use crate::{Array, ContentObjectRenderer, Error};

pub use crate::bridge::{php_float, php_int, php_string, typoscript_to_php};
pub use crate::event::listener_error;
pub use crate::fal::{from_record as record_to_php, to_record as record_from_php};
pub use crate::instance::key_string;
pub use crate::records::{quote_database_identifiers, strip_logical_operator_prefix};

type Title = dyn Fn(&mut ContentObjectRenderer<'_>) -> Result<String, Error>;
type HrefLangTags =
    dyn Fn(&mut ContentObjectRenderer<'_>, &mut ModifyHrefLangTagsEvent) -> Result<(), Error>;

pub(crate) struct PageTitleProvider {
    pub class: String,
    pub title: Box<Title>,
}

pub(crate) struct HrefLangGenerator(pub Box<HrefLangTags>);

/// The parts of an extension that render pages.
pub trait FrontendExtension {
    /// `getTitle()` of a class in `config.pageTitleProviders`; the renderer has the page record as
    /// its data. An empty title leaves it to the next provider.
    fn page_title_provider(
        self,
        class: &str,
        title: impl Fn(&mut ContentObjectRenderer<'_>) -> Result<String, Error> + 'static,
    ) -> Self;

    /// Adds hreflang tags that need content objects, before the listeners of
    /// [`ModifyHrefLangTagsEvent`].
    fn href_lang_generator(
        self,
        generate: impl Fn(
            &mut ContentObjectRenderer<'_>,
            &mut ModifyHrefLangTagsEvent,
        ) -> Result<(), Error>
        + 'static,
    ) -> Self;
}

impl FrontendExtension for Extension {
    fn page_title_provider(
        self,
        class: &str,
        title: impl Fn(&mut ContentObjectRenderer<'_>) -> Result<String, Error> + 'static,
    ) -> Self {
        self.provide(PageTitleProvider {
            class: class.trim_start_matches('\\').to_string(),
            title: Box::new(title),
        })
    }

    fn href_lang_generator(
        self,
        generate: impl Fn(
            &mut ContentObjectRenderer<'_>,
            &mut ModifyHrefLangTagsEvent,
        ) -> Result<(), Error>
        + 'static,
    ) -> Self {
        self.provide(HrefLangGenerator(Box::new(generate)))
    }
}

impl From<typo3_page_renderer::Error> for Error {
    fn from(error: typo3_page_renderer::Error) -> Self {
        Error::exception(error.code.max(0) as u64, error.message)
    }
}

impl From<typo3_resource::Error> for Error {
    fn from(error: typo3_resource::Error) -> Self {
        crate::fal::fal_error(error)
    }
}

impl From<typo3_page::Error> for Error {
    fn from(error: typo3_page::Error) -> Self {
        crate::services::page_error(error)
    }
}

impl From<typo3_database::Error> for Error {
    fn from(error: typo3_database::Error) -> Self {
        crate::services::database_error(error)
    }
}

impl ContentObjectRenderer<'_> {
    /// The values extensions gave with [`Extension::provide`].
    pub fn provided<T: 'static>(&self) -> Result<Vec<Rc<T>>, Error> {
        let services = self.services()?;
        Ok(services.extbase_settings.registry.provided().collect())
    }

    /// `createUrl()` with `queryParameters`, and with the option `page`: the record to link to in the
    /// language of the request, so that it is not read again.
    pub fn create_url_with(
        &mut self,
        conf: &TypoScriptArray,
        query_parameters: Option<&PhpArray>,
        page: Option<&Record>,
    ) -> Result<String, Error> {
        self.link_query_parameters = query_parameters.map(crate::bridge::php_to_site_array);
        self.link_page = page.cloned();
        let url = self.create_url(conf);
        self.link_query_parameters = None;
        self.link_page = None;
        url
    }

    /// Runs `f` as if the page was not requested through a mount point.
    pub fn without_mount_point<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let services = self.services()?;
        let before = services.ignores_mount_point.replace(true);
        let result = f(self);
        services.ignores_mount_point.set(before);
        result
    }

    /// `CanonicalizationUtility::getParamsToExcludeForCanonicalizedUrl()`.
    pub fn parameters_without_canonical(&self) -> Result<Vec<String>, Error> {
        crate::data_processing::params_to_exclude(self, &*self.services()?)
    }

    /// The items of `LanguageMenuProcessor` without configuration.
    pub fn language_menu(&mut self) -> Result<PhpArray, Error> {
        let name = "languagemenu";
        let configuration = TypoScriptArray::new();
        let data = PhpArray::new();
        let data = crate::data_processing::language_menu(self, &configuration, data)?;
        Ok(match data.get(&name.into()) {
            Some(typo3_php::Value::Array(menu)) => menu.clone(),
            _ => PhpArray::new(),
        })
    }

    /// `FileCollector::addFilesFromRelation()`, and the FAL to read the files with.
    pub fn related_files(
        &self,
        table: &str,
        field: &str,
        record: &Array,
    ) -> Result<(Rc<dyn FalProvider>, Vec<Resource>), Error> {
        let services = self.services()?;
        let fal = self.fal()?;
        let mut collector = crate::files::FileCollector::default();
        collector.add_files_from_relation(&fal.get(), &services.tca, table, field, record)?;
        Ok((fal, collector.into_files()))
    }

    /// `GeneralUtility::locationHeaderUrl()`.
    pub fn absolute_url(&self, url: &str) -> Result<String, Error> {
        let request = self.services()?.fluid(self.request())?.view_request();
        Ok(typo3_fluid_typo3::view_helpers::location_header_url(
            url,
            Some(&request),
        ))
    }

    /// Renders a template of these paths.
    pub fn render_view(
        &mut self,
        paths: &TemplatePathsArray,
        format: &str,
        template: &str,
        variables: &PhpArray,
    ) -> Result<String, Error> {
        let services = self.services()?;
        let fluid = services.fluid(self.request())?;
        let context = fluid.factory.create(paths, Some(fluid.view_request()));
        self.attach_files(&fluid, &context)?;
        context.template_paths().set_format(format);
        let view = TemplateView::new(Some(context));
        view.assign_multiple(variables)
            .map_err(crate::fluid::fluid_error)?;
        self.with_view(&fluid, || {
            let content = view
                .render(Some(template))
                .map_err(crate::fluid::fluid_error)?;
            crate::fluid_template::string(&content)
        })
    }

    /// What `SystemResourcePublisher` reads of the request.
    pub fn resource_request(&self) -> typo3_page_renderer::Request {
        let request = self.request();
        typo3_page_renderer::Request {
            site_path: request.normalized_params.site_path.clone(),
            site_url: request.normalized_params.site_url.clone(),
            typoscript: Some(typo3_page_renderer::UrlConfig {
                abs_ref_prefix: crate::renderer::conf_string(&request.config, "absRefPrefix"),
                force_absolute_urls: crate::renderer::conf_truthy(
                    &request.config,
                    "forceAbsoluteUrls",
                ),
            }),
        }
    }

    /// The error that ends the request with `ErrorController::pageNotFoundAction()`.
    pub fn page_not_found(&self, message: String) -> Error {
        match self.services() {
            Ok(services) => {
                *services.propagated.borrow_mut() = Some(Propagation::PageNotFound(message));
                Error::Propagate
            }
            Err(error) => error,
        }
    }

    /// `PolicyRegistry::appendMutationCollection()`: changes the Content Security Policy of the page,
    /// also when it comes from the cache.
    pub fn append_policy_mutations(
        &self,
        mutations: impl IntoIterator<Item = Mutation>,
    ) -> Result<(), Error> {
        let services = self.services()?;
        services.policy_mutations.borrow_mut().extend(mutations);
        Ok(())
    }
}
