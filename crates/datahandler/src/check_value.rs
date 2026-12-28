//! `checkValue()` and the evaluation of each TCA field type: `eval` rules, ranges, required
//! values, uniqueness, and the relations of group, select, category, inline and file fields.

use typo3_authentication::event::EnrichPasswordValidationContextDataEvent;
use typo3_authentication::password_hashing::PasswordHashFactory;
use typo3_authentication::password_policy::{ContextData, PasswordPolicyValidator};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::context::ResolvedLink;
use crate::datetime;
use crate::handler::{DbAnalysisStore, Instance, RemapAction, RemapFunc, log_data};
use crate::hook::Evaluation;
use crate::log::{action, error as log_error};
use crate::php::{self, array_at, get, int_at, string_at};
use crate::records::Fields;
use crate::schema::TranslationBehaviour;

/// The result of a check: `Some(value)` for `['value' => $value]`, `None` for `[]`.
pub(crate) type Checked = Option<Value>;

fn policy_error(error: typo3_authentication::Error) -> Error {
    match error {
        typo3_authentication::Error::Unsupported(what) => Error::unsupported(what),
        error => Error::exception("RuntimeException", error.code(), error.to_string()),
    }
}

impl<'c, 'a> Instance<'c, 'a> {
    /// `checkValue()`.
    #[allow(clippy::too_many_arguments)]
    pub fn check_value(
        &mut self,
        table: &str,
        field: &str,
        value: &Value,
        id: &Value,
        status: &str,
        real_pid: i64,
        tsc_pid: i64,
        incoming: &Array,
    ) -> Result<Checked, Error> {
        let mut current_record_value = Value::Null;
        let mut current_record: Option<Array> = None;
        if php::int(id) != 0 {
            current_record = self.ctx.db.record_raw(table, php::int(id))?;
            if let Some(record) = &current_record
                && let Some(stored) = get(record, field)
            {
                current_record_value = stored.clone();
            }
        }
        if table == "pages" && field == "doktype" {
            if !(self.is_admin()
                || php::in_list(
                    self.ctx
                        .user
                        .group_data
                        .get("pagetypes_select")
                        .unwrap_or_default(),
                    &php::string(value),
                ))
            {
                let pid = current_record
                    .as_ref()
                    .map_or(0, |record| int_at(record, "pid"));
                self.log(
                    table,
                    php::int(id),
                    action::CHECK,
                    log_error::USER_ERROR,
                    "User lacks permissions to set pages:{uid} doktype to \"{value}\"",
                    log_data(&[("uid", id.clone()), ("value", value.clone())]),
                    pid,
                )?;
                return Ok(None);
            }
            if status == "update" {
                let record_id = self.default_language_page_id(php::int(id))?;
                let disallowed =
                    self.does_page_have_unallowed_tables(record_id, php::int(value))?;
                if !disallowed.is_empty() {
                    self.log(
                        table,
                        php::int(id),
                        action::CHECK,
                        log_error::USER_ERROR,
                        "Can not set pages:{uid} doktype to \"{value}\". The page contains records from tables \"{disallowedTables}\" that are not allowed with new doktype.",
                        log_data(&[
                            ("uid", Value::Int(php::int(id))),
                            ("value", value.clone()),
                            ("disallowedTables", Value::from(disallowed.join(", "))),
                        ]),
                        record_id,
                    )?;
                    return Ok(None);
                }
            }
        }
        let record = self.check_value_current_record.clone();
        let config = self.field_config(table, field, &record)?;
        let rec_fid = if string_at(&config, "type") == "flex" {
            format!("{table}:{}:{field}", php::string(id))
        } else {
            String::new()
        };
        let mut additional = Array::new();
        additional.insert("incomingFieldArray", Value::Array(incoming.clone()));
        self.check_value_sw(
            value,
            &config,
            table,
            id,
            &current_record_value,
            status,
            real_pid,
            &rec_fid,
            field,
            tsc_pid,
            &additional,
        )
    }

    /// `doesPageHaveUnallowedTables()`.
    fn does_page_have_unallowed_tables(
        &self,
        page_uid: i64,
        doktype: i64,
    ) -> Result<Vec<String>, Error> {
        if page_uid == 0 {
            return Ok(Vec::new());
        }
        let allowed = self.allowed_types_for_doktype(doktype);
        if allowed.iter().any(|t| t == "*") {
            return Ok(Vec::new());
        }
        let mut tables = Vec::new();
        for schema in self.ctx.db.schema.all() {
            if allowed.contains(&schema.name) {
                continue;
            }
            let mut query = self.ctx.db.query_unrestricted();
            let parameter = query.create_named_parameter(page_uid);
            let condition = query.expr().eq("pid", &parameter);
            query
                .count("uid")
                .from(&schema.name, None)
                .and_where(condition);
            if self
                .ctx
                .db
                .fetch_value(&query)?
                .is_some_and(|count| count.to_bool())
            {
                tables.push(schema.name.clone());
            }
        }
        Ok(tables)
    }

    /// `checkValue_SW()`.
    #[allow(clippy::too_many_arguments)]
    pub fn check_value_sw(
        &mut self,
        value: &Value,
        config: &Array,
        table: &str,
        id: &Value,
        current_value: &Value,
        status: &str,
        real_pid: i64,
        rec_fid: &str,
        field: &str,
        tsc_pid: i64,
        additional: &Array,
    ) -> Result<Checked, Error> {
        if value.is_null() && php::bool_at(config, "nullable") {
            return Ok(Some(Value::Null));
        }
        let check_field = if !rec_fid.is_empty() {
            rec_fid.split(':').nth(2).unwrap_or_default().to_string()
        } else {
            field.to_string()
        };
        let incoming = array_at(additional, "incomingFieldArray")
            .cloned()
            .unwrap_or_default();
        let result = match string_at(config, "type").as_str() {
            "category" => {
                self.check_category(&php::string(value), config, table, id, status, field)?
            }
            "check" => self.check_check(value, config, table, id, real_pid, field)?,
            "color" => self.check_color(&php::string(value), config),
            "country" => Some(Value::from(php::string(value))),
            "datetime" => self.check_datetime(value, config)?,
            "email" => self.check_email(
                &php::string(value),
                config,
                table,
                id,
                real_pid,
                &check_field,
            )?,
            "flex" => self.check_flex(
                value,
                config,
                table,
                id,
                &php::string(current_value),
                status,
                real_pid,
                rec_fid,
                tsc_pid,
                field,
            )?,
            "inline" => self.check_inline(
                &php::string(value),
                config,
                table,
                id,
                status,
                field,
                additional,
            )?,
            "file" => self.check_file(&php::string(value), config, table, id, field, additional)?,
            "input" => self.check_input(value, config, table, id, real_pid, field)?,
            "language" => self.check_language(php::int(value), table, field),
            "link" => self.check_link(&php::string(value), config, table, id, &check_field)?,
            "number" => check_number(value, config),
            "password" => {
                self.check_password(&php::string(value), config, table, id, real_pid, &incoming)?
            }
            "radio" => self.check_radio(value, config, table, real_pid, field)?,
            "slug" => self.check_slug(
                &php::string(value),
                config,
                table,
                id,
                real_pid,
                field,
                &incoming,
            )?,
            "text" => self.check_text(value, config, table, field, real_pid)?,
            "group" | "folder" | "select" => {
                self.check_group_folder_select(value, config, table, id, status, field)?
            }
            "json" => check_json(value, config),
            "uuid" => check_uuid(&php::string(value), config),
            "passthrough" | "imageManipulation" | "user" => Some(value.clone()),
            _ => None,
        };
        Ok(self.check_value_for_internal_references(result, value, config, table, id, field))
    }

    /// `checkValueForInternalReferences()`.
    fn check_value_for_internal_references(
        &mut self,
        result: Checked,
        value: &Value,
        config: &Array,
        table: &str,
        id: &Value,
        field: &str,
    ) -> Checked {
        let mut relevant = Vec::new();
        if let Some(language) = self.schema(table).and_then(|schema| schema.language()) {
            relevant.push(language.translation_origin_pointer_field);
            if let Some(source) = language.translation_source_field {
                relevant.push(source);
            }
        }
        if field.is_empty()
            || !relevant.iter().any(|f| f == field)
            || result.is_none()
            || !php::string(value).contains("NEW")
        {
            return result;
        }
        self.remap_stack.push(RemapAction {
            func: RemapFunc::None,
            value_array: vec![php::string(value)],
            config: config.clone(),
            id: id.clone(),
            status: String::new(),
            table: table.to_string(),
            field: field.to_string(),
            additional_data: Array::new(),
        });
        None
    }

