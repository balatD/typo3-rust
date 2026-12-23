//! `Generic\Query` with `Generic\Qom` and `Generic\Typo3QuerySettings`.

use std::rc::{Rc, Weak};

use typo3_page::LanguageAspect;
use typo3_php::{Array, Value};

use super::QueryResult;
use super::storage;
use crate::event::{
    ModifyQueryBeforeFetchingObjectCountEvent, ModifyQueryBeforeFetchingObjectDataEvent,
    ModifyResultAfterFetchingObjectCountEvent, ModifyResultAfterFetchingObjectDataEvent,
};
use crate::{Error, Extbase, Result};

/// `QueryInterface::ORDER_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

/// `Typo3QuerySettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct QuerySettings {
    pub respect_storage_page: bool,
    pub storage_page_ids: Vec<i64>,
    /// True by default in the backend.
    pub ignore_enable_fields: bool,
    pub enable_fields_to_be_ignored: Vec<String>,
    pub include_deleted: bool,
    pub respect_sys_language: bool,
    pub language_aspect: LanguageAspect,
}

impl QuerySettings {
    /// `new Typo3QuerySettings()`: without storage pages, in the language of the request.
    pub fn new(extbase: &Extbase) -> Self {
        Self {
            respect_storage_page: true,
            storage_page_ids: Vec::new(),
            ignore_enable_fields: extbase.services().request().is_backend(),
            enable_fields_to_be_ignored: Vec::new(),
            include_deleted: false,
            respect_sys_language: true,
            language_aspect: extbase.services().context().language,
        }
    }
}

/// `Qom\DynamicOperandInterface`: what a query compares or sorts by.
#[derive(Debug, Clone)]
pub enum Operand {
    /// The path of a property, e.g. "blog.title".
    Property(String),
    LowerCase(Box<Operand>),
    UpperCase(Box<Operand>),
    Concat(Vec<Operand>),
    Trim(Box<Operand>),
    Coalesce(Vec<Operand>),
    /// A string within [`Operand::Concat`] or [`Operand::Coalesce`].
    Literal(String),
}

impl From<&str> for Operand {
    fn from(property: &str) -> Self {
        Operand::Property(property.to_owned())
    }
}

/// `QueryInterface::OPERATOR_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    EqualTo,
    LessThan,
    LessThanOrEqualTo,
    GreaterThan,
    GreaterThanOrEqualTo,
    Like,
    Contains,
    In,
}

/// `Qom\ConstraintInterface`, made by the methods of a query.
#[derive(Debug, Clone)]
pub enum Constraint {
    And(Box<Constraint>, Box<Constraint>),
    Or(Box<Constraint>, Box<Constraint>),
    Not(Box<Constraint>),
    Comparison(Operand, Operator, Value),
}

/// `Qom\SourceInterface`.
#[derive(Debug, Clone)]
pub enum Source {
    /// `Selector`: the table of a class.
    Selector { class: String, table: String },
    /// `Join` of a relation table, whose `property` holds the uid, with the table of a class.
    Join {
        table: String,
        property: String,
        class: String,
        class_table: String,
    },
}

impl Source {
    /// The table the objects come from.
    pub(super) fn object_table(&self) -> &str {
        match self {
            Source::Selector { table, .. } => table,
            Source::Join { class_table, .. } => class_table,
        }
    }
}

/// `Qom\Statement` of an SQL string.
#[derive(Debug, Clone)]
pub(super) struct Statement {
    pub sql: String,
    pub parameters: Array,
}

/// A query for the objects of a class.
#[derive(Clone)]
pub struct Query {
    extbase: Weak<Extbase>,
    object_type: String,
    source: Source,
    constraint: Option<Constraint>,
    statement: Option<Statement>,
    /// `getParentQuery()`: whether the query fetches a relation of queried objects.
    pub(super) has_parent: bool,
    pub orderings: Vec<(Operand, SortDirection)>,
    pub limit: Option<u64>,
    pub offset: Option<u64>,
    pub settings: QuerySettings,
}

