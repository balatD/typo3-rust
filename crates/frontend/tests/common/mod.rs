//! Replays complete frontend requests recorded on a real instance through the Rust request
//! pipeline (shared by the page and content rendering tests).

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use regex::Regex;
use serde_json::Value as Json;
use typo3_core::{Environment, Package, Tca};
use typo3_database::{Connection, Row, Value as DatabaseValue};
use typo3_frontend::{
    Application, Instance, InstanceConfiguration, RequestGlobals, RequestId, Response,
    ServerRequest,
};

#[path = "../../../database/tests/services/recordings.rs"]
pub mod recordings;
#[path = "../../../database/tests/services/mod.rs"]
pub mod services;

use services::TestDatabase;

/// The recordings of a fixture on the servers `TYPO3_RUST_TEST_DATABASES` selects, each with
/// the name of its server in `environment.server`. Says so where a server has no recording;
/// `Build/Scripts/rustTest.sh` counts it.
pub fn server_recordings(name: &str, sqlite: &Json) -> Vec<Json> {
    use std::io::Write;
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let mut recordings = Vec::new();
    for server in services::selected() {
        match recordings::of_server(&path, sqlite, &server.name()) {
            Some(mut recording) => {
                recording["environment"]["server"] = server.name().into();
                recordings.push(recording);
            }
            // not through the capture of the test, which hides the output of a passing test
            None => std::io::stderr()
                .write_all(
                    format!(
                        "{name}: not recorded on {}
",
                        server.name()
                    )
                    .as_bytes(),
                )
                .unwrap(),
        }
    }
    recordings
}

pub fn fixture(name: &str) -> Json {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture exists"))
        .expect("valid JSON")
}

pub fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

pub fn string(json: &Json) -> String {
    json.as_str().expect("string").to_string()
}

/// A JSON value of the fixture as PHP value: lists keep integer keys, numeric object keys
/// become integers.
pub fn php_value(json: &Json) -> typo3_php::Value {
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

pub fn php_array(object: &serde_json::Map<String, Json>) -> typo3_php::Array {
    object
        .iter()
        .map(|(key, value)| (key.as_str(), php_value(value)))
        .collect()
}

/// Names the modification time the oracle gave the files of a fixture extension in
/// `environment.mtimes`, by their paths below `/repository/`.
pub fn record_fixture_mtimes(fixture: &mut Json, extension: &str) {
    fn walk(path: &Path, root: &Path, mtime: u64, mtimes: &mut Json) {
        for entry in std::fs::read_dir(path).expect("fixture directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(&path, root, mtime, mtimes);
            } else {
                let relative = path.strip_prefix(root).expect("below the repository");
                mtimes[format!("/repository/{}", relative.display())] = mtime.into();
            }
        }
    }
    let extension = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("oracle/Extensions")
        .join(extension)
        .canonicalize()
        .expect("fixture extension");
    let environment = &mut fixture["environment"];
    let mtime = environment["mtime"].as_u64().expect("mtime");
    if !environment["mtimes"].is_object() {
        environment["mtimes"] = Json::Object(Default::default());
    }
    walk(
        &extension,
        &repository_root(),
        mtime,
        &mut environment["mtimes"],
    );
}

/// The modification times `environment.mtimes` names for files of the repository; they stand
/// for those of the checkout, which no test may change.
fn recorded_mtimes(environment: &Json) -> std::sync::Arc<HashMap<PathBuf, u64>> {
    let root = repository_root();
    let mtimes = environment["mtimes"].as_object().into_iter().flatten();
    std::sync::Arc::new(
        mtimes
            .filter_map(|(path, mtime)| {
                Some((
                    root.join(path.strip_prefix("/repository/")?),
                    mtime.as_u64()?,
                ))
            })
            .collect(),
    )
}

