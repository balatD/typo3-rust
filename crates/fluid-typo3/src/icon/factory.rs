//! `IconFactory`: icons by identifier, for records (TCA `typeicon_*` and status overlays) and
//! file extensions, shared through a runtime cache.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::Value as Json;
use typo3_core::{PackageManager, Tca};
use typo3_page_renderer::{Request as ResourceRequest, SystemResources};
use typo3_php::{Array, Key, Value};

use super::{Icon, IconRegistry, IconSize, IconState};
use crate::php::{json_to_value, php_empty, value_to_string};
use crate::{Exception, Result};

/// `$GLOBALS['TYPO3_CONF_VARS']['SYS']['IconFactory']` and `$GLOBALS['EXEC_TIME']`.
#[derive(Debug, Clone)]
pub struct IconFactoryConfiguration {
    /// `recordStatusMapping`: status → overlay icon identifier.
    pub record_status_mapping: IndexMap<String, String>,
    /// `overlayPriorities`: the statuses in the order they win.
    pub overlay_priorities: Vec<String>,
    /// `$GLOBALS['EXEC_TIME']`, compared with start and end times.
    pub exec_time: i64,
}

impl Default for IconFactoryConfiguration {
    /// The values of `DefaultConfiguration.php`.
    fn default() -> Self {
        Self {
            record_status_mapping: [
                ("hidden", "overlay-hidden"),
                ("fe_group", "overlay-restricted"),
                ("starttime", "overlay-scheduled"),
                ("endtime", "overlay-endtime"),
                ("futureendtime", "overlay-scheduled"),
                ("readonly", "overlay-readonly"),
                ("deleted", "overlay-deleted"),
                ("missing", "overlay-missing"),
                ("translated", "overlay-translated"),
                ("protectedSection", "overlay-includes-subpages"),
            ]
            .into_iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
            overlay_priorities: [
                "hidden",
                "starttime",
                "endtime",
                "futureendtime",
                "protectedSection",
                "fe_group",
            ]
            .into_iter()
            .map(str::to_string)
            .collect(),
            exec_time: 0,
        }
    }
}

/// `IconFactory` with its runtime cache.
pub struct IconFactory {
    registry: IconRegistry,
    configuration: IconFactoryConfiguration,
    resources: Rc<SystemResources>,
    packages: PackageManager,
    tca: Rc<Tca>,
    request: RefCell<Option<ResourceRequest>>,
    cache: RefCell<HashMap<String, Rc<Icon>>>,
    /// `$GLOBALS['EXEC_TIME']` of the current request, overriding the configuration.
    exec_time: std::cell::Cell<Option<i64>>,
}

impl IconFactory {
    pub fn new(
        registry: IconRegistry,
        configuration: IconFactoryConfiguration,
        resources: Rc<SystemResources>,
        packages: PackageManager,
        tca: Rc<Tca>,
    ) -> Self {
        Self {
            registry,
            configuration,
            resources,
            packages,
            tca,
            request: RefCell::new(None),
            cache: RefCell::new(HashMap::new()),
            exec_time: std::cell::Cell::new(None),
        }
    }

    /// Sets `$GLOBALS['EXEC_TIME']` of the current request for the record overlays.
    pub fn set_exec_time(&self, exec_time: i64) {
        self.exec_time.set(Some(exec_time));
    }

    pub fn registry(&self) -> &IconRegistry {
        &self.registry
    }

    pub fn configuration(&self) -> &IconFactoryConfiguration {
        &self.configuration
    }

    /// `$GLOBALS['TYPO3_REQUEST']`, which the providers use for the public URLs of icon files.
    pub fn set_request(&self, request: Option<ResourceRequest>) {
        *self.request.borrow_mut() = request;
    }

    /// Flushes the runtime cache (a new request upstream).
    pub fn flush_cache(&self) {
        self.cache.borrow_mut().clear();
    }

