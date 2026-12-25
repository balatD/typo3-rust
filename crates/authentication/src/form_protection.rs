//! `FormProtectionFactory` with `BackendFormProtection` (or `DisabledFormProtection` without
//! a logged-in user) and the `Registry` entries it keeps.

use typo3_database::{Row, Value as DbValue};
use typo3_php::Value;

use crate::php::{random_hex, to_string};
use crate::security::HashAlgo;
use crate::{BackendUser, Context, Error};

const SESSION_KEY: &str = "formProtectionSessionToken";
pub const HMAC_SECRET: &str = "TYPO3\\CMS\\Core\\FormProtection\\AbstractFormProtection";

/// The session token of `BackendFormProtection`: from the session, else a new one that is
/// persisted to the session.
pub fn session_token(ctx: &Context<'_>, user: &mut BackendUser) -> Result<String, Error> {
    if let Some(token) = ctx.form_protection_token.borrow().clone() {
        return Ok(token);
    }
    let mut token = user
        .session_data(SESSION_KEY)
        .map(|value| to_string(&value))
        .unwrap_or_default();
    if token.is_empty() || token == "0" {
        token = random_hex(64);
        user.set_and_save_session_data(ctx, SESSION_KEY, Value::from(token.as_str()))?;
    }
    *ctx.form_protection_token.borrow_mut() = Some(token.clone());
    Ok(token)
}

/// `generateToken($formName, $action)`: "dummyToken" without a logged-in user.
pub fn generate_token(
    ctx: &Context<'_>,
    user: Option<&mut BackendUser>,
    form_name: &str,
    action: &str,
) -> Result<String, Error> {
    let Some(user) = user.filter(|user| user.user_field("uid").is_some()) else {
        return Ok("dummyToken".into());
    };
    let token = session_token(ctx, user)?;
    Ok(ctx.hash.hmac(
        &format!("{form_name}{action}{token}"),
        HMAC_SECRET,
        HashAlgo::Sha3_256,
    ))
}

/// `validateToken($tokenId, $formName, $action)`; the caller adds the message of an invalid token.
pub fn validate_token(
    ctx: &Context<'_>,
    user: Option<&mut BackendUser>,
    token_id: &str,
    form_name: &str,
    action: &str,
) -> Result<bool, Error> {
    let Some(user) = user.filter(|user| user.user_field("uid").is_some()) else {
        return Ok(true);
    };
    let token = session_token(ctx, user)?;
    let valid = ctx.hash.hmac(
        &format!("{form_name}{action}{token}"),
        HMAC_SECRET,
        HashAlgo::Sha3_256,
    );
    Ok(crate::password_hashing::constant_time_eq(
        valid.as_bytes(),
        token_id.as_bytes(),
    ))
}

/// `clean()`: an empty token in the session.
pub fn clean(ctx: &Context<'_>, user: &mut BackendUser) -> Result<(), Error> {
    *ctx.form_protection_token.borrow_mut() = Some(String::new());
    user.set_and_save_session_data(ctx, SESSION_KEY, Value::from(""))
}

fn registry_key(user: &BackendUser) -> String {
    format!("formProtectionSessionToken:{}", user.user_id().unwrap_or(0))
}

/// `storeSessionTokenInRegistry()`.
pub fn store_session_token_in_registry(
    ctx: &Context<'_>,
    user: &mut BackendUser,
) -> Result<(), Error> {
    let token = session_token(ctx, user)?;
    registry_set(
        ctx,
        "core",
        &registry_key(user),
        &Value::from(token.as_str()),
    )
}

/// `setSessionTokenFromRegistry()` and `persistSessionToken()`.
pub fn restore_session_token_from_registry(
    ctx: &Context<'_>,
    user: &mut BackendUser,
) -> Result<(), Error> {
    let token = registry_get(ctx, "core", &registry_key(user))?
        .map(|value| to_string(&value))
        .filter(|token| !token.is_empty() && token != "0")
        .ok_or_else(|| {
            Error::exception(
                "UnexpectedValueException",
                1301827270,
                "Failed to restore the session token from the registry.",
            )
        })?;
    *ctx.form_protection_token.borrow_mut() = Some(token.clone());
    user.set_and_save_session_data(ctx, SESSION_KEY, Value::from(token.as_str()))
}

/// `removeSessionTokenFromRegistry()`.
pub fn remove_session_token_from_registry(
    ctx: &Context<'_>,
    user: &BackendUser,
) -> Result<(), Error> {
    ctx.database.delete(
        "sys_registry",
        &[
            ("entry_namespace", DbValue::from("core")),
            ("entry_key", DbValue::Text(registry_key(user))),
        ],
    )
}

/// `Registry::get()`.
pub fn registry_get(ctx: &Context<'_>, namespace: &str, key: &str) -> Result<Option<Value>, Error> {
    let rows = ctx.database.select_all(
        "sys_registry",
        &[
            ("entry_namespace", DbValue::from(namespace)),
            ("entry_key", DbValue::from(key)),
        ],
    )?;
    Ok(rows
        .first()
        .and_then(|row| row.get("entry_value"))
        .and_then(|value| typo3_php::serialize::unserialize(value.as_string().as_bytes())))
}

/// `Registry::set()`.
pub fn registry_set(ctx: &Context<'_>, namespace: &str, key: &str, value: &Value) -> Result<(), Error> {
    let serialized = typo3_php::serialize::serialize(value);
    let exists = !ctx
        .database
        .select_all(
            "sys_registry",
            &[
                ("entry_namespace", DbValue::from(namespace)),
                ("entry_key", DbValue::from(key)),
            ],
        )?
        .is_empty();
    if exists {
        let mut values = Row::new();
        values.insert("entry_value".into(), DbValue::Blob(serialized));
        ctx.database.update(
            "sys_registry",
            &values,
            &[
                ("entry_namespace", DbValue::from(namespace)),
                ("entry_key", DbValue::from(key)),
            ],
        )
    } else {
        let mut row = Row::new();
        row.insert("entry_namespace".into(), DbValue::from(namespace));
        row.insert("entry_key".into(), DbValue::from(key));
        row.insert("entry_value".into(), DbValue::Blob(serialized));
        ctx.database.insert("sys_registry", &row)
    }
}
