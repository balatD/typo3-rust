//! `Query\Expression\ExpressionBuilder`: SQL fragments. Values are raw SQL; pass
//! user input through `QueryBuilder::create_named_parameter()`. The output matches the
//! SQL text upstream generates on SQLite.

use crate::Connection;

pub struct ExpressionBuilder<'a> {
    pub(crate) connection: &'a Connection,
}

impl ExpressionBuilder<'_> {
    fn comparison(&self, field: &str, operator: &str, value: impl std::fmt::Display) -> String {
        format!(
            "{} {operator} {value}",
            self.connection.quote_identifier(field)
        )
    }

    pub fn eq(&self, field: &str, value: impl std::fmt::Display) -> String {
        self.comparison(field, "=", value)
    }

    pub fn neq(&self, field: &str, value: impl std::fmt::Display) -> String {
        self.comparison(field, "<>", value)
    }

    pub fn lt(&self, field: &str, value: impl std::fmt::Display) -> String {
        self.comparison(field, "<", value)
    }

    pub fn lte(&self, field: &str, value: impl std::fmt::Display) -> String {
        self.comparison(field, "<=", value)
    }

    pub fn gt(&self, field: &str, value: impl std::fmt::Display) -> String {
        self.comparison(field, ">", value)
    }

    pub fn gte(&self, field: &str, value: impl std::fmt::Display) -> String {
        self.comparison(field, ">=", value)
    }

    /// `like()` on SQLite: with the escape character `\`.
    pub fn like(&self, field: &str, value: impl std::fmt::Display) -> String {
        format!(
            "{} ESCAPE {}",
            self.comparison(field, "LIKE", value),
            self.connection.quote("\\")
        )
    }

    /// `notLike()` on SQLite: with the escape character `\`.
    pub fn not_like(&self, field: &str, value: impl std::fmt::Display) -> String {
        format!(
            "{} ESCAPE {}",
            self.comparison(field, "NOT LIKE", value),
            self.connection.quote("\\")
        )
    }

    pub fn is_null(&self, field: &str) -> String {
        format!("{} IS NULL", self.connection.quote_identifier(field))
    }

    pub fn is_not_null(&self, field: &str) -> String {
        format!("{} IS NOT NULL", self.connection.quote_identifier(field))
    }

    /// `in()` with SQL values, e.g. the placeholders of `create_named_parameter_array()`.
    pub fn in_list(&self, field: &str, values: &[String]) -> String {
        self.comparison(field, "IN", format!("({})", values.join(", ")))
    }

    pub fn not_in_list(&self, field: &str, values: &[String]) -> String {
        self.comparison(field, "NOT IN", format!("({})", values.join(", ")))
    }

    /// `inSet()` on SQLite: a quoted literal as an element of a comma separated field.
    pub fn in_set(&self, field: &str, literal: &str) -> String {
        format!(
            "instr({}, {})",
            self.list_field(field),
            self.literal(&format!(",{},", unquote_literal(literal)))
        )
    }

    /// `inSet()` with `$isColumn`: the value is an SQL expression, e.g. a quoted column.
    pub fn in_set_column(&self, field: &str, expression: &str) -> String {
        format!(
            "instr({}, {}||cast({expression} as text)||{})",
            self.list_field(field),
            self.literal(","),
            self.literal(",")
        )
    }

    fn list_field(&self, field: &str) -> String {
        [
            self.literal(","),
            self.connection.quote_identifier(field),
            self.literal(","),
        ]
        .join("||")
    }

    pub fn literal(&self, value: &str) -> String {
        self.connection.quote(value)
    }

    pub fn and(&self, parts: Vec<String>) -> String {
        composite("AND", parts)
    }

    pub fn or(&self, parts: Vec<String>) -> String {
        composite("OR", parts)
    }

    /// `as()`: an expression with an optional alias.
    pub fn alias(&self, expression: &str, alias: &str) -> String {
        if alias.is_empty() {
            expression.to_string()
        } else {
            format!(
                "{expression} AS {}",
                self.connection.quote_identifier(alias)
            )
        }
    }

    /// `if()` on SQLite.
    pub fn if_(&self, condition: &str, then: &str, otherwise: &str, alias: Option<&str>) -> String {
        let expression = format!("IIF({condition}, {then}, {otherwise})");
        match alias {
            Some(alias) => self.alias(&format!("({expression})"), alias),
            None => expression,
        }
    }

    pub fn cast_int(&self, value: &str, alias: &str) -> String {
        self.alias(&format!("(CAST({value} AS SIGNED INTEGER))"), alias)
    }

    pub fn cast_text(&self, expression: &str, alias: &str) -> String {
        self.alias(&format!("(CAST(({expression}) AS TEXT))"), alias)
    }

    pub fn concat(&self, parts: &[String]) -> String {
        parts.join(" || ")
    }

    /// `trim()` with `TrimMode::TRAILING`.
    pub fn trim_trailing(&self, field: &str, character: &str) -> String {
        format!(
            "RTRIM({}, {})",
            self.connection.quote_identifier(field),
            self.literal(character)
        )
    }
}

/// `ExpressionBuilder::unquoteLiteral()`.
fn unquote_literal(value: &str) -> String {
    if !value.starts_with('\'') || !value.ends_with('\'') {
        return value.to_string();
    }
    value
        .get(1..value.len() - 1)
        .unwrap_or_default()
        .replace("''", "'")
}

/// `CompositeExpression::__toString()`: parts that are empty apart from parentheses and
/// spaces are dropped, a single part stands alone.
fn composite(operator: &str, parts: Vec<String>) -> String {
    let mut parts: Vec<String> = parts
        .into_iter()
        .filter(|part| !part.trim_matches(['(', ')', ' ']).is_empty())
        .collect();
    match parts.len() {
        0 => String::new(),
        1 => parts.remove(0),
        _ => format!("(({}))", parts.join(&format!(") {operator} ("))),
    }
}
