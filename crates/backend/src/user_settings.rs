//! The user settings (`user_setup`): `SetupModuleController` with the form of the
//! `backendUserSettings` form data group, and `UserSettingsSchema`.

use typo3_authentication::event::EnrichPasswordValidationContextDataEvent;
use typo3_authentication::password_policy::{ContextData, PasswordPolicyValidator};
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::messaging::Severity;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_resource::AnyFile;

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{
    data_handler_error, print_log_error_messages, set_update_signal, with_data_handler,
};
use crate::form_engine::data::CompilerInput;
use crate::form_engine::{FormEngine, array_of, key_string, string_of};
use crate::php::{path, to_int, to_string};
use crate::shell::Shell;
use crate::template::{Attributes, Button, GenericButton, InputButton, ModuleTemplate};

const LABELS: &str = "LLL:EXT:backend/Resources/Private/Language/user_profile.xlf:";
const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
/// The table of the form, which only exists for FormEngine.
pub(crate) const TABLE: &str = "be_users_settings";
const FORM: &str = "BE user setup";
/// `SysLog\Type::SETTING` and `SysLog\Action\Setting::CHANGE`.
const LOG_SETTING: i64 = 254;
const LOG_CHANGE: i64 = 1;

const DISALLOWED_FIELD_NAMES: [&str; 6] = [
    "password",
    "password2",
    "email",
    "realName",
    "admin",
    "avatar",
];

/// `UserSettingsSchema` without the deprecated `$GLOBALS['TYPO3_USER_SETTINGS']`.
pub(crate) struct Schema {
    /// The columns of `be_users.user_settings` with `inheritFromParent` resolved.
    pub columns: Array,
    /// The columns stored in `be_users` itself.
    user_columns: Array,
    showitem: String,
}

impl Schema {
    pub fn new(engine: &FormEngine<'_, '_, '_>) -> Self {
        let user_columns = engine
            .tca("be_users")
            .map(|tca| array_of(&tca, "columns"))
            .unwrap_or_default();
        let settings = array_of(&user_columns, "user_settings");
        let columns = array_of(&settings, "columns")
            .iter()
            .map(|(name, column)| {
                let mut column = match column {
                    Value::Array(column) => column.clone(),
                    _ => Array::new(),
                };
                if column
                    .get(&Key::from("inheritFromParent"))
                    .is_some_and(Value::to_bool)
                {
                    let parent = array_of(&user_columns, &key_string(name));
                    column = crate::modules::replace_recursive(&parent, &column);
                    column.remove(&Key::from("inheritFromParent"));
                }
                (name.clone(), Value::Array(column))
            })
            .collect();
        Self {
            columns,
            user_columns,
            showitem: string_of(&settings, "showitem"),
        }
    }

    pub fn has(&self, field: &str) -> bool {
        self.columns.get(&Key::from(field)).is_some()
    }

    /// Whether the setting is a column of `be_users`.
    pub fn is_user_column(&self, field: &str) -> bool {
        self.user_columns
            .get(&Key::from(field))
            .is_some_and(|column| !column.is_null())
    }

    fn type_of(&self, field: &str) -> String {
        path(&self.columns, &[field, "config", "type"])
            .map(to_string)
            .unwrap_or_default()
    }

    /// `getTcaFieldName()`.
    pub fn tca_field_name(&self, field: &str) -> String {
        let partition = if self.is_user_column(field) {
            "be_users"
        } else {
            "user_settings"
        };
        format!("{partition}__{field}")
    }

    fn showitem(&self) -> Vec<String> {
        crate::form_engine::data::trim_explode(",", &self.showitem, true)
    }

    /// `getTca()` of the table of the form.
    fn tca(&self) -> Array {
        let mut columns = self.columns.clone();
        for (field, column) in self.columns.iter() {
            columns.insert(self.tca_field_name(&key_string(field)), column.clone());
        }
        let items: Vec<String> = self
            .showitem()
            .into_iter()
            .map(|item| {
                if self.has(&item) {
                    self.tca_field_name(&item)
                } else {
                    item
                }
            })
            .collect();
        let mut tca = Array::new();
        tca.set_at(&["ctrl", "title"], "backend.user_profile:user_settings");
        tca.insert("columns", columns);
        tca.set_at(&["types", "0", "showitem"], items.join(","));
        tca
    }
}

