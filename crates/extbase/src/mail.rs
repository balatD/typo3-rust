//! `Mail\Mailer` and `Mail\TemplatedEmailFactory` with the services and events of a request.

use typo3_mail::{FluidEmail, Mailer, TemplatePathOverrides};

use crate::{Extbase, Result};

impl Extbase {
    /// `MailerInterface`.
    pub fn mailer(&self) -> Result<Mailer> {
        let services = self.services();
        let fluid = services.fluid();
        let environment = &fluid.services().environment;
        Ok(Mailer::new(
            &services.configuration_variables(),
            environment,
        )?)
    }

    /// `TemplatedEmailFactory::createWithOverrides()` with the current request.
    pub fn create_email(&self, overrides: &TemplatePathOverrides) -> Result<FluidEmail> {
        let services = self.services();
        Ok(FluidEmail::with_overrides(
            &services.fluid(),
            &services.configuration_variables(),
            overrides,
            services.request(),
            services.http()?.normalized_params,
        )?)
    }

    /// `Mailer::send()`.
    pub fn send_email(&self, mailer: &Mailer, message: FluidEmail) -> Result<()> {
        let services = self.services();
        Ok(mailer.dispatch_and_send(message, services.now(), &services.context().events)?)
    }
}
