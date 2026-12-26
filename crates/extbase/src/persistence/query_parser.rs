//! `Generic\Storage\Typo3DbQueryParser`: turns queries into SQL.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_core::Tca;
use typo3_database::{Connection, Order, QueryBuilder, Restriction, Restrictions};
use typo3_datahandler::php::{int, string, to_db};
use typo3_datahandler::schema::RootLevelCapability;
use typo3_page::{OverlayType, PageRepository};
use typo3_php::Value;

use super::data_map::camel_case_to_underscored;
use super::query::Statement;
use super::{
    ColumnMap, Constraint, DataMap, DataMapper, Operand, Operator, Query, QuerySettings, Relation,
    SortDirection, Source,
};
use crate::domain_object::DomainObject;
use crate::reflection::value_name;
use crate::{Error, Extbase, Result};

const NAMESPACE: &str = "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\";

/// `LanguageMarker::ALL_LANGUAGES`.
const ALL_LANGUAGES: i64 = -1;

pub(super) struct ParsedQuery<'a> {
    pub builder: QueryBuilder<'a>,
    /// `isDistinctQuerySuggested()`: a relation to many may multiply the rows.
    pub distinct: bool,
}

/// `CompositeExpression` or a plain condition.
enum Predicate {
    And(Vec<String>),
    Other(String),
}

struct Join {
    from: String,
    table: String,
    alias: String,
    condition: String,
}

struct Parser<'a> {
    extbase: &'a Rc<Extbase>,
    connection: &'a Connection,
    tca: &'a Tca,
    settings: &'a QuerySettings,
    mapper: DataMapper,
    builder: QueryBuilder<'a>,
    has_conditions: bool,
    /// Alias to table, in the order of their use.
    aliases: IndexMap<String, String>,
    /// Property path to alias.
    property_aliases: IndexMap<String, String>,
    /// The aliases of joined relations, whose visibility is part of the join condition.
    joined: Vec<String>,
    joins: Vec<Join>,
    distinct: bool,
}

/// Where a property path leads: class and alias of the table, name of the last property.
struct Path {
    class: Option<String>,
    table: String,
    property: String,
    parent_path: String,
}

pub(super) fn parse<'a>(
    extbase: &'a Rc<Extbase>,
    connection: &'a Connection,
    tca: &'a Tca,
    query: &'a Query,
) -> Result<ParsedQuery<'a>> {
    let mut parser = Parser {
        extbase,
        connection,
        tca,
        settings: &query.settings,
        mapper: DataMapper::new(extbase, None),
        builder: QueryBuilder::new(connection, tca, workspace_restriction()),
        has_conditions: false,
        aliases: IndexMap::new(),
        property_aliases: IndexMap::new(),
        joined: Vec::new(),
        joins: Vec::new(),
        distinct: false,
    };
    parser.initialize(query.source())?;
    if let Some(constraint) = query.constraint() {
        let predicate = parser.constraint(constraint, query.source())?;
        parser.and_where(predicate);
    }
    for (operand, direction) in &query.orderings {
        let (expression, _) = parser.operand(operand, query.source())?;
        let order = match direction {
            SortDirection::Ascending => Order::Asc,
            SortDirection::Descending => Order::Desc,
        };
        parser.builder.order_by_literal(&expression, order);
    }
    parser.typo3_constraints()?;
    if let Some((alias, _)) = parser.aliases.first() {
        let joins = std::mem::take(&mut parser.joins);
        add_joins(&mut parser.builder, &joins, alias);
    }
    Ok(ParsedQuery {
        builder: parser.builder,
        distinct: parser.distinct,
    })
}

/// `getSQLForJoins()` of Doctrine: the joins to an alias, then those to the joined tables.
fn add_joins(builder: &mut QueryBuilder, joins: &[Join], from: &str) {
    let joins_from = || joins.iter().filter(|join| join.from == from);
    for join in joins_from() {
        builder.left_join(&join.table, &join.alias, join.condition.clone());
    }
    for join in joins_from() {
        add_joins(builder, joins, &join.alias);
    }
}

/// `createWorkspaceRestriction()` in the live workspace.
fn workspace_restriction() -> Restrictions {
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Workspace {
        workspace_id: 0,
        include_all_versioned_records: true,
    });
    restrictions
}

