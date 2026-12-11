//! `TcaFlexPrepare` and `TcaFlexProcess`: flex form fields are not ported, records rendering
//! one end with "unsupported".

use typo3_php::Value;
use typo3_php::array::ArrayPath;

use crate::Error;
use crate::form_engine::{FormData, FormEngine};
use crate::php::to_string;

impl FormEngine<'_, '_, '_> {
    /// `TcaFlexPrepare`.
    pub(super) fn tca_flex_prepare(&self, r: &mut FormData) -> Result<(), Error> {
        for (_, configuration) in r.array(&["processedTca", "columns"]).iter() {
            if let Value::Array(configuration) = configuration
                && configuration
                    .at(&["config", "type"])
                    .map(to_string)
                    .as_deref()
                    == Some("flex")
            {
                return Err(Error::unsupported("flex form fields in FormEngine"));
            }
        }
        Ok(())
    }

    /// `TcaFlexProcess`.
    pub(super) fn tca_flex_process(&self, r: &mut FormData) -> Result<(), Error> {
        self.tca_flex_prepare(r)
    }
}
