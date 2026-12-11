//! The rich text processing of `DataHandler::checkValueForText()`:
//! `Richtext::getConfiguration()` and `RteHtmlParser::transformTextForPersistence()` with
//! `proc.` of the configuration.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_datahandler::{Error as DataHandlerError, RichtextContext, RichtextProcessor};
use typo3_php::Array;

use crate::Error;
use crate::richtext::{self, PresetLoader};
use crate::rte_html_parser::{RteEnvironment, RteHtmlParser};
use crate::value::get_array;

/// The `RTE.` part of the page TSconfig of a page.
pub trait RtePageTsConfig {
    fn rte_page_ts_config(&self, page_id: i64) -> Result<Array, Error>;
}

/// [`RichtextProcessor`] with [`RteHtmlParser`]. The parser is kept between calls, like the
/// shared service upstream.
pub struct RteRichtextProcessor {
    parser: RefCell<RteHtmlParser>,
    presets: Rc<dyn PresetLoader>,
    page_ts_config: Rc<dyn RtePageTsConfig>,
}

impl RteRichtextProcessor {
    pub fn new(
        environment: RteEnvironment,
        presets: Rc<dyn PresetLoader>,
        page_ts_config: Rc<dyn RtePageTsConfig>,
    ) -> Self {
        Self {
            parser: RefCell::new(RteHtmlParser::new(environment)),
            presets,
            page_ts_config,
        }
    }

    fn transform(&self, context: &RichtextContext<'_>, value: &str) -> Result<String, Error> {
        let rte = self.page_ts_config.rte_page_ts_config(context.real_pid)?;
        let configuration = richtext::get_configuration(
            context.table,
            context.field,
            context.record_type,
            context.config,
            &rte,
            self.presets.as_ref(),
        )?;
        let proc = get_array(&configuration, "proc.")
            .cloned()
            .unwrap_or_default();
        let transformed = self
            .parser
            .borrow_mut()
            .transform_text_for_persistence(value.as_bytes(), &proc)?;
        String::from_utf8(transformed).map_err(|_| {
            Error::unsupported("rich text that is not valid UTF-8 after the transformation")
        })
    }
}

fn convert(error: Error) -> DataHandlerError {
    match error {
        Error::Exception {
            class,
            code,
            message,
        } => DataHandlerError::Exception {
            class,
            code,
            message,
        },
        Error::Unsupported(what) => DataHandlerError::Unsupported(what),
    }
}

impl RichtextProcessor for RteRichtextProcessor {
    fn transform_for_persistence(
        &self,
        context: &RichtextContext<'_>,
        value: &str,
    ) -> Option<Result<String, DataHandlerError>> {
        Some(self.transform(context, value).map_err(convert))
    }
}
