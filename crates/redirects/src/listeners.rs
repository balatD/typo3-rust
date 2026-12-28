//! The listeners for the backend: `RedirectEditPermissionGuard`, `QrCodeNewDocHeaderButton`,
//! `ShortUrlNewDocHeaderButtonEventListener`, and the update signal of `DispatchNotificationHook`.

use typo3_backend::event::{HeaderButton, ModifyButtonBarEvent, ModifyEditFormUserAccessEvent};
use typo3_extbase::{CoreServices, Extbase, Extension, Result};
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_page_renderer::javascript::FLAG_USE_TOP_WINDOW;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::TABLE;
use crate::hooks::SLUG_CHANGED;
use crate::permission::PermissionGuard;

pub(crate) fn register(extension: Extension) -> Extension {
    extension
        .listen(guard_edit_form)
        .listen_to_core(replace_new_button)
        .update_signal(SLUG_CHANGED, notify_browser)
}

/// Refuses the form of a redirect the user has no access to.
fn guard_edit_form(event: &mut ModifyEditFormUserAccessEvent, extbase: &Extbase) -> Result<()> {
    if event.table_name != TABLE || event.command == "new" {
        return Ok(());
    }
    if !PermissionGuard::new(extbase)?.allows(&event.database_row)? {
        event.user_has_access = false;
    }
    Ok(())
}

/// The parameters of the form for a new redirect of a module.
pub(crate) fn new_record(module: &str, redirect_type: &str, return_url: &str) -> Array {
    let mut parameters = Array::new();
    parameters.set_at(&["edit", TABLE, "0"], "new");
    parameters.insert("module", module);
    parameters.set_at(&["defVals", TABLE, "redirect_type"], redirect_type);
    parameters.insert("returnUrl", return_url);
    parameters
}

/// The button "New" of the form creates a record of the same type, if there is one.
fn replace_new_button(event: &mut ModifyButtonBarEvent, _: &CoreServices) -> Result<()> {
    let module = event.query.at(&["module"]).and_then(Value::as_str);
    let (module, redirect_type) = match module {
        Some("qrcodes") => ("qrcodes", "qrcode"),
        Some("short_urls") => ("short_urls", "short_url"),
        _ => return Ok(()),
    };
    let group = event
        .buttons
        .get_mut("left")
        .and_then(|left| left.get_mut(&4));
    let Some(button) = group.and_then(|group| group.first_mut()) else {
        return Ok(());
    };
    let return_url = event.uris.uri(module, &Array::new())?;
    *button = HeaderButton::Link {
        icon: "actions-plus".into(),
        title: "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:new".into(),
        href: event.uris.uri(
            "record_edit",
            &new_record(module, redirect_type, &return_url),
        )?,
    };
    Ok(())
}

/// `dispatchNotification()`: the frame of the backend shows what was changed and offers to undo it.
fn notify_browser(parameter: &Value) -> JavaScriptModuleInstruction {
    let mut script = JavaScriptModuleInstruction::create("@typo3/redirects/event-handler.js", None);
    script.add_flags(&[FLAG_USE_TOP_WINDOW]);
    let notifications = match parameter {
        Value::Array(parameter) => parameter.array_at(&["notifications"]),
        _ => None,
    };
    let notifications: Vec<Value> = match notifications {
        Some(notifications) => notifications.values().cloned().collect(),
        None => vec![parameter.clone()],
    };
    for notification in notifications {
        script.invoke(
            Some("dispatchCustomEvent"),
            vec!["typo3:redirects:slugChanged".into(), notification],
        );
    }
    script
}
