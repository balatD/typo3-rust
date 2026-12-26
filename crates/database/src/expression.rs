//! `Query\Expression\ExpressionBuilder`: SQL fragments in the SQL of the connection's platform.
//! Values are raw SQL; pass user input through `QueryBuilder::create_named_parameter()`.

use crate::{Connection, Error, Platform};

/// A length that PHP takes as `int|string`: a number goes into the SQL as it is, a string is
/// an SQL expression that is cast to an integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Length<'a> {
    Number(i64),
    Expression(&'a str),
}

impl Length<'_> {
    /// `(string)$length`
    fn text(self) -> String {
        match self {
            Length::Number(number) => number.to_string(),
            Length::Expression(expression) => expression.to_string(),
        }
    }
}

/// `Doctrine\DBAL\Platforms\TrimMode`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimMode {
    Unspecified,
    Leading,
    Trailing,
    Both,
}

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

    fn platform(&self) -> Platform {
        self.connection.platform()
    }

    /// `like()` with the escape character `\\`. PostgreSQL compares with `ILIKE`, to ignore
    /// case as the others do.
    pub fn like(&self, field: &str, value: impl std::fmt::Display) -> String {
        self.like_with("LIKE", field, value)
    }

    pub fn not_like(&self, field: &str, value: impl std::fmt::Display) -> String {
        self.like_with("NOT LIKE", field, value)
    }

    /// The operator that compares texts without case.
    pub fn like_operator(&self) -> &'static str {
        match self.platform() {
            Platform::PostgreSql => "ILIKE",
            _ => "LIKE",
        }
    }

    fn like_with(&self, operator: &str, field: &str, value: impl std::fmt::Display) -> String {
        let field = self.connection.quote_identifier(field);
        if self.platform() == Platform::PostgreSql {
            let operator = operator.replace("LIKE", "ILIKE");
            return format!("{} {operator} {value}", self.cast_text(&field, ""));
        }
        format!(
            "{field} {operator} {value} ESCAPE {}",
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

    /// `inSet()`: a quoted literal or a placeholder as an element of a comma separated field.
    pub fn in_set(&self, field: &str, value: &str) -> Result<String, Error> {
        self.set_membership(field, value, false, true)
    }

    /// `inSet()` with `$isColumn`: the value is an SQL expression, e.g. a quoted column.
    pub fn in_set_column(&self, field: &str, expression: &str) -> Result<String, Error> {
        self.set_membership(field, expression, true, true)
    }

    /// `notInSet()`
    pub fn not_in_set(&self, field: &str, value: &str) -> Result<String, Error> {
        self.set_membership(field, value, false, false)
    }

    /// `notInSet()` with `$isColumn`.
    pub fn not_in_set_column(&self, field: &str, expression: &str) -> Result<String, Error> {
        self.set_membership(field, expression, true, false)
    }

    fn set_membership(
        &self,
        field: &str,
        value: &str,
        is_column: bool,
        member: bool,
    ) -> Result<String, Error> {
        let (name, codes) = match member {
            true => ("inSet", [1459696089, 1459696090, 1476029421]),
            false => ("notInSet", [1627573099, 1627573100, 1627573103]),
        };
        if value.is_empty() {
            let message =
                format!("ExpressionBuilder::{name}() can not be used with an empty string value.");
            return Err(Error::new(codes[0], message));
        }
        if value.contains(',') {
            let message = format!(
                "ExpressionBuilder::{name}() can not be used with values that contain a comma (\",\")."
            );
            return Err(Error::new(codes[1], message));
        }
        let field = self.connection.quote_identifier(field);
        Ok(match self.platform() {
            Platform::PostgreSql => {
                let value = match is_column {
                    true => format!("{value}::text"),
                    false => self.literal(&self.unquote_literal(value)),
                };
                let (operator, quantifier) = if member { ("=", "ANY") } else { ("<>", "ALL") };
                format!(
                    "{value} {operator} {quantifier}(string_to_array({field}::text, {}))",
                    self.literal(",")
                )
            }
            Platform::Sqlite => {
                if value.starts_with(':') || value == "?" {
                    let message = format!(
                        "ExpressionBuilder::{name}() for SQLite can not be used with placeholder arguments."
                    );
                    return Err(Error::new(codes[2], message));
                }
                let comma = self.literal(",");
                let list = format!("{comma}||{field}||{comma}");
                let value = match is_column {
                    true => format!("{comma}||cast({value} as text)||{comma}"),
                    false => self.literal(&format!(",{},", self.unquote_literal(value))),
                };
                let negation = if member { "" } else { " = 0" };
                format!("instr({list}, {value}){negation}")
            }
            Platform::MariaDb | Platform::MySql => {
                let negation = if member { "" } else { "NOT " };
                format!("{negation}FIND_IN_SET({value}, {field})")
            }
        })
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
        let alias = self.unquote_literal(alias);
        let alias = trim_identifier_quotes(alias.trim());
        match alias.trim() {
            "" => expression.to_string(),
            alias => format!(
                "{expression} AS {}",
                self.connection.quote_identifier(alias)
            ),
        }
    }

    /// `if()`
    pub fn if_(&self, condition: &str, then: &str, otherwise: &str, alias: Option<&str>) -> String {
        let expression = match self.platform() {
            Platform::Sqlite => format!("IIF({condition}, {then}, {otherwise})"),
            Platform::PostgreSql => {
                format!("CASE WHEN {condition} THEN {then} ELSE {otherwise} END")
            }
            Platform::MariaDb | Platform::MySql => format!("IF({condition}, {then}, {otherwise})"),
        };
        match alias {
            Some(alias) => self.alias(&format!("({expression})"), alias),
            None => expression,
        }
    }

    /// `castInt()`
    pub fn cast_int(&self, value: &str, alias: &str) -> String {
        let cast = match self.platform() {
            Platform::PostgreSql => format!("{value}::INTEGER"),
            _ => format!("(CAST({value} AS SIGNED INTEGER))"),
        };
        self.alias(&cast, alias)
    }

    /// `castText()`
    pub fn cast_text(&self, expression: &str, alias: &str) -> String {
        let cast = match self.platform() {
            Platform::PostgreSql => format!("(({expression})::text)"),
            Platform::Sqlite => format!("(CAST(({expression}) AS TEXT))"),
            Platform::MariaDb => format!("(CAST(({expression}) AS VARCHAR(16383)))"),
            Platform::MySql => format!("(CAST(({expression}) AS CHAR(16383)))"),
        };
        self.alias(&cast, alias)
    }

    /// `QueryBuilder::castFieldToTextType()`
    pub fn cast_field_to_text_type(&self, field: &str) -> String {
        let field = self.connection.quote_identifier(field);
        match self.platform() {
            Platform::MariaDb | Platform::MySql => format!("CONVERT({field}, CHAR)"),
            Platform::PostgreSql => format!("{field}::text"),
            Platform::Sqlite => format!("CAST({field} as TEXT)"),
        }
    }

    /// `castVarchar()`
    pub fn cast_varchar(&self, value: &str, length: u32, alias: &str) -> String {
        let cast = match self.platform() {
            Platform::PostgreSql => format!("({value}::VARCHAR({length}))"),
            Platform::MySql => format!("(CAST({value} AS CHAR({length})))"),
            _ => format!("(CAST({value} AS VARCHAR({length})))"),
        };
        self.alias(&cast, alias)
    }

    /// `concat()`
    pub fn concat(&self, parts: &[String]) -> String {
        if self.platform().is_mysql_like() {
            format!("CONCAT({})", parts.join(", "))
        } else {
            parts.join(" || ")
        }
    }

    /// `trim()` with `TrimMode::TRAILING`.
    pub fn trim_trailing(&self, field: &str, character: &str) -> String {
        self.trim(field, TrimMode::Trailing, Some(character))
    }

    /// `trim()`
    pub fn trim(&self, field: &str, mode: TrimMode, character: Option<&str>) -> String {
        let field = self.connection.quote_identifier(field);
        let character = character.map(|character| self.literal(character));
        if self.platform() == Platform::Sqlite {
            let function = match mode {
                TrimMode::Unspecified | TrimMode::Both => "TRIM",
                TrimMode::Leading => "LTRIM",
                TrimMode::Trailing => "RTRIM",
            };
            return match character {
                Some(character) => format!("{function}({field}, {character})"),
                None => format!("{function}({field})"),
            };
        }
        let mut tokens = Vec::new();
        match mode {
            TrimMode::Unspecified => {}
            TrimMode::Leading => tokens.push("LEADING".to_string()),
            TrimMode::Trailing => tokens.push("TRAILING".to_string()),
            TrimMode::Both => tokens.push("BOTH".to_string()),
        }
        tokens.extend(character);
        if !tokens.is_empty() {
            tokens.push("FROM".to_string());
        }
        tokens.push(field);
        format!("TRIM({})", tokens.join(" "))
    }

    /// `bitAnd()`
    pub fn bit_and(&self, field: &str, value: i64) -> String {
        self.comparison(field, "&", value)
    }

    fn calculation(&self, aggregate: &str, field: &str, alias: Option<&str>) -> String {
        let sql = format!("{aggregate}({})", self.connection.quote_identifier(field));
        // PHP `empty()`
        match alias.filter(|alias| !alias.is_empty() && *alias != "0") {
            Some(alias) => format!("{sql} AS {}", self.connection.quote_identifier(alias)),
            None => sql,
        }
    }

    pub fn min(&self, field: &str, alias: Option<&str>) -> String {
        self.calculation("MIN", field, alias)
    }

    pub fn max(&self, field: &str, alias: Option<&str>) -> String {
        self.calculation("MAX", field, alias)
    }

    pub fn avg(&self, field: &str, alias: Option<&str>) -> String {
        self.calculation("AVG", field, alias)
    }

    pub fn sum(&self, field: &str, alias: Option<&str>) -> String {
        self.calculation("SUM", field, alias)
    }

    pub fn count(&self, field: &str, alias: Option<&str>) -> String {
        self.calculation("COUNT", field, alias)
    }

    pub fn length(&self, field: &str, alias: Option<&str>) -> String {
        self.calculation("LENGTH", field, alias)
    }

    /// `repeat()`
    pub fn repeat(&self, count: Length, value: &str, alias: &str) -> String {
        let count = self.cast_int(&count.text(), "");
        let repeated = match self.platform() {
            Platform::Sqlite => {
                format!("replace(printf('%.' || {count} || 'c', '/'),'/', {value})")
            }
            _ => format!("REPEAT({value}, {count})"),
        };
        self.alias(&repeated, alias)
    }

    /// `space()`
    pub fn space(&self, count: Length, alias: &str) -> String {
        if self.platform().is_mysql_like() {
            let count = self.cast_int(&count.text(), "");
            return self.alias(&format!("SPACE({count})"), alias);
        }
        self.repeat(count, &self.connection.quote(" "), alias)
    }

    fn length_expression(&self, length: Length) -> String {
        match length {
            Length::Number(number) => number.to_string(),
            Length::Expression(expression) => self.cast_int(expression, ""),
        }
    }

    /// `left()`
    pub fn left(&self, length: Length, value: &str, alias: &str) -> String {
        let length = self.length_expression(length);
        let left = match self.platform() {
            Platform::Sqlite => format!("SUBSTR({value}, 0, {length} + 1)"),
            _ => format!("LEFT({value}, {length})"),
        };
        self.alias(&left, alias)
    }

    /// `right()`
    pub fn right(&self, length: Length, value: &str, alias: &str) -> String {
        let alias = match alias {
            "" => String::new(),
            alias => {
                let alias = self.unquote_literal(&trim_identifier_quotes(alias));
                format!(" AS {}", self.connection.quote_identifier(&alias))
            }
        };
        let length = self.length_expression(length);
        match self.platform() {
            Platform::Sqlite => format!("SUBSTR({value}, {length} * -1){alias}"),
            _ => format!("RIGHT({value}, {length}){alias}"),
        }
    }

    fn padding(&self, name: &str, padding: &str, codes: [u64; 2]) -> Result<String, Error> {
        let unquoted = self.unquote_literal(padding);
        let trimmed = unquoted.trim_matches(' ');
        let method =
            format!("TYPO3\\CMS\\Core\\Database\\Query\\Expression\\ExpressionBuilder::{name}");
        if trimmed.is_empty() {
            return Err(Error::new(
                codes[0],
                format!("Empty $paddingValue provided for \"{method}\"."),
            ));
        }
        if trimmed.len() > 1 {
            let message = format!(
                "Invalid $paddingValue \"{padding}\" provided for \"{method}\". Exactly one char allowed."
            );
            return Err(Error::new(codes[1], message));
        }
        Ok(self.connection.quote(&unquoted))
    }

    /// `leftPad()`; `length` is a number or an SQL expression, `padding` one character,
    /// quoted or not.
    pub fn left_pad(
        &self,
        value: &str,
        length: Length,
        padding: &str,
        alias: &str,
    ) -> Result<String, Error> {
        let padding = self.padding("leftPad", padding, [1709658914, 1709659006])?;
        let value = self.cast_varchar(value, 255, "");
        let count = self.cast_int(&length.text(), "");
        let padded = match self.platform() {
            Platform::Sqlite => {
                let repeat = self.repeat(length, &padding, "");
                let right = self.right(length, &self.concat(&[repeat, value.clone()]), "");
                format!("IIF(LENGTH({value}) >= {count}, SUBSTR({value}, 0, {count} + 1), {right})")
            }
            _ => format!("LPAD({value}, {count}, {padding})"),
        };
        Ok(self.alias(&padded, alias))
    }

    /// `rightPad()`
    pub fn right_pad(
        &self,
        value: &str,
        length: Length,
        padding: &str,
        alias: &str,
    ) -> Result<String, Error> {
        let padding = self.padding("rightPad", padding, [1709664589, 1709664598])?;
        let value = self.cast_varchar(value, 255, "");
        let count = self.cast_int(&length.text(), "");
        let padded = match self.platform() {
            Platform::Sqlite => {
                let repeat = self.cast_varchar(&self.repeat(length, &padding, ""), 255, "");
                let filled = self.cast_varchar(&self.concat(&[value.clone(), repeat]), 255, "");
                let (short, long) = (
                    self.left(length, &value, ""),
                    self.left(length, &filled, ""),
                );
                format!("IIF(LENGTH({value}) >= {count}, {short}, {long})")
            }
            _ => format!("RPAD({value}, {count}, {padding})"),
        };
        Ok(self.alias(&padded, alias))
    }

    /// `unquoteLiteral()`: only the platform class of MySQL takes doubled backslashes back.
    fn unquote_literal(&self, value: &str) -> String {
        if !value.starts_with('\'') || !value.ends_with('\'') {
            return value.to_string();
        }
        let inner = value
            .get(1..value.len() - 1)
            .unwrap_or_default()
            .replace("''", "'");
        match self.platform() {
            Platform::MySql => inner.replace("\\\\", "\\"),
            _ => inner,
        }
    }
}

/// `trimIdentifierQuotes()`
fn trim_identifier_quotes(identifier: &str) -> String {
    identifier.replace(['`', '"', '[', ']'], "")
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
