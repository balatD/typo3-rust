//! Compares `FrontendTypoScriptFactory` with upstream results recorded on real instances by
//! `Build/Scripts/rustFunctionalOracle.sh crates/typoscript/oracle/FrontendTypoScriptOracleTest.php`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::{Value, json};
use typo3_condition::objects::{
    Aspects, Context as ConditionContext, DateTimeAspect, LanguageAspect, Request, RequestWrapper,
    SiteObject, UserAspect, VisibilityAspect, WorkspaceAspect, to_site_array,
};
use typo3_condition::typo3_php::datetime::{DateTime, TimeZone};
use typo3_condition::typo3_php::{Array as PhpArray, Key as PhpKey, Object, Value as PhpValue};
use typo3_condition::typo3_site::site::compose_settings;
use typo3_condition::typo3_site::{SetRegistry, Site};
use typo3_condition::{ConditionMatcher, Environment as ConditionEnvironment, site_evaluator};
use typo3_core::path::{DEFAULT_FILE_DENY_PATTERN, FileNameValidator};
use typo3_core::{Environment, Package, PackageManager, Tca};
use typo3_database::{Connection, Row, Value as DatabaseValue, Visibility};
use typo3_typoscript::include_tree::{
    Context, FrontendConfiguration, SiteSet, SiteTypoScript, SysTemplateRow,
};
use typo3_typoscript::{
    ArrayValue, FrontendTypoScriptFactory, TypoScriptArray, sys_template_repository,
};

fn repository_root() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn string(value: &Value) -> String {
    value.as_str().unwrap().to_string()
}

fn context(environment: &Value, frontend: &Value) -> Context {
    let root = repository_root();
    let packages: Vec<Package> = environment["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|package| Package {
            key: string(&package["key"]),
            composer_name: package["composerName"].as_str().map(str::to_string),
            path: string(&package["path"]),
        })
        .collect();
    let mounts = environment["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|package| {
            (
                string(&package["path"]),
                PathBuf::from(string(&package["realPath"]).replacen("/repository", &root, 1)),
            )
        })
        .collect();
    let scoped = |value: &Value| -> IndexMap<String, String> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| (string(&pair[0]), string(&pair[1])))
            .collect()
    };
    Context {
        environment: Environment {
            project_path: string(&environment["projectPath"]),
            public_path: string(&environment["publicPath"]),
            mounts,
            mtimes: Default::default(),
        },
        packages: PackageManager { active: packages },
        file_name_validator: FileNameValidator::new(
            environment["fileDenyPattern"]
                .as_str()
                .unwrap_or(DEFAULT_FILE_DENY_PATTERN),
        ),
        frontend: FrontendConfiguration {
            default_typoscript_constants: string(&frontend["defaultTypoScript_constants"]),
            default_typoscript_setup: string(&frontend["defaultTypoScript_setup"]),
            default_typoscript_constants_scoped: scoped(&frontend["defaultTypoScript_constants."]),
            default_typoscript_setup_scoped: scoped(&frontend["defaultTypoScript_setup."]),
            content_rendering_templates: frontend["contentRenderingTemplates"]
                .as_array()
                .unwrap()
                .iter()
                .map(string)
                .collect(),
        },
    }
}

fn row(value: &Value) -> SysTemplateRow {
    SysTemplateRow {
        uid: value["uid"].as_i64().unwrap(),
        pid: value["pid"].as_i64().unwrap(),
        title: string(&value["title"]),
        root: value["root"].as_bool().unwrap(),
        clear: value["clear"].as_i64().unwrap(),
        constants: value["constants"].as_str().map(str::to_string),
        config: value["config"].as_str().map(str::to_string),
        include_static_file: string(&value["includeStaticFile"]),
        based_on: string(&value["basedOn"]),
        include_static_after_based_on: value["includeStaticAfterBasedOn"].as_bool().unwrap(),
        static_file_mode: value["staticFileMode"].as_i64().unwrap(),
    }
}

fn site(value: &Value) -> Option<SiteTypoScript> {
    if value.is_null() {
        return None;
    }
    Some(SiteTypoScript {
        identifier: string(&value["identifier"]),
        website_title: string(&value["websiteTitle"]),
        is_typoscript_root: value["isTypoScriptRoot"].as_bool().unwrap(),
        sets: value["sets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|set| SiteSet {
                name: string(&set["name"]),
                typoscript: set["typoscript"].as_str().map(str::to_string),
            })
            .collect(),
        settings: value["settings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| (string(&pair[0]), string(&pair[1])))
            .collect(),
        constants: value["constants"].as_str().map(str::to_string),
        setup: value["setup"].as_str().map(str::to_string),
    })
}