    /// `checkValueForText()`.
    fn check_text(
        &self,
        value: &Value,
        config: &Array,
        table: &str,
        field: &str,
        real_pid: i64,
    ) -> Result<Checked, Error> {
        let richtext = php::bool_at(config, "enableRichtext");
        let mut value = value.clone();
        let min = get(config, "min").map_or(0, php::int);
        if !richtext && min > 0 && (typo3_php::string::mb_strlen(&php::bytes(&value)) as i64) < min
        {
            value = Value::from("");
        }
        let result = if !validate_required(config, &value) {
            None
        } else if php::isset(get(config, "eval")) && !string_at(config, "eval").is_empty() {
            let eval = php::trim_explode(",", &string_at(config, "eval"), true);
            check_text_eval(value.clone(), &eval, self.evaluations())
        } else {
            Some(value.clone())
        };
        if self.s.dont_process_transformations || value.is_null() {
            return Ok(result);
        }
        if richtext {
            if is_plain_text(&php::bytes(&value)) {
                // Text without markup, entities, quotes, line breaks or non-breaking spaces passes
                // every transformation mode, the HTML cleaner and the sanitizer unchanged
                return Ok(Some(value));
            }
            let record_type =
                self.record_type_with_fallback(table, &self.check_value_current_record)?;
            let context = crate::context::RichtextContext {
                table,
                field,
                record_type: &record_type,
                real_pid,
                config,
            };
            let transformed = self
                .ctx
                .env
                .richtext
                .transform_for_persistence(&context, &php::string(&value))
                .ok_or_else(|| {
                    Error::unsupported("rich text transformations (RteHtmlParser, HTML sanitizer)")
                })??;
            return Ok(Some(Value::from(transformed)));
        }
        Ok(result)
    }

    /// `checkValueForInput()`.
    fn check_input(
        &mut self,
        value: &Value,
        config: &Array,
        table: &str,
        id: &Value,
        real_pid: i64,
        field: &str,
    ) -> Result<Checked, Error> {
        let mut value = value.clone();
        if let Some(max) = get(config, "max").map(php::int).filter(|max| *max > 0) {
            value = Value::String(typo3_php::string::mb_substr(
                &php::bytes(&value),
                0,
                Some(max as usize),
            ));
        }
        let min = get(config, "min").map_or(0, php::int);
        if min > 0 && (typo3_php::string::mb_strlen(&php::bytes(&value)) as i64) < min {
            value = Value::from("");
        }
        let object = datetime::from_object(&value).transpose()?;
        let required_value = if object.is_some() {
            Value::from("1")
        } else {
            Value::from(php::string(&value))
        };
        if !validate_required(config, &required_value) {
            return Ok(None);
        }
        if php::empty(get(config, "eval")) {
            return Ok(Some(value));
        }
        let eval = php::trim_explode(",", &string_at(config, "eval"), true);
        let mut result = check_input_eval(
            &php::string(&value),
            &eval,
            &string_at(config, "is_in"),
            self.evaluations(),
        );
        if !field.is_empty() && result.as_ref().is_some_and(Value::to_bool) {
            if eval.iter().any(|e| e == "uniqueInPid") {
                let unique = self.get_unique(
                    table,
                    field,
                    &php::string(result.as_ref().unwrap_or(&Value::Null)),
                    id,
                    real_pid,
                )?;
                result = Some(Value::from(unique));
            }
            if result.as_ref().is_some_and(Value::to_bool) && eval.iter().any(|e| e == "unique") {
                let unique = self.get_unique(
                    table,
                    field,
                    &php::string(result.as_ref().unwrap_or(&Value::Null)),
                    id,
                    0,
                )?;
                result = Some(Value::from(unique));
            }
        }
        Ok(result)
    }

    /// `checkValueForColor()`.
    fn check_color(&self, value: &str, config: &Array) -> Checked {
        let value = php::trim(value);
        let length = if php::bool_at(config, "opacity") {
            9
        } else {
            7
        };
        let value = Value::String(typo3_php::string::mb_substr(
            value.as_bytes(),
            0,
            Some(length),
        ));
        if !validate_required(config, &value) {
            return None;
        }
        Some(value)
    }

    /// `checkValueForEmail()`.
    fn check_email(
        &mut self,
        value: &str,
        config: &Array,
        table: &str,
        id: &Value,
        real_pid: i64,
        field: &str,
    ) -> Result<Checked, Error> {
        let mut value = php::trim(value).to_string();
        if !validate_required(config, &Value::from(value.as_str())) {
            return Ok(None);
        }
        if !value.is_empty() && !valid_email(&value) {
            self.log(
                table,
                php::int(id),
                action::UPDATE,
                log_error::USER_ERROR,
                "\"{email}\" is not a valid e-mail address for the field \"{field}\" of the table \"{table}\"",
                log_data(&[
                    ("email", Value::from(value.as_str())),
                    ("field", Value::from(field)),
                    ("table", Value::from(table)),
                ]),
                -1,
            )?;
            value = String::new();
        }
        if get(config, "eval").is_none() {
            return Ok(Some(Value::from(value)));
        }
        let eval = php::trim_explode(",", &string_at(config, "eval"), true);
        if !field.is_empty() && Value::from(value.as_str()).to_bool() {
            if eval.iter().any(|e| e == "uniqueInPid") {
                value = self.get_unique(table, field, &value, id, real_pid)?;
            }
            if Value::from(value.as_str()).to_bool() && eval.iter().any(|e| e == "unique") {
                value = self.get_unique(table, field, &value, id, 0)?;
            }
        }
        Ok(Some(Value::from(value)))
    }

    /// `checkValueForPassword()`.
    fn check_password(
        &mut self,
        value: &str,
        config: &Array,
        table: &str,
        id: &Value,
        real_pid: i64,
        incoming: &Array,
    ) -> Result<Checked, Error> {
        let mut value = php::trim(value).to_string();
        if !validate_required(config, &Value::from(value.as_str())) {
            return Ok(None);
        }
        if !get(config, "hashed").is_none_or(Value::to_bool)
            && table != "fe_users"
            && table != "be_users"
        {
            return Ok(Some(Value::from(value)));
        }
        let mode = if table == "fe_users" { "FE" } else { "BE" };
        let available = Value::Array(
            [
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\Argon2iPasswordHash",
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\Argon2idPasswordHash",
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\BcryptPasswordHash",
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\Pbkdf2PasswordHash",
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\PhpassPasswordHash",
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\BlowfishPasswordHash",
                "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\Md5PasswordHash",
            ]
            .into_iter()
            .map(Value::from)
            .collect(),
        );
        let default_configuration = {
            let mut configuration = Array::new();
            configuration.insert(
                "className",
                Value::from("TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\Argon2idPasswordHash"),
            );
            configuration.insert("options", Value::Array(Array::new()));
            Value::Array(configuration)
        };
        let configuration = get(&self.ctx.env.password_hashing, mode)
            .filter(|configuration| matches!(configuration, Value::Array(_)))
            .cloned()
            .unwrap_or(default_configuration);
        let factory = PasswordHashFactory {
            available: &available,
            frontend: Some(&configuration),
            backend: Some(&configuration),
        };
        let hashing_error = |error: typo3_authentication::Error| {
            Error::exception("RuntimeException", 0, error.to_string())
        };
        let default_instance = factory.default_hash_instance(mode).map_err(hashing_error)?;
        if factory.get(&value, mode).is_ok() {
            return Ok(Some(Value::from(value)));
        }
        let violations =
            self.password_policy_violations(&value, config, mode, &factory, incoming)?;
        if !violations.is_empty() {
            let message = self.ctx.env.labels.label(
                "LLL:EXT:core/Resources/Private/Language/locallang_password_policy.xlf:dataHandler.passwordNotSaved",
            );
            self.log(
                table,
                php::int(id),
                action::UPDATE,
                log_error::WARNING,
                &format!("{message}{}", violations.join(". ")),
                log_data(&[
                    ("table", Value::from(table)),
                    ("uid", Value::from(php::string(id))),
                ]),
                real_pid,
            )?;
            if !php::string(id).contains("NEW") {
                return Ok(None);
            }
            // new users get a random password instead of an empty one
            let mut bytes = [0u8; 48];
            let _ = getrandom::fill(&mut bytes);
            value = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        }
        let hashed = default_instance
            .hashed_password(value.as_bytes())
            .map_err(hashing_error)?
            .unwrap_or_default();
        Ok(Some(Value::from(hashed)))
    }

