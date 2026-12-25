//! `MailerInterface` and `TemplatedEmailFactory::create()` for the mails the backend itself sends.
//! `BeforeMailerSentMessageEvent` and `AfterMailerSentMessageEvent` are not dispatched for them.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_fluid::Exception;
use typo3_fluid_typo3::RenderingContextFactory;
use typo3_mail::{FluidEmail, Mailer, TemplatePathOverrides};
use typo3_php::Array;

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::login_view::user_record;
use crate::view::{fluid_error, fluid_request, page_renderer, services};

pub(crate) struct Mail<'s, 'a> {
    scope: &'s Scope<'a>,
    request: &'s BackendRequest,
    variables: Array,
    mailer: Mailer,
}

impl<'s, 'a> Mail<'s, 'a> {
    /// An error when the transport is not supported, before anything depends on whether there is a
    /// mail to send.
    pub fn new(scope: &'s Scope<'a>, request: &'s BackendRequest) -> Result<Self, Error> {
        let instance = scope.instance;
        let variables = instance.extbase().configuration_variables(
            &instance.system,
            &instance.frontend,
            &scope.backend.configuration.backend,
        );
        let mailer = Mailer::new(&variables, &instance.environment).map_err(fluid_error)?;
        mailer.ensure_supported().map_err(fluid_error)?;
        Ok(Self {
            scope,
            request,
            variables,
            mailer,
        })
    }

    /// `create($request)->setTemplate($template)`.
    pub fn create(&self, template: &str) -> Result<FluidEmail, Error> {
        let scope = self.scope;
        let renderer = page_renderer(scope.instance, scope.backend)?;
        let services = services(
            scope.instance,
            scope.backend,
            Rc::new(RefCell::new(renderer)),
            user_record(scope),
            scope.globals.exec_time,
        );
        let mut mail = FluidEmail::with_overrides(
            &RenderingContextFactory::new(Rc::new(services)),
            &self.variables,
            &TemplatePathOverrides::default(),
            fluid_request(self.request),
            self.request.normalized_params.to_php_array(),
        )
        .map_err(fluid_error)?;
        mail.template = template.to_owned();
        Ok(mail)
    }

    /// `send()`; see [`is_transport_error`] for what callers may ignore.
    pub fn send(&self, mut mail: FluidEmail) -> Result<(), Exception> {
        self.mailer.enrich(&mut mail.email)?;
        self.mailer.send(&mut mail, self.scope.globals.now)
    }
}

/// Whether symfony/mailer throws a `TransportExceptionInterface`.
pub(crate) fn is_transport_error(error: &Exception) -> bool {
    let class = error
        .class
        .strip_prefix("Symfony\\Component\\Mailer\\Exception\\");
    matches!(
        class,
        Some("TransportException" | "UnexpectedResponseException")
    )
}