    /// `getIcon()`.
    pub fn get_icon(
        &self,
        identifier: &str,
        size: IconSize,
        overlay: Option<&str>,
        state: Option<IconState>,
    ) -> Result<Rc<Icon>> {
        let cache_identifier = format!(
            "{identifier}{}{}{}",
            size.value(),
            overlay.unwrap_or_default(),
            state.map(IconState::value).unwrap_or_default()
        );
        if let Some(icon) = self.cache.borrow().get(&cache_identifier) {
            return Ok(icon.clone());
        }
        let identifier = if !self.registry.is_deprecated(identifier)
            && !self.registry.is_registered(identifier)
        {
            self.registry.default_icon_identifier()
        } else {
            identifier
        };
        let configuration = self.registry.icon_configuration(identifier)?.clone();
        let overlay_icon = match overlay {
            Some(overlay) if !php_empty(overlay) => {
                Some(self.get_icon(overlay, IconSize::Overlay, None, None)?)
            }
            _ => None,
        };
        let (markup, inline) = configuration.provider.prepare_markup(
            identifier,
            size.dimensions(),
            &configuration.options,
            &self.resources,
            &self.packages,
            self.request.borrow().as_ref(),
        )?;
        let icon = Rc::new(Icon {
            identifier: identifier.to_string(),
            title: RefCell::new(None),
            overlay: overlay_icon,
            size: std::cell::Cell::new(size),
            spinning: configuration.options.spinning,
            bidi: configuration.options.bidi,
            state: state.unwrap_or(IconState::Default),
            markup,
            inline,
        });
        self.cache
            .borrow_mut()
            .insert(cache_identifier, icon.clone());
        Ok(icon)
    }

    /// `getIconForRecord()`; `UndefinedSchemaException` for tables without TCA.
    pub fn get_icon_for_record(
        &self,
        table: &str,
        row: &Array,
        size: IconSize,
    ) -> Result<Rc<Icon>> {
        self.get_icon_for_record_of(&self.tca, table, row, size)
    }

    /// `getIconForRecord()` with the schema of another TCA.
    pub fn get_icon_for_record_of(
        &self,
        tca: &Tca,
        table: &str,
        row: &Array,
        size: IconSize,
    ) -> Result<Rc<Icon>> {
        let Some(ctrl) = tca.ctrl(table) else {
            return Err(Exception::new(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
                format!("No TCA schema exists for the name \"{table}\"."),
                1661540376,
            ));
        };
        let identifier = self.map_record_type_to_icon_identifier(table, row, ctrl)?;
        let overlay = self.map_record_type_to_overlay_identifier(table, row, ctrl)?;
        self.get_icon(&identifier, size, Some(&overlay), None)
    }

    /// `getIconForFileExtension()`.
    pub fn get_icon_for_file_extension(
        &self,
        extension: &str,
        size: IconSize,
        overlay: Option<&str>,
    ) -> Result<Rc<Icon>> {
        let identifier = self
            .registry
            .icon_identifier_for_file_extension(extension)
            .to_string();
        self.get_icon(&identifier, size, overlay, None)
    }

