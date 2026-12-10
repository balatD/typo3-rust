//! `Routing\Aspect`: the aspect factory, the static mappers, `LocaleModifier`, the persisted
//! mappers and `MappableProcessor`.

use std::cmp::Ordering;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_database::{QueryBuilder, Restriction};
use typo3_page::{Context, Field, Record, from_row};
use typo3_php::pcre;
use typo3_site::value::{Array, Key, Value};
use typo3_site::{Site, SiteLanguage};

use crate::php::{can_be_interpreted_as_integer, numeric, smart_strcmp};
use crate::symfony::Route;
use crate::{Environment, Error, language_aspect};

fn invalid_argument(code: i64, message: &str) -> Error {
    Error::new("InvalidArgumentException", code, message)
}

/// The aspect types of `$GLOBALS['TYPO3_CONF_VARS']['SYS']['routing']['aspects']`.
#[derive(Debug)]
enum Kind {
    StaticValueMapper {
        map: Array,
        locale_map: Array,
    },
    StaticRangeMapper {
        range: Vec<String>,
    },
    LocaleModifier {
        locale_map: Array,
        default: Option<String>,
    },
    PersistedAliasMapper(PersistedAliasMapper),
    PersistedPatternMapper(PersistedPatternMapper),
}

/// A route aspect with its settings, enriched with the site language and site.
#[derive(Debug)]
pub struct Aspect {
    kind: Kind,
    settings: Array,
    language: SiteLanguage,
    site_root_page_id: i64,
}

#[derive(Debug)]
struct Persisted {
    table: String,
    language_field: Option<String>,
    parent_field: Option<String>,
    slug_unique_in_site: bool,
}

#[derive(Debug)]
struct PersistedAliasMapper {
    persisted: Persisted,
    route_field: String,
    route_value_prefix: String,
    fields: Vec<String>,
}

#[derive(Debug)]
struct PersistedPatternMapper {
    persisted: Persisted,
    route_field_pattern: String,
    route_field_result: String,
    result_names: Vec<String>,
}

fn string_setting(settings: &Array, name: &str) -> Option<String> {
    match settings.get(name) {
        Some(Value::String(string)) => Some(string.clone()),
        _ => None,
    }
}

fn array_setting(settings: &Array, name: &str, default: Option<Array>) -> Option<Array> {
    match settings.get(name) {
        Some(Value::Array(array)) => Some(array.clone()),
        None | Some(Value::Null) => default,
        _ => None,
    }
}

/// `array_map('strval', $map)`.
fn strval_map(map: &Array) -> Array {
    map.iter()
        .map(|(key, value)| (key.clone(), Value::String(value.to_php_string())))
        .collect()
}

/// `preg_match('#^' . str_replace('_', '-', $item['locale']) . '#i', $locale)`.
fn locale_matches(item: &Value, locale: &str) -> bool {
    let pattern = item
        .get("locale")
        .map(Value::to_php_string)
        .unwrap_or_default()
        .replace('_', "-");
    matches!(
        pcre::preg_match(format!("#^{pattern}#i").as_bytes(), locale.as_bytes()),
        Ok(Some(_))
    )
}

impl Persisted {
    fn new(environment: &Environment, table: &str, slug_fields: &[String]) -> Result<Self, Error> {
        environment.require_schema(table)?;
        let tca = environment.tca;
        let (language_field, parent_field) = if tca.is_language_aware(table) {
            (
                tca.language_field(table),
                tca.trans_orig_pointer_field(table),
            )
        } else {
            (None, None)
        };
        let slug_unique_in_site = slug_fields.iter().any(|field| {
            tca.columns(table)
                .and_then(|columns| columns.get(field))
                .and_then(|column| column.get("config"))
                .is_some_and(|config| {
                    config.get("type").and_then(|t| t.as_str()) == Some("slug")
                        && config
                            .get("eval")
                            .and_then(|eval| eval.as_str())
                            .is_some_and(|eval| eval.split(',').any(|item| item == "uniqueInSite"))
                })
        });
        Ok(Self {
            table: table.to_string(),
            language_field,
            parent_field,
            slug_unique_in_site,
        })
    }

    fn language_aware(&self) -> bool {
        self.language_field.is_some() && self.parent_field.is_some()
    }