    /// The messages of the validators of the `passwordPolicy` a new password violates
    /// (`PasswordPolicyValidator` for the action `newUserPassword`).
    fn password_policy_violations(
        &self,
        password: &str,
        config: &Array,
        mode: &str,
        factory: &PasswordHashFactory<'_>,
        incoming: &Array,
    ) -> Result<Vec<String>, Error> {
        let policy = match get(config, "passwordPolicy") {
            Some(Value::String(policy)) => String::from_utf8_lossy(policy).into_owned(),
            _ => String::new(),
        };
        let policies = &self.ctx.env.password_policies;
        let context = ContextData {
            login_mode: mode.to_owned(),
            data: [
                ("newUsername", "username"),
                ("newUserFirstName", "first_name"),
                ("newUserLastName", "last_name"),
                ("newUserFullName", "realName"),
            ]
            .into_iter()
            .map(|(name, field)| (name, string_at(incoming, field)))
            .collect(),
            ..ContextData::default()
        };
        let events = &self.ctx.env.events;
        let event = events.dispatch(|| EnrichPasswordValidationContextDataEvent {
            context_data: context.clone(),
            user_data: incoming.clone(),
            initiating_class: "TYPO3\\CMS\\Core\\DataHandling\\DataHandler".into(),
        });
        let event = event.map_err(|error| match error.into_exception() {
            Ok((class, code, message)) => Error::exception(&class, code, message),
            Err(what) => Error::unsupported(what),
        })?;
        let context = event.map_or(context, |event| event.context_data);
        let validator = PasswordPolicyValidator::new(policies, "newUserPassword", &policy)
            .map_err(policy_error)?;
        let violations = validator
            .violations(password.as_bytes(), &context, factory)
            .map_err(policy_error)?;
        let violations = violations.into_iter().map(|violation| {
            let label = self.ctx.env.labels.label(&violation.label);
            match violation.minimum_length {
                Some(length) => php::sprintf(&label, &[Value::Int(length)]).unwrap_or_default(),
                None => label,
            }
        });
        Ok(violations.collect())
    }

    /// `checkValueForSlug()`.
    #[allow(clippy::too_many_arguments)]
    fn check_slug(
        &mut self,
        value: &str,
        config: &Array,
        table: &str,
        id: &Value,
        real_pid: i64,
        field: &str,
        incoming: &Array,
    ) -> Result<Checked, Error> {
        let helper = crate::slug::SlugHelper::new(self.ctx, table, field, config, self.workspace());
        let full_record = php::array_replace_recursive(&self.check_value_current_record, incoming);
        let mut value = if value.is_empty() {
            helper.generate(&full_record, real_pid)?
        } else {
            helper.sanitize(value)
        };
        if php::empty(get(config, "eval")) {
            return Ok(Some(Value::from(value)));
        }
        let state = crate::slug::RecordState::from_array(
            self.ctx,
            table,
            &full_record,
            Some(real_pid),
            Some(id),
        );
        let eval = php::trim_explode(",", &string_at(config, "eval"), true);
        if eval.iter().any(|e| e == "unique") {
            value = helper.build_slug_for_unique_in_table(&value, &state)?;
        }
        if eval.iter().any(|e| e == "uniqueInSite") {
            value = helper.build_slug_for_unique_in_site(&value, &state)?;
        }
        if eval.iter().any(|e| e == "uniqueInPid") {
            value = helper.build_slug_for_unique_in_pid(&value, &state)?;
        }
        Ok(Some(Value::from(value)))
    }

    /// `checkValueForLanguage()`.
    fn check_language(&self, value: i64, table: &str, field: &str) -> Checked {
        if let Some(language) = self.schema(table).and_then(|schema| schema.language())
            && language.language_field == field
            && !self.ctx.check_language_access(&Value::Int(value))
        {
            return None;
        }
        Some(Value::Int(value))
    }

    /// `checkValueForLink()`.
    fn check_link(
        &mut self,
        value: &str,
        config: &Array,
        table: &str,
        id: &Value,
        field: &str,
    ) -> Result<Checked, Error> {
        let mut value = php::trim(value).to_string();
        if !validate_required(config, &Value::from(value.as_str())) {
            return Ok(None);
        }
        if let Some(Value::Array(allowed)) = get(config, "allowedTypes")
            && allowed.is_empty()
        {
            return Ok(None);
        }
        if !value.is_empty() {
            let url = typolink_url(&value);
            if url.is_empty() {
                self.log(
                    table,
                    php::int(id),
                    action::UPDATE,
                    log_error::USER_ERROR,
                    "\"{link}\" is not a valid link definition for the field \"{field}\" of the table \"{table}\"",
                    log_data(&[("link", Value::from(value.as_str())), ("field", Value::from(field)), ("table", Value::from(table))]),
                    -1,
                )?;
                value = String::new();
            } else if let Some((link_type, identifier)) = self.link_type(&url)? {
                let allowed = match get(config, "allowedTypes") {
                    Some(Value::Array(allowed)) => allowed,
                    _ => return Ok(Some(Value::from(value))),
                };
                let allowed: Vec<String> = allowed.values().map(php::string).collect();
                if allowed.first().map(String::as_str) != Some("*")
                    && !allowed.contains(&link_type)
                    && (link_type != "record" || !allowed.contains(&identifier))
                {
                    let message = if !identifier.is_empty() {
                        "Link type \"record\" with identifier \"{type}\" is not allowed for the field \"{field}\" of the table \"{table}\""
                    } else {
                        "Link type \"{type}\" is not allowed for the field \"{field}\" of the table \"{table}\""
                    };
                    let shown = if identifier.is_empty() {
                        link_type
                    } else {
                        identifier
                    };
                    self.log(
                        table,
                        php::int(id),
                        action::UPDATE,
                        log_error::USER_ERROR,
                        message,
                        log_data(&[
                            ("type", Value::from(shown)),
                            ("field", Value::from(field)),
                            ("table", Value::from(table)),
                        ]),
                        -1,
                    )?;
                    value = String::new();
                }
            } else {
                self.log(
                    table,
                    php::int(id),
                    action::UPDATE,
                    log_error::USER_ERROR,
                    "\"{link}\" is not a valid link for the field \"{field}\" of the table \"{table}\"",
                    log_data(&[
                        ("link", Value::from(value.as_str())),
                        ("field", Value::from(field)),
                        ("table", Value::from(table)),
                    ]),
                    -1,
                )?;
                value = String::new();
            }
        }
        Ok(Some(Value::from(value)))
    }

    /// The type of a link by `LinkService`, or by the form of the link where there is none; `None` for one
    /// without link handler.
    fn link_type(&self, url: &str) -> Result<Option<(String, String)>, Error> {
        Ok(match self.ctx.env.files.resolve_link(url)? {
            Some(ResolvedLink::Known { kind, identifier }) => Some((kind, identifier)),
            Some(ResolvedLink::Unknown) => None,
            None => link_type(url),
        })
    }

    /// `checkValueForCategory()`.
    fn check_category(
        &mut self,
        value: &str,
        config: &Array,
        table: &str,
        id: &Value,
        status: &str,
        field: &str,
    ) -> Result<Checked, Error> {
        let mut values = php::unique(php::trim_explode(",", value, true));
        if php::bool_at(config, "exclusiveKeys") {
            let exclusive = php::trim_explode(",", &string_at(config, "exclusiveKeys"), false);
            if let Some(key) = values.iter().find(|key| exclusive.contains(key)).cloned() {
                values = vec![key];
            }
        }
        if value.contains("NEW") {
            self.remap_stack.push(RemapAction {
                func: RemapFunc::Category,
                value_array: values,
                config: config.clone(),
                id: id.clone(),
                status: status.to_string(),
                table: table.to_string(),
                field: field.to_string(),
                additional_data: Array::new(),
            });
            return Ok(None);
        }
        let values = self.process_category_db_data(&values, config, id, status, table, field)?;
        let new_value = self.check_max(config, values).join(",");
        Ok(Some(if new_value.is_empty() {
            Value::Int(0)
        } else {
            Value::from(new_value)
        }))
    }