/// What the request changes and which messages the module shows for it.
#[derive(Default)]
struct Changes {
    language: bool,
    page_tree: bool,
    color_scheme: bool,
    theme: bool,
    title_format: bool,
    first_day_of_week: bool,
    /// Field names and values of the persistent storage in JavaScript.
    persistent: Vec<(String, String)>,
    password_submitted: bool,
    password: PasswordChange,
    setup_updated: bool,
    reset: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum PasswordChange {
    #[default]
    NotUpdated,
    Updated,
    NotTheSame,
    PolicyFailed,
}

/// `extractPartitionData()`.
fn partition(data: &Array, partition: &str) -> Array {
    let prefix = format!("{partition}__");
    data.iter()
        .filter_map(|(key, value)| {
            let name = key_string(key).strip_prefix(&prefix)?.to_string();
            Some((name, value.clone()))
        })
        .collect()
}

fn user_value(scope: &Scope<'_>, field: &str) -> Value {
    let user = scope.user.borrow();
    let user = user.as_ref().expect("backend user");
    user.user_field(field).cloned().unwrap_or(Value::Null)
}

fn set_user_value(scope: &Scope<'_>, field: &str, value: Value) {
    let mut user = scope.user.borrow_mut();
    if let Some(record) = user.as_mut().and_then(|user| user.user.as_mut()) {
        record.insert(field, value);
    }
}

/// The text of a submitted scalar; PHP throws a `TypeError` for arrays.
fn submitted_text(value: &Value) -> Result<String, Error> {
    match value {
        Value::Array(_) => Err(Error::engine(
            "Argument must be of type string, array given",
        )),
        value => Ok(to_string(value)),
    }
}

/// `substr($value, 0, $length)`.
fn cut(value: &Value, length: usize) -> Result<Value, Error> {
    let text = submitted_text(value)?;
    let bytes = text.as_bytes();
    std::str::from_utf8(&bytes[..bytes.len().min(length)])
        .map(Value::from)
        .map_err(|_| Error::unsupported("values cut within a character"))
}

struct Controller<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    schema: Schema,
    changes: Changes,
}

