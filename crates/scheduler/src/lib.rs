//! `typo3/cms-scheduler`: tasks that run once or again and again, started by cron.

pub mod cron;
pub mod execution;
pub mod zone;

use typo3_extbase::Error;

/// An exception with its code.
fn exception<T>(class: &'static str, code: i64, message: &str) -> Result<T, Error> {
    Err(Error::new(class, code, message))
}