    /// `checkValueForDatetime()`.
    fn check_datetime(&self, value: &Value, config: &Array) -> Result<Checked, Error> {
        let format = get(config, "format").map_or_else(|| "datetime".to_string(), php::string);
        if !["datetime", "date", "time", "timesec", "datetimesec"].contains(&format.as_str()) {
            return Ok(None);
        }
        let zone =
            typo3_php::datetime::TimeZone::parse(&self.ctx.env.timezone).ok_or_else(|| {
                Error::unsupported(format!("the time zone {}", self.ctx.env.timezone))
            })?;
        let mut value = value.clone();
        let db_type = string_at(config, "dbType");
        let native = ["date", "datetime", "time"].contains(&db_type.as_str());
        let mut is_nullable = php::bool_at(config, "nullable");
        let persistence = if native {
            is_nullable = get(config, "nullable").is_none_or(Value::to_bool);
            let empty = match db_type.as_str() {
                "date" => "0000-00-00",
                "datetime" => "0000-00-00 00:00:00",
                _ => "00:00:00",
            };
            if php::identical(&value, &Value::from(empty)) && db_type != "time" {
                value = Value::Null;
            }
            Some(db_type.as_str())
        } else {
            None
        };
        let object = datetime::from_object(&value).transpose()?;
        let required_value = if object.is_some() {
            Value::from("1")
        } else {
            Value::from(php::string(&value))
        };
        if !validate_required(config, &required_value) {
            return Ok(None);
        }
        if matches!(&value, Value::String(s) if s.is_empty()) {
            value = Value::Null;
        }
        if php::can_be_interpreted_as_integer(&value) {
            value = Value::Int(php::int(&value));
        }
        let mut parsed = match &value {
            _ if object.is_some() => object,
            Value::Null => None,
            Value::Int(timestamp) => datetime::from_database_value(*timestamp, config, zone),
            other => datetime::parse(&php::string(other), zone),
        };
        if let Some(current) = parsed.as_mut() {
            if let Some(upper) = php::path(config, &["range", "upper"]) {
                let upper = datetime::from_timestamp(php::int(upper), zone);
                if current.timestamp > upper.timestamp {
                    *current = upper;
                }
            }
            if let Some(lower) = php::path(config, &["range", "lower"]) {
                let lower = datetime::from_timestamp(php::int(lower), zone);
                if current.timestamp < lower.timestamp {
                    *current = lower;
                }
            }
        }
        Ok(Some(datetime::to_database_value(
            parsed,
            is_nullable,
            &format,
            persistence,
            zone,
        )))
    }

    /// `checkValueForCheck()`.
    fn check_check(
        &mut self,
        value: &Value,
        config: &Array,
        table: &str,
        id: &Value,
        real_pid: i64,
        field: &str,
    ) -> Result<Checked, Error> {
        let mut items = match get(config, "items") {
            Some(Value::Array(items)) => items.clone(),
            _ => Array::new(),
        };
        if let Some(Ok(processed)) = self.process_items(&items, config, table, field, real_pid)? {
            items = processed;
        }
        let item_count = items.len() as i64;
        let item_count = if item_count == 0 { 1 } else { item_count };
        let max = (1i64 << item_count) - 1;
        let mut value = value.clone();
        if php::compare(&value, &Value::Int(0)) < 0 {
            value = Value::Int(0);
        }
        if php::compare(&value, &Value::Int(max)) > 0 {
            value = Value::Int(php::int(&value) & max);
        }
        if !field.is_empty()
            && php::compare(&value, &Value::Int(0)) > 0
            && !php::empty(get(config, "eval"))
        {
            let eval = php::trim_explode(",", &string_at(config, "eval"), true);
            let mut others = 0usize;
            let mut max_checked = 0;
            if eval.iter().any(|e| e == "maximumRecordsCheckedInPid") {
                others = self.records_with_same_value(table, id, field, &value, real_pid)?;
                max_checked = php::path(config, &["validation", "maximumRecordsCheckedInPid"])
                    .map_or(0, php::int);
            }
            if eval.iter().any(|e| e == "maximumRecordsChecked") {
                others = self.records_with_same_value(table, id, field, &value, 0)?;
                max_checked =
                    php::path(config, &["validation", "maximumRecordsChecked"]).map_or(0, php::int);
            }
            if max_checked != 0 && others as i64 >= max_checked {
                value = Value::Int(0);
                self.log(
                    table,
                    php::int(id),
                    action::CHECK,
                    log_error::USER_ERROR,
                    "Could not activate checkbox for field \"{field}\". A total of {max} record(s) can have this checkbox activated. Uncheck other records first in order to activate the checkbox of this record",
                    log_data(&[("field", Value::from(field)), ("max", Value::Int(max_checked))]),
                    -1,
                )?;
            }
        }
        Ok(Some(value))
    }