    /// `createQueryBuilder()`: frontend restrictions without the group restriction.
    fn query<'a>(&self, environment: &Environment<'a>) -> QueryBuilder<'a> {
        let mut restrictions = environment
            .page_repository(environment.context.clone())
            .frontend_restrictions();
        restrictions.remove(&Restriction::FrontendGroup {
            group_ids: Vec::new(),
        });
        let mut query = QueryBuilder::new(environment.connection, environment.tca, restrictions);
        query.from(&self.table, None);
        query
    }

    fn fetch_by_uid(
        &self,
        environment: &Environment,
        value: &str,
        fields: &[&str],
    ) -> Result<Option<Record>, Error> {
        if !can_be_interpreted_as_integer(&Value::String(value.to_string())) {
            return Ok(None);
        }
        let mut query = self.query(environment);
        let parameter = query.create_named_parameter(crate::php::string_to_int(value));
        let condition = query.expr().eq("uid", parameter);
        query.select(fields).and_where(condition);
        Ok(query.fetch_one()?.map(from_row))
    }

    /// `resolveOverlay()`.
    fn resolve_overlay(
        &self,
        environment: &Environment,
        language: &SiteLanguage,
        record: Option<Record>,
    ) -> Result<Option<Record>, Error> {
        let Some(record) = record else {
            return Ok(None);
        };
        if language.language_id == 0 {
            return Ok(Some(record));
        }
        let context = Context {
            language: language_aspect(language),
            ..environment.context.clone()
        };
        Ok(environment
            .page_repository(context)
            .get_language_overlay(&self.table, record, None)?
            .filter(|record| !record.is_empty()))
    }

    /// `filterContainedInSite()` when the slug is unique in the site.
    fn filter_contained_in_site(
        &self,
        environment: &Environment,
        root_page_id: i64,
        results: Vec<Record>,
    ) -> Result<Vec<Record>, Error> {
        if !self.slug_unique_in_site {
            return Ok(results);
        }
        let mut filtered = Vec::new();
        for result in results {
            let pid = result.get("pid").map_or(0, Field::as_int);
            let contained = match environment.site_by_page_id(pid, "")? {
                None => true,
                Some(site) => site.root_page_id == root_page_id,
            };
            if contained {
                filtered.push(result);
            }
        }
        Ok(filtered)
    }

    /// `resolveLanguageFallback()` of language aware tables, the first result otherwise.
    fn resolve_language_fallback(
        &self,
        mut results: Vec<Record>,
        language_ids: &[i64],
    ) -> Option<Record> {
        let Some(field) = self
            .language_field
            .as_ref()
            .filter(|_| self.language_aware())
        else {
            return results.into_iter().next();
        };
        let position = |record: &Record| -> i64 {
            let language = record.get(field).map_or(0, Field::as_int);
            language_ids
                .iter()
                .position(|id| *id == language)
                .map_or(0, |index| index as i64)
        };
        results.sort_by_key(|record| position(record));
        results.into_iter().next()
    }
}

/// `resolveAllRelevantLanguageIds()`.
fn relevant_language_ids(language: &SiteLanguage) -> Vec<i64> {
    let mut ids = vec![-1, language.language_id];
    for entry in language_aspect(language).fallback_chain {
        if let typo3_page::FallbackEntry::Language(id) = entry
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    }
    ids
}

fn sql_values(ids: &[i64]) -> Vec<Value> {
    ids.iter().map(|id| Value::Int(*id)).collect()
}

fn database_value(value: &Value) -> typo3_database::Value {
    match value {
        Value::Int(int) => typo3_database::Value::Int(*int),
        value => typo3_database::Value::Text(value.to_php_string()),
    }
}