impl Controller<'_, '_, '_> {
    fn uid(&self) -> i64 {
        to_int(&user_value(self.shell.scope, "uid"))
    }

    fn uc(&self, field: &str) -> Value {
        self.shell
            .uc()
            .get(&Key::from(field))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `getFieldsFromShowItem()`: the fields of the form that user TSconfig does not disable.
    fn fields(&self) -> Result<Vec<String>, Error> {
        let mut fields: Vec<String> = self
            .schema
            .showitem()
            .iter()
            .map(|item| item.split(';').next().unwrap_or_default().to_string())
            .filter(|field| self.schema.has(field))
            .collect();
        let disabled = disabled_fields(&self.shell.ts_config()?);
        fields.retain(|field| !disabled.contains(field));
        Ok(fields)
    }

    /// `storeIncomingData()`.
    fn store_incoming_data(&mut self, request: &BackendRequest) -> Result<(), Error> {
        let scope = self.shell.scope;
        let Some(post) = request.body.as_ref().filter(|body| !body.is_empty()) else {
            return Ok(());
        };
        let uid = self.uid();
        let submission = match path(post, &["data", TABLE, &uid.to_string()]) {
            Some(Value::Array(submission)) => submission.clone(),
            None | Some(Value::Null) => Array::new(),
            Some(_) => return Err(Error::engine("the submitted settings are not an array")),
        };
        let user_submission = partition(&submission, "be_users");
        let settings = partition(&submission, "user_settings");
        if user_submission.is_empty() || settings.is_empty() {
            return Ok(());
        }
        let token = post
            .get(&Key::from("formToken"))
            .map(to_string)
            .unwrap_or_default();
        if !crate::middleware::validate_token(scope, request, &token, FORM, "edit")? {
            return Ok(());
        }
        let before = self.shell.uc();
        self.compare(&user_submission, &settings);
        let flag = |name: &str| path(post, &["data", name]).is_some_and(Value::to_bool);
        let mut records = Array::new();
        let mut save = false;
        if flag("setValuesToDefault") {
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("backend user");
            user.reset_uc(&scope.auth())?;
            self.changes.reset = true;
        } else if flag("save") {
            self.save_fields(&user_submission, &settings, uid, &mut records)?;
            self.save_personal_data(user_submission, &settings, uid, &mut records)?;
            save = true;
        }
        let changed = {
            let ctx = scope.auth();
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("backend user");
            for field in DISALLOWED_FIELD_NAMES {
                user.uc.remove(&Key::from(field));
            }
            user.override_uc(&ctx)?;
            let serialize = |uc: &Array| typo3_php::serialize::serialize(&Value::Array(uc.clone()));
            let changed = serialize(&before) != serialize(&user.uc);
            if changed {
                user.write_uc(&ctx)?;
                user.writelog(
                    &ctx,
                    LOG_SETTING,
                    LOG_CHANGE,
                    0,
                    "Personal settings changed",
                    Vec::new(),
                )?;
            }
            changed
        };
        self.changes.setup_updated |= changed;
        if save && !records.is_empty() {
            self.write_records(records, uid)?;
        }
        Ok(())
    }

    /// Which parts of the backend have to follow the submitted values.
    fn compare(&mut self, user_submission: &Array, settings: &Array) {
        let submitted = |field: &str| {
            settings
                .get(&Key::from(field))
                .filter(|value| !value.is_null())
        };
        let differs = |field: &str| {
            submitted(field)
                .is_some_and(|value| !typo3_datahandler::php::identical(value, &self.uc(field)))
        };
        let language = user_submission
            .get(&Key::from("lang"))
            .is_some_and(|language| {
                !typo3_datahandler::php::identical(language, &user_value(self.shell.scope, "lang"))
            });
        let mut persistent = Vec::new();
        let first_day_of_week = differs("dateTimeFirstDayOfWeek");
        if first_day_of_week {
            let value = submitted("dateTimeFirstDayOfWeek").map(to_string);
            persistent.push((
                "dateTimeFirstDayOfWeek".to_string(),
                value.unwrap_or_default(),
            ));
        }
        for (field, column) in self.schema.columns.iter() {
            let is_persistent = matches!(column, Value::Array(column)
                if column.get(&Key::from("persistentUpdate")).is_some_and(Value::to_bool));
            let field = key_string(field);
            if !is_persistent {
                continue;
            }
            let value = i64::from(submitted(&field).map_or(0, to_int) != 0);
            if !typo3_datahandler::php::identical(&Value::Int(value), &self.uc(&field)) {
                persistent.push((field, value.to_string()));
            }
        }
        let (page_tree, color_scheme, theme, title_format) = (
            differs("titleLen"),
            differs("colorScheme"),
            differs("theme"),
            differs("backendTitleFormat"),
        );
        self.changes = Changes {
            language,
            page_tree,
            color_scheme,
            theme,
            title_format,
            first_day_of_week,
            persistent,
            ..Changes::default()
        };
    }

    /// The fields of the form that are neither personal data nor the password.
    fn save_fields(
        &self,
        user_submission: &Array,
        settings: &Array,
        uid: i64,
        records: &mut Array,
    ) -> Result<(), Error> {
        let scope = self.shell.scope;
        let shown = self.fields()?;
        for (field, column) in self.schema.columns.iter() {
            let field = key_string(field);
            if !shown.contains(&field) || DISALLOWED_FIELD_NAMES.contains(&field.as_str()) {
                continue;
            }
            let is_check = self.schema.type_of(&field) == "check";
            if self.schema.is_user_column(&field) {
                let value = user_submission
                    .get(&Key::from(field.as_str()))
                    .cloned()
                    .unwrap_or(Value::Null);
                let access = path_of(column, "access");
                if access.is_some_and(|access| access != "admin" || !self.shell.is_admin()) {
                    continue;
                }
                let value = if is_check {
                    Value::Int(to_int(&value))
                } else {
                    value
                };
                records.set_at(&["be_users", &uid.to_string(), &field], value.clone());
                set_user_value(scope, &field, value);
                continue;
            }
            let value = settings
                .get(&Key::from(field.as_str()))
                .cloned()
                .unwrap_or(Value::Null);
            let value = if is_check {
                Value::Int(to_int(&value))
            } else {
                Value::from(crate::php::htmlspecialchars(&submitted_text(&value)?))
            };
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("backend user");
            user.uc.insert(field.as_str(), value);
        }
        Ok(())
    }

    /// Name, email address, password and avatar.
    fn save_personal_data(
        &mut self,
        submission: Array,
        settings: &Array,
        uid: i64,
        records: &mut Array,
    ) -> Result<(), Error> {
        let scope = self.shell.scope;
        let id = uid.to_string();
        let field = |name: &str| {
            submission
                .get(&Key::from(name))
                .filter(|value| !value.is_null())
        };
        let password = field("password").map(submitted_text).transpose()?;
        let password = password.unwrap_or_default();
        let repeated = settings
            .get(&Key::from("password2"))
            .cloned()
            .unwrap_or_else(|| Value::from(""));
        self.changes.password_submitted = !password.is_empty();
        let confirmed = self.changes.password_submitted
            && typo3_datahandler::php::identical(&Value::from(password.as_str()), &repeated);
        let context = self.password_context(&submission)?;
        let valid = !confirmed || self.is_valid_password(&password, &context)?;
        for (name, length) in [("realName", 80), ("email", 255)] {
            let Some(value) = field(name) else {
                continue;
            };
            if !typo3_datahandler::php::identical(value, &user_value(scope, name)) {
                let value = cut(value, length)?;
                records.set_at(&["be_users", &id, name], value.clone());
                set_user_value(scope, name, value);
            }
        }
        if self.changes.password_submitted {
            self.changes.password = match (confirmed, valid) {
                (true, true) => {
                    records.set_at(&["be_users", &id, "password"], password);
                    PasswordChange::Updated
                }
                (true, false) => PasswordChange::PolicyFailed,
                (false, _) => PasswordChange::NotTheSame,
            };
        }
        let avatar = field("avatar").map(submitted_text).transpose()?;
        self.set_avatar(uid, &avatar.unwrap_or_default(), records)
    }

    /// What the password policy knows about the user, with the additions of extensions.
    fn password_context(&self, submission: &Array) -> Result<ContextData, Error> {
        let scope = self.shell.scope;
        let full_name = submission.get(&Key::from("realName"));
        let full_name = full_name.filter(|name| !name.is_null()).cloned();
        let full_name = full_name.unwrap_or_else(|| user_value(scope, "realName"));
        let context_data = ContextData {
            login_mode: "BE".into(),
            current_password_hash: to_string(&user_value(scope, "password")),
            data: [
                ("newUserFullName", to_string(&full_name)),
                ("currentUsername", to_string(&user_value(scope, "username"))),
            ]
            .into_iter()
            .collect(),
        };
        let events = &scope.instance.events;
        let event = events.dispatch(|| EnrichPasswordValidationContextDataEvent {
            context_data: context_data.clone(),
            user_data: submission.clone(),
            initiating_class: "TYPO3\\CMS\\Backend\\Controller\\SetupModuleController".into(),
        })?;
        Ok(event.map_or(context_data, |event| event.context_data))
    }

    fn is_valid_password(&self, password: &str, context: &ContextData) -> Result<bool, Error> {
        let scope = self.shell.scope;
        let ctx = scope.auth();
        let action = {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            match user.original_user_id_when_in_switch_user_mode() {
                Some(_) => "updateUserPasswordSwitchUserMode",
                None => "updateUserPassword",
            }
        };
        let policies = match scope.sys(&["passwordPolicies"]) {
            Some(Value::Array(policies)) => policies.clone(),
            _ => Array::new(),
        };
        let policy = match scope.backend.be(&["passwordPolicy"]) {
            None | Some(Value::Null) => "default".to_string(),
            Some(Value::String(policy)) => String::from_utf8_lossy(policy).into_owned(),
            Some(_) => String::new(),
        };
        let violations = PasswordPolicyValidator::new(&policies, action, &policy)?.violations(
            password.as_bytes(),
            context,
            &ctx.password_hash_factory(),
        )?;
        Ok(violations.is_empty())
    }

    /// `setAvatarFileUid()`: "delete" or a file that cannot be used only removes the image.
    fn set_avatar(&self, uid: i64, submitted: &str, records: &mut Array) -> Result<(), Error> {
        let scope = self.shell.scope;
        let file_uid = to_int(&Value::from(submitted));
        if file_uid == avatar_file_uid(self.shell, uid)? || submitted.is_empty() || submitted == "0"
        {
            return Ok(());
        }
        scope.auth().database.delete(
            "sys_file_reference",
            &[
                ("tablenames", typo3_database::Value::from("be_users")),
                ("fieldname", typo3_database::Value::from("avatar")),
                ("uid_foreign", typo3_database::Value::Int(uid)),
            ],
        )?;
        if file_uid <= 0 {
            return Ok(());
        }
        let fal = crate::fal::fal(self.shell)?;
        let file = match typo3_resource::factory::get_file_object(&fal.fal, file_uid, None) {
            Ok(file) => file,
            Err(typo3_resource::Error::Exception { class, .. })
                if class.ends_with("\\FileDoesNotExistException") =>
            {
                return Ok(());
            }
            Err(error) => return Err(crate::fal::fal_error(error)),
        };
        let readable = file
            .storage()
            .check_file_action_permission(&fal.fal, "read", &AnyFile::File(file.clone()))
            .map_err(crate::fal::fal_error)?;
        if !readable || !file.is_image(&fal.fal).map_err(crate::fal::fal_error)? {
            return Ok(());
        }
        let reference: Array = [
            ("uid_local", Value::Int(file_uid)),
            ("uid_foreign", Value::Int(uid)),
            ("tablenames", Value::from("be_users")),
            ("fieldname", Value::from("avatar")),
            ("pid", Value::Int(0)),
        ]
        .into_iter()
        .collect();
        records.set_at(&["sys_file_reference", "NEW1234"], reference);
        records.set_at(&["be_users", &uid.to_string(), "avatar"], "NEW1234");
        Ok(())
    }

    /// Writes the user record with the DataHandler, as an administrator.
    fn write_records(&mut self, records: Array, uid: i64) -> Result<(), Error> {
        let shell = self.shell;
        let scope = shell.scope;
        let fields = path(&records, &["be_users", &uid.to_string()]);
        let has_more = matches!(fields, Some(Value::Array(fields)) if fields.len() > 1);
        let admin = user_value(scope, "admin");
        set_user_value(scope, "admin", Value::Int(1));
        let written = with_data_handler(shell, |data_handler| {
            data_handler
                .start(records, Array::new())
                .map_err(data_handler_error)?;
            data_handler.process_datamap().map_err(data_handler_error)
        })
        .and_then(|()| print_log_error_messages(shell).map(|_| ()));
        set_user_value(scope, "admin", admin);
        written?;
        if self.changes.password == PasswordChange::NotUpdated || has_more {
            self.changes.setup_updated = true;
        }
        set_update_signal(shell, "updateTopbar", Value::from(""))
    }

    /// The update signals for the changed settings.
    fn signal_changes(&self) -> Result<(), Error> {
        let changes = &self.changes;
        let shell = self.shell;
        if changes.page_tree || changes.reset {
            set_update_signal(shell, "updatePageTree", Value::from(""))?;
        }
        for (changed, signal, field, default) in [
            (
                changes.color_scheme,
                "updateColorScheme",
                "colorScheme",
                "auto",
            ),
            (changes.theme, "updateTheme", "theme", "modern"),
            (
                changes.title_format,
                "updateTitleFormat",
                "backendTitleFormat",
                "titleFirst",
            ),
            (
                changes.first_day_of_week,
                "updateDateTimeFirstDayOfWeek",
                "dateTimeFirstDayOfWeek",
                "",
            ),
        ] {
            if changed || changes.reset {
                let value = Some(self.uc(field)).filter(|value| !value.is_null());
                set_update_signal(shell, signal, value.unwrap_or_else(|| Value::from(default)))?;
            }
        }
        if changes.language {
            let language: Array = [("language", shell.locale.language_code())]
                .into_iter()
                .collect();
            set_update_signal(shell, "updateBackendLanguage", Value::Array(language))?;
        }
        for (field, value) in &changes.persistent {
            let parameter: Array = [("fieldName", field.as_str()), ("value", value.as_str())]
                .into_iter()
                .collect();
            set_update_signal(shell, "updatePersistent", Value::Array(parameter))?;
        }
        Ok(())
    }

    /// `addFlashMessages()`.
    fn add_flash_messages(&self, view: &ModuleTemplate<'_, '_, '_>) -> Result<(), Error> {
        let changes = &self.changes;
        let add = |message: &str, title: &str, severity: Severity| -> Result<(), Error> {
            view.add_flash_message(
                &self.shell.sl(&format!("{LABELS}{message}"))?,
                &self.shell.sl(&format!("{LABELS}{title}"))?,
                severity,
                true,
            );
            Ok(())
        };
        if changes.reset {
            add("settings_are_reset", "reset_configuration", Severity::Ok)?;
        } else if changes.setup_updated {
            add("setup_was_updated", "user_settings", Severity::Ok)?;
        }
        if changes.password_submitted {
            let (message, severity) = match changes.password {
                PasswordChange::NotTheSame => ("new_password_failed", Severity::Error),
                PasswordChange::Updated => ("new_password_ok", Severity::Ok),
                PasswordChange::PolicyFailed => ("password_policy_failed", Severity::Error),
                PasswordChange::NotUpdated => return Ok(()),
            };
            add(message, "new_password", severity)?;
        }
        Ok(())
    }
}

