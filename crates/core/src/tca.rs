//! `$GLOBALS['TCA']` and the table capabilities `Schema\TcaSchema` derives from `ctrl`.
//!
//! The TCA is data here. Until the PHP TCA files have a loader, it comes as a JSON
//! snapshot of the final, merged array.

use serde_json::{Map, Value};

#[derive(Debug, Clone, Default)]
pub struct Tca {
    tables: Map<String, Value>,
}

impl Tca {
    pub fn new(tables: Map<String, Value>) -> Self {
        Self { tables }
    }

    pub fn from_json(json: &str) -> serde_json::Result<Self> {
        Ok(Self {
            tables: serde_json::from_str(json)?,
        })
    }

    /// Table names in TCA order (`array_keys($GLOBALS['TCA'])`).
    pub fn table_names(&self) -> Vec<String> {
        self.tables.keys().cloned().collect()
    }

    /// `TcaSchemaFactory::has()`.
    pub fn has(&self, table: &str) -> bool {
        self.tables.contains_key(table)
    }

    pub fn table(&self, table: &str) -> Option<&Value> {
        self.tables.get(table)
    }

    pub fn ctrl(&self, table: &str) -> Option<&Map<String, Value>> {
        self.tables.get(table)?.get("ctrl")?.as_object()
    }

    fn ctrl_string(&self, table: &str, key: &str) -> Option<String> {
        self.ctrl(table)?.get(key).and_then(scalar_string)
    }

    fn enable_column(&self, table: &str, key: &str) -> Option<String> {
        self.ctrl(table)?
            .get("enablecolumns")?
            .get(key)
            .and_then(scalar_string)
    }

    /// `TcaSchemaCapability::SoftDelete`: the field marking deleted records.
    pub fn soft_delete_field(&self, table: &str) -> Option<String> {
        self.ctrl_string(table, "delete")
            .filter(|field| !php_empty(field))
    }

    /// `TcaSchemaCapability::RestrictionDisabledField`.
    pub fn disabled_field(&self, table: &str) -> Option<String> {
        self.enable_column(table, "disabled")
    }

    pub fn start_time_field(&self, table: &str) -> Option<String> {
        self.enable_column(table, "starttime")
    }

    pub fn end_time_field(&self, table: &str) -> Option<String> {
        self.enable_column(table, "endtime")
    }

    pub fn user_group_field(&self, table: &str) -> Option<String> {
        self.enable_column(table, "fe_group")
    }

    /// `TcaSchema::isWorkspaceAware()`.
    pub fn is_workspace_aware(&self, table: &str) -> bool {
        self.ctrl(table)
            .and_then(|ctrl| ctrl.get("versioningWS"))
            .is_some_and(php_bool)
    }

    /// `TcaSchema::isLanguageAware()`: `languageField` and `transOrigPointerField` are set.
    pub fn is_language_aware(&self, table: &str) -> bool {
        self.language_field(table).is_some() && self.trans_orig_pointer_field(table).is_some()
    }

    /// `ctrl.languageField`.
    pub fn language_field(&self, table: &str) -> Option<String> {
        self.ctrl_string(table, "languageField")
    }

    /// `ctrl.transOrigPointerField`.
    pub fn trans_orig_pointer_field(&self, table: &str) -> Option<String> {
        self.ctrl_string(table, "transOrigPointerField")
    }

    /// `RootLevelCapability::getRootLevelType()`: 0 on pages only, 1 on the root level
    /// only, -1 both.
    pub fn root_level(&self, table: &str) -> i64 {
        match self.ctrl(table).and_then(|ctrl| ctrl.get("rootLevel")) {
            Some(Value::Number(n)) => n
                .as_i64()
                .unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as i64),
            Some(Value::Bool(b)) => i64::from(*b),
            Some(Value::String(s)) => {
                let digits = s.trim_start();
                let end = digits
                    .char_indices()
                    .take_while(|&(i, c)| c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+')))
                    .count();
                digits[..end].parse().unwrap_or(0)
            }
            _ => 0,
        }
    }

    /// `columns` of a table in definition order.
    pub fn columns(&self, table: &str) -> Option<&Map<String, Value>> {
        self.tables.get(table)?.get("columns")?.as_object()
    }

    /// `types` of a table, the configurations of its sub schemata.
    pub fn types(&self, table: &str) -> Option<&Map<String, Value>> {
        self.tables.get(table)?.get("types")?.as_object()
    }
}

fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(true) => Some("1".into()),
        Value::Bool(false) => Some(String::new()),
        _ => None,
    }
}

fn php_empty(value: &str) -> bool {
    value.is_empty() || value == "0"
}

/// PHP `(bool)` of a JSON value.
pub fn php_bool(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !php_empty(s),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