    /// `getRecordsWithSameValue()`: the number of other records with the value.
    fn records_with_same_value(
        &self,
        table: &str,
        uid: &Value,
        field: &str,
        value: &Value,
        page_id: i64,
    ) -> Result<usize, Error> {
        if !self
            .schema(table)
            .is_some_and(|schema| schema.has_field(field))
        {
            return Ok(0);
        }
        let mut query = self.ctx.db.query_deleted_workspace(self.workspace());
        let value_parameter = query.create_named_parameter(php::to_db(value));
        let uid_parameter = query.create_named_parameter(php::int(uid));
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.eq(field, &value_parameter),
            expr.neq("uid", &uid_parameter),
        ]);
        query.select(&["*"]).from(table, None).and_where(condition);
        if page_id != 0 {
            let parameter = query.create_named_parameter(page_id);
            let condition = query.expr().eq("pid", &parameter);
            query.and_where(condition);
        }
        Ok(self.ctx.db.fetch_all(&query)?.len())
    }

    /// `checkValueForRadio()`.
    fn check_radio(
        &self,
        value: &Value,
        config: &Array,
        table: &str,
        real_pid: i64,
        field: &str,
    ) -> Result<Checked, Error> {
        let mut result = None;
        if let Some(Value::Array(items)) = get(config, "items") {
            for item in items.values() {
                if php::string(php::item(item, "value").unwrap_or(&Value::Null))
                    == php::string(value)
                {
                    result = Some(value.clone());
                    break;
                }
            }
        }
        if result.as_ref().is_none_or(|v| !v.to_bool()) {
            let items = match get(config, "items") {
                Some(Value::Array(items)) => items.clone(),
                _ => Array::new(),
            };
            if let Some(Ok(processed)) =
                self.process_items(&items, config, table, field, real_pid)?
            {
                for item in processed.values() {
                    if php::string(php::item(item, "value").unwrap_or(&Value::Null))
                        == php::string(value)
                    {
                        result = Some(value.clone());
                        break;
                    }
                }
            }
        }
        Ok(result)
    }

    /// `ItemProcessingService::processItems()` for a field with `itemsProcFunc` or
    /// `itemsProcessors`: `None` without, `Some(Err(_))` if a processor failed.
    fn process_items(
        &self,
        items: &Array,
        config: &Array,
        table: &str,
        field: &str,
        real_pid: i64,
    ) -> Result<Option<Result<Array, String>>, Error> {
        if string_at(config, "itemsProcFunc").is_empty()
            && !get(config, "itemsProcessors").is_some_and(|v| v.to_bool())
        {
            return Ok(None);
        }
        let context = crate::context::ItemsContext {
            table,
            field,
            row: &self.check_value_current_record,
            config,
            real_pid,
        };
        match self.ctx.env.items_processor.process_items(items, &context) {
            Some(result) => Ok(Some(result)),
            None => Err(Error::unsupported(format!(
                "the itemsProcFunc and itemsProcessors of {table}.{field}"
            ))),
        }
    }

    /// `checkValueForGroupFolderSelect()`.
    fn check_group_folder_select(
        &mut self,
        value: &Value,
        config: &Array,
        table: &str,
        id: &Value,
        status: &str,
        field: &str,
    ) -> Result<Checked, Error> {
        let value = match value {
            Value::Array(values) => values
                .values()
                .map(php::string)
                .collect::<Vec<_>>()
                .join(","),
            other => php::string(other),
        };
        let mut values = explode_select_group_value(&value);
        if !php::bool_at(config, "multiple") {
            values = php::unique(values);
        }
        let field_type = string_at(config, "type");
        if field_type == "select" && php::bool_at(config, "exclusiveKeys") {
            let exclusive = php::trim_explode(",", &string_at(config, "exclusiveKeys"), false);
            if let Some(key) = values.iter().find(|key| exclusive.contains(key)).cloned() {
                values = vec![key];
            }
        }
        values = self.apply_filters_to_values(config, values)?;
        if field_type == "select" && php::bool_at(config, "authMode") {
            let count = values.len();
            values.retain(|key| self.check_auth_mode(table, field, &Value::from(key.as_str())));
            if count > 0 && values.is_empty() {
                return Ok(None);
            }
        }
        if field_type == "group"
            || (field_type == "select" && php::bool_at(config, "foreign_table"))
        {
            if value.contains("NEW") {
                self.remap_stack.push(RemapAction {
                    func: RemapFunc::GroupSelect(field_type.clone()),
                    value_array: values,
                    config: config.clone(),
                    id: id.clone(),
                    status: status.to_string(),
                    table: table.to_string(),
                    field: field.to_string(),
                    additional_data: Array::new(),
                });
                return Ok(None);
            }
            values = self.process_group_select_db_data(
                &values,
                config,
                id,
                status,
                &field_type,
                table,
                field,
            )?;
        }
        let new_values = self.check_max(config, values);
        Ok(Some(Self::cast_reference_value(
            Value::from(new_values.join(",")),
            config,
            value.contains("NEW"),
        )))
    }

    /// `applyFiltersToValues()`.
    fn apply_filters_to_values(
        &self,
        config: &Array,
        values: Vec<String>,
    ) -> Result<Vec<String>, Error> {
        let Some(Value::Array(filters)) = get(config, "filter") else {
            return Ok(values);
        };
        if filters
            .values()
            .any(|filter| !php::empty(php::item(filter, "userFunc")))
        {
            return Err(Error::unsupported(
                "filter user functions of relation fields",
            ));
        }
        Ok(values)
    }

    /// `checkValueForFlex()`.
    #[allow(clippy::too_many_arguments)]
    fn check_flex(
        &mut self,
        value: &Value,
        config: &Array,
        table: &str,
        id: &Value,
        current_value: &str,
        status: &str,
        real_pid: i64,
        rec_fid: &str,
        tsc_pid: i64,
        field: &str,
    ) -> Result<Checked, Error> {
        if field.is_empty() {
            return Ok(None);
        }
        let Value::Array(value) = value else {
            return Ok(Some(value.clone()));
        };
        let mut row = self.check_value_current_record.clone();
        if status == "new" {
            row.insert("pid", real_pid);
        }
        let data_structure = crate::flexform::data_structure(self.ctx, table, field, config, &row)?
            .unwrap_or_else(|| {
                let mut sheets = Array::new();
                sheets.insert("sDEF", Array::new());
                let mut structure = Array::new();
                structure.insert("sheets", sheets);
                structure
            });
        let mut current = if current_value.is_empty() {
            Array::new()
        } else {
            crate::flexform::xml2array(current_value).unwrap_or_default()
        };
        let mut value = value.clone();
        let data = array_at(&value, "data").cloned().unwrap_or_default();
        let current_data = array_at(&current, "data").cloned().unwrap_or_default();
        let checked = self.check_flex_form_data(
            data,
            &current_data,
            &data_structure,
            table,
            id,
            status,
            real_pid,
            rec_fid,
            tsc_pid,
        )?;
        value.insert("data", checked);
        let xml = crate::flexform::flex_array_to_xml(&value);
        let as_array = crate::flexform::xml2array(&xml).unwrap_or_default();
        current = php::merge_recursive_with_overrule(&current, &as_array);
        let xml = crate::flexform::flex_array_to_xml(&current);
        let as_array = crate::flexform::xml2array(&xml).unwrap_or_default();
        let sorted = sort_and_delete_flex_section_container_elements(&as_array, &data_structure);
        Ok(Some(Value::from(crate::flexform::flex_array_to_xml(
            &sorted,
        ))))
    }

    /// `checkFlexFormData()`.
    #[allow(clippy::too_many_arguments)]
    fn check_flex_form_data(
        &mut self,
        mut data: Array,
        current: &Array,
        structure: &Array,
        table: &str,
        id: &Value,
        status: &str,
        real_pid: i64,
        rec_fid: &str,
        tsc_pid: i64,
    ) -> Result<Array, Error> {
        let sheets = array_at(structure, "sheets").cloned().unwrap_or_default();
        for (sheet_key, sheet) in sheets.iter() {
            let sheet_key = php::key_string(sheet_key);
            let elements = php::item(sheet, "ROOT")
                .and_then(|root| php::item(root, "el"))
                .cloned();
            let Some(Value::Array(elements)) = elements else {
                continue;
            };
            for (element_key, element) in elements.iter() {
                let element_key = php::key_string(element_key);
                let Value::Array(element) = element else {
                    continue;
                };
                if string_at(element, "type") == "array" {
                    let Some(Value::Array(section_elements)) = get(element, "el") else {
                        continue;
                    };
                    let containers =
                        php::array_path(&data, &[&sheet_key, "lDEF", &element_key, "el"]).cloned();
                    let Some(containers) = containers else {
                        continue;
                    };
                    for (container_key, container) in containers.iter() {
                        let container_key = php::key_string(container_key);
                        let Value::Array(container) = container else {
                            continue;
                        };
                        for (container_type, container_elements) in container.iter() {
                            let container_type = php::key_string(container_type);
                            let Some(Value::Array(type_elements)) =
                                php::path(section_elements, &[&container_type, "el"])
                            else {
                                continue;
                            };
                            for (child_key, child) in type_elements.iter() {
                                let child_key = php::key_string(child_key);
                                let Some(Value::Array(child_config)) =
                                    php::item(child, "config").cloned()
                                else {
                                    continue;
                                };
                                let path = [
                                    sheet_key.as_str(),
                                    "lDEF",
                                    element_key.as_str(),
                                    "el",
                                    container_key.as_str(),
                                    container_type.as_str(),
                                    "el",
                                    child_key.as_str(),
                                    "vDEF",
                                ];
                                if string_at(&child_config, "type") == "passthrough" {
                                    let current_value = php::path(current, &path).cloned();
                                    if !php::empty(current_value.as_ref()) {
                                        data = set_path(
                                            &data,
                                            &path,
                                            current_value.unwrap_or(Value::Null),
                                        );
                                    } else if !php::empty(get(&child_config, "default"))
                                        && !php::can_be_interpreted_as_integer(id)
                                    {
                                        data = set_path(
                                            &data,
                                            &path,
                                            get(&child_config, "default")
                                                .cloned()
                                                .unwrap_or(Value::Null),
                                        );
                                    }
                                }
                                let element_value = match container_elements {
                                    Value::Array(container_elements) => {
                                        php::path(container_elements, &["el", &child_key]).cloned()
                                    }
                                    _ => None,
                                };
                                if !matches!(element_value, Some(Value::Array(_))) {
                                    continue;
                                }
                                let flex_path = path.join("/");
                                let mut additional = Array::new();
                                additional.insert("flexFormId", rec_fid);
                                additional.insert("flexFormPath", flex_path);
                                let value = php::path(&data, &path).cloned().unwrap_or(Value::Null);
                                let current_value =
                                    php::path(current, &path).cloned().unwrap_or(Value::Null);
                                let result = self.check_value_sw(
                                    &value,
                                    &child_config,
                                    table,
                                    id,
                                    &current_value,
                                    status,
                                    real_pid,
                                    rec_fid,
                                    "",
                                    tsc_pid,
                                    &additional,
                                )?;
                                if let Some(result) = result.filter(|v| !v.is_null()) {
                                    data = set_path(&data, &path, result);
                                }
                            }
                        }
                    }
                } else {
                    let Some(Value::Array(field_config)) = get(element, "config").cloned() else {
                        continue;
                    };
                    let path = [sheet_key.as_str(), "lDEF", element_key.as_str(), "vDEF"];
                    if string_at(&field_config, "type") == "passthrough" {
                        let current_value = php::path(current, &path).cloned();
                        if !php::empty(current_value.as_ref()) {
                            data = set_path(&data, &path, current_value.unwrap_or(Value::Null));
                        } else if !php::empty(get(&field_config, "default"))
                            && !php::can_be_interpreted_as_integer(id)
                        {
                            data = set_path(
                                &data,
                                &path,
                                get(&field_config, "default")
                                    .cloned()
                                    .unwrap_or(Value::Null),
                            );
                        }
                    }
                    if !matches!(
                        php::path(&data, &[&sheet_key, "lDEF", &element_key]),
                        Some(Value::Array(_))
                    ) {
                        continue;
                    }
                    let flex_path = path.join("/");
                    let mut additional = Array::new();
                    additional.insert("flexFormId", rec_fid);
                    additional.insert("flexFormPath", flex_path);
                    let value = php::path(&data, &path).cloned().unwrap_or(Value::Null);
                    let current_value = php::path(current, &path).cloned().unwrap_or(Value::Null);
                    let result = self.check_value_sw(
                        &value,
                        &field_config,
                        table,
                        id,
                        &current_value,
                        status,
                        real_pid,
                        rec_fid,
                        "",
                        tsc_pid,
                        &additional,
                    )?;
                    if let Some(result) = result.filter(|v| !v.is_null()) {
                        data = set_path(&data, &path, result);
                    }
                }
            }
        }
        Ok(data)
    }

    /// `checkValueForInline()`.
    #[allow(clippy::too_many_arguments)]
    fn check_inline(
        &mut self,
        value: &str,
        config: &Array,
        table: &str,
        id: &Value,
        status: &str,
        field: &str,
        additional: &Array,
    ) -> Result<Checked, Error> {
        if !php::bool_at(config, "foreign_table") {
            return Ok(None);
        }
        let values = php::unique(php::trim_explode(",", value, false));
        let waits = !php::can_be_interpreted_as_integer(id)
            && Self::relation_field_type(config) != Some("mm");
        if Value::from(value).to_bool() && (value.contains("NEW") || waits) {
            self.remap_stack.push(RemapAction {
                func: RemapFunc::Inline,
                value_array: values,
                config: config.clone(),
                id: id.clone(),
                status: status.to_string(),
                table: table.to_string(),
                field: field.to_string(),
                additional_data: additional.clone(),
            });
            return Ok(None);
        }
        if Value::from(value).to_bool() || php::can_be_interpreted_as_integer(id) {
            return Ok(Some(self.process_inline_db_data(
                &values, config, id, status, table, field,
            )?));
        }
        Ok(None)
    }

    /// `checkValueForFile()`.
    fn check_file(
        &mut self,
        value: &str,
        config: &Array,
        table: &str,
        id: &Value,
        field: &str,
        additional: &Array,
    ) -> Result<Checked, Error> {
        let values = php::unique(php::trim_explode(",", value, false));
        if !value.is_empty() && (value.contains("NEW") || !php::can_be_interpreted_as_integer(id)) {
            self.remap_stack.push(RemapAction {
                func: RemapFunc::File,
                value_array: values,
                config: config.clone(),
                id: id.clone(),
                status: String::new(),
                table: table.to_string(),
                field: field.to_string(),
                additional_data: additional.clone(),
            });
            return Ok(None);
        }
        if !value.is_empty() || php::can_be_interpreted_as_integer(id) {
            return Ok(Some(self.process_file_db_data(&values, config, id, table)?));
        }
        Ok(None)
    }

    /// `checkValue_checkMax()`.
    pub fn check_max(&self, config: &Array, values: Vec<String>) -> Vec<String> {
        let max = get(config, "maxitems").map_or(99999, php::int);
        let max = if max < 0 {
            values.len().saturating_sub(max.unsigned_abs() as usize)
        } else {
            max as usize
        };
        values.into_iter().take(max).collect()
    }

    /// `getUnique()`.
    pub fn get_unique(
        &mut self,
        table: &str,
        field: &str,
        value: &str,
        id: &Value,
        new_pid: i64,
    ) -> Result<String, Error> {
        let Some(schema) = self.schema(table) else {
            return Ok(value.to_string());
        };
        let Some(tca_field) = schema.field(field).cloned() else {
            return Ok(value.to_string());
        };
        if tca_field.translation_behaviour() == TranslationBehaviour::Excluded
            && let Some(language) = schema.language()
            && int_at(
                &self.check_value_current_record,
                &language.translation_origin_pointer_field,
            ) > 0
        {
            return Ok(value.to_string());
        }
        let mut new_value = value.to_string();
        if self.unique_count(&new_value, table, field, php::int(id), new_pid)? {
            for counter in 0..=100 {
                new_value = format!("{value}{counter}");
                if !self.unique_count(&new_value, table, field, php::int(id), new_pid)? {
                    break;
                }
            }
        }
        if value != new_value {
            self.log(
                table,
                php::int(id),
                action::CHECK,
                log_error::WARNING,
                "The value of the field \"{field}\" has been changed from \"{originalValue}\" to \"{newValue}\" as it is required to be unique",
                log_data(&[
                    ("field", Value::from(field)),
                    ("originalValue", Value::from(value)),
                    ("newValue", Value::from(new_value.as_str())),
                ]),
                new_pid,
            )?;
        }
        Ok(new_value)
    }

    /// `getUniqueCountStatement()`: whether another record has the value.
    fn unique_count(
        &self,
        value: &str,
        table: &str,
        field: &str,
        uid: i64,
        pid: i64,
    ) -> Result<bool, Error> {
        let mut query = self.ctx.db.query_deleted();
        let value_parameter = query.create_named_parameter(value);
        let uid_parameter = query.create_named_parameter(uid);
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.eq(field, &value_parameter),
            expr.neq("uid", &uid_parameter),
        ]);
        query.count("uid").from(table, None).and_where(condition);
        if self.workspace() > 0 {
            return Err(Error::unsupported("unique values in workspaces"));
        }
        let schema = self.schema(table).expect("schema exists");
        if let Some(language) = schema.language()
            && schema
                .field(field)
                .is_some_and(|f| f.translation_behaviour() == TranslationBehaviour::Excluded)
        {
            let zero = query.create_named_parameter(0);
            let own = query.create_named_parameter(uid);
            let expr = query.expr();
            let condition = expr.or(vec![
                expr.eq(&language.translation_origin_pointer_field, &zero),
                expr.neq(&language.translation_origin_pointer_field, &own),
            ]);
            query.and_where(condition);
        }
        if pid != 0 {
            let parameter = query.create_named_parameter(pid);
            let condition = query.expr().eq("pid", &parameter);
            query.and_where(condition);
        }
        Ok(self
            .ctx
            .db
            .fetch_value(&query)?
            .is_some_and(|count| count.to_bool()))
    }

    /// `checkValue_category_processDBdata()`.
    pub fn process_category_db_data(
        &mut self,
        values: &[String],
        config: &Array,
        id: &Value,
        status: &str,
        table: &str,
        field: &str,
    ) -> Result<Vec<String>, Error> {
        let mut handler = self.relation_handler();
        handler.start(
            &values.join(","),
            &string_at(config, "foreign_table"),
            "",
            &Value::Int(0),
            table,
            config,
        )?;
        if php::bool_at(config, "MM") {
            handler.convert_item_array()?;
            let mm = string_at(config, "MM");
            if status == "update" {
                let mut old = self.relation_handler();
                old.initialize_for_field(table, config, id, &Value::Null)?;
                let old_relations = old.value_array(false).join(",");
                let new_relations = handler.value_array(false).join(",");
                handler.write_mm(&mm, id, false)?;
                self.record_mm_history(table, id, field, &old_relations, &new_relations);
            } else {
                self.db_analysis_store.push(DbAnalysisStore {
                    handler,
                    mm_table: mm,
                    id: id.clone(),
                    prepend: false,
                    table: table.to_string(),
                });
                return Ok(vec![
                    self.db_analysis_store
                        .last()
                        .map_or(0, |s| s.handler.count_items())
                        .to_string(),
                ]);
            }
            return Ok(vec![handler.count_items().to_string()]);
        }
        Ok(handler.value_array(false))
    }

    fn record_mm_history(&mut self, table: &str, id: &Value, field: &str, old: &str, new: &str) {
        let key = format!("{table}:{}", php::string(id));
        let mut entry = self
            .mm_history_records
            .get(&key)
            .cloned()
            .unwrap_or_default();
        let (old, new) = if old != new { (old, new) } else { ("", "") };
        for (part, value) in [("oldRecord", old), ("newRecord", new)] {
            let mut inner = array_at(&entry, part).cloned().unwrap_or_default();
            inner.insert(field, value);
            entry.insert(part, inner);
        }
        self.mm_history_records.insert(key, entry);
    }

    /// `checkValue_group_select_processDBdata()`.
    #[allow(clippy::too_many_arguments)]
    pub fn process_group_select_db_data(
        &mut self,
        values: &[String],
        config: &Array,
        id: &Value,
        status: &str,
        field_type: &str,
        table: &str,
        field: &str,
    ) -> Result<Vec<String>, Error> {
        let tables = if field_type == "group" {
            string_at(config, "allowed")
        } else {
            string_at(config, "foreign_table")
        };
        let prepend = field_type == "group" && php::bool_at(config, "prepend_tname");
        let mut handler = self.relation_handler();
        handler.register_non_table_values = !php::empty(get(config, "allowNonIdValues"));
        handler.start(
            &values.join(","),
            &tables,
            "",
            &Value::Int(0),
            table,
            config,
        )?;
        if php::bool_at(config, "MM") {
            handler.convert_item_array()?;
            let mm = string_at(config, "MM");
            if status == "update" {
                let mut old = self.relation_handler();
                old.initialize_for_field(table, config, id, &Value::Null)?;
                let old_relations = old.value_array(false).join(",");
                let new_relations = handler.value_array(false).join(",");
                handler.write_mm(&mm, id, prepend)?;
                self.record_mm_history(table, id, field, &old_relations, &new_relations);
                return Ok(vec![handler.count_items().to_string()]);
            }
            let count = handler.count_items();
            self.db_analysis_store.push(DbAnalysisStore {
                handler,
                mm_table: mm,
                id: id.clone(),
                prepend,
                table: table.to_string(),
            });
            return Ok(vec![count.to_string()]);
        }
        Ok(handler.value_array(prepend))
    }

    /// `checkValue_inline_processDBdata()`.
    pub fn process_inline_db_data(
        &mut self,
        values: &[String],
        config: &Array,
        id: &Value,
        status: &str,
        table: &str,
        field: &str,
    ) -> Result<Value, Error> {
        let foreign_table = string_at(config, "foreign_table");
        let values = self.apply_filters_to_values(config, values.to_vec())?;
        let mut handler = self.relation_handler();
        handler.start(
            &values.join(","),
            &foreign_table,
            "",
            &Value::Int(0),
            table,
            config,
        )?;
        if php::bool_at(config, "foreign_field") {
            handler.write_foreign_field(config, id, 0)?;
            return Ok(Value::Int(handler.count_items()));
        }
        if Self::relation_field_type(config) == Some("mm") {
            let values = self.process_group_select_db_data(
                &values, config, id, status, "select", table, field,
            )?;
            return Ok(Value::from(values.first().cloned().unwrap_or_default()));
        }
        let values = self.check_max(config, handler.value_array(false));
        Ok(Self::cast_reference_value(
            Value::from(values.join(",")),
            config,
            status == "new",
        ))
    }

    /// `checkValue_file_processDBdata()`.
    pub fn process_file_db_data(
        &mut self,
        values: &[String],
        config: &Array,
        id: &Value,
        table: &str,
    ) -> Result<Value, Error> {
        let filtered = self.filter_file_extensions(
            values,
            &string_at(config, "allowed"),
            &string_at(config, "disallowed"),
        )?;
        for reference in values.iter().filter(|value| !filtered.contains(value)) {
            let parts = php::rev_explode("_", reference, 2);
            let uid = php::int(&Value::from(parts.last().cloned().unwrap_or_default()));
            if uid > 0 {
                self.delete_action("sys_file_reference", uid, false, false)?;
            }
        }
        let mut handler = self.relation_handler();
        handler.initialize_for_field(
            table,
            config,
            &Value::Int(0),
            &Value::from(filtered.join(",")),
        )?;
        handler.write_foreign_field(config, id, 0)?;
        Ok(Value::Int(handler.count_items()))
    }
}

