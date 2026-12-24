//! The providers of the `siteConfiguration` group: `SiteDatabaseEditRow`, `SiteTcaInline` and
//! `TcaSiteLanguage`, which read sites from their YAML files, and the record titles of the site
//! tables (`Configuration\TCA\UserFunctions`).

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_site::{Site, SiteLanguage};

use super::CompilerInput;
use crate::Error;
use crate::form_engine::inline::structure_level;
use crate::form_engine::{FormData, FormEngine, array_of, filled, key_string, list, string_of};
use crate::php::{to_int, to_string};
use crate::routing::{site_to_php, site_value_to_php};

pub(crate) const SITE_GROUP: &str = "siteConfiguration";
const LANGUAGE_TABLE: &str = "site_language";
const LANGUAGE_FIELD: &str = "languageId";
const TCA_LABELS: &str =
    "LLL:EXT:backend/Resources/Private/Language/locallang_siteconfiguration_tca.xlf:";
const COMMON_LABELS: &str = "LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:";

/// The row of a language as other sites may start with it.
pub(crate) fn language_defaults(language: &SiteLanguage) -> Array {
    let mut row = Array::new();
    row.insert("locale", language.locale.posix_formatted());
    if !language.title.is_empty() {
        row.insert("title", language.title.as_str());
    }
    if !language.navigation_title().is_empty() {
        row.insert("navigationTitle", language.navigation_title());
    }
    if !language.hreflang.is_empty() {
        row.insert("hreflang", language.hreflang());
    }
    if language.flag_identifier.starts_with("flags-") {
        let flag = language.flag_identifier.replace("flags-", "");
        row.insert("flag", if flag == "multiple" { "global" } else { &flag });
    }
    row
}

