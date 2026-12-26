//! Replays the scenarios of `oracle/persistence.php` on the recorded databases and compares the
//! SQL, rows and objects of the queries, the results of the steps and the tables changed by
//! `persist_all()`. Also compares the data maps of the fixture models.
//!
//! Regenerate the fixture with
//! `Build/Scripts/rustFunctionalOracle.sh crates/extbase/oracle/PersistenceOracleTest.php`.

mod blog_example;
mod persistence_fixtures;

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::{Value as Json, json};
use typo3_core::{Environment, Tca};
use typo3_database::{Connection, Value as DbValue};
use typo3_datahandler::php::{from_db, from_json, md5};
use typo3_extbase::domain::Country;
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::persistence::{
    ColumnMap, Constraint, DataMap, DataMapper, LazyLoadingProxy, ObjectStorage, Operand, Query,
    QueryResult, Relation, SortDirection, Source, create_date,
};
use typo3_extbase::{Error, Extbase, HostServices, Registry, Result};
use typo3_fluid::{
    RenderingContext, StandardVariableProvider, TemplateView, VariableProvider, ViewHelperRegistry,
};
use typo3_fluid_typo3::RenderingContextFactory;
use typo3_fluid_typo3::context::{ApplicationType, NormalizedParams, Request};
use typo3_fluid_typo3::date::{PhpDateTime, strtotime};
use typo3_fluid_typo3::resource::FalProvider;
use typo3_page::{
    Context, DateTimeAspect, FallbackEntry, Globals, LanguageAspect, OverlayType, UserAspect,
    WorkspaceAspect,
};
use typo3_php::datetime::{DateTime, TimeZone};
use typo3_php::format::json_encode;
use typo3_php::{Array, Key, Value, compare};
use typo3_resource::Fal;

fn fixture() -> Json {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/persistence.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn language(aspect: &[Json]) -> LanguageAspect {
    LanguageAspect {
        id: aspect[0].as_i64().unwrap(),
        content_id: aspect[1].as_i64(),
        overlay_type: OverlayType::from_name(aspect[2].as_str().unwrap()).unwrap(),
        fallback_chain: aspect[3]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| FallbackEntry::Language(id.as_i64().unwrap()))
            .collect(),
    }
}

struct Files {
    connection: Rc<Connection>,
    tca: Rc<Tca>,
    environment: Environment,
    backend: bool,
}

impl FalProvider for Files {
    fn fal(&self) -> Fal<'_> {
        let mut fal = Fal::new(
            &self.connection,
            &self.tca,
            &self.environment,
            Default::default(),
            0,
        );
        fal.request = Some(typo3_resource::Request {
            application: if self.backend {
                typo3_resource::ApplicationType::Backend
            } else {
                typo3_resource::ApplicationType::Frontend
            },
            entry_script_url: String::new(),
            eid: false,
        });
        fal.user = self.backend.then(|| typo3_resource::User {
            uid: 1,
            admin: true,
            ..Default::default()
        });
        fal
    }
}

struct Host {
    connection: Rc<Connection>,
    tca: Rc<Tca>,
    context: RefCell<Context>,
    classes: Array,
    features: Array,
    time: i64,
    user: (String, i64),
    application: ApplicationType,
    cache_tags: RefCell<Vec<String>>,
}

impl HostServices for Host {
    fn connection(&self) -> Rc<Connection> {
        self.connection.clone()
    }
    fn tca(&self) -> Rc<Tca> {
        self.tca.clone()
    }
    fn context(&self) -> Context {
        self.context.borrow().clone()
    }
    fn globals(&self) -> Globals {
        Globals {
            sim_exec_time: self.time,
            sim_access_time: self.time - self.time % 60,
            enable_mount_pids: true,
            hide_pages_if_not_translated_by_default: false,
        }
    }
    fn configuration_variables(&self) -> Array {
        let system: Array = [("features", self.features.clone())].into_iter().collect();
        [("SYS", system)].into_iter().collect()
    }
    fn persistence_classes(&self) -> Array {
        self.classes.clone()
    }
    fn typoscript_setup(&self) -> Result<Rc<Array>> {
        unimplemented!()
    }
    fn request(&self) -> Request {
        Request {
            application_type: self.application,
            uri: String::new(),
            query_params: Array::new(),
            parsed_body: None,
            normalized_params: NormalizedParams::default(),
            site: None,
            language: None,
            page_id: None,
            page_arguments: Array::new(),
            route: None,
            module: None,
            typoscript: None,
        }
    }
    fn fluid(&self) -> Rc<RenderingContextFactory> {
        unimplemented!()
    }
    fn frontend_user_id(&self) -> i64 {
        if self.user.0 == "frontend" {
            self.user.1
        } else {
            0
        }
    }
    fn backend_user_id(&self) -> i64 {
        if self.user.0 == "backend" {
            self.user.1
        } else {
            0
        }
    }
    fn add_cache_tag(&self, tag: &str, _: Option<(&str, &Array)>) -> Result<()> {
        self.cache_tags.borrow_mut().push(tag.to_owned());
        Ok(())
    }
    fn files(&self) -> Result<Rc<dyn FalProvider>> {
        Ok(Rc::new(Files {
            connection: self.connection.clone(),
            tca: self.tca.clone(),
            environment: Environment {
                project_path: "/instance".into(),
                public_path: "/instance".into(),
                mounts: Vec::new(),
                mtimes: Default::default(),
            },
            backend: self.application == ApplicationType::Backend,
        }))
    }
    fn now(&self) -> i64 {
        self.time
    }
    fn exec_time(&self) -> i64 {
        self.time
    }
    fn timezone(&self) -> TimeZone {
        TimeZone::Utc
    }
}