impl<'c, 'a> Instance<'c, 'a> {
    /// `FileExtensionFilter::filter()`: the references to existing file references whose file
    /// has an allowed extension.
    fn filter_file_extensions(
        &self,
        references: &[String],
        allowed: &str,
        disallowed: &str,
    ) -> Result<Vec<String>, Error> {
        let allowed = php::trim_explode(",", &allowed.to_lowercase(), true);
        let disallowed = php::trim_explode(",", &disallowed.to_lowercase(), true);
        let mut clean = Vec::new();
        for reference in references {
            if php::empty(Some(&Value::from(reference.as_str()))) {
                continue;
            }
            let parts = php::rev_explode("_", reference, 2);
            let uid = php::int(&Value::from(parts.last().cloned().unwrap_or_default()));
            let Some(file_reference) = self.ctx.db.record("sys_file_reference", uid)? else {
                continue;
            };
            let mut query = self.ctx.db.query_unrestricted();
            let parameter = query.create_named_parameter(int_at(&file_reference, "uid_local"));
            let condition = query.expr().eq("uid", &parameter);
            query
                .select(&["name"])
                .from("sys_file", None)
                .and_where(condition);
            let Some(file) = self.ctx.db.fetch_one(&query)? else {
                continue;
            };
            let name = string_at(&file, "name");
            let base = name.rsplit('/').next().unwrap_or_default();
            let extension = base
                .rsplit_once('.')
                .map_or(String::new(), |(_, extension)| extension.to_lowercase());
            let is_allowed = (allowed.is_empty() || allowed.contains(&extension))
                && !disallowed.contains(&extension);
            if is_allowed {
                clean.push(reference.clone());
            }
        }
        Ok(clean)
    }
}