impl FormEngine<'_, '_, '_> {
    /// `EnvPlaceholderProcessor`, when it can process the value.
    fn processed_root_page_id(&self, value: &Value) -> Result<i64, Error> {
        crate::site_writer::processed_page_id(self.shell, value)
    }

    /// The identifier of the site of a root page, also of an invalid one.
    fn site_identifier(&self, root_page_id: i64) -> Result<String, Error> {
        let sites = self.shell.scope.instance.sites();
        match sites.by_root_page_id(root_page_id) {
            Ok(site) => Ok(site.identifier.clone()),
            Err(error) => sites
                .invalid_sites
                .values()
                .find(|site| site.root_page_id == Some(root_page_id))
                .map(|site| site.identifier.clone())
                .ok_or_else(|| crate::site_writer::site_error(error)),
        }
    }

    /// `getRawConfigurationForSiteWithRootPageId()`: the configuration as it is stored.
    fn raw_site_configuration(&self, root_page_id: i64) -> Result<Array, Error> {
        let identifier = self.site_identifier(root_page_id)?;
        let mut configuration = crate::site_writer::load(self.shell, &identifier)?;
        let tca = self.tca("site").unwrap_or_default();
        let fields: Vec<String> = configuration.keys().map(key_string).collect();
        for field in fields {
            let config = tca
                .array_at(&["columns", &field, "config"])
                .cloned()
                .unwrap_or_default();
            if string_of(&config, "type") == "select"
                && string_of(&config, "renderType") == "selectMultipleSideBySide"
                && let Some(Value::Array(values)) = configuration.get(&Key::from(field.as_str()))
            {
                let values: Vec<String> = values.values().map(to_string).collect();
                configuration.insert(field.as_str(), values.join(","));
            }
        }
        Ok(configuration)
    }

    /// `SiteDatabaseEditRow`.
    pub(super) fn site_database_edit_row(&self, r: &mut FormData) -> Result<(), Error> {
        if r.command() != "edit" || r.filled(&["databaseRow"]) {
            return Ok(());
        }
        let table = r.table();
        let mut row = Array::new();
        let values = if table == "site" {
            let values = self.raw_site_configuration(r.int(&["vanillaUid"]))?;
            row.insert(
                "uid",
                values
                    .get(&Key::from("rootPageId"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            row.insert("identifier", r.string(&["customData", "siteIdentifier"]));
            values
        } else if [
            "site_errorhandling",
            LANGUAGE_TABLE,
            "site_route",
            "site_base_variant",
        ]
        .contains(&table.as_str())
        {
            let root_page_id = r
                .at(&["inlineTopMostParentUid"])
                .filter(|value| !value.is_null())
                .or_else(|| r.at(&["inlineParentUid"]))
                .cloned()
                .unwrap_or(Value::Null);
            let root_page_id = self.processed_root_page_id(&root_page_id)?;
            match self.raw_site_configuration(root_page_id) {
                Ok(configuration) => {
                    let field = r.string(&["inlineParentFieldName"]);
                    let Some(rows) = configuration
                        .get(&Key::from(field.as_str()))
                        .filter(|value| !value.is_null())
                    else {
                        return Err(Error::exception(
                            "RuntimeException",
                            1520886092,
                            format!("Field \"{field}\" not found"),
                        ));
                    };
                    let uid = r.at(&["vanillaUid"]).cloned().unwrap_or(Value::Null);
                    row.insert("uid", uid.clone());
                    match rows {
                        Value::Array(rows) => match rows.get(&Key::Int(to_int(&uid))) {
                            Some(Value::Array(values)) => values.clone(),
                            _ => Array::new(),
                        },
                        _ => Array::new(),
                    }
                }
                Err(error) if crate::site_writer::is_site_not_found(&error) => Array::new(),
                Err(error) => return Err(error),
            }
        } else {
            return Err(Error::exception(
                "RuntimeException",
                1520886234,
                "Other tables not implemented",
            ));
        };
        for (field, value) in values.iter() {
            if !matches!(value, Value::Array(_)) {
                row.insert(field.clone(), value.clone());
            }
        }
        row.insert("pid", 0);
        r.set(&["databaseRow"], row);
        Ok(())
    }

    /// The keys of the rows a field of a site has, whose root page is that of the form.
    fn connected_uids(&self, field: &str, root_page_id: i64) -> Result<Vec<Key>, Error> {
        let sites = self.shell.scope.instance.sites();
        let rows = match sites.by_root_page_id(root_page_id) {
            Ok(site) => site
                .configuration
                .get(field)
                .map(site_value_to_php)
                .unwrap_or(Value::Null),
            Err(_) => match self.site_identifier(root_page_id) {
                Ok(identifier) => crate::site_writer::load(self.shell, &identifier)?
                    .get(&Key::from(field))
                    .cloned()
                    .unwrap_or(Value::Null),
                Err(_) => Value::Null,
            },
        };
        Ok(match rows {
            Value::Array(rows) => rows.keys().cloned().collect(),
            _ => Vec::new(),
        })
    }

    /// The input of the `FormDataCompiler` for a child of the site.
    fn site_child_input(&self, r: &FormData, field: &str) -> Array {
        let top = structure_level(&r.array(&["inlineStructure"]), 0).unwrap_or_default();
        let top_value = |key: &str, level_key: &str| match r.at(&[key]) {
            Some(value) if value.to_bool() => value.clone(),
            _ => top
                .get(&Key::from(level_key))
                .cloned()
                .unwrap_or(Value::Null),
        };
        let value = |key: &str| r.at(&[key]).cloned().unwrap_or(Value::Null);
        [
            ("isInlineChild", Value::Bool(true)),
            ("inlineStructure", value("inlineStructure")),
            (
                "inlineExpandCollapseStateArray",
                value("inlineExpandCollapseStateArray"),
            ),
            ("inlineFirstPid", value("inlineFirstPid")),
            (
                "inlineParentConfig",
                Value::Array(r.array(&["processedTca", "columns", field, "config"])),
            ),
            (
                "inlineParentUid",
                r.at(&["databaseRow", "uid"])
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            ("inlineParentTableName", value("tableName")),
            ("inlineParentFieldName", Value::from(field)),
            (
                "inlineTopMostParentUid",
                top_value("inlineTopMostParentUid", "uid"),
            ),
            (
                "inlineTopMostParentTableName",
                top_value("inlineTopMostParentTableName", "table"),
            ),
            (
                "inlineTopMostParentFieldName",
                top_value("inlineTopMostParentFieldName", "field"),
            ),
        ]
        .into_iter()
        .collect()
    }

    /// `compileChild()` of both providers.
    fn compile_site_child(
        &self,
        r: &FormData,
        table: &str,
        field: &str,
        uid: i64,
    ) -> Result<Array, Error> {
        let child = self.compile_group(
            CompilerInput {
                table: table.to_string(),
                vanilla_uid: Value::Int(uid),
                command: "edit".into(),
                return_url: r.at(&["returnUrl"]).map(to_string),
                default_values: None,
                override_values: None,
                extra: self.site_child_input(r, field),
            },
            SITE_GROUP,
        )?;
        Ok(child.data)
    }

    /// `SiteTcaInline`.
    pub(super) fn site_tca_inline(&self, r: &mut FormData) -> Result<(), Error> {
        self.add_inline_first_pid(r)?;
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let config = array_of(configuration, "config");
            if string_of(&config, "type") != "inline" {
                continue;
            }
            let field = key_string(field);
            let table = string_of(&config, "foreign_table");
            if !["site_errorhandling", "site_route", "site_base_variant"].contains(&table.as_str())
            {
                return Err(Error::exception(
                    "RuntimeException",
                    1522494737,
                    "Inline relation to other tables not implemented",
                ));
            }
            let uids = if r.command() == "edit" {
                self.connected_uids(&field, r.int(&["databaseRow", "rootPageId", "0"]))?
            } else {
                Vec::new()
            };
            let keys: Vec<String> = uids.iter().map(key_string).collect();
            r.set(&["databaseRow", &field], keys.join(","));
            let mut children = Array::new();
            if r.filled(&["inlineCompileExistingChildren"]) {
                for uid in keys.iter().filter(|uid| !uid.starts_with("NEW")) {
                    children.push(self.compile_site_child(
                        r,
                        &table,
                        &field,
                        to_int(&Value::from(uid.as_str())),
                    )?);
                }
            }
            r.set(&["processedTca", "columns", &field, "children"], children);
            if filled(&config, "selectorOrUniqueConfiguration") {
                return Err(Error::exception(
                    "RuntimeException",
                    1624313533,
                    "selectorOrUniqueConfiguration not implemented in sites module",
                ));
            }
        }
        Ok(())
    }

    /// `TcaSiteLanguage`.
    pub(super) fn tca_site_language(&self, r: &mut FormData) -> Result<(), Error> {
        for (field, configuration) in r.array(&["processedTca", "columns"]).iter() {
            let Value::Array(configuration) = configuration else {
                continue;
            };
            let mut config = array_of(configuration, "config");
            if string_of(&config, "type") != "siteLanguage" {
                continue;
            }
            let field = key_string(field);
            let table = r.table();
            let unexpected = |code: i64, message: String| {
                Error::exception("UnexpectedValueException", code, message)
            };
            let Some(language_tca) = self.tca(LANGUAGE_TABLE) else {
                return Err(Error::exception(
                    "RuntimeException",
                    1624029932,
                    format!("Table {LANGUAGE_TABLE} does not exists"),
                ));
            };
            let language_config = language_tca
                .array_at(&["columns", LANGUAGE_FIELD, "config"])
                .cloned()
                .unwrap_or_default();
            if string_of(&language_config, "type") != "select" {
                return Err(unexpected(
                    1624029933,
                    format!(
                        "Table {table} field {field} points to field {LANGUAGE_FIELD} of table {LANGUAGE_TABLE}, but this field is either not defined or is not of type select"
                    ),
                ));
            }
            if !filled(&language_config, "itemsProcFunc") {
                return Err(unexpected(
                    1624029934,
                    format!(
                        "Table {table} field {field} points to field {LANGUAGE_FIELD} of table {LANGUAGE_TABLE}. This field must define an 'itemsProcFunc'."
                    ),
                ));
            }
            config.insert("foreign_table", LANGUAGE_TABLE);
            config.insert("foreign_selector", LANGUAGE_FIELD);
            let items = |name: &str, min: i64, default: i64| {
                config
                    .get(&Key::from(name))
                    .filter(|value| !value.is_null())
                    .map_or(default, |value| {
                        typo3_datahandler::php::force_integer_in_range(value, min, 2_000_000_000, 0)
                    })
            };
            let (minitems, maxitems) = (items("minitems", 1, 1), items("maxitems", 2, 99999));
            config.insert("minitems", minitems);
            config.insert("maxitems", maxitems);
            let mut appearance = array_of(&config, "appearance");
            appearance.insert("showPossibleLocalizationRecords", false);
            appearance.insert("collapseAll", true);
            appearance.insert("expandSingle", false);
            let mut controls = Array::new();
            for control in [
                "info", "new", "dragdrop", "sort", "hide", "delete", "localize",
            ] {
                controls.insert(control, control == "delete");
            }
            appearance.insert("enabledControls", controls);
            config.insert("appearance", appearance);
            let size = config
                .get(&Key::from("size"))
                .filter(|value| !value.is_null())
                .map_or(4, to_int);
            config.insert("size", size);
            r.set(&["processedTca", "columns", &field, "config"], config);
            self.resolve_site_language_children(r, &field)?;
            self.add_unique_possible_languages(r, &field, language_config)?;
        }
        Ok(())
    }

    /// `resolveSiteLanguageChildren()`: there is always a child for the default language.
    fn resolve_site_language_children(&self, r: &mut FormData, field: &str) -> Result<(), Error> {
        let mut uids: Vec<String> = Vec::new();
        let mut children: Vec<Array> = Vec::new();
        let is_edit = r.command() == "edit";
        if is_edit {
            let root_page_id = r
                .at(&["databaseRow", "rootPageId", "0"])
                .cloned()
                .unwrap_or(Value::Null);
            let root_page_id = self.processed_root_page_id(&root_page_id)?;
            uids.extend(
                self.connected_uids(field, root_page_id)?
                    .iter()
                    .map(key_string),
            );
        } else {
            let child = self.compile_default_site_language_child(r, field)?;
            uids.push(string_of(&array_of(&child, "databaseRow"), "uid"));
            children.push(child);
        }
        if r.filled(&["inlineCompileExistingChildren"]) {
            for uid in uids.iter().filter(|uid| !uid.starts_with("NEW")) {
                children.push(self.compile_site_child(
                    r,
                    LANGUAGE_TABLE,
                    field,
                    to_int(&Value::from(uid.as_str())),
                )?);
            }
        }
        let has_default = children.iter().any(|child| {
            child
                .at(&["databaseRow", LANGUAGE_FIELD, "0"])
                .is_some_and(|id| !id.is_null() && to_int(id) == 0)
        });
        let mut value = uids.join(",");
        if is_edit && !has_default {
            let child = self.compile_default_site_language_child(r, field)?;
            value = format!(
                "{},{value}",
                string_of(&array_of(&child, "databaseRow"), "uid")
            );
            children.insert(0, child);
        }
        r.set(&["databaseRow", field], value);
        r.set(
            &["processedTca", "columns", field, "children"],
            list(children),
        );
        Ok(())
    }

    /// `compileDefaultSiteLanguageChild()` with `getDefaultDatabaseRow()`: the default language
    /// of another site.
    fn compile_default_site_language_child(
        &self,
        r: &FormData,
        field: &str,
    ) -> Result<Array, Error> {
        let sites = self.shell.scope.instance.sites();
        let row = sites
            .sites
            .values()
            .find_map(|site| site.languages.get(&0))
            .map(language_defaults)
            .unwrap_or_default();
        let mut extra = self.site_child_input(r, field);
        extra.insert("databaseRow", row);
        extra.insert("inlineStructure", Array::new());
        extra.insert("inlineChildChildUid", 0);
        let child = self.compile_group(
            CompilerInput {
                table: LANGUAGE_TABLE.into(),
                vanilla_uid: r.at(&["inlineFirstPid"]).cloned().unwrap_or(Value::Null),
                command: "new".into(),
                return_url: r.at(&["returnUrl"]).map(to_string),
                default_values: None,
                override_values: None,
                extra,
            },
            SITE_GROUP,
        )?;
        Ok(child.data)
    }

    /// `addUniquePossibleRecords()`: the items of the selector with the languages of all sites.
    fn add_unique_possible_languages(
        &self,
        r: &mut FormData,
        field: &str,
        language_config: Array,
    ) -> Result<(), Error> {
        let mut extra = Array::new();
        for key in [
            "pageTsConfig",
            "userTsConfig",
            "databaseRow",
            "inlineExpandCollapseStateArray",
        ] {
            extra.insert(key, r.at(&[key]).cloned().unwrap_or(Value::Null));
        }
        extra.set_at(&["processedTca", "ctrl"], Array::new());
        extra.set_at(
            &["processedTca", "columns", LANGUAGE_FIELD, "config"],
            language_config,
        );
        let possible = self.compile_with_providers(
            CompilerInput {
                table: LANGUAGE_TABLE.into(),
                vanilla_uid: Value::Int(0),
                command: "new".into(),
                return_url: None,
                default_values: None,
                override_values: None,
                extra,
            },
            &["TcaSelectItems"],
        )?;
        r.set(
            &[
                "processedTca",
                "columns",
                field,
                "config",
                "uniquePossibleRecords",
            ],
            possible.array(&["processedTca", "columns", LANGUAGE_FIELD, "config", "items"]),
        );
        Ok(())
    }

    /// The `label_userFunc`s of the site tables; `None` for other functions.
    pub(super) fn site_record_title(
        &self,
        function: &str,
        r: &FormData,
    ) -> Result<Option<String>, Error> {
        let row = r.array(&["databaseRow"]);
        let first = |field: &str| {
            row.at(&[field, "0"])
                .filter(|value| !value.is_null())
                .cloned()
        };
        let Some(method) =
            function.strip_prefix("TYPO3\\CMS\\Backend\\Configuration\\TCA\\UserFunctions->")
        else {
            return Ok(None);
        };
        Ok(Some(match method {
            "getSiteLanguageTitle" => {
                let language_id = first(LANGUAGE_FIELD).as_ref().map_or(0, to_int);
                if language_id == i64::MAX && string_of(&row, "uid").starts_with("NEW") {
                    format!("[{}]", self.sl(&format!("{TCA_LABELS}site.languages.new"))?)
                } else {
                    let disabled = if filled(&row, "enabled") {
                        String::new()
                    } else {
                        format!("[{}]", self.sl(&format!("{COMMON_LABELS}disabled"))?)
                    };
                    format!(
                        "{disabled} {} [{language_id}] ({}) Base: {}",
                        string_of(&row, "title"),
                        string_of(&row, "locale"),
                        string_of(&row, "base")
                    )
                }
            }
            "getRouteTitle" => {
                let route = string_of(&row, "route");
                if first("type").as_ref().map(to_string).as_deref() == Some("uri") {
                    let source = if filled(&row, "source") {
                        string_of(&row, "source")
                    } else {
                        format!("[{}]", self.sl(&format!("{COMMON_LABELS}undefined"))?)
                    };
                    format!(
                        "{route} {} {source}",
                        self.sl(&format!("{TCA_LABELS}site.routes.irreHeader.redirectsTo"))?
                    )
                } else {
                    route
                }
            }
            "getErrorHandlingTitle" => {
                let handler = first("errorHandler")
                    .as_ref()
                    .map(to_string)
                    .unwrap_or_default();
                let target = match handler.as_str() {
                    "Fluid" => string_of(&row, "errorFluidTemplate"),
                    "Page" => string_of(&row, "errorContentSource"),
                    "PHP" => string_of(&row, "errorPhpClassFQCN"),
                    _ => handler,
                };
                format!("{}: {target}", string_of(&row, "errorCode"))
            }
            _ => return Ok(None),
        }))
    }
}

/// A site as array for the templates.
pub(crate) fn site_variables(site: &Site) -> Array {
    let language = |language: &SiteLanguage| {
        Value::Array(
            [
                ("languageId", Value::Int(language.language_id)),
                ("title", Value::from(language.title.as_str())),
                (
                    "flagIdentifier",
                    Value::from(language.flag_identifier.as_str()),
                ),
                ("enabled", Value::Bool(language.enabled)),
                ("base", Value::from(language.base.to_string())),
            ]
            .into_iter()
            .collect(),
        )
    };
    let languages = |languages: Vec<&SiteLanguage>| {
        let languages: Array = languages
            .into_iter()
            .map(|entry| (Key::Int(entry.language_id), language(entry)))
            .collect();
        Value::Array(languages)
    };
    [
        ("identifier", Value::from(site.identifier.as_str())),
        ("rootPageId", Value::Int(site.root_page_id)),
        ("base", Value::from(site.base.to_string())),
        ("languages", languages(site.enabled_languages().collect())),
        ("allLanguages", languages(site.languages.values().collect())),
        (
            "defaultLanguage",
            site.default_language().map_or(Value::Null, language),
        ),
        (
            "sets",
            Value::Array(
                site.sets
                    .iter()
                    .map(|set| Value::from(set.as_str()))
                    .collect(),
            ),
        ),
        (
            "invalidSets",
            Value::Array(invalid_set_variables(&site.invalid_sets)),
        ),
        (
            "configuration",
            Value::Array(site_to_php(&site.configuration)),
        ),
    ]
    .into_iter()
    .collect()
}

/// `getInvalidSets()` as arrays for the templates.
pub(crate) fn invalid_set_variables(
    sets: &indexmap::IndexMap<String, typo3_site::set::InvalidSet>,
) -> Array {
    sets.iter()
        .map(|(name, set)| {
            let mut error = Array::new();
            error.insert("label", set.error.label());
            error.insert("value", set.error.value());
            let mut entry = Array::new();
            entry.insert("error", error);
            entry.insert("name", set.name.as_str());
            entry.insert("context", set.context.as_str());
            (Key::from(name.as_str()), Value::Array(entry))
        })
        .collect()
}
