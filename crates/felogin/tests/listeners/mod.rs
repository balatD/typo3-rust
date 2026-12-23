//! `EventRecorder` of the fixture extension "rust_oracle_felogin".

use typo3_extbase::event::{
    AfterMailerSentMessageEvent, BeforeMailerSentMessageEvent,
    EnrichPasswordValidationContextDataEvent, Event,
};
use typo3_extbase::{Extbase, Extension, Result};
use typo3_felogin::event::*;
use typo3_mail::Address;
use typo3_php::array::ArrayPath;
use typo3_php::format::{JSON_UNESCAPED_SLASHES, JSON_UNESCAPED_UNICODE, json_encode};
use typo3_php::{Array, Value};

/// Writes the event while `EXTCONF/rust_oracle_felogin` has a mode, which it returns.
fn record<E: Event>(extbase: &Extbase, detail: impl IntoIterator<Item = Value>) -> Result<String> {
    let services = extbase.services();
    let variables = services.configuration_variables();
    let mode = variables.at(&["EXTCONF", "rust_oracle_felogin"]);
    let Some(mode) = mode.and_then(Value::as_str).filter(|mode| !mode.is_empty()) else {
        return Ok(String::new());
    };
    let detail: Array = detail.into_iter().collect();
    let flags = JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE;
    let detail = json_encode(&detail.into(), flags).unwrap();
    let row = [
        ("name", E::CLASS.rsplit('\\').next().unwrap().to_owned()),
        ("detail", String::from_utf8(detail).unwrap()),
    ];
    let row = row
        .into_iter()
        .map(|(column, value)| (column.to_owned(), value.into()))
        .collect();
    let connection = services.connection();
    connection.insert("tx_rustoraclefelogin_event", &row)?;
    Ok(mode.to_owned())
}

fn text(text: &str) -> Value {
    text.into()
}

fn settings<const N: usize>(settings: [(&str, &str); N]) -> Array {
    settings.into_iter().collect()
}

fn listen<E: Event>(
    extension: Extension,
    listener: impl Fn(&mut E, &Extbase) -> Result<()> + 'static,
) -> Extension {
    extension.event_listener(E::CLASS, listener).unwrap()
}

pub fn extension() -> Extension {
    let extension = Extension::new("rust_oracle_felogin");
    let extension = listen(extension, |event: &mut BeforeRedirectEvent, extbase| {
        let detail = [
            text(&event.login_type),
            text(&event.redirect_url),
            text(&event.request.action_name),
        ];
        match &*record::<BeforeRedirectEvent>(extbase, detail)? {
            "modify" => event.redirect_url = "/public?listener=1".into(),
            "cancel" => event.redirect_url = String::new(),
            _ => {}
        }
        Ok(())
    });
    let extension = listen(extension, |event: &mut LoginConfirmedEvent, extbase| {
        let mode = record::<LoginConfirmedEvent>(extbase, [text(&event.request.action_name)])?;
        if mode == "modify" {
            let changed = settings([("success_header", "From the listener")]);
            event.view.assign("settings", changed)?;
        }
        Ok(())
    });
    let extension = listen(extension, |event: &mut LoginErrorOccurredEvent, extbase| {
        record::<LoginErrorOccurredEvent>(extbase, [text(&event.request.action_name)])?;
        Ok(())
    });
    let extension = listen(extension, |event: &mut LogoutConfirmedEvent, extbase| {
        let mode = record::<LogoutConfirmedEvent>(extbase, [text(&event.request.action_name)])?;
        if mode == "modify" {
            let changed = settings([("logout_message", "Bye")]);
            event.view.assign("settings", changed)?;
        }
        Ok(())
    });
    let extension = listen(
        extension,
        |event: &mut ModifyLoginFormViewEvent, extbase| {
            let mode =
                record::<ModifyLoginFormViewEvent>(extbase, [text(&event.request.action_name)])?;
            if mode == "modify" {
                let mut changed = settings([("welcome_header", "From the listener")]);
                changed.insert("showForgotPassword", 1);
                event.view.assign("settings", changed)?;
            }
            Ok(())
        },
    );
    let extension = listen(
        extension,
        |event: &mut ModifyRedirectUrlValidationResultEvent, extbase| {
            let detail = [text(&event.redirect_url), event.validation_result.into()];
            let mode = record::<ModifyRedirectUrlValidationResultEvent>(extbase, detail)?;
            if mode == "modify" {
                event.validation_result = event.redirect_url == "https://allowed.example/";
            }
            Ok(())
        },
    );
    let extension = listen(extension, |event: &mut PasswordChangeEvent, extbase| {
        let username = event.user.at(&["username"]).cloned().unwrap();
        let detail = [
            username,
            text(&event.password_hash),
            text(&event.raw_password),
            text(&event.request.action_name),
        ];
        record::<PasswordChangeEvent>(extbase, detail)?;
        Ok(())
    });
    let extension = listen(
        extension,
        |event: &mut EnrichPasswordValidationContextDataEvent, extbase| {
            let data = |name: &str| event.context_data.data.at(&[name]).cloned().unwrap();
            let detail = [
                text(&event.initiating_class),
                event.user_data.at(&["username"]).cloned().unwrap(),
                text(&event.context_data.login_mode),
                text(&event.context_data.current_password_hash),
                data("currentUsername"),
                data("currentFirstname"),
                data("currentLastname"),
            ];
            record::<EnrichPasswordValidationContextDataEvent>(extbase, detail)?;
            Ok(())
        },
    );
    let extension = listen(extension, |event: &mut SendRecoveryEmailEvent, extbase| {
        let email = &mut event.email;
        let detail = [
            event.user.at(&["username"]).cloned().unwrap(),
            event.user.at(&["password"]).is_some().into(),
            text(email.email.subject().unwrap()),
            text(&email.email.addresses("To")[0].to_string()),
        ];
        if record::<SendRecoveryEmailEvent>(extbase, detail)? == "modify" {
            email.email.set_subject("From the lïstener");
            email.assign("receiverName", "Listener")?;
            let reply_to = Address::new("reply@example.com", "")?;
            email.email.set_addresses("Reply-To", vec![reply_to]);
        }
        Ok(())
    });
    let extension = listen(
        extension,
        |event: &mut BeforeMailerSentMessageEvent, extbase| {
            let subject = text(event.message.email.subject().unwrap());
            record::<BeforeMailerSentMessageEvent>(extbase, [subject])?;
            Ok(())
        },
    );
    listen(extension, |_: &mut AfterMailerSentMessageEvent, extbase| {
        record::<AfterMailerSentMessageEvent>(extbase, [])?;
        Ok(())
    })
}