/// `validateValueForRequired()`.
fn validate_required(config: &Array, value: &Value) -> bool {
    if !php::bool_at(config, "required") {
        return true;
    }
    value.to_bool() || matches!(value, Value::String(s) if s == b"0")
}

/// The class of an extension that `eval` names.
fn evaluation<'e>(evaluations: &'e [(String, Evaluation)], name: &str) -> Option<&'e Evaluation> {
    let mut evaluations = evaluations.iter();
    evaluations
        .find(|(class, _)| class == name)
        .map(|(_, evaluate)| evaluate)
}

/// `checkValue_text_Eval()`.
fn check_text_eval(value: Value, eval: &[String], evaluations: &[(String, Evaluation)]) -> Checked {
    let mut value = value;
    for function in eval {
        if function == "trim" {
            value = Value::from(php::trim(&php::string(&value)).to_string());
        } else if let Some(evaluate) = evaluation(evaluations, function) {
            value = Value::from(evaluate(&php::string(&value)));
        }
    }
    Some(value)
}

/// `checkValue_input_Eval()`.
fn check_input_eval(
    value: &str,
    eval: &[String],
    is_in: &str,
    evaluations: &[(String, Evaluation)],
) -> Checked {
    let mut value = value.to_string();
    let mut set = true;
    for function in eval {
        match function.as_str() {
            "md5" => {
                if value.len() != 32 {
                    set = false;
                }
            }
            "trim" => value = php::trim(&value).to_string(),
            "upper" => {
                value = String::from_utf8_lossy(&typo3_php::string::mb_strtoupper(value.as_bytes()))
                    .into_owned()
            }
            "lower" => {
                value = String::from_utf8_lossy(&typo3_php::string::mb_strtolower(value.as_bytes()))
                    .into_owned()
            }
            "is_in" => {
                if !value.is_empty() {
                    value = value.chars().filter(|c| is_in.contains(*c)).collect();
                }
            }
            "nospace" => value = value.replace(' ', ""),
            "alpha" => value = value.chars().filter(char::is_ascii_alphabetic).collect(),
            "num" => value = value.chars().filter(char::is_ascii_digit).collect(),
            "alphanum" => value = value.chars().filter(char::is_ascii_alphanumeric).collect(),
            "alphanum_x" => {
                value = value
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                    .collect()
            }
            _ => {
                if let Some(evaluate) = evaluation(evaluations, function) {
                    value = evaluate(&value);
                }
            }
        }
    }
    set.then(|| Value::from(value))
}

/// `checkValueForNumber()`.
fn check_number(value: &Value, config: &Array) -> Checked {
    let format = get(config, "format").map_or_else(|| "integer".to_string(), php::string);
    if format != "integer" && format != "decimal" {
        return None;
    }
    if !validate_required(config, &Value::from(php::string(value))) {
        return None;
    }
    let mut result = if format == "decimal" {
        let cleaned: String = php::string(value)
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == ',' || *c == '.' || *c == '-')
            .collect();
        let negative = cleaned.starts_with('-');
        let mut cleaned: String = cleaned.replace(',', ".").replace('-', "");
        if !cleaned.contains('.') {
            cleaned.push_str(".0");
        }
        let mut parts: Vec<&str> = cleaned.split('.').collect();
        let decimals = parts.pop().unwrap_or_default();
        let number = php::float(&Value::from(format!("{}.{decimals}", parts.join(""))));
        let number = if negative { -number } else { number };
        Value::String(typo3_php::format::number_format(number, 2, b".", b""))
    } else {
        Value::Int(php::int(value))
    };
    if let Some(Value::Array(range)) = get(config, "range") {
        if format == "decimal" {
            if let Some(upper) = get(range, "upper")
                && php::float(&result).ceil() > php::float(upper)
            {
                result = Value::Float(php::float(upper));
            }
            if let Some(lower) = get(range, "lower")
                && php::float(&result).floor() < php::float(lower)
            {
                result = Value::Float(php::float(lower));
            }
        } else {
            if let Some(upper) = get(range, "upper")
                && php::float(&result).ceil() > php::int(upper) as f64
            {
                result = Value::Int(php::int(upper));
            }
            if let Some(lower) = get(range, "lower")
                && php::float(&result).floor() < php::int(lower) as f64
            {
                result = Value::Int(php::int(lower));
            }
        }
    }
    Some(result)
}

