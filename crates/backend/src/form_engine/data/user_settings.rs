//! The data providers of the form of the user settings: `UserSettingsDatabaseEditRow`,
//! `UserSettingsDisabledFields` and `UserSettingsOverrideFields`, and the items of its select
//! fields (`UserSettingsItemsProcFunc`).

use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::form_engine::{FormData, FormEngine, key_string};
use crate::items_processor::ItemsProcessorContext;
use crate::php::{path, to_int, to_string};
use crate::user_settings::{Schema, TABLE, avatar_file_uid, disabled_fields};

const LABELS: &str = "LLL:EXT:backend/Resources/Private/Language/user_profile.xlf:";

impl FormEngine<'_, '_, '_> {
    /// `UserSettingsDatabaseEditRow`.
    pub(super) fn user_settings_database_edit_row(&self, r: &mut FormData) -> Result<(), Error> {
        if r.command() != "edit" || r.table() != TABLE {
            return Ok(());
        }
        let schema = Schema::new(self);
        let (record, uc) =
            self.user(|user| (user.user.clone().unwrap_or_default(), user.uc.clone()));
        // UserSettingsFactory::extractJsonFieldSettings()
        let stored = record
            .get(&Key::from("user_settings"))
            .map(to_string)
            .unwrap_or_default();
        let settings = match crate::shell::json_decode(&stored) {
            Some(Value::Array(settings)) => settings,
            _ => Array::new(),
        };
        let mut row = r.array(&["databaseRow"]);
        let isset =
            |array: &Array, key: &Key| array.get(key).filter(|value| !value.is_null()).cloned();
        for (column, _) in schema.columns.iter() {
            let setting = || match settings.contains_key(column) {
                true => isset(&settings, column),
                false => isset(&uc, column),
            };
            if let Some(value) = isset(&record, column).or_else(setting) {
                row.insert(schema.tca_field_name(&key_string(column)), value);
            }
        }
        let uid = record.get(&Key::from("uid")).map_or(0, to_int);
        row.insert("uid", uid);
        row.insert("pid", 0);
        let random = crate::php::random_hex(40);
        for field in ["password", "password2"] {
            row.insert(schema.tca_field_name(field), random.as_str());
        }
        row.insert(
            schema.tca_field_name("avatar"),
            avatar_file_uid(self.shell, uid)?,
        );
        r.set(&["databaseRow"], row);
        Ok(())
    }

    /// `UserSettingsDisabledFields`.
    pub(super) fn user_settings_disabled_fields(&self, r: &mut FormData) -> Result<(), Error> {
        if r.table() != TABLE {
            return Ok(());
        }
        let schema = Schema::new(self);
        let disabled: Vec<String> = disabled_fields(&r.array(&["userTsConfig"]))
            .iter()
            .filter(|field| schema.has(field))
            .map(|field| schema.tca_field_name(field))
            .collect();
        if disabled.is_empty() {
            return Ok(());
        }
        for (name, _) in r.array(&["processedTca", "types"]).iter() {
            let name = key_string(name);
            let keys = ["processedTca", "types", name.as_str(), "showitem"];
            let items: Vec<String> = super::trim_explode(",", &r.string(&keys), true)
                .into_iter()
                .filter(|item| {
                    let field = item.split(';').next().unwrap_or_default().trim();
                    !disabled.iter().any(|disabled| disabled == field)
                })
                .collect();
            r.set(&keys, items.join(","));
        }
        Ok(())
    }

    /// `UserSettingsOverrideFields`.
    pub(super) fn user_settings_override_fields(&self, r: &mut FormData) -> Result<(), Error> {
        if r.table() != TABLE {
            return Ok(());
        }
        let schema = Schema::new(self);
        for (field, _) in r.array(&["userTsConfig", "setup.", "override."]).iter() {
            let field = key_string(field);
            let field = field.trim_end_matches('.');
            if !schema.has(field) {
                continue;
            }
            let name = schema.tca_field_name(field);
            if r.isset(&["processedTca", "columns", &name]) {
                r.set(
                    &["processedTca", "columns", &name, "config", "readOnly"],
                    true,
                );
            }
        }
        Ok(())
    }
}

