//! Record access checks of `BackendUserAuthentication` that need the schema:
//! `checkAuthMode()`, `checkFullLanguagesAccess()`, `checkRecordEditAccess()` and
//! `mayMakeShortcut()`.

use typo3_database::{Restriction, Restrictions};
use typo3_php::{Array, Value};

use crate::php::{get, get_int, in_list, path, to_int, to_string};
use crate::{Context, Error, database_error};

/// `AccessCheckResult`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessCheckResult {
    pub is_allowed: bool,
    pub error_message: String,
}

impl AccessCheckResult {
    fn allowed() -> Self {
        Self {
            is_allowed: true,
            error_message: String::new(),
        }
    }

    fn denied(message: impl Into<String>) -> Self {
        Self {
            is_allowed: false,
            error_message: message.into(),
        }
    }
}

/// `checkAuthMode($table, $field, $value)`.
pub fn check_auth_mode(ctx: &Context<'_>, table: &str, field: &str, value: &str) -> bool {
    ctx.with_user(|user| {
        if user.is_admin() || value.is_empty() || value == "--div--" {
            return true;
        }
        if value.contains([':', '|', ',']) {
            return false;
        }
        in_list(
            user.group_data
                .get("explicit_allowdeny")
                .unwrap_or_default(),
            &format!("{table}:{field}:{value}"),
        )
    })
    .unwrap_or(false)
}

/// `checkLanguageAccess()` of the user.
pub fn check_language_access(ctx: &Context<'_>, language: i64) -> bool {
    ctx.with_user(|user| user.check_language_access(language))
        .unwrap_or(false)
}

/// `checkFullLanguagesAccess($table, $record)`.
pub fn check_full_languages_access(
    ctx: &Context<'_>,
    table: &str,
    record: &Array,
) -> Result<bool, Error> {
    if !check_language_access(ctx, 0) {
        return Ok(false);
    }
    let Some(schema) = ctx.schema(table) else {
        return Ok(true);
    };
    if let (Some(language_field), Some(pointer_field)) = (
        schema.language_field(),
        schema.translation_origin_pointer_field(),
    ) {
        let pointer = get_int(record, &pointer_field);
        let pointer = if pointer > 0 {
            pointer
        } else {
            get_int(record, "uid")
        };
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        let mut query = ctx.auth.database.query_builder(restrictions);
        let parameter = query.create_named_parameter(pointer);
        let condition = query.expr().eq(&pointer_field, &parameter);
        query.select(&["*"]).from(table, None).and_where(condition);
        for row in query.fetch_all().map_err(database_error)? {
            let language = row
                .get(&language_field)
                .map(typo3_database::Value::as_int)
                .unwrap_or(0);
            if !check_language_access(ctx, language) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// `checkRecordEditAccess($table, $row, $newRecord, $checkFullLanguageAccess)`.
pub fn check_record_edit_access(
    ctx: &Context<'_>,
    table: &str,
    row: &Array,
    new_record: bool,
    check_full_language_access: bool,
) -> Result<AccessCheckResult, Error> {
    let Some(schema) = ctx.schema(table) else {
        return Ok(AccessCheckResult::denied(""));
    };
    if ctx.is_admin() {
        return Ok(AccessCheckResult::allowed());
    }
    if table == "pages"
        && check_full_language_access
        && !check_full_languages_access(ctx, table, row)?
    {
        return Ok(AccessCheckResult::denied(""));
    }
    if let Some(language_field) = schema.language_field() {
        match get(row, &language_field) {
            Some(language) => {
                if !check_language_access(ctx, to_int(language)) {
                    return Ok(AccessCheckResult::denied(
                        "ERROR: Language was not allowed.",
                    ));
                }
                if check_full_language_access
                    && to_int(language) == 0
                    && !check_full_languages_access(ctx, table, row)?
                {
                    return Ok(AccessCheckResult::denied(
                        "ERROR: Related/affected language was not allowed.",
                    ));
                }
            }
            None => {
                return Ok(AccessCheckResult::denied(format!(
                    "ERROR: The \"languageField\" field named \"{language_field}\" was not found in testing record!"
                )));
            }
        }
    }
    for field in schema.fields() {
        if field.is_type("select")
            && let Some(auth_mode) = field.config("authMode").filter(|mode| mode.to_bool())
            && let Some(value) = get(row, &field.name)
            && !check_auth_mode(ctx, table, &field.name, &to_string(value))
        {
            return Ok(AccessCheckResult::denied(format!(
                "ERROR: authMode \"{}\" failed for field \"{}\" with value \"{}\" evaluated",
                to_string(auth_mode),
                field.name,
                to_string(value)
            )));
        }
    }
    if !new_record && let Some(edit_lock) = schema.edit_lock_field() {
        match get(row, &edit_lock) {
            Some(locked) if locked.to_bool() => {
                return Ok(AccessCheckResult::denied(
                    "ERROR: Record was locked for editing. Only admin users can change this state.",
                ));
            }
            Some(_) => {}
            None => {
                return Ok(AccessCheckResult::denied(format!(
                    "ERROR: The \"editLock\" field named \"{edit_lock}\" was not found in testing record!"
                )));
            }
        }
    }
    Ok(AccessCheckResult::allowed())
}

/// `mayMakeShortcut()`.
pub fn may_make_shortcut(ctx: &Context<'_>) -> Result<bool, Error> {
    let ts_config = ctx.user_ts_config()?;
    Ok(
        path(&ts_config, &["options.", "enableBookmarks"]).is_some_and(Value::to_bool)
            && !path(&ts_config, &["options.", "mayNotCreateEditBookmarks"])
                .is_some_and(Value::to_bool),
    )
}