/// The database of a scenario: in memory, or a database of its own on the server
/// `environment.server` names, which is dropped with the returned value.
pub fn database(environment: &Json, scenario: &Json) -> (Connection, Option<TestDatabase>) {
    let server = environment["server"].as_str().map(|name| {
        let mut servers = services::SERVERS.iter();
        servers
            .find(|server| server.name() == name)
            .expect("server")
    });
    let own = server.map(services::Server::create);
    let connection = match &own {
        Some(own) => own.connect(),
        None => Connection::open_in_memory().expect("SQLite"),
    };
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
    let tables = scenario["database"].as_object().expect("tables").iter();
    let with_uid = tables.filter(|(_, rows)| rows[0]["uid"].is_number());
    services::advance_sequences(&connection, with_uid.map(|(table, _)| table.as_str()));
    (connection, own)
}

/// Fake image processing binaries: they log their arguments and write the output (and print
/// the output) the real binary produced in the recording, call by call.
const FAKE_BINARY: &str = r#"#!/bin/sh
dir=$(dirname "$0")
name=$(basename "$0")
n=$(cat "$dir/counter")
echo $((n + 1)) > "$dir/counter"
for argument in "$name" "$@"; do printf '%s\0' "$argument"; done > "$dir/calls/$n.argv"
eval "last=\${$#}"
if [ -f "$dir/recorded/$n.out" ]; then cp "$dir/recorded/$n.out" "$last"; fi
if [ -f "$dir/recorded/$n.stdout" ]; then cat "$dir/recorded/$n.stdout"; fi
exit $(cat "$dir/recorded/$n.status" 2>/dev/null || echo 127)
"#;

/// The files of `fileadmin/` the scenario recorded, with their modification time.
pub fn provide_files(scenario: &Json, directory: &Path) {
    let Some(files) = scenario["files"].as_object() else {
        return;
    };
    for (target, file) in files {
        let path = directory.join(target);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        match file["source"].as_str() {
            Some(source) => {
                std::fs::copy(repository_root().join(source), &path).expect("fixture file");
            }
            None => std::fs::write(
                &path,
                typo3_php::base64::base64_decode(
                    file["content"].as_str().unwrap_or_default().as_bytes(),
                ),
            )
            .unwrap(),
        }
        let mtime = file["mtime"].as_u64().unwrap_or(0);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(mtime))
            .unwrap();
    }
}

/// Fake binaries in `directory/oracle-fake/` that replay the recorded executions; their path.
pub fn fake_binaries(scenario: &Json, directory: &Path) -> Option<String> {
    Some(replay_executions(
        scenario["executions"].as_array()?,
        directory,
    ))
}

/// Prepares the fake binaries for the recorded executions of the next call; their path.
pub fn replay_executions(executions: &[Json], directory: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let fake = directory.join("oracle-fake");
    let _ = std::fs::remove_dir_all(fake.join("calls"));
    let _ = std::fs::remove_dir_all(fake.join("recorded"));
    std::fs::create_dir_all(fake.join("calls")).unwrap();
    std::fs::create_dir_all(fake.join("recorded")).unwrap();
    std::fs::write(fake.join("counter"), "0").unwrap();
    for binary in ["gm", "convert", "identify", "composite"] {
        let path = fake.join(binary);
        std::fs::write(&path, FAKE_BINARY).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let recorded = fake.join("recorded");
    for (n, execution) in executions.iter().enumerate() {
        std::fs::write(
            recorded.join(format!("{n}.status")),
            execution["status"].to_string(),
        )
        .unwrap();
        std::fs::write(
            recorded.join(format!("{n}.stdout")),
            execution["stdout"].as_str().unwrap_or_default(),
        )
        .unwrap();
        if let Some(output) = execution["output"].as_str() {
            std::fs::write(
                recorded.join(format!("{n}.out")),
                typo3_php::base64::base64_decode(output.as_bytes()),
            )
            .unwrap();
        }
    }
    format!("{}/", fake.display())
}

/// The arguments the fake binaries got, with the instance directory as `/instance`.
pub fn fake_executions(directory: &Path) -> Vec<Vec<String>> {
    let fake = directory.join("oracle-fake");
    let count: usize = std::fs::read_to_string(fake.join("counter"))
        .ok()
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0);
    let prefix = format!("{}/", directory.display());
    (0..count)
        .map(|n| {
            let argv = std::fs::read(fake.join(format!("calls/{n}.argv"))).unwrap_or_default();
            argv.split(|b| *b == 0)
                .filter(|argument| !argument.is_empty())
                .map(|argument| String::from_utf8_lossy(argument).replace(&prefix, "/instance/"))
                .collect()
        })
        .collect()
}