fn item(label: String, value: &str) -> Array {
    [("label", label.as_str()), ("value", value)]
        .into_iter()
        .collect()
}

/// `addLanguageItems()`: the languages with label packs.
pub(super) fn languages(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    let scope = engine.shell.scope;
    let localization = &scope.backend.localization;
    let locales = &localization.locales;
    let english = locales.create_locale("en", None);
    let english =
        localization.create_language_service(typo3_localization::LocaleArgument::Locale(&english));
    for (code, name) in locales.languages() {
        if !locales.is_language_key_available(
            &scope.instance.environment,
            &scope.backend.configuration.labels_path,
            code,
        ) {
            continue;
        }
        let label = if code == "ch" {
            format!("{LABELS}warning.chinese_simplified")
        } else {
            format!("LLL:EXT:core/Resources/Private/Language/Iso/languages.xlf:{code}")
        };
        let mut localized = engine.sl(&label)?;
        if localized.is_empty() || localized == "0" {
            localized = name.clone();
        }
        let mut default = english
            .sl(&label)
            .map_err(crate::controller::localization_error)?;
        if default == localized || default.is_empty() {
            default = code.clone();
        }
        if default != *code {
            default.push_str(&format!(" - {code}"));
        }
        items.push(item(format!("{localized} [{default}]"), code));
    }
    Ok(items)
}

/// `renderStartModuleSelect()`.
pub(super) fn start_modules(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    items.push(item(format!("{LABELS}start_module.first_in_menu"), ""));
    let shell = engine.shell;
    let registry = &shell.scope.backend.modules;
    let user = shell.scope.user.borrow();
    let user = shell.module_user(user.as_ref().expect("backend user"))?;
    let provider = shell.modules();
    for module in provider.modules(&user) {
        let title = engine.sl(&module.title)?;
        let sub_modules = provider.accessible_sub_modules(&module.identifier, &user);
        let entries = if !sub_modules.is_empty() {
            sub_modules
        } else if module.standalone {
            vec![module.identifier.clone()]
        } else {
            Vec::new()
        };
        for identifier in entries {
            let entry = registry.module(&identifier).expect("registered module");
            items.push(item(
                format!("{title}: {}", engine.sl(&entry.title)?),
                &identifier,
            ));
        }
    }
    Ok(items)
}

/// `renderDateTimeFirstDayOfWeekSelect()`: 1 is Sunday.
pub(super) fn first_days_of_week(
    engine: &FormEngine<'_, '_, '_>,
    _context: &ItemsProcessorContext<'_>,
    mut items: Array,
) -> Result<Array, Error> {
    items.push(item(
        format!("{LABELS}datetime_first_day_of_week.inherit"),
        "",
    ));
    let names = weekday_names(engine.shell.locale.name())
        .ok_or_else(|| Error::unsupported("the names of weekdays in this language"))?;
    for (index, name) in names.enumerate() {
        items.push(item(name.to_string(), &(index + 1).to_string()));
    }
    Ok(items)
}

/// The weekdays from Sunday to Saturday as ICU names them; the table is written by
/// `UserSettingsOracleTest`.
fn weekday_names(locale: &str) -> Option<impl Iterator<Item = &'static str>> {
    const NAMES: &str = include_str!("../../weekday_names.tsv");
    let language = locale.split('-').next().unwrap_or_default();
    let find = |locale: &str| {
        NAMES.lines().find_map(|line| {
            let (name, days) = line.split_once('\t')?;
            (name == locale).then(|| days.split('\t'))
        })
    };
    find(locale).or_else(|| find(language))
}

/// `$user['mfa']`: whether a provider of multi-factor authentication is active.
pub(crate) fn has_active_mfa_provider(record: &Array) -> bool {
    let providers = record
        .get(&Key::from("mfa"))
        .map(to_string)
        .and_then(|mfa| crate::shell::json_decode(&mfa));
    let Some(Value::Array(providers)) = providers else {
        return false;
    };
    providers.values().any(|provider| {
        matches!(provider, Value::Array(provider)
            if path(provider, &["active"]).is_some_and(Value::to_bool))
    })
}
