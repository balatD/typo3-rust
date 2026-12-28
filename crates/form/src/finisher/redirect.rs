//! `RedirectFinisher`.

use typo3_extbase::{Error, Propagation, Result};
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_fluid_typo3::view_helpers::location_header_url;
use typo3_php::{Array, Value};

use super::{Execution, Finisher};

pub(super) struct Redirect;

impl Finisher for Redirect {
    fn default_options(&self) -> Array {
        let mut options = Array::new();
        options.insert("pageUid", 1);
        options.insert("additionalParameters", "");
        options.insert("statusCode", 303);
        options.insert("fragment", "");
        options
    }

    /// Ends the request; no finisher runs after this one.
    fn execute(&self, finisher: &Execution) -> Result<Option<String>> {
        let page = value_to_string(&finisher.option("pageUid")?)?.replace("pages_", "");
        let parameters = match finisher.option("additionalParameters")? {
            Value::String(parameters) => String::from_utf8_lossy(&parameters).into_owned(),
            _ => String::new(),
        };
        let status = to_int(&finisher.option("statusCode")?);
        let fragment = value_to_string(&finisher.option("fragment")?)?;
        finisher.context.cancel();

        let mut configuration = Array::new();
        configuration.insert("parameter", to_int(&page.into()));
        configuration.insert(
            "additionalParams",
            format!("&{}", parameters.trim_start_matches('&')),
        );
        configuration.insert("section", fragment);
        let services = finisher.extbase().services();
        let request = services.request();
        let fluid = services.fluid();
        let links = fluid.services().link_factory.clone();
        let links =
            links.ok_or_else(|| Error::unsupported("a redirect in a host without links"))?;
        let uri = links.create_url(&configuration, Some(&request))?;
        let uri = location_header_url(&uri, Some(&request));
        let response = Propagation::Response {
            status: u16::try_from(status)
                .map_err(|_| Error::unsupported(format!("a redirect with the status {status}")))?,
            headers: vec![("location".into(), uri)],
            body: Vec::new(),
        };
        Err(services.propagate(response, 1477070964))
    }
}