impl PersistedAliasMapper {
    fn new(environment: &Environment, settings: &Array) -> Result<Self, Error> {
        let table = string_setting(settings, "tableName")
            .ok_or_else(|| invalid_argument(1537277133, "tableName must be string"))?;
        let route_field = string_setting(settings, "routeFieldName")
            .ok_or_else(|| invalid_argument(1537277134, "routeFieldName name must be string"))?;
        let prefix = match settings.get("routeValuePrefix") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(prefix)) if prefix.len() <= 1 => prefix.clone(),
            _ => {
                return Err(invalid_argument(
                    1537277136,
                    "$routeValuePrefix must be string with one character",
                ));
            }
        };
        let persisted = Persisted::new(environment, &table, std::slice::from_ref(&route_field))?;
        let fields = [
            Some("uid".to_string()),
            Some("pid".to_string()),
            Some(route_field.clone()),
            persisted.language_field.clone(),
            persisted.parent_field.clone(),
        ]
        .into_iter()
        .flatten()
        .filter(|field| !field.is_empty() && field != "0")
        .collect();
        Ok(Self {
            persisted,
            route_field,
            route_value_prefix: prefix,
            fields,
        })
    }

    fn purge_prefix(&self, value: &str) -> String {
        if self.route_value_prefix.is_empty() || self.route_value_prefix == "0" {
            return value.to_string();
        }
        let prefix = self
            .route_value_prefix
            .chars()
            .next()
            .expect("one character");
        value.trim_start_matches(prefix).to_string()
    }

    fn generate(
        &self,
        environment: &Environment,
        aspect: &Aspect,
        value: &str,
    ) -> Result<Option<String>, Error> {
        let fields: Vec<&str> = self.fields.iter().map(String::as_str).collect();
        let record = self.persisted.fetch_by_uid(environment, value, &fields)?;
        let record = self
            .persisted
            .resolve_overlay(environment, &aspect.language, record)?;
        Ok(record
            .and_then(|record| {
                record
                    .get(&self.route_field)
                    .filter(|v| **v != Field::Null)
                    .cloned()
            })
            .map(|value| self.purge_prefix(&value.as_string())))
    }

    fn resolve(
        &self,
        environment: &Environment,
        aspect: &Aspect,
        value: &str,
    ) -> Result<Option<String>, Error> {
        let value = format!("{}{}", self.route_value_prefix, self.purge_prefix(value));
        let mut query = self.persisted.query(environment);
        let parameter = query.create_named_parameter(value.as_str());
        let mut constraints = vec![query.expr().eq(&self.route_field, parameter)];
        let mut language_ids = Vec::new();
        if self.persisted.language_aware() {
            language_ids = relevant_language_ids(&aspect.language);
            let placeholders = query
                .create_named_parameter_array(sql_values(&language_ids).iter().map(database_value));
            let field = self
                .persisted
                .language_field
                .clone()
                .expect("language aware");
            constraints.push(query.expr().in_list(&field, &placeholders));
        }
        let fields: Vec<&str> = self.fields.iter().map(String::as_str).collect();
        query.select(&fields);
        for constraint in constraints {
            query.and_where(constraint);
        }
        let results: Vec<Record> = query.fetch_all()?.into_iter().map(from_row).collect();
        let results = self.persisted.filter_contained_in_site(
            environment,
            aspect.site_root_page_id,
            results,
        )?;
        let Some(result) = self
            .persisted
            .resolve_language_fallback(results, &language_ids)
        else {
            return Ok(None);
        };
        if let Some(parent) = &self.persisted.parent_field
            && let Some(translated) = result.get(parent).filter(|value| value.is_truthy())
        {
            return Ok(Some(translated.as_string()));
        }
        Ok(result
            .get("uid")
            .filter(|uid| **uid != Field::Null)
            .map(Field::as_string))
    }
}

/// `$value > 0` for a database value.
fn greater_than_zero(value: &Field) -> bool {
    match value {
        Field::Int(int) => *int > 0,
        Field::Float(float) => *float > 0.0,
        Field::Bool(bool) => *bool,
        Field::Text(text) => match numeric(text) {
            Some(typo3_php::php::Number::Int(int)) => int > 0,
            Some(typo3_php::php::Number::Float(float)) => float > 0.0,
            None => smart_strcmp(text, "0") == Ordering::Greater,
        },
        _ => false,
    }
}