fn array(json: &Json) -> Array {
    match from_json(json) {
        Value::Array(array) => array,
        _ => Array::new(),
    }
}

fn registry() -> Rc<Registry> {
    Registry::new([
        blog_example::extension(),
        persistence_fixtures::parent_child_translation(),
        persistence_fixtures::test_data_mapper(),
        persistence_fixtures::test_startingpoint(),
        persistence_fixtures::test_json_fields(),
        persistence_fixtures::mapper_fixtures(),
    ])
}

/// The TCA with the changes of a scenario.
fn tca(fixture: &Json, changes: &Json) -> Rc<Tca> {
    let mut tca = fixture["tca"].clone();
    for change in changes.as_array().into_iter().flatten() {
        let mut target = &mut tca;
        for key in change[0].as_array().unwrap() {
            if !target.is_object() {
                *target = json!({});
            }
            target = &mut target[key.as_str().unwrap()];
        }
        *target = change[1].clone();
    }
    let Json::Object(tables) = tca else { panic!() };
    Rc::new(Tca::new(tables))
}

fn database(fixture: &Json, hash: &str) -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    for sql in fixture["schema"].as_array().unwrap() {
        connection.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    connection.execute_batch("BEGIN").unwrap();
    let tables = fixture["databases"][hash].as_object();
    for (table, content) in tables.into_iter().flatten() {
        let columns = content["columns"].as_array().unwrap();
        for row in content["rows"].as_array().unwrap() {
            let row = columns
                .iter()
                .zip(row.as_array().unwrap())
                .map(|(column, value)| (column.as_str().unwrap().to_owned(), db_value(value)))
                .collect();
            connection.insert(table, &row).unwrap();
        }
    }
    connection.execute_batch("COMMIT").unwrap();
    connection
}

fn db_value(value: &Json) -> DbValue {
    match value {
        Json::Null => DbValue::Null,
        Json::Number(number) => match number.as_i64() {
            Some(int) => DbValue::Int(int),
            None => DbValue::Float(number.as_f64().unwrap()),
        },
        value => DbValue::Text(value.as_str().unwrap().to_owned()),
    }
}

fn host(fixture: &Json, scenario: &Json) -> Host {
    let ints = |list: &Json| -> Vec<i64> {
        let list = list.as_array().unwrap().iter();
        list.map(|id| id.as_i64().unwrap()).collect()
    };
    let time = fixture["time"].as_i64().unwrap();
    Host {
        connection: Rc::new(database(fixture, scenario["database"].as_str().unwrap())),
        tca: tca(fixture, &scenario["tca"]),
        context: RefCell::new(Context {
            date: DateTimeAspect { timestamp: time },
            workspace: WorkspaceAspect {
                id: scenario["workspace"].as_i64().unwrap(),
            },
            language: language(scenario["language"].as_array().unwrap()),
            frontend_user: UserAspect {
                group_ids: ints(&scenario["groups"]),
            },
            ..Context::default()
        }),
        classes: array(&fixture["classes"]),
        features: array(&scenario["features"]),
        time,
        user: (
            scenario["user"][0].as_str().unwrap().to_owned(),
            scenario["user"][1].as_i64().unwrap(),
        ),
        application: if scenario["application"] == "backend" {
            ApplicationType::Backend
        } else {
            ApplicationType::Frontend
        },
        cache_tags: RefCell::default(),
    }
}

// Data maps

fn dump_column_map(column: &ColumnMap) -> Json {
    let relation = match column.type_of_relation {
        Relation::None => "NONE",
        Relation::HasOne => "HAS_ONE",
        Relation::HasMany => "HAS_MANY",
        Relation::HasAndBelongsToMany => "HAS_AND_BELONGS_TO_MANY",
    };
    let match_fields: Vec<Json> = column
        .relation_table_match_fields
        .iter()
        .map(|(key, value)| json!([plain(&key.to_value()), plain(value)]))
        .collect();
    json!({
        "type": column.column_type,
        "typeOfRelation": relation,
        "columnName": column.column_name,
        "dateTimeFormat": column.date_time_format,
        "dateTimeStorageFormat": column.date_time_storage_format,
        "childTableName": column.child_table_name,
        "relationTableName": column.relation_table_name,
        "relationTableMatchFields": match_fields,
        "parentKeyFieldName": column.parent_key_field_name,
        "parentTableFieldName": column.parent_table_field_name,
        "childKeyFieldName": column.child_key_field_name,
        "childSortByFieldName": column.child_sort_by_field_name,
        "childTableDefaultSortings": column.child_table_default_sortings,
        "isNullable": column.is_nullable,
    })
}

/// Match fields as pairs: PHP encodes an empty array as list.
fn expected_column_map(column: &Json) -> Json {
    let mut column = column.clone();
    let fields = array(&column["relationTableMatchFields"]);
    column["relationTableMatchFields"] = fields
        .iter()
        .map(|(key, value)| json!([plain(&key.to_value()), plain(value)]))
        .collect();
    column
}

