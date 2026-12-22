//! `Service\ActionAuthorizationService`: the `#[Authorize]` attributes of an action.

use typo3_php::Value;

use super::{ActionArguments, ActionContext, Controller};
use crate::reflection::{Authorize, AuthorizeCallback};
use crate::service::Propagation;
use crate::{Error, Result};

/// `ActionController::performAuthorizationChecks()`: ends the request with an "access denied"
/// response unless every attribute allows the call.
pub(super) fn check(
    controller: &dyn Controller,
    context: &ActionContext,
    attributes: &[Authorize],
    arguments: &ActionArguments,
) -> Result<()> {
    for authorize in attributes {
        if let Some(message) = denied(controller, context, authorize, arguments)? {
            return Err(context
                .extbase
                .services()
                .propagate(Propagation::AccessDenied(message.into()), 1761287264));
        }
    }
    Ok(())
}

/// `evaluateAuthorizeAttribute()`: the message of a denial.
fn denied(
    controller: &dyn Controller,
    context: &ActionContext,
    authorize: &Authorize,
    arguments: &ActionArguments,
) -> Result<Option<&'static str>> {
    if authorize.callback.is_none()
        && !authorize.require_login
        && authorize.require_groups.is_empty()
    {
        return Err(Error::new(
            "InvalidArgumentException",
            1761287265,
            "Authorize attribute requires at least one of: callback, requireLogin, or requireGroups",
        ));
    }
    let fluid = context.extbase.services().fluid();
    let user = &fluid.services().frontend_user;
    if authorize.require_login && !user.is_logged_in() {
        return Ok(Some("Access denied: Login required"));
    }
    let is_member = |group: &Value| {
        let name = crate::configuration::text(Some(group));
        if typo3_php::php::numeric(name.as_bytes(), false).is_some() {
            user.group_ids
                .contains(&typo3_fluid_typo3::php::to_int(group))
        } else {
            user.group_names.contains(&name)
        }
    };
    if !authorize.require_groups.is_empty() && !authorize.require_groups.iter().any(is_member) {
        return Ok(Some("Access denied: Insufficient permissions"));
    }
    let allowed = match &authorize.callback {
        None => true,
        Some(AuthorizeCallback::Method(method)) => {
            controller.authorize(method, context, arguments)?
        }
        Some(AuthorizeCallback::Class(class, method)) => {
            let callback = context.extbase.registry().authorization(class, method)?;
            callback(context, arguments)?
        }
    };
    Ok((!allowed).then_some("Access denied"))
}