impl PersistedPatternMapper {
    fn new(environment: &Environment, settings: &Array) -> Result<Self, Error> {
        let table = string_setting(settings, "tableName")
            .ok_or_else(|| invalid_argument(1537277173, "tableName must be string"))?;
        let route_field_pattern = string_setting(settings, "routeFieldPattern")
            .ok_or_else(|| invalid_argument(1537277174, "routeFieldPattern must be string"))?;
        let route_field_result = string_setting(settings, "routeFieldResult")
            .ok_or_else(|| invalid_argument(1537277175, "routeFieldResult must be string"))?;
        let names: Vec<String> = pcre::preg_match_all(
            br"#\{(?P<fieldName>[^}]+)\}#",
            route_field_result.as_bytes(),
        )
        .unwrap_or_default()
        .iter()
        .map(|captures| String::from_utf8_lossy(captures.name_or_empty("fieldName")).into_owned())
        .collect();
        if names.is_empty() {
            return Err(invalid_argument(
                1537962752,
                "routeFieldResult must contain substitutable field names",
            ));
        }
        let persisted = Persisted::new(environment, &table, &names)?;
        Ok(Self {
            persisted,
            route_field_pattern,
            route_field_result,
            result_names: names,
        })
    }

    fn generate(
        &self,
        environment: &Environment,
        aspect: &Aspect,
        value: &str,
    ) -> Result<Option<String>, Error> {
        let record = self.persisted.fetch_by_uid(environment, value, &["*"])?;
        let Some(record) = self
            .persisted
            .resolve_overlay(environment, &aspect.language, record)?
        else {
            return Ok(None);
        };
        let mut result = self.route_field_result.clone();
        let mut substitutes = Vec::new();
        for name in &self.result_names {
            match record.get(name).filter(|value| **value != Field::Null) {
                Some(value) => substitutes.push((format!("{{{name}}}"), value.as_string())),
                None => return Ok(None),
            }
        }
        for (search, replace) in substitutes {
            result = result.replace(&search, &replace);
        }
        Ok(Some(result))
    }

    fn resolve(
        &self,
        environment: &Environment,
        aspect: &Aspect,
        value: &str,
    ) -> Result<Option<String>, Error> {
        let pattern = format!("#{}#", self.route_field_pattern);
        let Ok(Some(captures)) = pcre::preg_match(pattern.as_bytes(), value.as_bytes()) else {
            return Ok(None);
        };
        let mut values: Vec<(String, String)> = Vec::new();
        for (index, name) in captures.names().iter().enumerate() {
            if let (Some(name), Some(found)) = (name, captures.get(index)) {
                let name = String::from_utf8_lossy(name).into_owned();
                if numeric(&name).is_none() {
                    values.push((name, String::from_utf8_lossy(found).into_owned()));
                }
            }
        }
        let persisted = &self.persisted;
        let language_aware = persisted.language_aware();
        let uid = values
            .iter()
            .find(|(name, _)| name == "uid")
            .map(|(_, value)| value.clone());
        let language_expansion = language_aware && uid.is_some();
        let mut query = persisted.query(environment);
        let mut constraints = Vec::new();
        for (field, value) in &values {
            if language_expansion && field == "uid" {
                continue;
            }
            let parameter = query.create_named_parameter(value.as_str());
            constraints.push(query.expr().eq(field, parameter));
        }
        let language_ids = relevant_language_ids(&aspect.language);
        if language_expansion {
            let parent = persisted.parent_field.clone().expect("language aware");
            let parameter =
                query.create_named_parameter(crate::php::string_to_int(&uid.expect("checked")));
            let expression = query.expr();
            constraints.push(expression.or(vec![
                expression.eq("uid", &parameter),
                expression.eq(&parent, &parameter),
            ]));
        } else if language_aware {
            let placeholders = query
                .create_named_parameter_array(sql_values(&language_ids).iter().map(database_value));
            let field = persisted.language_field.clone().expect("language aware");
            constraints.push(query.expr().in_list(&field, &placeholders));
        }
        query.select(&["*"]);
        for constraint in constraints {
            query.and_where(constraint);
        }
        let results: Vec<Record> = query.fetch_all()?.into_iter().map(from_row).collect();
        let results =
            persisted.filter_contained_in_site(environment, aspect.site_root_page_id, results)?;
        let Some(result) = persisted.resolve_language_fallback(results, &language_ids) else {
            return Ok(None);
        };
        if let Some(parent) = &persisted.parent_field
            && result.get(parent).is_some_and(greater_than_zero)
        {
            return Ok(Some(result.get(parent).expect("checked").as_string()));
        }
        Ok(result
            .get("uid")
            .filter(|uid| **uid != Field::Null)
            .map(Field::as_string))
    }
}