fn dump_data_map(data_map: &DataMap) -> Json {
    let columns: serde_json::Map<String, Json> = data_map
        .column_maps
        .iter()
        .map(|(property, column)| (property.clone(), dump_column_map(column)))
        .collect();
    json!({
        "className": data_map.class_name,
        "tableName": data_map.table_name,
        "recordType": data_map.record_type,
        "subclasses": data_map.subclasses,
        "columnMaps": columns,
        "languageIdColumnName": data_map.language_id_column_name,
        "translationOriginColumnName": data_map.translation_origin_column_name,
        "translationOriginDiffSourceName": data_map.translation_origin_diff_source_name,
        "modificationDateColumnName": data_map.modification_date_column_name,
        "creationDateColumnName": data_map.creation_date_column_name,
        "deletedFlagColumnName": data_map.deleted_flag_column_name,
        "disabledFlagColumnName": data_map.disabled_flag_column_name,
        "startTimeColumnName": data_map.start_time_column_name,
        "endTimeColumnName": data_map.end_time_column_name,
        "frontendUserGroupColumnName": data_map.frontend_user_group_column_name,
        "recordTypeColumnName": data_map.record_type_column_name,
        "rootLevel": data_map.root_level,
    })
}

fn any_scenario(fixture: &Json) -> &Json {
    let mut scenarios = fixture["scenarios"].as_object().unwrap().values();
    scenarios.next().unwrap()
}

#[test]
fn data_maps_match() {
    let fixture = fixture();
    let host = host(&fixture, any_scenario(&fixture));
    let extbase = Extbase::new(registry(), Rc::new(host));
    let data_maps = fixture["dataMaps"].as_object().unwrap();
    assert_eq!(data_maps.len(), 28);
    for (class, expected) in data_maps {
        let data_map = extbase.persistence_manager().build_data_map(class).unwrap();
        let mut expected = expected.clone();
        let columns: serde_json::Map<String, Json> = expected["columnMaps"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(property, column)| (property.clone(), expected_column_map(column)))
            .collect();
        expected["columnMaps"] = columns.into();
        assert_eq!(dump_data_map(&data_map), expected, "{class}");
    }
}

#[test]
fn column_maps_match() {
    let fixture = fixture();
    let column_maps = fixture["columnMaps"].as_object().unwrap();
    assert_eq!(column_maps.len(), 29);
    for (name, case) in column_maps {
        let class = persistence_fixtures::COLUMN_MAP_FIXTURE;
        let mut columns = serde_json::Map::new();
        columns.insert(
            case["column"].as_str().unwrap().to_owned(),
            case["configuration"].clone(),
        );
        let table = json!({"ctrl": {}, "columns": columns});
        let mut host = host(&fixture, any_scenario(&fixture));
        host.tca = Rc::new(Tca::new(
            [("virtual".to_owned(), table)].into_iter().collect(),
        ));
        host.classes = array(&json!({class: {"tableName": "virtual"}}));
        let extbase = Extbase::new(registry(), Rc::new(host));
        let data_map = extbase.persistence_manager().build_data_map(class).unwrap();
        let property = case["property"].as_str().unwrap();
        let actual = dump_column_map(data_map.column_map(property).unwrap());
        assert_eq!(actual, expected_column_map(&case["result"]), "{name}");
    }
}

// Scenarios

fn plain(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(value) => json!(value),
        Value::Int(value) => json!(value),
        Value::Float(value) => json!({"float": typo3_php::php::float_to_string(*value)}),
        Value::String(value) => json!(String::from_utf8_lossy(value)),
        value => panic!("{value:?} is no scalar"),
    }
}

/// `new $class($time)` for the notations of the scenarios.
fn date(time: &str) -> DateTime {
    let zone = match time.get(19..) {
        _ if time.starts_with('@') => TimeZone::Offset(0),
        None | Some("") => TimeZone::Utc,
        Some("Z") => TimeZone::Offset(0),
        Some(offset) => TimeZone::parse(offset).unwrap(),
    };
    DateTime::new(strtotime(time, 0).unwrap(), zone)
}

struct Scenario {
    extbase: Rc<Extbase>,
    host: Rc<Host>,
    variables: IndexMap<String, Value>,
    snapshot: IndexMap<String, Json>,
    scopes: Vec<String>,
}

impl Scenario {
    fn new(fixture: &Json, scenario: &Json) -> Self {
        let host = Rc::new(host(fixture, scenario));
        let extbase = Extbase::new(registry(), host.clone());
        extbase
            .persistence_manager()
            .use_framework_configuration(array(&json!({"persistence": scenario["persistence"]})));
        let mut scenario = Self {
            extbase,
            host,
            variables: IndexMap::new(),
            snapshot: IndexMap::new(),
            scopes: Vec::new(),
        };
        scenario.snapshot = scenario.take_snapshot();
        scenario
    }