fn path_of(column: &Value, key: &str) -> Option<String> {
    match column {
        Value::Array(column) => column
            .get(&Key::from(key))
            .filter(|value| !value.is_null())
            .map(to_string),
        _ => None,
    }
}

/// The settings user TSconfig disables; the password with its repetition.
pub(crate) fn disabled_fields(ts_config: &Array) -> Vec<String> {
    let Some(Value::Array(fields)) = path(ts_config, &["setup.", "fields."]) else {
        return Vec::new();
    };
    let mut disabled: Vec<String> = fields
        .iter()
        .filter(|(_, configuration)| {
            matches!(configuration, Value::Array(configuration)
                if configuration.get(&Key::from("disabled")).is_some_and(Value::to_bool))
        })
        .map(|(field, _)| key_string(field).trim_end_matches('.').to_string())
        .collect();
    if disabled.iter().any(|field| field == "password") {
        disabled.push("password2".into());
    }
    disabled
}

/// `getAvatarFileUid()`: the `sys_file` uid of the image of a backend user, 0 without one.
pub(crate) fn avatar_file_uid(shell: &Shell<'_, '_>, user: i64) -> Result<i64, Error> {
    typo3_fluid_typo3::view_helpers::backend::avatar_file_uid(
        &shell.scope.instance.connection,
        user,
    )
    .map_err(crate::view::fluid_error)
}