/// PHP `range($start, $end)` of two strings, as strings.
fn php_range(start: &str, end: &str) -> Vec<String> {
    use typo3_php::php::Number;
    enum Input {
        Number(Number),
        Char(u8),
    }
    let input = |value: &str| match numeric(value) {
        Some(number) => Input::Number(number),
        None if value.is_empty() => Input::Number(Number::Int(0)),
        None => Input::Char(value.as_bytes()[0]),
    };
    let (start, end) = match (input(start), input(end)) {
        (Input::Char(a), Input::Char(b)) => {
            let range: Vec<u8> = if a <= b {
                (a..=b).collect()
            } else {
                (b..=a).rev().collect()
            };
            return range
                .into_iter()
                .map(|c| String::from_utf8_lossy(&[c]).into_owned())
                .collect();
        }
        (Input::Number(a), Input::Number(b)) => (a, b),
        (Input::Number(a), Input::Char(_)) => (a, Number::Int(0)),
        (Input::Char(_), Input::Number(b)) => (Number::Int(0), b),
    };
    match (start, end) {
        (Number::Int(a), Number::Int(b)) => {
            if a <= b {
                (a..=b).map(|i| i.to_string()).collect()
            } else {
                (b..=a).rev().map(|i| i.to_string()).collect()
            }
        }
        (a, b) => {
            let as_float = |n: Number| match n {
                Number::Int(i) => i as f64,
                Number::Float(f) => f,
            };
            let (a, b) = (as_float(a), as_float(b));
            let count = (a - b).abs().floor() as i64 + 1;
            let step = if a <= b { 1.0 } else { -1.0 };
            (0..count)
                .map(|i| typo3_site::value::float_to_string(a + step * i as f64))
                .collect()
        }
    }
}

fn digits_only(value: &str) -> bool {
    let value = value.strip_suffix('\n').unwrap_or(value);
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit())
}

