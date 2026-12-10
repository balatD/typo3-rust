//! `Schema\SchemaInformation::getTableInfo()` on SQLite: the Doctrine type of each column as
//! `SQLiteSchemaManager` derives it from the declared column type, and how a value of that type
//! is converted and bound when written (`Connection::ensureDatabaseValueTypes()`).

use indexmap::IndexMap;

use crate::Value;

/// A Doctrine DBAL type, named as `Type::getTypeRegistry()->lookupName()` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    Integer,
    SmallInt,
    BigInt,
    Boolean,
    String,
    Text,
    Blob,
    Float,
    SmallFloat,
    Decimal,
    Date,
    DateTime,
    Time,
    Json,
    Guid,
}

impl ColumnType {
    /// `SQLitePlatform::getDoctrineTypeMapping()` of a lower-cased declared type name.
    pub fn from_sqlite(declared: &str) -> Option<Self> {
        Some(match declared {
            "bigint" | "bigserial" => ColumnType::BigInt,
            "blob" => ColumnType::Blob,
            "boolean" | "tinyint" => ColumnType::Boolean,
            "char" | "image" | "longvarchar" | "ntext" | "nvarchar" | "string" | "varchar"
            | "varchar2" => ColumnType::String,
            "clob" | "longtext" | "mediumtext" | "text" | "tinytext" => ColumnType::Text,
            "date" => ColumnType::Date,
            "datetime" | "timestamp" => ColumnType::DateTime,
            "decimal" | "numeric" => ColumnType::Decimal,
            "double" | "double precision" | "float" => ColumnType::Float,
            "int" | "integer" | "mediumint" | "serial" => ColumnType::Integer,
            "real" => ColumnType::SmallFloat,
            "smallint" => ColumnType::SmallInt,
            "time" => ColumnType::Time,
            "json" => ColumnType::Json,
            "uuid" | "guid" => ColumnType::Guid,
            _ => return None,
        })
    }

    /// The name of the type in the Doctrine type registry.
    pub fn name(self) -> &'static str {
        match self {
            ColumnType::Integer => "integer",
            ColumnType::SmallInt => "smallint",
            ColumnType::BigInt => "bigint",
            ColumnType::Boolean => "boolean",
            ColumnType::String => "string",
            ColumnType::Text => "text",
            ColumnType::Blob => "blob",
            ColumnType::Float => "float",
            ColumnType::SmallFloat => "smallfloat",
            ColumnType::Decimal => "decimal",
            ColumnType::Date => "date",
            ColumnType::DateTime => "datetime",
            ColumnType::Time => "time",
            ColumnType::Json => "json",
            ColumnType::Guid => "guid",
        }
    }

    /// `IntegerType` and its relatives, as `DataHandler` tests with `instanceof IntegerType`.
    pub fn is_integer(self) -> bool {
        matches!(self, ColumnType::Integer)
    }

    /// The parameter type a value of this column is bound with.
    pub fn binding(self) -> ParameterType {
        match self {
            ColumnType::Integer | ColumnType::SmallInt => ParameterType::Integer,
            ColumnType::Boolean => ParameterType::Boolean,
            ColumnType::Blob => ParameterType::LargeObject,
            _ => ParameterType::String,
        }
    }
}

/// Doctrine's `ParameterType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterType {
    Null,
    Integer,
    String,
    LargeObject,
    Boolean,
}

impl ParameterType {
    /// How `pdo_sqlite` binds a PHP value with this parameter type: integers and booleans are cast
    /// with `zval_get_long()`, strings with `zval_get_string()`, large objects become blobs.
    pub fn bind(self, value: &Value) -> Value {
        if value.is_null() {
            return Value::Null;
        }
        match self {
            ParameterType::Null => Value::Null,
            ParameterType::Integer | ParameterType::Boolean => Value::Int(value.as_int()),
            ParameterType::String => match value {
                Value::Blob(bytes) => Value::Text(String::from_utf8_lossy(bytes).into_owned()),
                Value::Text(_) => value.clone(),
                other => Value::Text(other.as_string()),
            },
            ParameterType::LargeObject => match value {
                Value::Blob(_) => value.clone(),
                Value::Text(text) => Value::Blob(text.clone().into_bytes()),
                other => Value::Blob(other.as_string().into_bytes()),
            },
        }
    }
}

/// A column of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnInfo {
    pub name: String,
    /// `None` for declared types Doctrine does not know.
    pub column_type: Option<ColumnType>,
    pub not_null: bool,
    /// The declared default value, as SQL literal.
    pub default: Option<String>,
}

/// `Schema\Information\TableInfo`: the columns of a table in table order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableInfo {
    pub name: String,
    pub columns: IndexMap<String, ColumnInfo>,
}

impl TableInfo {
    pub fn has_column(&self, name: &str) -> bool {
        self.columns.contains_key(name)
    }

    pub fn column(&self, name: &str) -> Option<&ColumnInfo> {
        self.columns.get(name)
    }

    /// The Doctrine type of a column, `None` for unknown columns.
    pub fn column_type(&self, name: &str) -> Option<ColumnType> {
        self.columns.get(name).and_then(|column| column.column_type)
    }

    pub fn column_names(&self) -> impl Iterator<Item = &str> {
        self.columns.keys().map(String::as_str)
    }
}

/// `SQLiteSchemaManager::_getPortableTableColumnDefinition()`: the type name of a declared column
/// type without length, precision and the `UNSIGNED` flag.
pub(crate) fn declared_type_name(declared: &str) -> String {
    let lower = declared.to_ascii_lowercase();
    let base = lower
        .split('(')
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    base.replace(" unsigned", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_declared_types_like_doctrine() {
        for (declared, expected) in [
            ("INTEGER UNSIGNED", "integer"),
            ("SMALLINT UNSIGNED", "smallint"),
            ("VARCHAR(255)", "string"),
            ("CLOB", "text"),
            ("BLOB", "blob"),
            ("BIGINT", "bigint"),
            ("DOUBLE PRECISION", "float"),
            ("NUMERIC(10, 2)", "decimal"),
        ] {
            let name = declared_type_name(declared);
            assert_eq!(
                ColumnType::from_sqlite(&name).map(ColumnType::name),
                Some(expected)
            );
        }
    }

    #[test]
    fn binds_like_pdo_sqlite() {
        let integer = ParameterType::Integer;
        assert_eq!(integer.bind(&Value::from("12abc")), Value::Int(12));
        assert_eq!(integer.bind(&Value::from("")), Value::Int(0));
        assert_eq!(integer.bind(&Value::Null), Value::Null);
        assert_eq!(ParameterType::String.bind(&Value::Int(5)), Value::from("5"));
        assert_eq!(
            ParameterType::LargeObject.bind(&Value::from("x")),
            Value::Blob(b"x".to_vec())
        );
    }
}