/// `checkValueForJson()`.
fn check_json(value: &Value, config: &Array) -> Checked {
    let value = match value {
        Value::Null => Value::Array(Array::new()),
        Value::String(s) if s.is_empty() => Value::Array(Array::new()),
        Value::String(_) => php::json_decode(&php::string(value))?,
        other => other.clone(),
    };
    if !validate_required(config, &value) {
        return None;
    }
    Some(value)
}

/// `checkValueForUuid()`.
fn check_uuid(value: &str, config: &Array) -> Checked {
    if is_uuid(value) {
        return Some(Value::from(value));
    }
    if get(config, "required").is_none_or(Value::to_bool) {
        return Some(Value::from(new_uuid(config)));
    }
    None
}

/// `Uuid::isValid()`.
pub fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// `Uuid::v4()`, or `Uuid::v6()` and `Uuid::v7()` for fields of that `version`.
pub fn new_uuid(config: &Array) -> String {
    let mut bytes = [0u8; 16];
    let _ = getrandom::fill(&mut bytes);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let version = match get(config, "version").map_or(0, php::int) {
        6 => {
            // 100 ns intervals since 1582-10-15, the lowest 12 bits after the version
            let time = now.as_nanos() as u64 / 100 + 0x01b2_1dd2_1381_4000;
            bytes[..6].copy_from_slice(&(time >> 12).to_be_bytes()[2..]);
            bytes[6..8].copy_from_slice(&(time as u16 & 0x0fff).to_be_bytes());
            0x60
        }
        7 => {
            bytes[..6].copy_from_slice(&(now.as_millis() as u64).to_be_bytes()[2..]);
            0x70
        }
        _ => 0x40,
    };
    bytes[6] = (bytes[6] & 0x0f) | version;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// Whether a password value is a hash `PasswordHashFactory::get()` recognizes.
/// Whether a rich text value contains nothing the RTE transformations or the HTML sanitizer
/// would change.
fn is_plain_text(value: &[u8]) -> bool {
    !value.windows(2).any(|pair| pair == b"\xc2\xa0")
        && value.iter().all(|byte| {
            !byte.is_ascii_control() && !matches!(byte, b'<' | b'>' | b'&' | b'"' | b'\'')
        })
        && std::str::from_utf8(value).is_ok()
}

/// `checkValue_group_select_explodeSelectGroupValue()`.
fn explode_select_group_value(value: &str) -> Vec<String> {
    php::trim_explode(",", value, true)
        .into_iter()
        .map(|item| {
            let first = item.split('|').next().unwrap_or_default();
            rawurldecode(first).replace(['|', ','], "")
        })
        .collect()
}

fn rawurldecode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&value[i + 1..i + 3], 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `GeneralUtility::validEmail()` with the RFC validation of egulias/email-validator for
/// common addresses: a dot-atom or quoted local part and a domain of labels or an IP literal.
fn valid_email(email: &str) -> bool {
    if php::trim(email) != email || !email.contains('@') {
        return false;
    }
    let Some((local, domain)) = email.rsplit_once('@') else {
        return false;
    };
    if local.is_empty() || domain.is_empty() || local.len() > 64 {
        return false;
    }
    let atom = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c))
    };
    let local_ok = (local.starts_with('"') && local.ends_with('"') && local.len() > 1)
        || local.split('.').all(atom);
    let domain_ok = (domain.starts_with('[') && domain.ends_with(']'))
        || domain.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        });
    local_ok && domain_ok
}

/// `TypoLinkCodecService::decode()['url']`: the link of a typolink definition.
fn typolink_url(value: &str) -> String {
    let value = php::trim(value);
    if value.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            '"' => quoted = !quoted,
            ' ' if !quoted => {
                parts.push(std::mem::take(&mut current));
                while chars.peek() == Some(&' ') {
                    chars.next();
                }
            }
            _ => current.push(c),
        }
    }
    parts.push(current);
    let url = parts.into_iter().next().unwrap_or_default();
    if url == "-" { String::new() } else { url }
}

/// `LinkService::resolve()`: the type of a link and the identifier of record links; `None` for a type
/// without link handler (`UnknownLinkHandlerException`).
fn link_type(url: &str) -> Option<(String, String)> {
    let plain = |kind: &str| Some((kind.to_string(), String::new()));
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("t3://") {
        let rest = &url["t3://".len()..];
        let kind = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let known = [
            "page",
            "file",
            "folder",
            "url",
            "email",
            "record",
            "telephone",
        ];
        if !known.contains(&kind) {
            return None;
        }
        let query = rest.split_once('?').map_or("", |(_, query)| query);
        let mut pairs = query.split('&');
        let identifier = pairs.find_map(|pair| pair.strip_prefix("identifier="));
        let identifier = identifier.filter(|_| kind == "record").unwrap_or_default();
        return Some((kind.to_string(), identifier.to_string()));
    }
    if url.starts_with("//") || url.find("://").is_some_and(|position| position > 0) {
        return plain("url");
    }
    if lower.starts_with("mailto:") {
        return plain("email");
    }
    if lower.starts_with("tel:") {
        return plain("telephone");
    }
    // `LegacyLinkNotationConverter::resolve()`
    let (keyword, value) = url.split_once(':').unwrap_or(("", url));
    if lower.starts_with("file:") {
        return plain(if value.ends_with('/') {
            "folder"
        } else {
            "file"
        });
    }
    if valid_email(value.split(['?', '#']).next().unwrap_or_default()) {
        return plain("email");
    }
    if url.contains(':') {
        let keyword = php::trim(keyword).to_ascii_lowercase();
        return match (keyword.as_str(), value.split_once(':')) {
            (_, _) if value.is_empty() => plain("unknown"),
            ("record", Some((identifier, _))) => Some((keyword, identifier.to_string())),
            _ => plain(&keyword),
        };
    }
    if php::is_integer_string(url) || url.starts_with('#') {
        return plain("page");
    }
    plain("url")
}

/// `sortAndDeleteFlexSectionContainerElements()`.
fn sort_and_delete_flex_section_container_elements(value: &Array, structure: &Array) -> Array {
    let mut value = value.clone();
    let Some(sheets) = array_at(structure, "sheets") else {
        return value;
    };
    for (sheet_name, sheet) in sheets.iter() {
        let sheet_name = php::key_string(sheet_name);
        let Some(Value::Array(fields)) = php::item(sheet, "ROOT")
            .and_then(|root| php::item(root, "el"))
            .cloned()
        else {
            continue;
        };
        for (field_name, definition) in fields.iter() {
            let field_name = php::key_string(field_name);
            if php::item(definition, "type").map(php::string).as_deref() != Some("array")
                || php::item(definition, "section").map(php::string).as_deref() != Some("1")
            {
                continue;
            }
            let Some(containers) =
                php::array_path(&value, &["data", &sheet_name, "lDEF", &field_name, "el"]).cloned()
            else {
                continue;
            };
            let mut elements: Vec<(Key, Array)> = Vec::new();
            let mut counter = 0i64;
            for (key, section) in containers.iter() {
                let mut section = match section {
                    Value::Array(section) => section.clone(),
                    _ => Array::new(),
                };
                let action = get(&section, "_ACTION")
                    .map(php::string)
                    .unwrap_or_default();
                if action == "DELETE" {
                    continue;
                }
                if action.is_empty() {
                    section.insert("_ACTION", counter);
                }
                elements.push((key.clone(), section));
                counter += 1;
            }
            elements.sort_by_key(|(_, section)| get(section, "_ACTION").map_or(0, php::int));
            let sorted: Array = elements
                .into_iter()
                .map(|(key, mut section)| {
                    section.remove(&Key::from("_ACTION"));
                    (key, Value::Array(section))
                })
                .collect();
            value = set_path(
                &value,
                &["data", &sheet_name, "lDEF", &field_name, "el"],
                Value::Array(sorted),
            );
        }
    }
    value
}

/// Sets a value at a path of keys, creating arrays on the way.
pub(crate) fn set_path(array: &Array, path: &[&str], value: Value) -> Array {
    let mut result = array.clone();
    let Some((first, rest)) = path.split_first() else {
        return result;
    };
    if rest.is_empty() {
        result.insert(*first, value);
    } else {
        let inner = match get(array, first) {
            Some(Value::Array(inner)) => inner.clone(),
            _ => Array::new(),
        };
        result.insert(*first, Value::Array(set_path(&inner, rest, value)));
    }
    result
}

/// The fields of a record that are fetched for `checkValue()` comparisons.
#[allow(dead_code)]
pub(crate) fn all_fields() -> Fields<'static> {
    Fields::All
}
