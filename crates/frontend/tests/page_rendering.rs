//! Replays complete frontend requests recorded on a real instance by
//! `Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/PageRenderingOracleTest.php`
//! through the Rust request pipeline and requires the identical response: status, headers
//! and body byte for byte.
//!
//! Files written to `typo3temp/` carry the time they were written as version suffix
//! (`?1796896224`), which the comparison normalizes; the fixture extension's files get the
//! modification time the oracle gave them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use regex::Regex;
use serde_json::Value as Json;
use tempfile::TempDir;
use typo3_core::{Environment, Package, Tca};
use typo3_database::{Connection, Row, Value as DatabaseValue};
use typo3_frontend::{
    Application, Instance, InstanceConfiguration, RequestGlobals, RequestId, Response,
    ServerRequest,
};

fn fixture() -> Json {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/page-rendering.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture exists"))
        .expect("valid JSON")
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

fn string(json: &Json) -> String {
    json.as_str().expect("string").to_string()
}

/// A JSON value of the fixture as PHP value: lists keep integer keys, numeric object keys
/// become integers.
fn php_value(json: &Json) -> typo3_php::Value {
    match json {
        Json::Null => typo3_php::Value::Null,
        Json::Bool(b) => typo3_php::Value::Bool(*b),
        Json::Number(n) => n.as_i64().map_or_else(
            || typo3_php::Value::Float(n.as_f64().expect("float")),
            typo3_php::Value::Int,
        ),
        Json::String(s) => typo3_php::Value::from(s.as_str()),
        Json::Array(list) => typo3_php::Value::Array(list.iter().map(php_value).collect()),
        Json::Object(object) => typo3_php::Value::Array(php_array(object)),
    }
}

fn php_array(object: &serde_json::Map<String, Json>) -> typo3_php::Array {
    object
        .iter()
        .map(|(key, value)| (key.as_str(), php_value(value)))
        .collect()
}

/// The fixture extension's files get the modification time the oracle gave them.
fn touch_fixture_files(mtime: u64) {
    fn walk(path: &Path, time: std::time::SystemTime) {
        for entry in std::fs::read_dir(path).expect("fixture directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(&path, time);
            } else {
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .expect("writable fixture file")
                    .set_modified(time)
                    .expect("set mtime");
            }
        }
    }
    let extension =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("oracle/Extensions/rust_oracle_page");
    walk(&extension, UNIX_EPOCH + Duration::from_secs(mtime));
}

fn database(environment: &Json, scenario: &Json) -> Connection {
    let connection = Connection::open_in_memory().expect("SQLite");
    for statement in environment["schema"].as_array().expect("schema") {
        connection
            .execute_batch(statement.as_str().expect("statement"))
            .expect("schema statement");
    }
    for (table, rows) in scenario["database"].as_object().expect("tables") {
        for row in rows.as_array().expect("rows") {
            let row: Row = row
                .as_object()
                .expect("row")
                .iter()
                .map(|(column, value)| {
                    let value = match value {
                        Json::Null => DatabaseValue::Null,
                        Json::Number(n) if n.is_i64() => DatabaseValue::Int(n.as_i64().unwrap()),
                        Json::Number(n) => DatabaseValue::Float(n.as_f64().unwrap()),
                        Json::String(s) => DatabaseValue::Text(s.clone()),
                        other => panic!("unexpected column value {other}"),
                    };
                    (column.clone(), value)
                })
                .collect();
            connection.insert(table, &row).expect("row");
        }
    }
    connection
}

/// An instance of the oracle's environment with the scenario's database and site files; the
/// instance directory (sites, `typo3temp/`) lives in `directory`.
fn instance(environment: &Json, scenario: &Json, directory: &Path) -> Instance {
    let root = repository_root().to_string_lossy().into_owned();
    for (file, content) in scenario["sites"].as_object().expect("sites") {
        let path = directory.join("typo3conf/sites").join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content.as_str().expect("site file")).unwrap();
    }
    let mut mounts = vec![("/instance/".to_string(), directory.to_path_buf())];
    let mut packages = Vec::new();
    for package in environment["packages"].as_array().expect("packages") {
        let path = string(&package["path"]);
        mounts.push((
            path.clone(),
            PathBuf::from(string(&package["realPath"]).replacen("/repository", &root, 1)),
        ));
        packages.push(Package {
            key: string(&package["key"]),
            composer_name: package["composerName"].as_str().map(str::to_string),
            path,
        });
    }
    let confvars = &environment["confVars"];
    Instance::boot(InstanceConfiguration {
        environment: Environment {
            project_path: string(&environment["projectPath"]),
            public_path: string(&environment["publicPath"]),
            mounts,
        },
        application_context: string(&environment["context"]),
        packages,
        tca: Tca::new(environment["tca"].as_object().expect("TCA").clone()),
        connection: database(environment, scenario),
        frontend: php_array(confvars["FE"].as_object().expect("FE")),
        system: php_array(confvars["SYS"].as_object().expect("SYS")),
        backend: confvars["BE"]
            .as_object()
            .map(php_array)
            .unwrap_or_default(),
        env: HashMap::new(),
        boot_time: scenario["execTime"].as_i64().expect("exec time"),
    })
    .expect("instance boots")
}