fn joined(ids: &[i64]) -> Vec<String> {
    ids.iter().map(i64::to_string).collect()
}

impl Parser<'_> {
    fn data_map(&self, class: &str) -> Result<Rc<DataMap>> {
        self.extbase
            .persistence_manager()
            .data_map(self.extbase, class)
    }

    /// `andWhere()`: conditions join an AND expression that comes first.
    fn and_where(&mut self, predicate: Predicate) {
        match predicate {
            Predicate::And(parts) if !self.has_conditions => {
                for part in parts {
                    self.builder.and_where(part);
                }
            }
            predicate => {
                let condition = self.to_sql(predicate);
                self.builder.and_where(condition);
            }
        }
        self.has_conditions = true;
    }

    fn to_sql(&self, predicate: Predicate) -> String {
        match predicate {
            Predicate::And(parts) => self.builder.expr().and(parts),
            Predicate::Other(sql) => sql,
        }
    }

    /// `initializeQueryBuilder()` and `parseJoin()`.
    fn initialize(&mut self, source: &Source) -> Result<()> {
        match source {
            Source::Selector { class, table } => {
                let alias = self.unique_alias(table, None);
                self.builder
                    .select(&[&format!("{alias}.*")])
                    .from(table, Some(&alias));
                self.record_type_constraint(class)
            }
            Source::Join {
                table,
                property,
                class,
                class_table,
            } => {
                let left = self.unique_alias(table, None);
                self.builder
                    .select(&[&format!("{left}.*")])
                    .from(table, Some(&left));
                self.builder.add_select(&[&format!("{class_table}.*")]);
                self.record_type_constraint(class)?;
                let right = self.unique_alias(class_table, None);
                let uid = self.builder.quote_identifier(&format!("{right}.uid"));
                let column = camel_case_to_underscored(property);
                let condition = self.builder.expr().eq(&format!("{left}.{column}"), uid);
                self.left_join(&left, class_table, &right, condition);
                Ok(())
            }
        }
    }

    /// `addRecordTypeConstraint()`.
    fn record_type_constraint(&mut self, class: &str) -> Result<()> {
        let data_map = self.data_map(class)?;
        let Some(column) = &data_map.record_type_column_name else {
            return Ok(());
        };
        let mut types: Vec<String> = data_map.record_type.iter().cloned().collect();
        for subclass in &data_map.subclasses {
            types.extend(self.data_map(subclass)?.record_type.clone());
        }
        if types.is_empty() {
            return Ok(());
        }
        let field = format!("{}.{column}", data_map.table_name);
        let conditions = types
            .into_iter()
            .map(|record_type| {
                let parameter = self.builder.create_named_parameter(record_type);
                self.builder.expr().eq(&field, parameter)
            })
            .collect();
        let condition = self.builder.expr().or(conditions);
        self.and_where(Predicate::Other(condition));
        Ok(())
    }

    /// `parseConstraint()`.
    fn constraint(&mut self, constraint: &Constraint, source: &Source) -> Result<Predicate> {
        Ok(match constraint {
            Constraint::And(left, right) => {
                let left = self.constraint(left, source)?;
                let left = self.to_sql(left);
                let right = self.constraint(right, source)?;
                Predicate::And(vec![left, self.to_sql(right)])
            }
            Constraint::Or(left, right) => {
                let left = self.constraint(left, source)?;
                let left = self.to_sql(left);
                let right = self.constraint(right, source)?;
                let right = self.to_sql(right);
                Predicate::Other(self.builder.expr().or(vec![left, right]))
            }
            Constraint::Not(constraint) => {
                let constraint = self.constraint(constraint, source)?;
                Predicate::Other(format!(" NOT({})", self.to_sql(constraint)))
            }
            Constraint::Comparison(operand, Operator::Contains, value) => {
                Predicate::Other(self.contains(operand, value, source)?)
            }
            Constraint::Comparison(operand, operator, value) => {
                Predicate::Other(self.comparison(operand, *operator, value, source)?)
            }
        })
    }

    /// The property a path ends with, after joining the relations before it.
    fn resolve(&mut self, property: &str, source: &Source) -> Result<Path> {
        let mut path = Path {
            class: None,
            table: String::new(),
            property: property.to_owned(),
            parent_path: String::new(),
        };
        match source {
            Source::Selector { class, table } => {
                path.class = Some(class.clone());
                path.table = table.clone();
                while path.property.contains('.') {
                    self.join_relation(&mut path)?;
                }
            }
            Source::Join { table, .. } => path.table = table.clone(),
        }
        Ok(path)
    }

    /// `convertPropertyNameToColumnName()`.
    fn column_name(&self, property: &str, class: Option<&str>) -> Result<String> {
        if let Some(class) = class
            && let Some(column) = self.data_map(class)?.column_map(property)
        {
            return Ok(column.column_name.clone());
        }
        Ok(camel_case_to_underscored(property))
    }

    /// `parseComparison()` of `contains()`.
    fn contains(&mut self, operand: &Operand, value: &Value, source: &Source) -> Result<String> {
        if value.is_null() {
            return Err(Error::new(
                format!("{NAMESPACE}Storage\\Exception\\BadConstraintException"),
                1484828468,
                "The value for the CONTAINS operator must not be null.",
            ));
        }
        let value = self.mapper.plain_value(value, None)?;
        let Operand::Property(property) = operand else {
            return Err(Error::unsupported("contains() of an expression"));
        };
        let path = self.resolve(property, source)?;
        let Some(class) = &path.class else {
            return Err(Error::new(
                "RuntimeException",
                1395362539,
                "Source is not of type \"SelectorInterface\"",
            ));
        };
        let column_name = self.column_name(&path.property, Some(class))?;
        let data_map = self.data_map(class)?;
        let column = data_map.column_map(&path.property);
        let uid = format!("{}.uid", path.table);
        match column {
            Some(column) if column.type_of_relation == Relation::HasAndBelongsToMany => {
                let table = column.relation_table_name.clone().unwrap_or_default();
                let mut relations =
                    QueryBuilder::new(self.connection, self.tca, Restrictions::default());
                let parameter = self.builder.create_named_parameter(to_db(&value));
                let expression = relations.expr();
                let child = column.child_key_field_name.as_deref().unwrap_or_default();
                relations
                    .select(&[column.parent_key_field_name.as_deref().unwrap_or_default()])
                    .from(&table, None)
                    .and_where(expression.eq(child, parameter));
                let match_fields = self.match_fields(column, &table, &table);
                relations.and_where(match_fields);
                Ok(format!(
                    "{} IN ({})",
                    self.builder.quote_identifier(&uid),
                    database(relations.get_sql())?
                ))
            }
            Some(column) if column.type_of_relation == Relation::HasMany => {
                let expression = self.builder.expr();
                let Some(parent) = &column.parent_key_field_name else {
                    let field = format!("{}.{column_name}", path.table);
                    let literal = expression.literal(&string(&value));
                    return Ok(expression.in_set(&field, &literal)?);
                };
                let mut children =
                    QueryBuilder::new(self.connection, self.tca, Restrictions::default());
                children
                    .select(&[parent])
                    .from(column.child_table_name.as_deref().unwrap_or_default(), None)
                    .and_where(expression.eq("uid", int(&value)));
                Ok(expression.eq(&uid, format!("({})", database(children.get_sql())?)))
            }
            _ => Err(Error::new(
                format!("{NAMESPACE}Exception\\RepositoryException"),
                1327065745,
                format!(
                    "Unsupported or non-existing property name \"{}\" used in relation matching.",
                    path.property
                ),
            )),
        }
    }

    /// `parseDynamicOperand()`.
    fn comparison(
        &mut self,
        operand: &Operand,
        operator: Operator,
        value: &Value,
        source: &Source,
    ) -> Result<String> {
        let (field, column) = self.operand(operand, source)?;
        let column = column.as_ref();
        let sign = match operator {
            Operator::In => {
                let mut parameters = Vec::new();
                if let Value::Array(values) = value {
                    for value in values.values() {
                        parameters.push(self.parameter(value, column)?);
                    }
                }
                if parameters.is_empty() {
                    return Err(Error::new(
                        format!("{NAMESPACE}Storage\\Exception\\BadConstraintException"),
                        1484828466,
                        "The IN operator needs a non-empty value list to compare against. \
                         The given value list is empty.",
                    ));
                }
                return Ok(format!("{field} IN ({})", parameters.join(", ")));
            }
            Operator::EqualTo if value.is_null() => return Ok(format!("{field} IS NULL")),
            Operator::Like => {
                let value = string(&self.plain_or_localized(value, column)?);
                let parameter = self.builder.create_named_parameter(value);
                // PostgreSQL compares with case otherwise
                let operator = match self.connection.platform() {
                    typo3_database::Platform::PostgreSql => "ILIKE",
                    _ => "LIKE",
                };
                return Ok(format!("{field} {operator} {parameter}"));
            }
            Operator::EqualTo => "=",
            Operator::LessThan => "<",
            Operator::LessThanOrEqualTo => "<=",
            Operator::GreaterThan => ">",
            Operator::GreaterThanOrEqualTo => ">=",
            Operator::Contains => return self.contains(operand, value, source),
        };
        Ok(format!("{field} {sign} {}", self.parameter(value, column)?))
    }

    fn plain_or_localized(&self, value: &Value, column: Option<&ColumnMap>) -> Result<Value> {
        if let Some(object) = DomainObject::from_value(value)
            && let Value::Int(uid @ 1..) = object.get_property("_localizedUid")
        {
            return Ok(uid.into());
        }
        self.mapper.plain_value(value, column)
    }

    /// `createTypedNamedParameter()`.
    fn parameter(&mut self, value: &Value, column: Option<&ColumnMap>) -> Result<String> {
        let plain = self.plain_or_localized(value, column)?;
        if !matches!(plain, Value::Int(_) | Value::String(_)) {
            return Err(Error::new(
                "InvalidArgumentException",
                1494878863,
                format!(
                    "Unsupported parameter type encountered. Expected integer or string, {} given.",
                    value_name(&plain)
                ),
            ));
        }
        Ok(self.builder.create_named_parameter(to_db(&plain)))
    }

    /// `parseOperand()`: the SQL and, for a property, its column.
    fn operand(
        &mut self,
        operand: &Operand,
        source: &Source,
    ) -> Result<(String, Option<ColumnMap>)> {
        let property = match operand {
            Operand::Property(property) => property,
            Operand::LowerCase(operand) => {
                let (sql, column) = self.operand(operand, source)?;
                return Ok((format!("LOWER({sql})"), column));
            }
            Operand::UpperCase(operand) => {
                let (sql, column) = self.operand(operand, source)?;
                return Ok((format!("UPPER({sql})"), column));
            }
            Operand::Concat(operands) => return self.function("CONCAT", operands, source),
            Operand::Coalesce(operands) => return self.function("COALESCE", operands, source),
            Operand::Trim(operand) => {
                return self.function("TRIM", std::slice::from_ref(&**operand), source);
            }
            Operand::Literal(literal) => {
                let parameter = self.builder.create_named_parameter(literal.as_str());
                return Ok((parameter, None));
            }
        };
        let path = self.resolve(property, source)?;
        let column = match &path.class {
            Some(class) => self.data_map(class)?.column_map(&path.property).cloned(),
            None => None,
        };
        let name = self.column_name(&path.property, path.class.as_deref())?;
        let field = format!("{}.{name}", path.table);
        Ok((self.builder.quote_identifier(&field), column))
    }

    /// `parseFunctionExpression()`.
    fn function(
        &mut self,
        name: &str,
        operands: &[Operand],
        source: &Source,
    ) -> Result<(String, Option<ColumnMap>)> {
        let mut parsed = Vec::new();
        for operand in operands {
            parsed.push(self.operand(operand, source)?.0);
        }
        Ok((format!("{name}({})", parsed.join(", ")), None))
    }

    /// `getAdditionalMatchFieldsStatement()`.
    fn match_fields(&mut self, column: &ColumnMap, alias: &str, parent_table: &str) -> String {
        let mut fields: Vec<(String, String)> = column
            .relation_table_match_fields
            .iter()
            .map(|(field, value)| (string(&field.to_value()), string(value)))
            .collect();
        if let Some(field) = &column.parent_table_field_name
            && !field.is_empty()
        {
            fields.push((field.clone(), parent_table.to_owned()));
        }
        let conditions = fields
            .into_iter()
            .map(|(field, value)| {
                let parameter = self.builder.create_named_parameter(value);
                self.builder
                    .expr()
                    .eq(&format!("{alias}.{field}"), parameter)
            })
            .collect();
        self.builder.expr().and(conditions)
    }

    /// `getUniqueAlias()`.
    fn unique_alias(&mut self, table: &str, path: Option<&str>) -> String {
        if let Some(alias) = path.and_then(|path| self.property_aliases.get(path)) {
            return alias.clone();
        }
        let mut alias = table.to_owned();
        let mut index = 0;
        while self.aliases.contains_key(&alias) {
            alias = format!("{table}{index}");
            index += 1;
        }
        self.aliases.insert(alias.clone(), table.to_owned());
        if let Some(path) = path {
            self.property_aliases.insert(path.to_owned(), alias.clone());
        }
        alias
    }

    /// `addUnionStatement()`: joins the relation a property path starts with.
    fn join_relation(&mut self, path: &mut Path) -> Result<()> {
        let class = path.class.clone().unwrap_or_default();
        let (name, rest) = path
            .property
            .split_once('.')
            .map(|(name, rest)| (name.to_owned(), rest.to_owned()))
            .unwrap_or_default();
        let data_map = self.data_map(&class)?;
        let table = self
            .property_aliases
            .get(&path.parent_path)
            .unwrap_or(&data_map.table_name)
            .clone();
        let column = data_map.column_map(&name).ok_or_else(|| {
            Error::new(
                format!("{NAMESPACE}Exception\\MissingColumnMapException"),
                1355142232,
                format!("The ColumnMap for property \"{name}\" of class \"{class}\" is missing."),
            )
        })?;
        let child_table = column.child_table_name.as_deref().ok_or_else(|| {
            Error::new(
                format!("{NAMESPACE}Exception\\InvalidRelationConfigurationException"),
                1353170925,
                format!(
                    "The relation information for property \"{name}\" of class \"{class}\" is missing."
                ),
            )
        })?;
        if !path.parent_path.is_empty() {
            path.parent_path.push('.');
        }
        path.parent_path.push_str(&name);
        let alias = self.unique_alias(child_table, Some(&path.parent_path));
        if !self.joined.contains(&alias) {
            self.join(column, &data_map.table_name, &table, &alias, path)?;
            self.joined.push(alias.clone());
        }
        path.class = Some(self.extbase.class_schema(&class)?.child_type(&name)?);
        path.property = rest;
        path.table = alias;
        Ok(())
    }

    fn left_join(&mut self, from: &str, table: &str, alias: &str, condition: String) {
        self.joins.push(Join {
            from: from.to_owned(),
            table: table.to_owned(),
            alias: alias.to_owned(),
            condition,
        });
    }

    fn join(
        &mut self,
        column: &ColumnMap,
        parent_table: &str,
        parent: &str,
        alias: &str,
        path: &Path,
    ) -> Result<()> {
        let child_table = column.child_table_name.as_deref().unwrap_or_default();
        let expression = self.builder.expr();
        let quote = |identifier: String| self.connection.quote_identifier(&identifier);
        let uid = format!("{parent}.uid");
        let own_column = format!("{parent}.{}", column.column_name);
        let child_uid = quote(format!("{alias}.uid"));
        let relation = match (column.type_of_relation, &column.parent_key_field_name) {
            (Relation::HasOne | Relation::HasMany, Some(key)) => {
                expression.eq(&uid, quote(format!("{alias}.{key}")))
            }
            (Relation::HasOne, None) => expression.eq(&own_column, child_uid),
            (Relation::HasMany, None) => expression.in_set_column(&own_column, &child_uid)?,
            (Relation::HasAndBelongsToMany, key) => {
                let table = column.relation_table_name.as_deref().unwrap_or_default();
                let mm_path = format!("{}_mm", path.parent_path);
                let mm = self.unique_alias(table, Some(&mm_path));
                let key = key.as_deref().unwrap_or_default();
                let condition = expression.eq(&uid, quote(format!("{mm}.{key}")));
                let match_fields = self.match_fields(column, &mm, parent_table);
                let condition = expression.and(vec![condition, match_fields]);
                self.left_join(parent, table, &mm, condition);
                let child_key = column.child_key_field_name.as_deref().unwrap_or_default();
                let condition = expression.and(vec![
                    expression.eq(&format!("{mm}.{child_key}"), child_uid),
                    self.visibility(child_table, alias)?,
                ]);
                self.left_join(&mm, child_table, alias, condition);
                self.distinct = true;
                return Ok(());
            }
            (Relation::None, _) => {
                return Err(Error::new(
                    "TYPO3\\CMS\\Extbase\\Persistence\\Generic\\Exception",
                    1252502725,
                    "Could not determine type of relation.",
                ));
            }
        };
        let condition = expression.and(vec![
            relation,
            self.match_fields(column, alias, parent_table),
            self.visibility(child_table, alias)?,
        ]);
        self.left_join(parent, child_table, alias, condition);
        self.distinct |= column.type_of_relation == Relation::HasMany;
        Ok(())
    }

    /// `addTypo3Constraints()`: language, pages and version of the first table, the visibility of
    /// all tables that are not joined for a property path.
    fn typo3_constraints(&mut self) -> Result<()> {
        for (index, (alias, table)) in self.aliases.clone().iter().enumerate() {
            if self.joined.contains(alias) {
                continue;
            }
            let mut conditions = Vec::new();
            if index == 0 {
                if self.settings.respect_sys_language {
                    conditions.push(self.language(table, alias)?);
                }
                if self.settings.respect_storage_page {
                    conditions.push(self.pages(table, alias)?);
                }
                if self.tca.is_workspace_aware(table) {
                    let field = format!("{alias}.t3ver_oid");
                    conditions.push(self.builder.expr().eq(&field, 0));
                }
            }
            conditions.push(self.visibility(table, alias)?);
            for condition in conditions {
                self.and_where(Predicate::Other(condition));
            }
        }
        Ok(())
    }

    /// `getVisibilityConstraintStatement()`.
    fn visibility(&self, table: &str, alias: &str) -> Result<String> {
        if !self.tca.has(table) {
            return Ok(String::new());
        }
        let settings = self.settings;
        let deleted = || {
            self.tca
                .soft_delete_field(table)
                .map(|field| format!("{alias}.{field}=0"))
        };
        let services = self.extbase.services();
        if services.request().is_frontend() {
            if settings.include_deleted {
                if settings.ignore_enable_fields {
                    return Ok(String::new());
                }
                return Err(Error::new(
                    format!("{NAMESPACE}Exception\\InconsistentQuerySettingsException"),
                    1460975922,
                    "Query setting \"ignoreEnableFields=FALSE\" can not be used together with \
                     \"includeDeleted=TRUE\" in frontend context.",
                ));
            }
            let ignored = &settings.enable_fields_to_be_ignored;
            if settings.ignore_enable_fields && ignored.is_empty() {
                return Ok(deleted().unwrap_or_default());
            }
            let ignored: Vec<(&str, bool)> = if settings.ignore_enable_fields {
                ignored.iter().map(|field| (field.as_str(), true)).collect()
            } else {
                Vec::new()
            };
            let pages = PageRepository::new(
                self.connection,
                self.tca,
                services.context(),
                services.globals(),
            );
            let constraints = pages.get_default_constraints(table, &ignored, Some(alias));
            let constraints: Vec<String> = constraints.into_values().collect();
            return Ok(constraints.join(" AND "));
        }
        let mut statement = String::new();
        if !settings.ignore_enable_fields {
            statement = self.backend_enable_fields(table, alias);
        }
        if let Some(deleted) = deleted().filter(|_| !settings.include_deleted) {
            if !statement.is_empty() {
                statement.push_str(" AND ");
            }
            statement.push_str(&deleted);
        }
        Ok(statement)
    }

    /// `BackendUtility::BEenableFields()`.
    fn backend_enable_fields(&self, table: &str, alias: &str) -> String {
        let access_time = self.extbase.services().globals().sim_access_time;
        let expression = self.builder.expr();
        let field = |name: String| format!("{alias}.{name}");
        let mut conditions = Vec::new();
        if let Some(name) = self.tca.disabled_field(table) {
            conditions.push(expression.eq(&field(name), 0));
        }
        if let Some(name) = self.tca.start_time_field(table) {
            conditions.push(expression.lte(&field(name), access_time));
        }
        if let Some(name) = self.tca.end_time_field(table) {
            let field = field(name);
            conditions.push(expression.or(vec![
                expression.eq(&field, 0),
                expression.gt(&field, access_time),
            ]));
        }
        expression.and(conditions)
    }

    /// `getLanguageStatement()`.
    fn language(&self, table: &str, alias: &str) -> Result<String> {
        let (Some(language_field), Some(origin_field)) = (
            self.tca.language_field(table),
            self.tca.trans_orig_pointer_field(table),
        ) else {
            return Ok(String::new());
        };
        let aspect = &self.settings.language_aspect;
        let language = aspect.content_id();
        let expression = self.builder.expr();
        let language_of = |alias: &str| format!("{alias}.{language_field}");
        let origin_of = |alias: &str| format!("{alias}.{origin_field}");
        if language == 0 || !aspect.do_overlays() {
            return Ok(expression.in_list(&language_of(alias), &joined(&[language, ALL_LANGUAGES])));
        }
        let subselect = |alias: &str, column: String, conditions: Vec<String>| -> Result<String> {
            let mut query = QueryBuilder::new(self.connection, self.tca, workspace_restriction());
            query.select(&[&column]).from(table, Some(alias));
            for condition in conditions {
                query.and_where(condition);
            }
            query.and_where(self.visibility(table, alias)?);
            database(query.get_sql())
        };
        let default = format!("{alias}_dl");
        let defaults = subselect(
            &default,
            format!("{default}.uid"),
            vec![
                expression.eq(&origin_of(&default), 0),
                expression.eq(&language_of(&default), 0),
            ],
        )?;
        let mut conditions = vec![
            expression.eq(&language_of(alias), ALL_LANGUAGES),
            expression.and(vec![
                expression.eq(&language_of(alias), language),
                expression.in_list(&origin_of(alias), &[defaults]),
            ]),
        ];
        if aspect.overlay_type == OverlayType::OnWithFloating {
            conditions.push(expression.and(vec![
                expression.eq(&language_of(alias), language),
                expression.eq(&origin_of(alias), 0),
            ]));
        }
        if aspect.overlay_type == OverlayType::Mixed {
            let translated = format!("{alias}_to");
            let translations = subselect(
                &translated,
                origin_of(&translated),
                vec![
                    expression.gt(&origin_of(&translated), 0),
                    expression.eq(&language_of(&translated), language),
                ],
            )?;
            conditions.push(expression.and(vec![
                expression.eq(&language_of(alias), 0),
                expression.not_in_list(&format!("{alias}.uid"), &[translations]),
            ]));
        }
        Ok(expression.or(conditions))
    }

    /// `getPageIdStatement()`.
    fn pages(&self, table: &str, alias: &str) -> Result<String> {
        if !self.tca.has(table) {
            return Ok(String::new());
        }
        let mut pages = self.settings.storage_page_ids.clone();
        match self.tca.root_level(table) {
            RootLevelCapability::TYPE_ONLY_ON_ROOTLEVEL => pages = vec![0],
            RootLevelCapability::TYPE_BOTH => pages.push(0),
            RootLevelCapability::TYPE_ONLY_ON_PAGES => {
                if pages.is_empty() {
                    return Err(Error::new(
                        format!("{NAMESPACE}Exception\\InconsistentQuerySettingsException"),
                        1365779762,
                        "Missing storage page ids.",
                    ));
                }
            }
            _ => return Ok(String::new()),
        }
        let field = format!("{alias}.pid");
        let expression = self.builder.expr();
        Ok(match pages.as_slice() {
            [page] => expression.eq(&field, page),
            pages => expression.in_list(&field, &joined(pages)),
        })
    }
}

fn database<T>(result: Result<T, typo3_database::Error>) -> Result<T> {
    result.map_err(|error| Error::new("RuntimeException", error.code as i64, error.message))
}

/// The SQL of a statement with named instead of positional parameters.
pub(super) fn named_statement(
    statement: &Statement,
) -> (String, Vec<(String, typo3_database::Value)>) {
    let parameters = statement.parameters.iter().map(|(key, value)| {
        let name = match key {
            typo3_php::Key::Int(index) => format!(":position{index}"),
            key => format!(":{}", string(&key.to_value()).trim_start_matches(':')),
        };
        (name, to_db(value))
    });
    let mut sql = String::new();
    let mut quote = None;
    let mut position = 0;
    for c in statement.sql.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if matches!(c, '\'' | '"' | '`') => quote = Some(c),
            None if c == '?' => {
                sql.push_str(&format!(":position{position}"));
                position += 1;
                continue;
            }
            _ => {}
        }
        sql.push(c);
    }
    (sql, parameters.collect())
}