fn pairs(array: &TypoScriptArray) -> Value {
    array
        .iter()
        .map(|(key, value)| match value {
            ArrayValue::Value(value) => json!([key, value]),
            ArrayValue::Array(array) => json!([key, pairs(array)]),
        })
        .collect()
}

fn flat_pairs<V: Clone + Into<Value>>(map: &IndexMap<String, V>) -> Value {
    map.iter()
        .map(|(key, value)| Value::Array(vec![key.clone().into(), value.clone().into()]))
        .collect()
}

fn first_difference(expected: &Value, actual: &Value, path: &str) -> Option<String> {
    match (expected, actual) {
        (Value::Array(e), Value::Array(a)) => {
            for (index, (e, a)) in e.iter().zip(a).enumerate() {
                let key = e
                    .get(0)
                    .and_then(Value::as_str)
                    .map_or(index.to_string(), str::to_string);
                if let Some(difference) = first_difference(e, a, &format!("{path}/{key}")) {
                    return Some(difference);
                }
            }
            (e.len() != a.len())
                .then(|| format!("{path}: {} expected entries, {} actual", e.len(), a.len()))
        }
        (Value::Object(e), Value::Object(a)) => e.iter().find_map(|(key, e)| {
            first_difference(
                e,
                a.get(key).unwrap_or(&Value::Null),
                &format!("{path}/{key}"),
            )
        }),
        _ if expected != actual => Some(format!("{path}: expected {expected}, actual {actual}")),
        _ => None,
    }
}

/// A PHP value in the type-tagged encoding of the condition oracle.
fn php_value(json: &Value) -> PhpValue {
    match json[0].as_str().unwrap() {
        "null" => PhpValue::Null,
        "bool" => PhpValue::Bool(json[1].as_bool().unwrap()),
        "int" => PhpValue::Int(json[1].as_i64().unwrap()),
        "float" => PhpValue::Float(json[1].as_str().unwrap().parse().unwrap()),
        "string" => PhpValue::from(json[1].as_str().unwrap()),
        "array" => PhpValue::Array(php_array(json)),
        other => panic!("cannot decode {other}"),
    }
}

fn php_array(json: &Value) -> PhpArray {
    json[1]
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| {
            let key = match &pair[0] {
                Value::Number(n) => PhpKey::Int(n.as_i64().unwrap()),
                Value::String(s) => PhpKey::from(s.as_str()),
                other => panic!("bad key {other}"),
            };
            (key, php_value(&pair[1]))
        })
        .collect()
}

/// A database row as PHP array.
fn php_row(row: &Value) -> PhpValue {
    PhpValue::Array(
        row.as_object()
            .unwrap()
            .iter()
            .map(|(column, value)| {
                let value = match value {
                    Value::Null => PhpValue::Null,
                    Value::Bool(b) => PhpValue::Bool(*b),
                    Value::Number(n) if n.is_i64() => PhpValue::Int(n.as_i64().unwrap()),
                    Value::Number(n) => PhpValue::Float(n.as_f64().unwrap()),
                    Value::String(s) => PhpValue::from(s.as_str()),
                    other => panic!("unexpected column value {other}"),
                };
                (column.as_str(), value)
            })
            .collect(),
    )
}

fn user_aspect(json: &Value) -> UserAspect {
    UserAspect {
        id: json["id"].as_i64().unwrap(),
        username: string(&json["username"]),
        is_logged_in: json["isLoggedIn"].as_bool().unwrap(),
        is_admin: json["isAdmin"].as_bool().unwrap(),
        group_ids: php_array(&json["groupIds"]),
        group_names: json["groupNames"][1]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| string(&pair[1][1]))
            .collect(),
        is_user_or_group_set: json["isUserOrGroupSet"].as_bool().unwrap(),
    }
}