impl Aspect {
    fn create(
        environment: &Environment,
        kind_name: &str,
        settings: Array,
        language: &SiteLanguage,
        site: &Site,
    ) -> Result<Self, Error> {
        let kind = match kind_name {
            "StaticValueMapper" => {
                let map = array_setting(&settings, "map", None)
                    .ok_or_else(|| invalid_argument(1537277143, "map must be array"))?;
                let locale_map = array_setting(&settings, "localeMap", Some(Array::new()))
                    .ok_or_else(|| invalid_argument(1537277144, "localeMap must be array"))?;
                Kind::StaticValueMapper {
                    map: strval_map(&map),
                    locale_map,
                }
            }
            "StaticRangeMapper" => {
                let start = string_setting(&settings, "start")
                    .ok_or_else(|| invalid_argument(1537277163, "start must be string"))?;
                let end = string_setting(&settings, "end")
                    .ok_or_else(|| invalid_argument(1537277164, "end must be string"))?;
                let mut range = php_range(&start, &end);
                if range.len() > 1000 {
                    return Err(Error::new(
                        "LengthException",
                        1537696771,
                        "Range is larger than 1000 items",
                    ));
                }
                let pad = digits_only(&start)
                    && digits_only(&end)
                    && start != "0"
                    && end != "0"
                    && (start.starts_with('0') || end.starts_with('0'));
                if pad {
                    let longest = if smart_strcmp(&end, &start) == Ordering::Greater {
                        &end
                    } else {
                        &start
                    };
                    let length = longest.len();
                    range = range
                        .into_iter()
                        .map(|value| format!("{value:0>length$}"))
                        .collect();
                }
                Kind::StaticRangeMapper { range }
            }
            "LocaleModifier" => {
                let locale_map = array_setting(&settings, "localeMap", None)
                    .ok_or_else(|| invalid_argument(1537277153, "localeMap must be array"))?;
                let default = match settings.get("default") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(default)) => Some(default.clone()),
                    Some(_) => return Err(invalid_argument(1537277154, "default must be string")),
                };
                Kind::LocaleModifier {
                    locale_map,
                    default,
                }
            }
            "PersistedAliasMapper" => {
                Kind::PersistedAliasMapper(PersistedAliasMapper::new(environment, &settings)?)
            }
            "PersistedPatternMapper" => {
                Kind::PersistedPatternMapper(PersistedPatternMapper::new(environment, &settings)?)
            }
            _ => unreachable!("checked by the factory"),
        };
        Ok(Self {
            kind,
            settings,
            language: language.clone(),
            site_root_page_id: site.root_page_id,
        })
    }

    /// `MappableAspectInterface`.
    pub(crate) fn is_mappable(&self) -> bool {
        !matches!(self.kind, Kind::LocaleModifier { .. })
    }

    /// `StaticMappableAspectInterface`.
    pub(crate) fn is_static_mappable(&self) -> bool {
        self.is_mappable()
    }

    /// `PersistedMappableAspectInterface`.
    fn is_persisted(&self) -> bool {
        matches!(
            self.kind,
            Kind::PersistedAliasMapper(_) | Kind::PersistedPatternMapper(_)
        )
    }

    /// `\Countable`.
    pub(crate) fn is_countable(&self) -> bool {
        matches!(
            self.kind,
            Kind::StaticValueMapper { .. } | Kind::StaticRangeMapper { .. }
        )
    }

    /// `UnresolvedValueInterface`.
    fn is_unresolved_value_aware(&self) -> bool {
        matches!(
            self.kind,
            Kind::StaticValueMapper { .. }
                | Kind::PersistedAliasMapper(_)
                | Kind::PersistedPatternMapper(_)
        )
    }

    /// `hasFallbackValue()`.
    fn has_fallback_value(&self) -> bool {
        self.settings.contains_key("fallbackValue")
    }

    /// `getFallbackValue()`.
    fn fallback_value(&self) -> Option<String> {
        match self.settings.get("fallbackValue") {
            None | Some(Value::Null) => None,
            Some(value) => Some(value.to_php_string()),
        }
    }

    fn locale(&self) -> &str {
        self.language.locale.name()
    }

    /// `retrieveLocaleMap()` of `StaticValueMapper`.
    fn value_map(&self) -> Option<Array> {
        let Kind::StaticValueMapper { map, locale_map } = &self.kind else {
            return None;
        };
        for item in locale_map.values() {
            if locale_matches(item, self.locale()) {
                let map = item
                    .get("map")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                return Some(strval_map(&map));
            }
        }
        Some(map.clone())
    }

    /// `count()`.
    pub(crate) fn count(&self) -> usize {
        match &self.kind {
            Kind::StaticRangeMapper { range } => range.len(),
            _ => self.value_map().map_or(0, |map| map.len()),
        }
    }

    /// `ModifiableAspectInterface::modify()`.
    pub(crate) fn modify(&self) -> Option<String> {
        let Kind::LocaleModifier {
            locale_map,
            default,
        } = &self.kind
        else {
            return None;
        };
        for item in locale_map.values() {
            if locale_matches(item, self.locale()) {
                return Some(
                    item.get("value")
                        .map(Value::to_php_string)
                        .unwrap_or_default(),
                );
            }
        }
        default.clone()
    }

    pub(crate) fn is_modifiable(&self) -> bool {
        matches!(self.kind, Kind::LocaleModifier { .. })
    }

    /// `MappableAspectInterface::generate()`.
    pub(crate) fn generate(
        &self,
        environment: &Environment,
        value: &str,
    ) -> Result<Option<String>, Error> {
        match &self.kind {
            Kind::StaticValueMapper { .. } => {
                let map = self.value_map().unwrap_or_default();
                Ok(map
                    .iter()
                    .find(|(_, mapped)| mapped.as_str() == Some(value))
                    .map(|(key, _)| key.to_php_string()))
            }
            Kind::StaticRangeMapper { range } => {
                Ok(range.iter().find(|item| *item == value).cloned())
            }
            Kind::LocaleModifier { .. } => Ok(None),
            Kind::PersistedAliasMapper(mapper) => mapper.generate(environment, self, value),
            Kind::PersistedPatternMapper(mapper) => mapper.generate(environment, self, value),
        }
    }

    /// `MappableAspectInterface::resolve()`.
    pub(crate) fn resolve(
        &self,
        environment: &Environment,
        value: &str,
    ) -> Result<Option<String>, Error> {
        match &self.kind {
            Kind::StaticValueMapper { .. } => {
                let map = self.value_map().unwrap_or_default();
                Ok(map
                    .get(Key::from(value))
                    .filter(|mapped| !mapped.is_null())
                    .map(Value::to_php_string))
            }
            Kind::StaticRangeMapper { range } => {
                Ok(range.iter().find(|item| *item == value).cloned())
            }
            Kind::LocaleModifier { .. } => Ok(None),
            Kind::PersistedAliasMapper(mapper) => mapper.resolve(environment, self, value),
            Kind::PersistedPatternMapper(mapper) => mapper.resolve(environment, self, value),
        }
    }
}

