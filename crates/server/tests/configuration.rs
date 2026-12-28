//! What requests and extensions get of the configuration: the time zone, and nothing about the database.

#[path = "../../extbase/tests/oracle_extension/mod.rs"]
mod oracle_extension;
mod support;

use std::path::PathBuf;
use std::rc::Rc;

use support::{repository, snapshot};
use typo3_console::{Output, Verbosity};
use typo3_extbase::Extension;
use typo3_extbase::command::Command;
use typo3_php::datetime::default_timezone;
use typo3_server::environment::migrate;
use typo3_server::local::LocalInstance;
use typo3_server::{Config, Registration, command};

fn register(registration: &mut Registration) {
    let extensions = oracle_extension::extensions();
    registration.extensions.extend(extensions);
    registration.user_functions.register(
        "Vendor\\Demo->hello",
        Rc::new(|_, _, _| Ok(format!("zone {}", default_timezone().name()).into())),
    );
    let zone = Command::new("demo:zone", "", |_, _, output| {
        output.writeln(&default_timezone().name())?;
        Ok(0)
    });
    let variables = Command::new("demo:variables", "", |context, _, output| {
        let variables = context.extbase.services().configuration_variables();
        let json = typo3_php::format::json_encode(&variables.into(), 0).unwrap();
        output.write_raw(&String::from_utf8(json).unwrap())?;
        Ok(0)
    });
    registration
        .extensions
        .push(Extension::new("demo").command(zone).command(variables));
}

/// An instance with own files and these additional settings.
fn instance(settings: &str) -> (tempfile::TempDir, Config) {
    let directory = tempfile::TempDir::new().unwrap();
    snapshot(directory.path());
    let path = directory.path().join("instance.json");
    let recording = std::fs::read_to_string(&path).unwrap();
    let mut environment: serde_json::Value = serde_json::from_str(&recording).unwrap();
    // Those of the testing framework
    let packages = environment["packages"].as_array_mut().unwrap();
    let is_known = |key: &str| !["json_response", "private_container"].contains(&key);
    packages.retain(|package| is_known(package["key"].as_str().unwrap()));
    std::fs::write(&path, environment.to_string()).unwrap();
    let config = Config {
        instance: directory.path().to_path_buf(),
        repository: repository(),
        extensions: PathBuf::new(),
        register,
    };
    assert!(migrate(&config, &[]).unwrap());
    std::fs::remove_file(&path).unwrap();
    let database = directory.path().join("database.sqlite");
    let database = typo3_database::Connection::open(&database.to_string_lossy()).unwrap();
    let data = "UPDATE sys_template SET config = config || char(10) || 'page.40 = TEXT' || char(10) \
        || 'page.40.data = context:date:timezone' || char(10) || 'page.40.wrap = <i>|</i>'";
    database.execute_batch(data).unwrap();
    let file = directory.path().join("typo3conf/system/additional.yaml");
    std::fs::write(file, settings).unwrap();
    (directory, config)
}

fn run(config: &Config, name: &str) -> String {
    let output = Output::buffers(Verbosity::Normal, false);
    let code = command::run_with(config, &[name.to_string()], &output);
    assert_eq!(code, 0, "{}", output.error().fetch());
    output.fetch()
}

fn zone(name: &str) -> String {
    format!("- set: {{path: [SYS, phpTimeZone], value: '{name}'}}\n")
}

#[test]
fn each_request_has_the_zone_of_its_instance() {
    let (_first, berlin) = instance(&zone("Europe/Berlin"));
    let (_second, new_york) = instance(&zone("America/New_York"));
    let (_third, unset) = instance("[]\n");
    // On one thread, so the last one that boots leaves its zone
    let sites = [&berlin, &new_york, &unset].map(|config| LocalInstance::boot(config).unwrap());
    let zones = ["Europe/Berlin", "America/New_York", "UTC"];
    for (site, zone) in sites.iter().zip(zones) {
        let body = site.get("http", "localhost", "/").body;
        assert!(body.contains(&format!("zone {zone}")), "{zone}: {body}");
        assert!(body.contains(&format!("<i>{zone}</i>")), "{zone}: {body}");
    }
    // The last request was one of another instance
    for (site, zone) in sites.iter().zip(zones) {
        let session = site.log_in("admin", "localhost").unwrap();
        let url = session.url("main", "").unwrap();
        assert_eq!(site.request(&session.request(&url, None)).status, 200);
        assert_eq!(default_timezone().name(), zone, "in the backend");
    }
    drop(sites);
    assert_eq!(run(&berlin, "demo:zone"), "Europe/Berlin\n");
    assert_eq!(run(&unset, "demo:zone"), "UTC\n");
}

#[test]
fn a_zone_that_does_not_exist_is_an_error() {
    let (_directory, config) = instance(&zone("Europe/Bochum"));
    let error = LocalInstance::boot(&config).err().unwrap().to_string();
    assert!(
        error.contains("SYS.phpTimeZone \"Europe/Bochum\""),
        "{error}"
    );
}

#[test]
fn extensions_do_not_get_the_connections() {
    let settings = "\
- set: {path: [DB, Connections, Archive], value: {driver: mysqli, host: db.example.com, user: SECRETUSER, password: TOPSECRET}}
- set: {path: [DB, TableMapping, tx_archive], value: Archive}
- set: {path: [SC_OPTIONS, scheduler, tasks, Vendor\\Task, options], value: {tables: {sys_log: {dateField: tstamp}}}}
- set: {path: [SC_OPTIONS, other, hook], value: {key: OTHERHOOK}}
";
    let (_directory, config) = instance(settings);
    let variables = run(&config, "demo:variables");
    assert!(
        variables.contains("\"DB\":{\"TableMapping\":{\"tx_archive\":\"Archive\"}}"),
        "{variables}"
    );
    assert!(
        variables.contains("\"dateField\":\"tstamp\""),
        "{variables}"
    );
    assert!(variables.contains("\"cacheConfigurations\""), "{variables}");
    let environment = typo3_server::environment::load_environment(&config).unwrap();
    for (place, text) in [
        ("variables", variables),
        ("environment", environment.to_string()),
    ] {
        for secret in ["TOPSECRET", "SECRETUSER", "db.example.com", "Connections"] {
            assert!(!text.contains(secret), "{secret} is in the {place}");
        }
    }
    assert!(!run(&config, "demo:variables").contains("OTHERHOOK"));
}
