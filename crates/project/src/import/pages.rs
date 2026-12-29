//! The check of all pages after the import.

use super::{Findings, Found, Target};
use crate::{Error, Notes};

pub fn check(
    _found: &Found,
    _target: &Target,
    _findings: &mut Findings,
    _notes: Notes<'_>,
) -> Result<(), Error> {
    Ok(())
}