    fn take_snapshot(&mut self) -> IndexMap<String, Json> {
        let connection = &self.host.connection;
        let tables = connection
            .fetch_all(
                "SELECT name FROM sqlite_master WHERE type = 'table' \
                 AND name NOT LIKE 'sqlite%' ORDER BY name",
                &[],
            )
            .unwrap();
        let mut snapshot = IndexMap::new();
        for table in tables {
            let table = table["name"].as_string();
            let rows = connection
                .fetch_all(&format!("SELECT * FROM \"{table}\" ORDER BY rowid"), &[])
                .unwrap();
            let columns: Vec<String> = rows
                .first()
                .map(|row| row.keys().cloned().collect())
                .unwrap_or_default();
            let rows: Vec<Vec<Json>> = rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|(column, value)| match value {
                            DbValue::Text(id) if column == "correlation_id" => {
                                json!(number_scope(&mut self.scopes, id))
                            }
                            DbValue::Float(value) => json!(value),
                            value => plain(&from_db(value)),
                        })
                        .collect()
                })
                .collect();
            snapshot.insert(table, json!({"columns": columns, "rows": rows}));
        }
        snapshot
    }

    fn argument(&self, argument: &Json) -> Value {
        match argument {
            Json::Array(items) => Value::Array(items.iter().map(|i| self.argument(i)).collect()),
            Json::Object(object) => {
                if let Some(name) = object.get("ref") {
                    return self.variables[name.as_str().unwrap()].clone();
                }
                if let Some(time) = object.get("date") {
                    let class = object["class"].as_str().unwrap();
                    return create_date(&self.extbase, class, date(time.as_str().unwrap()));
                }
                if let Some(value) = object.get("value") {
                    return persistence_fixtures::json_value(&from_json(value)).unwrap();
                }
                let (class, case) = object["enum"].as_str().unwrap().split_once("::").unwrap();
                let cases = self.extbase.registry().enumeration(class).unwrap();
                cases.case(case).unwrap()
            }
            scalar => from_json(scalar),
        }
    }

    fn arguments(&self, arguments: &Json) -> Vec<Value> {
        let list = arguments.as_array().into_iter().flatten();
        list.map(|argument| self.argument(argument)).collect()
    }

    fn object(&self, name: &str) -> Result<Rc<DomainObject>> {
        let object = self.variables.get(name).and_then(DomainObject::from_value);
        object.ok_or_else(|| Error::new("Error", 0, "no domain object"))
    }

    fn php_object(&self, name: &str) -> Result<Rc<dyn typo3_php::Object>> {
        match self.variables.get(name) {
            Some(Value::Object(object)) => Ok(object.clone()),
            _ => Err(Error::new("Error", 0, "no object")),
        }
    }

    fn all(&self) -> Array {
        let variables = self.variables.iter();
        variables
            .map(|(name, value)| (Key::from(name.as_str()), value.clone()))
            .collect()
    }

    fn store(&mut self, name: &str, value: Value) -> Json {
        self.variables.shift_remove(name);
        let dumped = self.dump(&value);
        self.variables.insert(name.to_owned(), value);
        dumped
    }

    fn store_object(&mut self, name: &str, object: Option<Rc<DomainObject>>) -> Json {
        let value = object.map_or(Value::Null, |object| object.to_value());
        self.store(name, value)
    }

    fn dump(&self, value: &Value) -> Json {
        let object = match value {
            Value::Array(array) => {
                let entries = array
                    .iter()
                    .map(|(key, value)| json!([plain(&key.to_value()), self.dump(value)]));
                return json!({"array": entries.collect::<Vec<_>>()});
            }
            Value::Object(object) => object,
            scalar => return plain(scalar),
        };
        let mut variables = self.variables.iter();
        if let Some((name, _)) = variables.find(|(_, held)| compare::identical(held, value)) {
            return json!({"is": name});
        }
        let class = object.class_name();
        if object.instance_of("UnitEnum") {
            let name = object.property("name").unwrap();
            return json!({"enum": format!("{class}::{}", name.as_str().unwrap())});
        }
        let any = object.as_any();
        if let Some(date) = any.and_then(|o| o.downcast_ref::<PhpDateTime>()) {
            let date = date.get().format(b"Y-m-d\\TH:i:sP");
            return json!({"class": class, "date": String::from_utf8(date).unwrap()});
        }
        if any.is_some_and(|o| o.is::<Country>()) {
            let call = |method| plain(&object.call_method(method, Vec::new()).unwrap());
            return json!({"country": [
                call("getAlpha2IsoCode"), call("getName"), call("getOfficialName"),
            ]});
        }
        if let Some(proxy) = LazyLoadingProxy::from_value(value) {
            return json!({"proxy": proxy.type_and_uid_string().unwrap()});
        }
        if let Some(storage) = ObjectStorage::from_value(value) {
            if !storage.is_initialized() {
                return json!({"lazy": class});
            }
            let items = storage.to_vec().unwrap();
            let items: Vec<Json> = items.iter().map(|item| self.dump(item)).collect();
            return json!({"class": class, "dirty": storage.is_dirty(), "items": items});
        }
        if let Some(object) = DomainObject::from_value(value) {
            let localized = plain(&object.get_property("_localizedUid"));
            return json!({"class": class, "uid": object.uid(), "localized": localized});
        }
        let mut dumped = json!({"class": class});
        if let Some(string) = object.to_php_string() {
            dumped["string"] = json!(String::from_utf8(string).unwrap());
        }
        dumped
    }

    fn dump_object(&self, object: &DomainObject, depth: i64) -> Result<Json> {
        let mut properties = serde_json::Map::new();
        for (name, value) in object.get_properties().iter() {
            let mut value = value.clone();
            if depth > 1 {
                value = LazyLoadingProxy::resolve(value)?;
            }
            let dumped = if let Some(related) = DomainObject::from_value(&value)
                && depth > 1
            {
                self.dump_object(&related, depth - 1)?
            } else if let Some(storage) = ObjectStorage::from_value(&value)
                && depth > 1
            {
                let mut items = Vec::new();
                for item in storage.to_vec()? {
                    let item = DomainObject::from_value(&item).unwrap();
                    items.push(self.dump_object(&item, depth - 1)?);
                }
                items.into()
            } else {
                self.dump(&value)
            };
            let name = plain(&name.to_value());
            properties.insert(name.as_str().unwrap().to_owned(), dumped);
        }
        for name in ["_localizedUid", "_languageUid", "_versionedUid"] {
            properties.insert(name.to_owned(), plain(&object.get_property(name)));
        }
        let class = object.schema().class_name();
        Ok(json!({"class": class, "properties": properties}))
    }

    fn objects(&self, result: &QueryResult, depth: i64) -> Result<Json> {
        let objects = result.to_vec()?;
        let objects = objects.iter().map(|object| match depth {
            0 => Ok(self.dump(&object.to_value())),
            depth => self.dump_object(object, depth),
        });
        Ok(objects.collect::<Result<Vec<_>>>()?.into())
    }

    // Queries

    fn constraint(&self, query: &Query, constraint: &Json) -> Result<Constraint> {
        let list = constraint.as_array().unwrap();
        let property = || list[1].as_str().unwrap();
        let operand = |index: usize| self.argument(&list[index]);
        let nested = || -> Result<Vec<Constraint>> {
            list[1..]
                .iter()
                .map(|c| self.constraint(query, c))
                .collect()
        };
        match list[0].as_str().unwrap() {
            "and" => query.logical_and(nested()?),
            "or" => query.logical_or(nested()?),
            "not" => query.logical_not(nested()?.remove(0)),
            "equals" if list.get(3) == Some(&json!(false)) => {
                query.equals_ignoring_case(property(), list[2].as_str().unwrap())
            }
            "equals" => query.equals(property(), operand(2)),
            "like" => query.like(property(), list[2].as_str().unwrap()),
            "contains" => query.contains(property(), operand(2)),
            "in" => {
                let values = match operand(2) {
                    Value::Array(values) => values.values().cloned().collect(),
                    Value::Object(object) => {
                        let items = object.iterate().unwrap();
                        items.into_iter().map(|(_, item)| item).collect()
                    }
                    _ => panic!("in() without list"),
                };
                query.is_in(property(), values)
            }
            "lessThan" => query.less_than(property(), operand(2)),
            "lessThanOrEqual" => query.less_than_or_equal(property(), operand(2)),
            "greaterThan" => query.greater_than(property(), operand(2)),
            "greaterThanOrEqual" => query.greater_than_or_equal(property(), operand(2)),
            "between" => query.between(property(), operand(2), operand(3)),
            operator => panic!("unknown operator {operator}"),
        }
    }

    fn query(&self, class: &str, spec: &Json) -> Result<Query> {
        let manager = self.extbase.persistence_manager();
        let mut query = if class.contains("\\Repository\\") {
            manager.repository(class)?.create_query()?
        } else {
            manager.create_query_for_type(class)?
        };
        let settings = &mut query.settings;
        for (name, value) in spec["settings"].as_object().into_iter().flatten() {
            let flag = value.as_bool().unwrap_or_default();
            match name.as_str() {
                "language" => settings.language_aspect = language(value.as_array().unwrap()),
                "respectStoragePage" => settings.respect_storage_page = flag,
                "ignoreEnableFields" => settings.ignore_enable_fields = flag,
                "includeDeleted" => settings.include_deleted = flag,
                "respectSysLanguage" => settings.respect_sys_language = flag,
                "storagePageIds" => {
                    let ids = value.as_array().unwrap().iter();
                    settings.storage_page_ids = ids.map(|id| id.as_i64().unwrap()).collect();
                }
                "enableFieldsToBeIgnored" => {
                    let fields = value.as_array().unwrap().iter();
                    settings.enable_fields_to_be_ignored = fields
                        .map(|field| field.as_str().unwrap().to_owned())
                        .collect();
                }
                name => panic!("unknown setting {name}"),
            }
        }
        if let Some(join) = spec["join"].as_array() {
            let text = |index: usize| join[index].as_str().unwrap().to_owned();
            query = query.set_source(Source::Join {
                table: text(0),
                property: text(1),
                class: text(2),
                class_table: text(3),
            });
        }
        if let Some(orderings) = spec["orderings"].as_array() {
            query = query.set_orderings(orderings.iter().map(ordering));
        }
        if !spec["matching"].is_null() {
            let constraint = self.constraint(&query, &spec["matching"])?;
            query = query.matching(constraint);
        }
        if let Some(statement) = spec["statement"].as_array() {
            query = query.statement(statement[0].as_str().unwrap(), array(&statement[1]));
        }
        if let Some(limit) = spec["limit"].as_i64() {
            query = query.set_limit(limit)?;
        }
        if let Some(offset) = spec["offset"].as_i64() {
            query = query.set_offset(offset)?;
        }
        Ok(query)
    }

    fn run_query(&self, query: &Query, spec: &Json) -> Json {
        let mut results = serde_json::Map::new();
        if spec["statement"].is_null() {
            let sql = query.sql().map(|(sql, parameters)| {
                let parameters: serde_json::Map<String, Json> = parameters
                    .iter()
                    .map(|(name, value)| {
                        let name = plain(&name.to_value());
                        (name.as_str().unwrap().to_owned(), plain(value))
                    })
                    .collect();
                json!([normalize_sql(&sql), parameters])
            });
            results.insert("sql".into(), outcome(sql));
        }
        let rows = query.execute_raw().map(|rows| {
            rows.iter()
                .map(|row| {
                    let field = |name: &str| row.get(&name.into()).map_or(Json::Null, plain);
                    let row: Array = row
                        .iter()
                        .filter(|(name, _)| **name != Key::from("_TRANSLATION_SOURCE"))
                        .map(|(name, value)| (name.clone(), value.clone()))
                        .collect();
                    let hash = md5(&json_encode(&row.into(), 0).unwrap());
                    json!([field("uid"), field("_LOCALIZED_UID"), hash])
                })
                .collect::<Json>()
        });
        results.insert("rows".into(), outcome(rows));
        let result = || query.clone().execute().unwrap();
        let count = result().len().map(|count| json!(count));
        results.insert("count".into(), outcome(count));
        let first = result()
            .first()
            .map(|first| first.map_or(Json::Null, |object| self.dump(&object.to_value())));
        results.insert("first".into(), outcome(first));
        let depth = spec["dump"].as_i64().unwrap_or(0);
        results.insert("objects".into(), outcome(self.objects(&result(), depth)));
        results.into()
    }

    fn step(&mut self, step: &Json) -> Result<Json> {
        let extbase = self.extbase.clone();
        let manager = extbase.persistence_manager();
        let text = |index: usize| step[index].as_str().unwrap_or_default().to_owned();
        let name = text(1);
        Ok(match text(0).as_str() {
            "new" => {
                let class = text(2);
                let value = if class.ends_with("\\Persistence\\ObjectStorage") {
                    ObjectStorage::new().to_value()
                } else {
                    extbase.create(&class, self.arguments(&step[3]))?.to_value()
                };
                self.variables.insert(name, value);
                Json::Null
            }
            "clone" => {
                let clone = self.php_object(&text(2))?.php_clone().unwrap();
                self.variables.insert(name, clone);
                Json::Null
            }
            "item" => {
                let storage = ObjectStorage::from_value(&self.variables[&text(2)]).unwrap();
                let item = storage.get(step[3].as_u64().unwrap() as usize)?;
                self.store(&name, item)
            }
            "call" => {
                let arguments = self.arguments(&step[3]);
                let result = self.php_object(&name)?.call_method(&text(2), arguments)?;
                match step[4].as_str() {
                    Some(variable) => self.store(variable, result),
                    None => self.dump(&result),
                }
            }
            "count" => {
                let count = self.php_object(&name)?.count();
                self.reported(count)?.into()
            }
            "iterate" => {
                let items = self.php_object(&name)?.iterate();
                let items = self.reported(items)?;
                items.iter().map(|(_, item)| self.dump(item)).collect()
            }
            "path" => {
                let provider = StandardVariableProvider::new(self.all().into());
                self.dump(&provider.get_by_path(name.as_bytes())?)
            }
            "render" => {
                let context = RenderingContext::new(ViewHelperRegistry::standalone());
                context.template_paths().set_template_source(name);
                let view = TemplateView::new(Some(context));
                view.assign_multiple(&self.all())?;
                self.dump(&view.render(None)?)
            }
            "dump" if self.variables.get(&name).is_some_and(Value::is_null) => Json::Null,
            "dump" => self.dump_object(&*self.object(&name)?, step[2].as_i64().unwrap())?,
            "find" => {
                let object = manager
                    .repository(&text(2))?
                    .find_by_uid(step[3].as_i64().unwrap())?;
                self.store_object(&name, object)
            }
            "findAll" => {
                let result = manager.repository(&text(2))?.find_all()?;
                self.store(&name, result.to_value()?)
            }
            "findBy" => {
                let criteria = self.criteria(&step[3]);
                let result = manager.repository(&text(2))?.find_by(
                    &criteria,
                    &order_by(&step[4]),
                    step[5].as_u64(),
                    step[6].as_u64(),
                )?;
                self.variables.insert(name, result.to_value()?);
                self.objects(&result, 0)?
            }
            "findOneBy" => {
                let criteria = self.criteria(&step[3]);
                let object = manager
                    .repository(&text(2))?
                    .find_one_by(&criteria, &order_by(&step[4]))?;
                self.store_object(&name, object)
            }
            "countBy" => json!(manager.repository(&name)?.count(&self.criteria(&step[2]))?),
            "byIdentifier" => {
                let identifier = plain(&self.argument(&step[3]));
                let identifier = identifier
                    .as_str()
                    .map_or_else(|| identifier.to_string(), str::to_owned);
                let object = manager.get_object_by_identifier(&identifier, &text(2))?;
                self.store_object(&name, object)
            }
            "identifier" => {
                let identifier = manager.get_identifier_by_value(&self.variables[&name])?;
                match step[2].as_str() {
                    Some(variable) => self.store(variable, identifier.into()),
                    None => json!(identifier),
                }
            }
            "isNew" => json!(manager.is_new_object(&self.object(&name)?)?),
            operation @ ("add" | "update" | "remove") => {
                let object = self.object(&name)?;
                match (operation, step[2].as_str()) {
                    ("add", Some(class)) => manager.repository(class)?.add(&object),
                    ("update", Some(class)) => manager.repository(class)?.update(&object),
                    ("remove", Some(class)) => manager.repository(class)?.remove(&object),
                    ("add", None) => manager.add(&object),
                    ("update", None) => manager.update(&object),
                    _ => manager.remove(&object),
                }?;
                Json::Null
            }
            "persist" => {
                let result = manager.persist_all();
                let snapshot = self.take_snapshot();
                let before = std::mem::replace(&mut self.snapshot, snapshot);
                result?;
                let changed: serde_json::Map<String, Json> = self
                    .snapshot
                    .iter()
                    .filter(|(table, rows)| before[*table] != **rows)
                    .map(|(table, rows)| (table.clone(), rows.clone()))
                    .collect();
                if changed.is_empty() {
                    json!([])
                } else {
                    changed.into()
                }
            }
            "clear" => {
                manager.clear_state()?;
                Json::Null
            }
            "language" => {
                self.host.context.borrow_mut().language = language(&step.as_array().unwrap()[1..]);
                Json::Null
            }
            "map" => {
                let rows: Vec<Array> = step[3].as_array().unwrap().iter().map(array).collect();
                let mapper = DataMapper::new(&extbase, None);
                let object = mapper.map(&text(2), &rows)?.remove(0);
                self.store_object(&name, Some(object))
            }
            "plain" => {
                let data_map = match step[2].as_str() {
                    Some(class) => Some(manager.build_data_map(class)?),
                    None => None,
                };
                let column = data_map
                    .as_ref()
                    .and_then(|data_map| data_map.column_map(step[3].as_str().unwrap()));
                let mapper = DataMapper::new(&extbase, None);
                plain(&mapper.plain_value(&self.argument(&step[1]), column)?)
            }
            "result" => {
                let result = self.query(&text(2), &step[3])?.execute()?;
                self.store(&name, result.to_value()?)
            }
            "query" => {
                let query = self.query(&name, &step[2])?;
                self.run_query(&query, &step[2])
            }
            operation => panic!("unknown step {operation}"),
        })
    }

    /// Errors PHP throws from `count()` and `foreach` are parked by the port.
    fn reported<T>(&self, value: Option<T>) -> Result<T> {
        value.ok_or_else(|| self.extbase.take_reported_error().unwrap())
    }

    fn criteria<'j>(&self, criteria: &'j Json) -> Vec<(&'j str, Value)> {
        let criteria = criteria.as_object().into_iter().flatten();
        criteria
            .map(|(name, value)| (name.as_str(), self.argument(value)))
            .collect()
    }
}

