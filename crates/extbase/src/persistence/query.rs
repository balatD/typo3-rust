//! `Generic\Query` with `Generic\Qom` and `Generic\Typo3QuerySettings`. Not ported yet.

use std::rc::Weak;

use typo3_page::LanguageAspect;
use typo3_php::Value;

use super::QueryResult;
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

/// `Qom\ConstraintInterface`, made by the methods of a query.
#[derive(Debug, Clone)]
pub struct Constraint {
    _private: (),
}

/// A query for the objects of a class.
pub struct Query {
    #[allow(dead_code)]
    extbase: Weak<Extbase>,
    object_type: String,
    /// `setOrderings()`: property paths.
    pub orderings: Vec<(String, SortDirection)>,
    pub limit: Option<u64>,
    pub offset: Option<u64>,
    pub settings: QuerySettings,
}

fn unsupported<T>(method: &str) -> Result<T> {
    Err(Error::unsupported(format!("Extbase queries: {method}()")))
}

impl Query {
    #[expect(dead_code)]
    pub(crate) fn new(extbase: Weak<Extbase>, object_type: &str, settings: QuerySettings) -> Self {
        Self {
            extbase,
            object_type: object_type.to_owned(),
            orderings: Vec::new(),
            limit: None,
            offset: None,
            settings,
        }
    }

    /// `getType()`.
    pub fn object_type(&self) -> &str {
        &self.object_type
    }

    /// `matching()`.
    pub fn matching(self, constraint: Constraint) -> Self {
        let _ = constraint;
        self
    }

    pub fn equals(&self, property: &str, operand: impl Into<Value>) -> Result<Constraint> {
        let _ = (property, operand.into());
        unsupported("equals")
    }

    pub fn like(&self, property: &str, operand: &str) -> Result<Constraint> {
        let _ = (property, operand);
        unsupported("like")
    }

    pub fn contains(&self, property: &str, operand: impl Into<Value>) -> Result<Constraint> {
        let _ = (property, operand.into());
        unsupported("contains")
    }

    /// `in()`.
    pub fn is_in(&self, property: &str, operand: Vec<Value>) -> Result<Constraint> {
        let _ = (property, operand);
        unsupported("in")
    }

    pub fn less_than(&self, property: &str, operand: impl Into<Value>) -> Result<Constraint> {
        let _ = (property, operand.into());
        unsupported("lessThan")
    }

    pub fn less_than_or_equal(
        &self,
        property: &str,
        operand: impl Into<Value>,
    ) -> Result<Constraint> {
        let _ = (property, operand.into());
        unsupported("lessThanOrEqual")
    }

    pub fn greater_than(&self, property: &str, operand: impl Into<Value>) -> Result<Constraint> {
        let _ = (property, operand.into());
        unsupported("greaterThan")
    }

    pub fn greater_than_or_equal(
        &self,
        property: &str,
        operand: impl Into<Value>,
    ) -> Result<Constraint> {
        let _ = (property, operand.into());
        unsupported("greaterThanOrEqual")
    }

    pub fn logical_and(&self, constraints: Vec<Constraint>) -> Result<Constraint> {
        let _ = constraints;
        unsupported("logicalAnd")
    }

    pub fn logical_or(&self, constraints: Vec<Constraint>) -> Result<Constraint> {
        let _ = constraints;
        unsupported("logicalOr")
    }

    pub fn logical_not(&self, constraint: Constraint) -> Result<Constraint> {
        let _ = constraint;
        unsupported("logicalNot")
    }

    /// `execute()`: a result that runs the query when it is used.
    pub fn execute(self) -> Result<QueryResult> {
        unsupported("execute")
    }

    /// `count()`.
    pub fn count(&self) -> Result<usize> {
        unsupported("count")
    }
}