/// `mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    ModuleTemplate::new(&shell, "user_setup")?;
    {
        let mut renderer = shell.renderer.borrow_mut();
        for module in ["modal", "form-engine", "setup-module"] {
            renderer
                .load_java_script_module(&format!("@typo3/backend/{module}.js"))
                .map_err(crate::page::page_renderer_error)?;
        }
        renderer
            .add_inline_setting(Some("FormEngine"), "formName", Value::from("editform"))
            .map_err(crate::page::page_renderer_error)?;
        let label = shell.sl(&format!("{CORE}labels.remainingCharacters"))?;
        renderer.add_inline_language_label_array(
            &[("FormEngine.remainingCharacters", Value::from(label))]
                .into_iter()
                .collect(),
        );
    }
    let title = shell.sl(&format!("{LABELS}user_settings"))?;
    let mut controller = Controller {
        shell: &shell,
        schema: Schema::new(&FormEngine::new(&shell)),
        changes: Changes::default(),
    };
    controller.store_incoming_data(request)?;
    // the rest of the page is in the new language
    let changes = controller.changes;
    if changes.language {
        let language = to_string(&user_value(scope, "lang"));
        *scope.language.borrow_mut() = if language.is_empty() {
            "en".into()
        } else {
            language
        };
    }
    let shell = {
        let mut translated = Shell::new(scope, request)?;
        translated.renderer = shell.renderer.clone();
        translated.flash_messages = shell.flash_messages.clone();
        translated
    };
    let controller = Controller {
        shell: &shell,
        schema: Schema::new(&FormEngine::new(&shell)),
        changes,
    };
    controller.signal_changes()?;
    let engine = FormEngine::new(&shell);
    engine.define_table(TABLE, controller.schema.tca());
    let mut form_data = engine.compile_group(
        CompilerInput {
            table: TABLE.into(),
            vanilla_uid: Value::Int(controller.uid()),
            command: "edit".into(),
            return_url: Some(String::new()),
            default_values: None,
            override_values: None,
            extra: Array::new(),
        },
        "backendUserSettings",
    )?;
    form_data.set(&["renderType"], "fullRecordContainer");
    let result = engine.render(&form_data)?;
    crate::edit_document::add_assets(&shell, std::slice::from_ref(&result))?;
    let mut view = ModuleTemplate::with_prepared_renderer(&shell, "user_setup");
    view.set_title(&title, "");
    view.layout = "normal";
    controller.add_flash_messages(&view)?;
    add_buttons(&shell, &mut view)?;
    view.set_shortcut_context(
        "user_setup",
        &shell.sl("backend.modules.user_settings:short_description")?,
        &Array::new(),
    )?;
    let token = typo3_authentication::form_protection::generate_token(
        &scope.auth(),
        scope.user.borrow_mut().as_mut(),
        FORM,
        "edit",
    )?;
    let variables: Array = [
        ("isLanguageUpdate", Value::Bool(controller.changes.language)),
        ("formEngineHtml", Value::from(result.html)),
        ("formEngineFooter", Value::from("")),
        ("formToken", Value::from(token)),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("Setup/Main"), None, variables)
}