    /// `mapRecordTypeToIconIdentifier()`.
    pub fn map_record_type_to_icon_identifier(
        &self,
        table: &str,
        row: &Array,
        ctrl: &serde_json::Map<String, Json>,
    ) -> Result<String> {
        let classes = ctrl.get("typeicon_classes").and_then(Json::as_object);
        let mut record_type: IndexMap<i64, Value> = IndexMap::new();
        if let Some(column) = ctrl.get("typeicon_column") {
            let column = crate::php::json_to_string(column);
            let column_value = row
                .get(&Key::from(column.as_str()))
                .filter(|v| !v.is_null());
            let type_value = match column_value {
                Some(Value::Array(values)) => Value::from(
                    values
                        .values()
                        .map(value_to_string)
                        .collect::<Result<Vec<_>>>()?
                        .join(","),
                ),
                Some(value) => value.clone(),
                None => Value::from("default"),
            };
            record_type.insert(1, type_value.clone());
            if table == "pages" {
                let type_name = value_to_string(&type_value)?;
                if greater_than_zero(row_value(row, "nav_hide")) {
                    record_type.insert(
                        2,
                        Value::from(record_type_for_page_type(
                            classes,
                            &type_name,
                            "hideinmenu",
                            "1",
                        )),
                    );
                }
                if greater_than_zero(row_value(row, "is_siteroot")) {
                    record_type.insert(
                        3,
                        Value::from(record_type_for_page_type(classes, &type_name, "root", "1")),
                    );
                }
                if let Some(module) = row.get(&Key::from("module")).filter(|v| v.to_bool()) {
                    let suffix = match module {
                        Value::Array(values) => values
                            .values()
                            .next()
                            .cloned()
                            .unwrap_or(Value::Bool(false)),
                        other => other.clone(),
                    };
                    record_type.insert(
                        4,
                        Value::from(format!("contains-{}", value_to_string(&suffix)?)),
                    );
                }
                let content_from_pid = match row.get(&Key::from("content_from_pid")) {
                    Some(Value::Array(values)) => match values.get(&Key::Int(0)) {
                        Some(Value::Array(first)) => first
                            .get(&Key::from("uid"))
                            .cloned()
                            .unwrap_or(Value::Int(0)),
                        _ => Value::Int(0),
                    },
                    Some(value) if !value.is_null() => value.clone(),
                    _ => Value::Int(0),
                };
                if crate::php::compare(&content_from_pid, &Value::Int(0)) > 0 {
                    let entry = if row_value(row, "is_siteroot").to_bool() {
                        record_type_for_page_type(classes, &type_name, "contentFromPid-root", "1")
                    } else {
                        let nav_hide = row
                            .get(&Key::from("nav_hide"))
                            .map(crate::php::to_int)
                            .unwrap_or(0);
                        let suffix = if nav_hide == 0 {
                            "contentFromPid"
                        } else {
                            "contentFromPid-hideinmenu"
                        };
                        record_type_for_page_type(classes, &type_name, suffix, "page")
                    };
                    record_type.insert(4, Value::from(entry));
                }
            }
            if let Some(classes) = classes {
                let mut mapped = IndexMap::new();
                for (key, value) in &record_type {
                    let lookup = class_lookup(classes, value)?;
                    if let Some(class) = lookup {
                        mapped.insert(*key, json_to_value(class));
                    }
                }
                record_type = mapped;
                record_type.insert(
                    0,
                    classes
                        .get("default")
                        .filter(|v| !v.is_null())
                        .map(json_to_value)
                        .unwrap_or_else(|| Value::from("")),
                );
                if let Some(mask) = classes.get("mask").filter(|v| !v.is_null())
                    && let Some(Value::String(column_string)) = column_value
                {
                    let mask = crate::php::json_to_string(mask);
                    record_type.insert(
                        5,
                        Value::String(typo3_php::string::replace_all(
                            mask.as_bytes(),
                            b"###TYPE###",
                            column_string,
                        )),
                    );
                }
                if classes.get("userFunc").is_some_and(|v| !v.is_null()) {
                    return Err(crate::unsupported("typeicon_classes.userFunc"));
                }
            } else {
                for value in record_type.values_mut() {
                    *value = Value::from(format!("tcarecords-{table}-{}", value_to_string(value)?));
                }
                record_type.insert(0, Value::from(format!("tcarecords-{table}-default")));
            }
        } else if let Some(classes) = classes {
            record_type.insert(
                0,
                classes
                    .get("default")
                    .map(json_to_value)
                    .unwrap_or(Value::Null),
            );
        } else {
            record_type.insert(0, Value::from(format!("tcarecords-{table}-default")));
        }
        let mut entries: Vec<(i64, Value)> = record_type
            .into_iter()
            .filter(|(_, value)| value.to_bool())
            .collect();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.0));
        for (_, name) in entries {
            let name = value_to_string(&name)?;
            if self.registry.is_registered(&name) {
                return Ok(name);
            }
        }
        Ok(self.registry.default_icon_identifier().to_string())
    }

    /// `mapRecordTypeToOverlayIdentifier()`.
    fn map_record_type_to_overlay_identifier(
        &self,
        table: &str,
        row: &Array,
        ctrl: &serde_json::Map<String, Json>,
    ) -> Result<String> {
        let mut status: IndexMap<&str, bool> = IndexMap::new();
        for name in [
            "hidden",
            "starttime",
            "endtime",
            "futureendtime",
            "fe_group",
            "deleted",
            "protectedSection",
        ] {
            status.insert(name, false);
        }
        status.insert("nav_hide", row_value(row, "nav_hide").to_bool());
        let exec_time = self.exec_time.get().unwrap_or(self.configuration.exec_time);
        if let Some(enable_columns) = ctrl.get("enablecolumns").and_then(Json::as_object) {
            if let Some(field) = enable_columns.get("disabled").filter(|v| !v.is_null())
                && row_value(row, &crate::php::json_to_string(field)).to_bool()
            {
                status.insert("hidden", true);
            }
            if let Some(field) = enable_columns.get("starttime").filter(|v| !v.is_null())
                && let Some(start) =
                    timestamp(row.get(&Key::from(crate::php::json_to_string(field).as_str())))?
                && start > exec_time
            {
                status.insert("starttime", true);
            }
            if let Some(field) = enable_columns.get("endtime").filter(|v| !v.is_null())
                && let Some(end) =
                    timestamp(row.get(&Key::from(crate::php::json_to_string(field).as_str())))?
                && end != 0
            {
                if end < exec_time {
                    status.insert("endtime", true);
                } else {
                    status.insert("futureendtime", true);
                }
            }
            if let Some(field) = enable_columns.get("fe_group")
                && crate::php::json_truthy(field)
                && row_value(row, &crate::php::json_to_string(field)).to_bool()
            {
                status.insert("fe_group", true);
            }
        }
        if let Some(field) = ctrl.get("delete").filter(|v| !v.is_null())
            && row_value(row, &crate::php::json_to_string(field)).to_bool()
        {
            status.insert("deleted", true);
        }
        if table == "pages"
            && row
                .get(&Key::from("extendToSubpages"))
                .map(crate::php::to_int)
                .unwrap_or(0)
                > 0
        {
            status.insert("protectedSection", true);
        }
        let version_state = row
            .get(&Key::from("t3ver_state"))
            .cloned()
            .unwrap_or(Value::Int(0));
        if crate::php::int_parameter(
            &version_state,
            "TYPO3\\CMS\\Core\\Versioning\\VersionState::tryFrom",
        )? == 2
        {
            status.insert("deleted", true);
        }
        for priority in &self.configuration.overlay_priorities {
            if status.get(priority.as_str()).copied().unwrap_or(false) {
                let mapped = self
                    .configuration
                    .record_status_mapping
                    .get(priority)
                    .filter(|value| !php_empty(value));
                let Some(mapped) = mapped else {
                    return Err(Exception::new(
                        "LogicException",
                        format!("Priority {priority} is not configured"),
                        1719756056,
                    ));
                };
                return Ok(mapped.clone());
            }
        }
        Ok(String::new())
    }
}