fn direction(direction: &Json) -> SortDirection {
    if direction == "DESC" {
        SortDirection::Descending
    } else {
        SortDirection::Ascending
    }
}

fn order_by(orderings: &Json) -> Vec<(&str, SortDirection)> {
    let orderings = orderings.as_object().into_iter().flatten();
    orderings
        .map(|(name, order)| (name.as_str(), direction(order)))
        .collect()
}

fn ordering(ordering: &Json) -> (Operand, SortDirection) {
    fn operand(spec: &Json) -> Operand {
        let Some(list) = spec.as_array() else {
            return spec.as_str().unwrap().into();
        };
        let mut operands: Vec<Operand> = list[1..].iter().map(operand).collect();
        match list[0].as_str().unwrap() {
            "concat" => Operand::Concat(operands),
            "coalesce" => Operand::Coalesce(operands),
            "trim" => Operand::Trim(Box::new(operands.remove(0))),
            function => panic!("unknown function {function}"),
        }
    }
    (operand(&ordering[0]), direction(&ordering[1]))
}

/// The random scopes of the history by their first appearance.
fn number_scope(scopes: &mut Vec<String>, id: &str) -> String {
    let Some((scope, subject)) = id
        .strip_prefix("0400$")
        .and_then(|rest| Some((rest.get(..32)?, rest.get(33..)?)))
    else {
        return id.to_owned();
    };
    if !scopes.iter().any(|known| known == scope) {
        scopes.push(scope.to_owned());
    }
    let number = scopes.iter().position(|known| known == scope).unwrap();
    format!("0400${number}:{subject}")
}