/// `AspectFactory::createAspects()`: persisted mappers sorted last.
pub(crate) fn create_aspects(
    environment: &Environment,
    configuration: &Array,
    language: &SiteLanguage,
    site: &Site,
) -> Result<IndexMap<String, Rc<Aspect>>, Error> {
    const TYPES: [&str; 5] = [
        "LocaleModifier",
        "PersistedAliasMapper",
        "PersistedPatternMapper",
        "StaticRangeMapper",
        "StaticValueMapper",
    ];
    let mut aspects = Vec::new();
    for (name, settings) in configuration.iter() {
        let mut settings = settings.as_array().cloned().unwrap_or_default();
        let kind = settings
            .get("type")
            .map(Value::to_php_string)
            .unwrap_or_default();
        if kind.is_empty() || kind == "0" {
            return Err(invalid_argument(1538079481, "Aspect type cannot be empty"));
        }
        if !TYPES.contains(&kind.as_str()) {
            return Err(Error::new(
                "OutOfRangeException",
                1538079482,
                format!("No aspect found for {kind}"),
            ));
        }
        settings.remove("type");
        aspects.push((
            name.to_php_string(),
            Rc::new(Aspect::create(
                environment,
                &kind,
                settings,
                language,
                site,
            )?),
        ));
    }
    aspects.sort_by_key(|(_, aspect)| aspect.is_persisted());
    Ok(aspects.into_iter().collect())
}

/// `MappableProcessor`.
pub(crate) struct MappableProcessor;

impl MappableProcessor {
    fn mappers(route: &Route, attributes: &Array) -> IndexMap<String, Rc<Aspect>> {
        if attributes.is_empty() {
            return IndexMap::new();
        }
        let names: Vec<String> = attributes
            .keys()
            .filter_map(|key| key.as_str().map(str::to_string))
            .collect();
        if names.is_empty() {
            return IndexMap::new();
        }
        route.filter_aspects(Aspect::is_mappable, &names)
    }

    /// `resolve()`: `false` when a value cannot be resolved.
    pub fn resolve(
        environment: &Environment,
        route: &Route,
        attributes: &mut Array,
    ) -> Result<bool, Error> {
        let mappers = Self::mappers(route, attributes);
        if mappers.is_empty() {
            return Ok(true);
        }
        let mut values = Array::new();
        for (name, mapper) in &mappers {
            let input = attributes
                .get(name.as_str())
                .map(Value::to_php_string)
                .unwrap_or_default();
            let value = match mapper.resolve(environment, &input)? {
                Some(value) => Some(value),
                None => {
                    if !mapper.is_unresolved_value_aware() || !mapper.has_fallback_value() {
                        return Ok(false);
                    }
                    mapper.fallback_value()
                }
            };
            values.insert(name.as_str(), value.map_or(Value::Null, Value::String));
        }
        *attributes = crate::php::array_merge(attributes, &values);
        Ok(true)
    }

    /// `generate()`: `false` when a value cannot be mapped; `attributes` then stay as they are.
    pub fn generate(
        environment: &Environment,
        route: &Route,
        attributes: &mut Array,
    ) -> Result<bool, Error> {
        let mappers = Self::mappers(route, attributes);
        if mappers.is_empty() {
            return Ok(true);
        }
        let mut values = Array::new();
        for (name, mapper) in &mappers {
            let input = attributes
                .get(name.as_str())
                .map(Value::to_php_string)
                .unwrap_or_default();
            match mapper.generate(environment, &input)? {
                Some(value) => values.insert(name.as_str(), Value::String(value)),
                None => return Ok(false),
            }
        }
        *attributes = crate::php::array_merge(attributes, &values);
        Ok(true)
    }
}