/// The random parts of a request (`RequestId`), as far as the recorded response shows them.
fn request_id(body: &str) -> RequestId {
    let capture = |pattern: &str| {
        Regex::new(pattern)
            .unwrap()
            .captures(body)
            .map(|found| found[1].to_string())
            .unwrap_or_default()
    };
    RequestId {
        short: capture(r"Request: ([0-9a-f]+)</p>"),
        nonce: capture(r#"nonce="([^"]+)""#),
    }
}

/// The version suffix of files written to `typo3temp/` is their modification time.
fn normalize(body: &str) -> String {
    Regex::new(r"(typo3temp/assets/(?:css|js)/[0-9a-f]{32}\.(?:css|js)\?)[0-9]+")
        .unwrap()
        .replace_all(body, "${1}<mtime>")
        .into_owned()
}

fn recorded_headers(response: &Json) -> Vec<(String, Vec<String>)> {
    response["headers"]
        .as_object()
        .expect("headers")
        .iter()
        .map(|(name, values)| {
            (
                name.clone(),
                values
                    .as_array()
                    .expect("values")
                    .iter()
                    .map(string)
                    .collect(),
            )
        })
        .collect()
}

fn actual_headers(response: &Response) -> Vec<(String, Vec<String>)> {
    response
        .headers
        .all()
        .iter()
        .map(|(name, values)| (name.clone(), values.clone()))
        .collect()
}

fn run(
    environment: &Json,
    scenario: &Json,
    directory: &Path,
) -> Result<Response, typo3_frontend::Error> {
    let instance = instance(environment, scenario, directory);
    let globals = RequestGlobals {
        exec_time: scenario["execTime"].as_i64().unwrap(),
        sim_access_time: scenario["simAccessTime"].as_i64().unwrap(),
        request_id: request_id(scenario["response"]["body"].as_str().unwrap()),
    };
    let request = ServerRequest::get(scenario["url"].as_str().unwrap())?;
    Application::new(&instance).handle(request, globals)
}

/// The first line where two bodies differ, for the failure report.
fn first_difference(expected: &str, actual: &str) -> String {
    for (number, (e, a)) in expected.lines().zip(actual.lines()).enumerate() {
        if e != a {
            return format!("line {}:\n  expected: {e:?}\n  actual:   {a:?}", number + 1);
        }
    }
    format!(
        "{} expected lines, {} actual lines",
        expected.lines().count(),
        actual.lines().count()
    )
}

#[test]
fn middleware_stack_matches_upstream_order() {
    let fixture = fixture();
    let environment = &fixture["environment"];
    let scenario = &fixture["scenarios"]["hello world"];
    let directory = TempDir::new().unwrap();
    let instance = instance(environment, scenario, directory.path());
    let mut recorded: Vec<String> = environment["middlewares"]
        .as_array()
        .expect("middlewares")
        .iter()
        .map(string)
        .collect();
    recorded.reverse();
    assert_eq!(Application::new(&instance).middlewares(), recorded);
}

#[test]
fn renders_recorded_responses() {
    let fixture = fixture();
    let environment = &fixture["environment"];
    touch_fixture_files(environment["mtime"].as_u64().expect("mtime"));
    let scenarios = fixture["scenarios"].as_object().expect("scenarios");
    let mut failures = Vec::new();
    for (name, scenario) in scenarios {
        let directory = TempDir::new().unwrap();
        let expected = &scenario["response"];
        let response = match run(environment, scenario, directory.path()) {
            Ok(response) => response,
            Err(error) => {
                failures.push(format!("{name}: {error}"));
                continue;
            }
        };
        if i64::from(response.status) != expected["status"].as_i64().unwrap() {
            failures.push(format!(
                "{name}: status {} instead of {}",
                response.status, expected["status"]
            ));
        }
        let expected_headers = recorded_headers(expected);
        if actual_headers(&response) != expected_headers {
            failures.push(format!(
                "{name}: headers {:?} instead of {expected_headers:?}",
                actual_headers(&response)
            ));
        }
        let expected_body = normalize(expected["body"].as_str().unwrap());
        let actual_body = normalize(&response.body);
        if actual_body != expected_body {
            failures.push(format!(
                "{name}: body differs at {}",
                first_difference(&expected_body, &actual_body)
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} scenarios differ:\n{}",
        failures.len(),
        scenarios.len(),
        failures.join("\n")
    );
}

/// The version suffix of a written `typo3temp/` file is its modification time.
#[test]
fn temporary_files_carry_their_modification_time() {
    let fixture = fixture();
    let environment = &fixture["environment"];
    touch_fixture_files(environment["mtime"].as_u64().expect("mtime"));
    let scenario = &fixture["scenarios"]["full root"];
    let directory = TempDir::new().unwrap();
    let response = run(environment, scenario, directory.path()).expect("renders");
    let found = Regex::new(r"/(typo3temp/assets/css/[0-9a-f]{32}\.css)\?([0-9]+)")
        .unwrap()
        .captures(&response.body)
        .expect("a written stylesheet");
    let modified = std::fs::metadata(directory.path().join(&found[1]))
        .expect("the stylesheet was written")
        .modified()
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert_eq!(found[2].parse::<u64>().unwrap(), modified);
}
