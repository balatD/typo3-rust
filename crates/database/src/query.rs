//! `Query\QueryBuilder` for SELECT, UPDATE and DELETE queries: for SELECT, restrictions are
//! added for every queried table (FROM and INNER JOIN) when the SQL is generated; LEFT JOIN
//! tables get them in their join condition, built with the restrictions at the time of the
//! join. UPDATE and DELETE get no restrictions, like upstream.

use typo3_core::Tca;

use crate::expression::ExpressionBuilder;
use crate::{Connection, Error, Platform, Restrictions, Row, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Asc,
    Desc,
}

/// The kind of statement, `QueryBuilder::getType()`.
#[derive(Debug, Clone, PartialEq)]
enum Statement {
    Select,
    Update { table: String, sets: Vec<String> },
    Delete { table: String },
}

struct Join {
    kind: &'static str,
    table: String,
    alias: String,
    condition: String,
    /// LEFT JOIN: the restrictions applied in the join condition.
    restrictions: Option<Restrictions>,
}

pub struct QueryBuilder<'a> {
    connection: &'a Connection,
    tca: &'a Tca,
    pub restrictions: Restrictions,
    statement: Statement,
    with: Option<String>,
    select: Vec<String>,
    from: Vec<(String, String)>,
    joins: Vec<Join>,
    conditions: Vec<String>,
    group_by: Vec<String>,
    order_by: Vec<String>,
    max_results: Option<u64>,
    first_result: u64,
    parameters: Vec<(String, Value)>,
}

impl<'a> QueryBuilder<'a> {
    pub fn new(connection: &'a Connection, tca: &'a Tca, restrictions: Restrictions) -> Self {
        Self {
            connection,
            tca,
            restrictions,
            statement: Statement::Select,
            with: None,
            select: Vec::new(),
            from: Vec::new(),
            joins: Vec::new(),
            conditions: Vec::new(),
            group_by: Vec::new(),
            order_by: Vec::new(),
            max_results: None,
            first_result: 0,
            parameters: Vec::new(),
        }
    }