fn at_least(value: i64, minimum: i64, message: &str, code: i64) -> Result<Option<u64>> {
    match u64::try_from(value) {
        Ok(number) if value >= minimum => Ok(Some(number)),
        _ => Err(Error::new("InvalidArgumentException", code, message)),
    }
}

impl Query {
    pub(crate) fn new(
        extbase: Weak<Extbase>,
        object_type: &str,
        table: &str,
        settings: QuerySettings,
    ) -> Self {
        Self {
            extbase,
            object_type: object_type.to_owned(),
            source: Source::Selector {
                class: object_type.to_owned(),
                table: table.to_owned(),
            },
            constraint: None,
            statement: None,
            has_parent: false,
            orderings: Vec::new(),
            limit: None,
            offset: None,
            settings,
        }
    }

    pub(super) fn extbase(&self) -> Result<Rc<Extbase>> {
        super::upgrade(&self.extbase)
    }

    /// `getType()`.
    pub fn object_type(&self) -> &str {
        &self.object_type
    }

    /// `getSource()`.
    pub fn source(&self) -> &Source {
        &self.source
    }

    /// `setSource()`.
    pub fn set_source(mut self, source: Source) -> Self {
        self.source = source;
        self
    }

    /// `getConstraint()`.
    pub fn constraint(&self) -> Option<&Constraint> {
        self.constraint.as_ref()
    }

    pub(super) fn sql_statement(&self) -> Option<&Statement> {
        self.statement.as_ref()
    }

    /// `setOrderings()`.
    pub fn set_orderings<O: Into<Operand>>(
        mut self,
        orderings: impl IntoIterator<Item = (O, SortDirection)>,
    ) -> Self {
        self.orderings = orderings
            .into_iter()
            .map(|(operand, direction)| (operand.into(), direction))
            .collect();
        self
    }

    /// `setLimit()`: at least 1.
    pub fn set_limit(mut self, limit: i64) -> Result<Self> {
        let message = "The limit must be an integer >= 1";
        self.limit = at_least(limit, 1, message, 1245071870)?;
        Ok(self)
    }

    /// `setOffset()`: not negative.
    pub fn set_offset(mut self, offset: i64) -> Result<Self> {
        let message = "The offset must be a positive integer";
        self.offset = at_least(offset, 0, message, 1245071872)?;
        Ok(self)
    }

    /// `matching()`.
    pub fn matching(mut self, constraint: Constraint) -> Self {
        self.constraint = Some(constraint);
        self
    }

    /// `statement()` with an SQL string. Integer keys of the parameters stand for the "?" of the
    /// statement, others for ":name". Query builders and prepared statements are not supported.
    pub fn statement(mut self, sql: &str, parameters: Array) -> Self {
        self.statement = Some(Statement {
            sql: sql.to_owned(),
            parameters,
        });
        self
    }

    fn compare(property: &str, operator: Operator, operand: Value) -> Result<Constraint> {
        Ok(Constraint::Comparison(property.into(), operator, operand))
    }

    pub fn equals(&self, property: &str, operand: impl Into<Value>) -> Result<Constraint> {
        Self::compare(property, Operator::EqualTo, operand.into())
    }

    /// `equals()` with `$caseSensitive = false`.
    pub fn equals_ignoring_case(&self, property: &str, operand: &str) -> Result<Constraint> {
        let lower = typo3_php::string::mb_strtolower(operand.as_bytes());
        Ok(Constraint::Comparison(
            Operand::LowerCase(Box::new(property.into())),
            Operator::EqualTo,
            lower.into(),
        ))
    }

    pub fn like(&self, property: &str, operand: &str) -> Result<Constraint> {
        Self::compare(property, Operator::Like, operand.into())
    }

    /// `contains()`: whether a relation to many holds the object or uid.
    pub fn contains(&self, property: &str, operand: impl Into<Value>) -> Result<Constraint> {
        Self::compare(property, Operator::Contains, operand.into())
    }