/// Without the parentheses around the conditions of a WHERE clause: Doctrine omits them.
fn normalize_sql(sql: &str) -> String {
    let mut normalized = String::new();
    let mut rest = sql;
    while let Some(position) = rest.find(" WHERE ((") {
        let start = position + " WHERE ".len();
        let mut depth = 0;
        let end = rest[start..].find(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0
        });
        let end = start + end.unwrap();
        let (group, after) = (&rest[start..end], &rest[end + 1..]);
        normalized.push_str(&rest[..start]);
        if after.starts_with(" AND ") || after.starts_with(" OR ") {
            normalized.push_str(&normalize_sql(group));
            normalized.push(')');
        } else {
            normalized.push_str(&normalize_sql(&group[1..]));
        }
        rest = after;
    }
    normalized + rest
}

fn outcome(result: Result<Json>) -> Json {
    match result {
        Ok(result) => json!({"result": result}),
        Err(Error::Exception(e)) => {
            // The messages come from the drivers.
            let message = if e.class.ends_with("SqlErrorException") {
                String::new()
            } else {
                e.message
            };
            json!({"exception": [e.class, e.code, message]})
        }
        Err(Error::Unsupported(what)) => json!({"unsupported": what}),
    }
}

fn without_driver_messages(json: &mut Json) {
    match json {
        Json::Object(object) => {
            if let Some(Json::Array(exception)) = object.get_mut("exception")
                && exception[0]
                    .as_str()
                    .unwrap()
                    .ends_with("SqlErrorException")
            {
                exception[2] = json!("");
            }
            object.values_mut().for_each(without_driver_messages);
        }
        Json::Array(list) => list.iter_mut().for_each(without_driver_messages),
        _ => {}
    }
}