fn condition_environment(conditions: &Value) -> ConditionEnvironment {
    let json = &conditions["environment"];
    let context = &json["context"];
    let flag = |index: usize| context["visibility"][index].as_bool().unwrap();
    let language = &context["language"];
    let aspects = Aspects {
        date: DateTimeAspect::new(DateTime::new(
            context["date"]["timestamp"].as_i64().unwrap(),
            TimeZone::parse(context["date"]["timezone"].as_str().unwrap()).unwrap(),
        )),
        visibility: VisibilityAspect {
            include_hidden_pages: flag(0),
            include_hidden_content: flag(1),
            include_deleted_records: flag(2),
            include_scheduled_records: flag(3),
        },
        frontend_user: user_aspect(&context["frontendUser"]),
        backend_user: user_aspect(&context["backendUser"]),
        workspace: WorkspaceAspect {
            id: context["workspace"].as_i64().unwrap(),
        },
        language: LanguageAspect {
            id: language["id"].as_i64().unwrap(),
            content_id: language["contentId"].as_i64().unwrap(),
            overlay_type: string(&language["overlayType"]),
            fallback_chain: php_array(&language["fallbackChain"]),
        },
    };
    ConditionEnvironment {
        application_context: string(&json["applicationContext"]),
        version: string(&json["version"]),
        branch: string(&json["branch"]),
        dev_ip_mask: string(&json["devIPmask"]),
        features: php_array(&json["features"]),
        env: php_array(&json["env"]),
        packages: conditions["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(string)
            .collect(),
        context: Rc::new(ConditionContext::new(aspects)),
        extensions: Vec::new(),
    }
}

/// The variables `FrontendTypoScriptOracleTest` hands to the condition matcher.
fn condition_matcher(scenario: &Value) -> ConditionMatcher {
    let conditions = &scenario["conditions"];
    let environment = condition_environment(conditions);
    let site = match conditions["site"].as_object() {
        None => SiteObject::null(),
        Some(recorded) => {
            let configuration = to_site_array(&php_array(&recorded["configuration"]));
            let inline = configuration
                .get("settings")
                .and_then(|settings| settings.as_array())
                .cloned()
                .unwrap_or_default();
            let settings = compose_settings(&SetRegistry::default(), &inline, &[]).unwrap();
            let site = Site::new(
                recorded["identifier"].as_str().unwrap(),
                recorded["rootPageId"].as_i64().unwrap(),
                configuration,
                Some(settings),
                None,
                None,
                &mut site_evaluator(&environment),
            )
            .unwrap();
            SiteObject::new(site)
        }
    };
    let site = Rc::new(site);
    let site_language = site.call_method("getDefaultLanguage", Vec::new()).unwrap();
    let site = PhpValue::Object(site);
    let request = Request {
        headers: php_array(&conditions["headers"]),
        site: site.clone(),
        ..Request::default()
    };
    let rows = scenario["database"]["pages"].as_array().unwrap();
    let row = |uid: &Value| {
        php_row(
            rows.iter()
                .find(|row| row["uid"] == *uid)
                .expect("rootline page in the database"),
        )
    };
    let root_line: Vec<PhpValue> = scenario["rootline"]
        .as_array()
        .unwrap()
        .iter()
        .map(row)
        .collect();
    let mut variables = PhpArray::new();
    variables.insert(
        "request",
        PhpValue::object(RequestWrapper::new(Some(request))),
    );
    variables.insert(
        "pageId",
        PhpValue::Int(scenario["rootline"][0].as_i64().unwrap()),
    );
    variables.insert("page", root_line[0].clone());
    variables.insert(
        "fullRootLine",
        root_line.iter().cloned().collect::<PhpArray>(),
    );
    variables.insert(
        "localRootLine",
        root_line.iter().rev().cloned().collect::<PhpArray>(),
    );
    variables.insert("site", site);
    variables.insert("siteLanguage", site_language);
    ConditionMatcher::new(variables, &environment).unwrap()
}

#[test]
fn matches_upstream_php() {
    let oracle: Value =
        serde_json::from_str(include_str!("fixtures/frontend-oracle.json")).unwrap();
    let mut failures = Vec::new();
    let scenarios = oracle["scenarios"].as_object().unwrap();
    for (name, scenario) in scenarios {
        let context = context(&oracle["environment"], &scenario["frontend"]);
        let rows: Vec<SysTemplateRow> = scenario["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(row)
            .collect();
        let based_on: HashMap<i64, SysTemplateRow> = scenario["basedOn"]
            .as_array()
            .unwrap()
            .iter()
            .map(row)
            .map(|row| (row.uid, row))
            .collect();
        let site = site(&scenario["site"]);
        let matcher = condition_matcher(scenario);
        let mut evaluate = matcher.evaluator();
        let factory = FrontendTypoScriptFactory {
            context: &context,
            based_on: &based_on,
        };
        let actual = match factory.create(
            &rows,
            site.as_ref(),
            scenario["type"].as_str().unwrap(),
            &mut evaluate,
        ) {
            Ok(typoscript) => json!({
                "flatSettings": flat_pairs(&typoscript.flat_settings),
                "settingsConditions": flat_pairs(&typoscript.settings_conditions),
                "setupConditions": flat_pairs(&typoscript.setup_conditions),
                "setup": pairs(&typoscript.setup_array),
                "config": pairs(&typoscript.config_array),
                "page": typoscript.page_array.as_ref().map_or(Value::Null, pairs),
            }),
            Err(error) => json!({ "error": error.code }),
        };
        let expected = match scenario.get("error") {
            Some(code) => json!({ "error": code }),
            None => json!({
                "flatSettings": scenario["flatSettings"],
                "settingsConditions": scenario["settingsConditions"],
                "setupConditions": scenario["setupConditions"],
                "setup": scenario["setup"],
                "config": scenario["config"],
                "page": scenario["page"],
            }),
        };
        if let Some(difference) = first_difference(&expected, &actual, "") {
            failures.push(format!("{name}: {difference}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} scenarios differ from upstream:\n{}",
        failures.len(),
        scenarios.len(),
        failures.join("\n")
    );
}

/// The verdicts upstream's matcher reached for the scenarios' conditions agree with the port's.
#[test]
fn condition_verdicts_match_upstream() {
    let oracle: Value =
        serde_json::from_str(include_str!("fixtures/frontend-oracle.json")).unwrap();
    let mut failures = Vec::new();
    let mut count = 0;
    for (name, scenario) in oracle["scenarios"].as_object().unwrap() {
        let matcher = condition_matcher(scenario);
        for pair in scenario["evaluations"].as_array().unwrap() {
            count += 1;
            let expression = pair[0].as_str().unwrap();
            let verdict = matcher.match_condition(expression);
            if verdict.as_ref().ok() != Some(&pair[1].as_bool().unwrap()) {
                failures.push(format!(
                    "{name}: [{expression}] upstream {}, port {verdict:?}",
                    pair[1]
                ));
            }
        }
    }
    assert!(count > 0, "the oracle recorded no condition verdicts");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn database(oracle: &Value, scenario: &Value) -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    for statement in oracle["environment"]["schema"].as_array().unwrap() {
        connection
            .execute_batch(statement.as_str().unwrap())
            .unwrap();
    }
    for (table, rows) in scenario["database"].as_object().unwrap() {
        for row in rows.as_array().unwrap() {
            let row: Row = row
                .as_object()
                .unwrap()
                .iter()
                .map(|(column, value)| {
                    let value = match value {
                        Value::Null => DatabaseValue::Null,
                        Value::Number(n) if n.is_i64() => DatabaseValue::Int(n.as_i64().unwrap()),
                        Value::Number(n) => DatabaseValue::Float(n.as_f64().unwrap()),
                        Value::String(s) => DatabaseValue::Text(s.clone()),
                        other => panic!("unexpected column value {other}"),
                    };
                    (column.clone(), value)
                })
                .collect();
            connection.insert(table, &row).unwrap();
        }
    }
    connection
}

fn row_json(row: &SysTemplateRow) -> Value {
    json!({
        "uid": row.uid,
        "pid": row.pid,
        "title": row.title,
        "root": row.root,
        "clear": row.clear,
        "constants": row.constants,
        "config": row.config,
        "includeStaticFile": row.include_static_file,
        "basedOn": row.based_on,
        "includeStaticAfterBasedOn": row.include_static_after_based_on,
        "staticFileMode": row.static_file_mode,
    })
}

#[test]
fn sys_template_repository_matches_upstream() {
    let oracle: Value =
        serde_json::from_str(include_str!("fixtures/frontend-oracle.json")).unwrap();
    let tca = Tca::new(oracle["environment"]["tca"].as_object().unwrap().clone());
    let mut failures = Vec::new();
    for (name, scenario) in oracle["scenarios"].as_object().unwrap() {
        let connection = database(&oracle, scenario);
        let rootline: Vec<i64> = scenario["rootline"]
            .as_array()
            .unwrap()
            .iter()
            .map(|uid| uid.as_i64().unwrap())
            .collect();
        let access_time = scenario["accessTime"].as_i64().unwrap();
        let visibility = Visibility::default();
        let rows: Value = sys_template_repository::rows_by_rootline(
            &connection,
            &tca,
            &rootline,
            access_time,
            visibility,
        )
        .unwrap()
        .iter()
        .map(|row| row_json(&SysTemplateRow::from_row(row)))
        .collect();
        if let Some(difference) = first_difference(&scenario["rows"], &rows, "/rows") {
            failures.push(format!("{name}: {difference}"));
        }
        let mut enabled: Vec<i64> =
            sys_template_repository::enabled_by_uid(&connection, &tca, access_time, visibility)
                .unwrap()
                .into_keys()
                .collect();
        enabled.sort_unstable();
        let mut expected: Vec<i64> = scenario["basedOn"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["uid"].as_i64().unwrap())
            .collect();
        expected.sort_unstable();
        if enabled != expected {
            failures.push(format!(
                "{name}: enabled sys_template uids {enabled:?}, expected {expected:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