    pub fn expr(&self) -> ExpressionBuilder<'a> {
        ExpressionBuilder {
            connection: self.connection,
        }
    }

    /// `getConnection()`
    pub fn connection(&self) -> &'a Connection {
        self.connection
    }

    /// `quoteIdentifier()`.
    pub fn quote_identifier(&self, identifier: &str) -> String {
        self.connection.quote_identifier(identifier)
    }

    /// `createNamedParameter()`: binds a value and returns its placeholder.
    pub fn create_named_parameter(&mut self, value: impl Into<Value>) -> String {
        let name = format!(":dcValue{}", self.parameters.len() + 1);
        self.parameters.push((name.clone(), value.into()));
        name
    }

    /// `createNamedParameter()` with an array type: one placeholder per value. Like
    /// Doctrine's expansion, an empty array becomes `NULL`, which matches nothing in `IN`.
    pub fn create_named_parameter_array<V: Into<Value>>(
        &mut self,
        values: impl IntoIterator<Item = V>,
    ) -> Vec<String> {
        let placeholders: Vec<String> = values
            .into_iter()
            .map(|value| self.create_named_parameter(value))
            .collect();
        if placeholders.is_empty() {
            return vec!["NULL".to_string()];
        }
        placeholders
    }

    /// `quoteIdentifiersForSelect()` of one field: "a.*" keeps its star, "a AS b" is taken
    /// apart, and more than one " AS " is an error like upstream's 1461170686.
    fn quote_for_select(&self, select: &str) -> String {
        let lower = select.to_ascii_lowercase();
        let (field, alias) = match lower.find(" as ") {
            Some(at) => (select[..at].trim(), select[at + 4..].trim()),
            None => (select.trim(), ""),
        };
        let quote = |identifier: &str| self.connection.quote_identifier(identifier);
        let mut quoted = match field.strip_suffix(".*") {
            Some(table) => format!("{}.*", quote(table)),
            None => quote(field),
        };
        // PHP `empty()`
        if !alias.is_empty() && alias != "0" {
            quoted.push_str(&format!(" AS {}", quote(alias)));
        }
        quoted
    }

    /// `select()`: identifiers are quoted.
    pub fn select(&mut self, fields: &[&str]) -> &mut Self {
        self.select = fields.iter().map(|f| self.quote_for_select(f)).collect();
        self
    }

    /// `addSelect()`: identifiers are quoted.
    pub fn add_select(&mut self, fields: &[&str]) -> &mut Self {
        for field in fields {
            self.select.push(self.quote_for_select(field));
        }
        self
    }

    /// `update()`: turns the query into an UPDATE of the table.
    pub fn update(&mut self, table: &str) -> &mut Self {
        self.statement = Statement::Update {
            table: table.to_string(),
            sets: Vec::new(),
        };
        self
    }

    /// `set()`: a quoted column set to a value bound as named parameter.
    pub fn set(&mut self, field: &str, value: impl Into<Value>) -> &mut Self {
        let placeholder = self.create_named_parameter(value);
        self.set_literal(field, &placeholder)
    }

    /// `set()` with `$createNamedParameter = false`: a quoted column set to an SQL expression.
    pub fn set_literal(&mut self, field: &str, expression: &str) -> &mut Self {
        let assignment = format!("{} = {expression}", self.connection.quote_identifier(field));
        if let Statement::Update { sets, .. } = &mut self.statement {
            sets.push(assignment);
        }
        self
    }

    /// `delete()`: turns the query into a DELETE from the table.
    pub fn delete(&mut self, table: &str) -> &mut Self {
        self.statement = Statement::Delete {
            table: table.to_string(),
        };
        self
    }

    /// `setParameter()` of a named parameter created before, e.g. to run a query again.
    pub fn set_parameter(&mut self, placeholder: &str, value: impl Into<Value>) -> &mut Self {
        let value = value.into();
        match self
            .parameters
            .iter_mut()
            .find(|(name, _)| name == placeholder)
        {
            Some(parameter) => parameter.1 = value,
            None => self.parameters.push((placeholder.to_string(), value)),
        }
        self
    }

    /// `selectLiteral()`: SQL expressions taken as they are.
    pub fn select_literal(&mut self, expressions: Vec<String>) -> &mut Self {
        self.select = expressions;
        self
    }

    /// `count()`.
    pub fn count(&mut self, field: &str) -> &mut Self {
        let field = if field == "*" {
            field.to_string()
        } else {
            self.connection.quote_identifier(field)
        };
        self.select = vec![format!("COUNT({field})")];
        self
    }

    pub fn from(&mut self, table: &str, alias: Option<&str>) -> &mut Self {
        self.from
            .push((table.to_string(), alias.unwrap_or(table).to_string()));
        self
    }

    pub fn inner_join(&mut self, table: &str, alias: &str, condition: String) -> &mut Self {
        self.joins.push(Join {
            kind: "INNER",
            table: table.to_string(),
            alias: alias.to_string(),
            condition,
            restrictions: None,
        });
        self
    }

    pub fn left_join(&mut self, table: &str, alias: &str, condition: String) -> &mut Self {
        self.joins.push(Join {
            kind: "LEFT",
            table: table.to_string(),
            alias: alias.to_string(),
            condition,
            restrictions: Some(self.restrictions.clone()),
        });
        self
    }

    /// `typo3_withRecursive()`: a recursive common table expression of two SELECT statements.
    pub fn with_recursive(
        &mut self,
        name: &str,
        unique_rows: bool,
        initial: &str,
        recursive: &str,
        fields: &[String],
    ) -> &mut Self {
        let fields = if fields.is_empty() {
            String::new()
        } else {
            format!("({})", fields.join(", "))
        };
        let union = if unique_rows { "UNION" } else { "UNION ALL" };
        self.with = Some(format!(
            "WITH RECURSIVE {}{fields} AS ({initial} {union} {recursive})",
            self.connection.quote_identifier(name)
        ));
        self
    }

    /// `where()`/`andWhere()`: all conditions are combined with AND.
    pub fn and_where(&mut self, condition: String) -> &mut Self {
        if !condition.is_empty() {
            self.conditions.push(condition);
        }
        self
    }

    /// `groupBy()`/`addGroupBy()`: columns are appended.
    pub fn group_by(&mut self, fields: &[&str]) -> &mut Self {
        for field in fields {
            self.group_by.push(self.connection.quote_identifier(field));
        }
        self
    }

    /// `orderBy()`/`addOrderBy()`: orderings are appended.
    pub fn order_by(&mut self, field: &str, order: Order) -> &mut Self {
        let direction = if order == Order::Asc { "ASC" } else { "DESC" };
        self.order_by.push(format!(
            "{} {direction}",
            self.connection.quote_identifier(field)
        ));
        self
    }

    /// `addOrderBy()` of the concrete query builder: an SQL expression taken as it is.
    pub fn order_by_literal(&mut self, expression: &str, order: Order) -> &mut Self {
        let direction = if order == Order::Asc { "ASC" } else { "DESC" };
        self.order_by.push(format!("{expression} {direction}"));
        self
    }

    /// `resetOrderBy()`.
    pub fn reset_order_by(&mut self) -> &mut Self {
        self.order_by.clear();
        self
    }

    /// `getSelect()`.
    pub fn select_parts(&self) -> &[String] {
        &self.select
    }

    pub fn set_max_results(&mut self, max_results: u64) -> &mut Self {
        self.max_results = Some(max_results);
        self
    }

    pub fn set_first_result(&mut self, first_result: u64) -> &mut Self {
        self.first_result = first_result;
        self
    }

    pub fn get_sql(&self) -> Result<String, Error> {
        match &self.statement {
            Statement::Select => self.select_sql(),
            Statement::Update { table, sets } => {
                let mut sql = format!(
                    "UPDATE {} SET {}",
                    self.connection.quote_identifier(table),
                    sets.join(", ")
                );
                let condition = predicates(&self.conditions);
                if !condition.is_empty() {
                    sql.push_str(&format!(" WHERE {condition}"));
                }
                Ok(sql)
            }
            Statement::Delete { table } => {
                let mut sql = format!("DELETE FROM {}", self.connection.quote_identifier(table));
                let condition = predicates(&self.conditions);
                if !condition.is_empty() {
                    sql.push_str(&format!(" WHERE {condition}"));
                }
                Ok(sql)
            }
        }
    }

    fn select_sql(&self) -> Result<String, Error> {
        let queried: Vec<(String, String)> = self
            .from
            .iter()
            .map(|(table, alias)| (alias.clone(), table.clone()))
            .chain(
                self.joins
                    .iter()
                    .filter(|join| join.restrictions.is_none())
                    .map(|join| (join.alias.clone(), join.table.clone())),
            )
            .collect();
        let expression = self.expr();
        let restrictions = self.restrictions.build(&queried, self.tca, &expression)?;
        let mut conditions = self.conditions.clone();
        if !restrictions.is_empty() {
            conditions.push(restrictions);
        }
        let condition = predicates(&conditions);

        let quote = |identifier: &str| self.connection.quote_identifier(identifier);
        let mut sql = String::new();
        if let Some(with) = &self.with {
            sql.push_str(with);
            sql.push(' ');
        }
        sql.push_str(&format!(
            "SELECT {} FROM {}",
            if self.select.is_empty() {
                "*".to_string()
            } else {
                self.select.join(", ")
            },
            self.from
                .iter()
                .map(|(table, alias)| if table == alias {
                    quote(table)
                } else {
                    format!("{} {}", quote(table), quote(alias))
                })
                .collect::<Vec<_>>()
                .join(", ")
        ));
        for join in &self.joins {
            let condition = match &join.restrictions {
                Some(restrictions) => expression.and(vec![
                    join.condition.clone(),
                    restrictions.build(
                        &[(join.alias.clone(), join.table.clone())],
                        self.tca,
                        &expression,
                    )?,
                ]),
                None => join.condition.clone(),
            };
            sql.push_str(&format!(
                " {} JOIN {} {} ON {condition}",
                join.kind,
                quote(&join.table),
                quote(&join.alias),
            ));
        }
        if !condition.is_empty() {
            sql.push_str(&format!(" WHERE {condition}"));
        }
        if !self.group_by.is_empty() {
            sql.push_str(&format!(" GROUP BY {}", self.group_by.join(", ")));
        }
        if !self.order_by.is_empty() {
            sql.push_str(&format!(" ORDER BY {}", self.order_by.join(", ")));
        }
        // `doModifyLimitQuery()` of the platforms
        let platform = self.connection.platform();
        match (self.max_results, self.first_result, platform) {
            (None, 0, _) => {}
            (Some(max), 0, _) => sql.push_str(&format!(" LIMIT {max}")),
            (Some(max), offset, _) => sql.push_str(&format!(" LIMIT {max} OFFSET {offset}")),
            (None, offset, Platform::Sqlite) => sql.push_str(&format!(" LIMIT -1 OFFSET {offset}")),
            (None, offset, Platform::PostgreSql) => sql.push_str(&format!(" OFFSET {offset}")),
            (None, offset, Platform::MariaDb | Platform::MySql) => {
                sql.push_str(&format!(" LIMIT 18446744073709551615 OFFSET {offset}"))
            }
        }
        Ok(sql)
    }

    /// `getParameters()`: the bound parameters, for running the SQL as part of another
    /// statement.
    pub fn parameters(&self) -> &[(String, Value)] {
        &self.parameters
    }

    /// `executeStatement()` of an UPDATE or DELETE query: the number of affected rows.
    pub fn execute_statement(&self) -> Result<u64, Error> {
        self.connection
            .execute_statement(&self.get_sql()?, &self.parameters)
    }

    pub fn fetch_all(&self) -> Result<Vec<Row>, Error> {
        self.connection
            .fetch_all(&self.get_sql()?, &self.parameters)
    }

    pub fn fetch_one(&self) -> Result<Option<Row>, Error> {
        Ok(self.fetch_all()?.into_iter().next())
    }

    /// `fetchOne()`: the first column of the first row.
    pub fn fetch_one_value(&self) -> Result<Option<Value>, Error> {
        Ok(self.fetch_one()?.and_then(|row| row.into_values().next()))
    }
}

/// The `CompositeExpression` of Doctrine that `where()` and `andWhere()` build: without the
/// outer parentheses of TYPO3's own.
fn predicates(conditions: &[String]) -> String {
    match conditions {
        [] => String::new(),
        [condition] => condition.clone(),
        conditions => format!("({})", conditions.join(") AND (")),
    }
}