/// The first place two values differ at.
fn difference(expected: &Json, actual: &Json, path: &str) -> Option<String> {
    match (expected, actual) {
        (Json::Object(a), Json::Object(b)) if a.keys().eq(b.keys()) => a
            .iter()
            .find_map(|(key, value)| difference(value, &b[key], &format!("{path}.{key}"))),
        (Json::Array(a), Json::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .enumerate()
            .find_map(|(index, (a, b))| difference(a, b, &format!("{path}.{index}"))),
        // PHP encodes empty arrays as list.
        (Json::Array(a), Json::Object(b)) | (Json::Object(b), Json::Array(a))
            if a.is_empty() && b.is_empty() =>
        {
            None
        }
        _ if expected == actual => None,
        _ => {
            let (a, b) = (expected.to_string(), actual.to_string());
            let same = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
            let short = |text: &str| -> String {
                let context = same.saturating_sub(100);
                text.chars().skip(context).take(400).collect()
            };
            Some(format!(
                "{path}\n  expected {}\n  actual   {}",
                short(&a),
                short(&b)
            ))
        }
    }
}

#[test]
fn scenarios_match() {
    let fixture = fixture();
    let only = std::env::var("SCENARIO").unwrap_or_default();
    let mut failures = IndexMap::new();
    let (mut count, mut differing) = (0, 0);
    for (name, recorded) in fixture["scenarios"].as_object().unwrap() {
        // See workspaces_are_unsupported().
        if name == "workspaces" || !name.contains(&only) {
            continue;
        }
        let mut scenario = Scenario::new(&fixture, recorded);
        for (index, step) in recorded["steps"].as_array().unwrap().iter().enumerate() {
            count += 1;
            let mut expected = step.clone();
            let step = expected
                .as_object_mut()
                .unwrap()
                .shift_remove("step")
                .unwrap();
            without_driver_messages(&mut expected);
            if let Some(Json::String(sql)) = expected.pointer_mut("/result/sql/result/0") {
                *sql = normalize_sql(sql);
            }
            let mut actual = outcome(scenario.step(&step));
            actual["cacheTags"] = json!(scenario.host.cache_tags.take());
            let reported = scenario.extbase.take_reported_error();
            let difference = difference(&expected, &actual, "")
                .or_else(|| reported.map(|error| format!("reported {error}")));
            if let Some(difference) = difference {
                differing += 1;
                // The first difference of a scenario usually causes the others.
                failures
                    .entry(name)
                    .or_insert_with(|| format!("{name} #{index} {step}: {difference}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{differing} of {count} steps differ:\n{}",
        failures.into_values().collect::<Vec<_>>().join("\n")
    );
    if only.is_empty() {
        assert_eq!(count, 3316);
    }
}

#[test]
fn workspaces_are_unsupported() {
    let fixture = fixture();
    let recorded = &fixture["scenarios"]["workspaces"];
    let mut scenario = Scenario::new(&fixture, recorded);
    let mut step = |step: Json| outcome(scenario.step(&step));
    let repository = "TYPO3Tests\\BlogExample\\Domain\\Repository\\BlogRepository";
    let expected = json!({"unsupported": "Extbase persistence in the workspace 1"});
    let results = step(json!(["query", repository, {}]));
    for part in ["sql", "rows", "count", "first", "objects"] {
        assert_eq!(results["result"][part], expected, "{part}");
    }
    assert_eq!(step(json!(["find", "blog", repository, 1])), expected);
    let class = "TYPO3Tests\\BlogExample\\Domain\\Model\\Blog";
    step(json!(["new", "blog", class]));
    step(json!(["add", "blog"]));
    assert_eq!(step(json!(["persist"])), expected);
}

/// Models that refer to each other are freed with the request, also those `clear_state()` forgot.
#[test]
fn objects_end_with_the_request() {
    let fixture = fixture();
    let recorded = &fixture["scenarios"]["removeLastPostFromBlog"];
    let mut scenario = Scenario::new(&fixture, recorded);
    let repository = "TYPO3Tests\\BlogExample\\Domain\\Repository\\BlogRepository";
    let mut objects = Vec::new();
    for _ in 0..2 {
        scenario
            .step(&json!(["find", "blog", repository, 1]))
            .unwrap();
        scenario.step(&json!(["dump", "blog", 3])).unwrap();
        let blog = scenario.object("blog").unwrap();
        assert_eq!(blog.uid(), Some(1));
        objects.push(Rc::downgrade(&blog));
        scenario.step(&json!(["clear"])).unwrap();
        assert_eq!(blog.uid(), Some(1), "usable after clear_state()");
    }
    assert!(!objects[0].ptr_eq(&objects[1]));
    drop(scenario);
    assert!(objects.iter().all(|blog| blog.upgrade().is_none()));
}

/// An error keeps the registered objects, so that `persist_all()` can run again.
#[test]
fn failed_runs_can_be_repeated() {
    let fixture = fixture();
    let recorded = &fixture["scenarios"]["removeLastPostFromBlog"];
    let mut scenario = Scenario::new(&fixture, recorded);
    let mut step = |step: Json| outcome(scenario.step(&step));
    step(json!([
        "new",
        "blog",
        "TYPO3Tests\\BlogExample\\Domain\\Model\\Blog"
    ]));
    step(json!(["add", "blog"]));
    let table = "tx_blogexample_domain_model_blog";
    let connection = scenario.host.connection.clone();
    let rename = |from: &str, to: &str| {
        let sql = format!("ALTER TABLE {from} RENAME TO {to}");
        connection.execute_batch(&sql).unwrap();
    };
    rename(table, "gone");
    let manager = scenario.extbase.persistence_manager();
    assert_eq!(manager.persist_all().unwrap_err().code(), 1470230766);
    rename("gone", table);
    manager.persist_all().unwrap();
    assert_eq!(scenario.object("blog").unwrap().uid(), Some(2));
}
