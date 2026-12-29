//! The extensions of the project: which can be used, converted or not.

use super::{Findings, Found, Target};
use crate::{Error, Notes};

/// Without a target nothing is written.
pub fn extensions(
    _found: &Found,
    _target: Option<&Target>,
    _findings: &mut Findings,
    _notes: Notes<'_>,
) -> Result<(), Error> {
    Ok(())
}
