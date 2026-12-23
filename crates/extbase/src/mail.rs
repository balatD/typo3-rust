//! `Mail\Mailer` and `Mail\TemplatedEmailFactory` with the services and events of a request.

use typo3_mail::{FluidEmail, Mailer, TemplatePathOverrides};

use crate::event::{AfterMailerSentMessageEvent, BeforeMailerSentMessageEvent};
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
    pub fn send_email(&self, mailer: &Mailer, mut message: FluidEmail) -> Result<()> {
        mailer.enrich(&mut message.email)?;
        let event = self.dispatch(|| BeforeMailerSentMessageEvent {
            message: message.clone(),
        })?;
        let mut message = event.map_or(message, |event| event.message);
        mailer.send(&mut message, self.services().now())?;
        self.dispatch(|| AfterMailerSentMessageEvent { message })?;
        Ok(())
    }
}