fn add_buttons(shell: &Shell<'_, '_>, view: &mut ModuleTemplate<'_, '_, '_>) -> Result<(), Error> {
    let save = InputButton {
        name: "data[save]".into(),
        value: "1".into(),
        title: shell.sl(&format!("{CORE}cm.save"))?,
        form: "SetupModuleController".into(),
        show_label_text: true,
        ..Default::default()
    }
    .with_icon(view.icon("actions-document-save", IconSize::Small)?);
    view.doc_header.add_button(Button::Input(save), "left", 1);
    let label = |key: &str| shell.sl(&format!("{LABELS}{key}"));
    let reset = GenericButton {
        tag: "button".into(),
        label: label("reset_configuration_button")?,
        title: Some(label("reset_configuration")?),
        show_label_text: true,
        classes: "t3js-modal-trigger".into(),
        attributes: Attributes::from([
            ("type", "button".to_string()),
            ("data-severity", "warning".into()),
            ("data-title", label("reset_configuration")?),
            ("data-content", label("set_to_standard_question")?),
            ("data-event", "confirm".into()),
            ("data-event-name", "setup:confirmation:response".into()),
            ("data-event-payload", "resetConfiguration".into()),
        ]),
        ..Default::default()
    }
    .with_icon(view.icon("actions-undo", IconSize::Small)?);
    view.doc_header
        .add_button(Button::Generic(reset), "right", 1);
    Ok(())
}