    /// `in()`.
    pub fn is_in(&self, property: &str, operand: Vec<Value>) -> Result<Constraint> {
        let values: Array = operand.into_iter().collect();
        Self::compare(property, Operator::In, values.into())
    }

    pub fn less_than(&self, property: &str, operand: impl Into<Value>) -> Result<Constraint> {
        Self::compare(property, Operator::LessThan, operand.into())
    }

    pub fn less_than_or_equal(
        &self,
        property: &str,
        operand: impl Into<Value>,
    ) -> Result<Constraint> {
        Self::compare(property, Operator::LessThanOrEqualTo, operand.into())
    }

    pub fn greater_than(&self, property: &str, operand: impl Into<Value>) -> Result<Constraint> {
        Self::compare(property, Operator::GreaterThan, operand.into())
    }

    pub fn greater_than_or_equal(
        &self,
        property: &str,
        operand: impl Into<Value>,
    ) -> Result<Constraint> {
        Self::compare(property, Operator::GreaterThanOrEqualTo, operand.into())
    }

    pub fn between(
        &self,
        property: &str,
        lower: impl Into<Value>,
        upper: impl Into<Value>,
    ) -> Result<Constraint> {
        self.logical_and(vec![
            self.greater_than_or_equal(property, lower)?,
            self.less_than_or_equal(property, upper)?,
        ])
    }

    /// Joins constraints pairwise; fewer than two are completed with a neutral one.
    fn combine(
        mut constraints: Vec<Constraint>,
        neutral: Constraint,
        join: fn(Box<Constraint>, Box<Constraint>) -> Constraint,
    ) -> Constraint {
        while constraints.len() < 2 {
            constraints.push(neutral.clone());
        }
        constraints
            .into_iter()
            .reduce(|left, right| join(Box::new(left), Box::new(right)))
            .unwrap_or(neutral)
    }

    pub fn logical_and(&self, constraints: Vec<Constraint>) -> Result<Constraint> {
        let always_true = self.greater_than("uid", 0)?;
        Ok(Self::combine(constraints, always_true, Constraint::And))
    }

    pub fn logical_or(&self, constraints: Vec<Constraint>) -> Result<Constraint> {
        let always_false = self.equals("uid", 0)?;
        Ok(Self::combine(constraints, always_false, Constraint::Or))
    }

    pub fn logical_not(&self, constraint: Constraint) -> Result<Constraint> {
        Ok(Constraint::Not(Box::new(constraint)))
    }

    /// `execute()`: a result that runs the query when it is used.
    pub fn execute(self) -> Result<QueryResult> {
        Ok(QueryResult::new(self))
    }

    /// `execute(true)`: the rows with their overlays.
    pub fn execute_raw(&self) -> Result<Vec<Array>> {
        let extbase = self.extbase()?;
        let modified = extbase.dispatch(|| ModifyQueryBeforeFetchingObjectDataEvent {
            query: self.clone(),
        })?;
        let query = modified.as_ref().map_or(self, |event| &event.query);
        let result = storage::object_data(&extbase, query)?;
        let event = extbase.dispatch(|| ModifyResultAfterFetchingObjectDataEvent {
            query: query.clone(),
            result: result.clone(),
        })?;
        Ok(event.map_or(result, |event| event.result))
    }

    /// `count()`.
    pub fn count(&self) -> Result<usize> {
        let extbase = self.extbase()?;
        let modified = extbase.dispatch(|| ModifyQueryBeforeFetchingObjectCountEvent {
            query: self.clone(),
        })?;
        let query = modified.as_ref().map_or(self, |event| &event.query);
        let result = storage::object_count(&extbase, query)?;
        let event = extbase.dispatch(|| ModifyResultAfterFetchingObjectCountEvent {
            query: query.clone(),
            result,
        })?;
        Ok(event.map_or(result, |event| event.result))
    }

    /// `Typo3DbQueryParser::convertQueryToDoctrineQueryBuilder()`: the SQL of the query without
    /// limit and offset, and its named parameters.
    pub fn sql(&self) -> Result<(String, Array)> {
        storage::sql(&self.extbase()?, self)
    }
}