/// An instance of the oracle's environment with the scenario's database and site files; the
/// instance directory (sites, `typo3temp/`, `fileadmin/`) lives in `directory`.
pub fn instance(environment: &Json, scenario: &Json, directory: &Path) -> Instance {
    instance_with_database(environment, scenario, directory).1
}

/// The instance and, on a server, its database; the caller keeps it as long as the instance.
pub fn instance_with_database(
    environment: &Json,
    scenario: &Json,
    directory: &Path,
) -> (Option<TestDatabase>, Instance) {
    let root = repository_root().to_string_lossy().into_owned();
    provide_files(scenario, directory);
    let host_binary_path = fake_binaries(scenario, directory);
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
    let section = |name: &str| {
        confvars[name]
            .as_object()
            .map(php_array)
            .unwrap_or_default()
    };
    let mut fal = typo3_frontend::FalSettings {
        configuration: typo3_frontend::fal_configuration(
            &section("SYS"),
            &section("BE"),
            &section("GFX"),
        ),
        case_sensitive_file_system: true,
        http_client: None,
    };
    fal.configuration.graphics.host_binary_path = host_binary_path;
    let (connection, own) = database(environment, scenario);
    let instance = Instance::boot(InstanceConfiguration {
        environment: Environment {
            project_path: string(&environment["projectPath"]),
            public_path: string(&environment["publicPath"]),
            mounts,
            mtimes: recorded_mtimes(environment),
        },
        application_context: string(&environment["context"]),
        packages,
        tca: Tca::new(environment["tca"].as_object().expect("TCA").clone()),
        connection,
        frontend: php_array(confvars["FE"].as_object().expect("FE")),
        system: php_array(confvars["SYS"].as_object().expect("SYS")),
        backend: confvars["BE"]
            .as_object()
            .map(php_array)
            .unwrap_or_default(),
        env: HashMap::new(),
        boot_time: scenario["execTime"].as_i64().expect("exec time"),
    })
    .expect("instance boots");
    instance.set_fal(fal);
    (own, instance)
}

/// The random parts of a request (`RequestId`), as far as the recorded response shows them.
pub fn request_id(body: &str) -> RequestId {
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

/// The version suffix of files written to `typo3temp/` and of file icons and the theme Camino in
/// the checkout is their modification time.
pub fn normalize(body: &str) -> String {
    Regex::new(r"(typo3temp/assets/(?:css|js)/[0-9a-f]{32}\.(?:css|js)\?|/Icons/FileIcons/[a-z0-9]+\.gif\?|/(?:theme_camino|backend)/Resources/Public/[A-Za-z/.-]+\?)[0-9]+")
        .unwrap()
        .replace_all(body, "${1}<mtime>")
        .into_owned()
}

pub fn recorded_headers(response: &Json) -> Vec<(String, Vec<String>)> {
    response["headers"]
        .as_object()
        .into_iter()
        .flatten()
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

pub fn actual_headers(response: &Response) -> Vec<(String, Vec<String>)> {
    response
        .headers
        .all()
        .iter()
        .map(|(name, values)| (name.clone(), values.clone()))
        .collect()
}

pub fn run(
    environment: &Json,
    scenario: &Json,
    directory: &Path,
) -> Result<Response, typo3_frontend::Error> {
    // declared before the instance, so that the database is dropped after its connection
    let (_database, instance) = instance_with_database(environment, scenario, directory);
    let globals = RequestGlobals {
        exec_time: scenario["execTime"].as_i64().unwrap(),
        sim_access_time: scenario["simAccessTime"].as_i64().unwrap(),
        ..RequestGlobals::at(
            scenario["execTime"].as_i64().unwrap(),
            request_id(scenario["response"]["body"].as_str().unwrap()),
        )
    };
    let request = ServerRequest::get(scenario["url"].as_str().unwrap())?;
    Application::new(&instance).handle(request, globals)
}

/// The first line where two bodies differ, for the failure report.
pub fn first_difference(expected: &str, actual: &str) -> String {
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