fn row_value(row: &Array, field: &str) -> Value {
    row.get(&Key::from(field)).cloned().unwrap_or(Value::Null)
}

/// `($row[$field] ?? 0) > 0`.
fn greater_than_zero(value: Value) -> bool {
    let value = if value.is_null() {
        Value::Int(0)
    } else {
        value
    };
    crate::php::compare(&value, &Value::Int(0)) > 0
}

/// `getRecordTypeForPageType()`.
fn record_type_for_page_type(
    classes: Option<&serde_json::Map<String, Json>>,
    type_name: &str,
    suffix: &str,
    fallback: &str,
) -> String {
    let record_type = format!("{type_name}-{suffix}");
    if classes.is_some_and(|classes| {
        class_lookup_key(classes, &Key::from(record_type.as_str())).is_some()
    }) {
        record_type
    } else {
        format!("{fallback}-{suffix}")
    }
}

/// `isset($typeiconClasses[$type])` with PHP's key normalization.
fn class_lookup<'a>(
    classes: &'a serde_json::Map<String, Json>,
    value: &Value,
) -> Result<Option<&'a Json>> {
    let key = match value {
        Value::Null => Key::from(""),
        Value::Bool(b) => Key::Int(*b as i64),
        Value::Int(i) => Key::Int(*i),
        Value::Float(f) => Key::Int(*f as i64),
        Value::String(s) => Key::from_bytes(s),
        _ => return Ok(None),
    };
    Ok(class_lookup_key(classes, &key))
}

fn class_lookup_key<'a>(classes: &'a serde_json::Map<String, Json>, key: &Key) -> Option<&'a Json> {
    classes
        .iter()
        .find(|(name, value)| Key::from(name.as_str()) == *key && !value.is_null())
        .map(|(_, value)| value)
}

/// `getTimestampFromRecordValue()`.
fn timestamp(value: Option<&Value>) -> Result<Option<i64>> {
    Ok(match value {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(Value::Object(object)) if object.instance_of("DateTimeInterface") => {
            let timestamp = object.call_method("getTimestamp", Vec::new())?;
            Some(crate::php::to_int(&timestamp))
        }
        Some(value) => Some(crate::php::to_int(value)),
    })
}
