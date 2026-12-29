//! Conditions in the user TSconfig with functions an extension adds in PHP, and files beside an
//! extension. The recording of the
//! original (`crates/backend/tests/user_ts_config.rs`) has everything the core knows.

use std::cell::RefCell;

use typo3_authentication::security::{HashService, SecurityAspect};
use typo3_authentication::{BackendUser, Context, Database, Error};
use typo3_condition::{ConditionProvider, ConditionProviders};
use typo3_core::event::CoreEvent;
use typo3_core::{Environment, Events, Package, PackageManager, Tca};
use typo3_database::Connection;
use typo3_php::{Array, Key, Value};

/// The TSconfig `a` of a user, and what is reported. `functions` is the file an extension has.
/// A source that begins with "EXT:" is an included file.
fn ts_config(
    source: &str,
    is_admin: bool,
    functions: Option<&str>,
) -> Result<(String, usize), Error> {
    ts_config_with(source, is_admin, functions, &Events::default())
}

fn ts_config_with(
    source: &str,
    is_admin: bool,
    functions: Option<&str>,
    events: &Events,
) -> Result<(String, usize), Error> {
    let root = std::env::temp_dir().join(format!(
        "t3-tsconfig-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let directory = root.join("own/Configuration");
    std::fs::create_dir_all(&directory).unwrap();
    if let Some(functions) = functions {
        std::fs::write(directory.join(functions), "typoscript").unwrap();
    }
    std::fs::write(directory.join("User.tsconfig"), "a = package").unwrap();
    std::fs::write(root.join("own/inside.tsconfig"), "a = inside").unwrap();
    std::fs::write(root.join("outside.tsconfig"), "a = outside").unwrap();
    let packages = PackageManager {
        active: vec![Package {
            key: "own".into(),
            composer_name: None,
            path: "/instance/own/".into(),
        }],
    };
    let environment = Environment {
        project_path: "/instance".into(),
        public_path: "/instance".into(),
        mounts: vec![("/instance/".into(), root.clone())],
        ..Environment::default()
    };
    let connection = Connection::open_in_memory().unwrap();
    let (tca, nothing) = (Tca::new(Default::default()), Array::new());
    let context = Context {
        database: Database {
            connection: &connection,
            tca: &tca,
        },
        backend: &nothing,
        system: &nothing,
        frontend: &nothing,
        hash: &HashService {
            encryption_key: "key".into(),
        },
        environment: &environment,
        packages: &packages,
        tca: &tca,
        application_context: "Production",
        env: &[("OWN_VARIABLE".to_string(), "set".to_string())].into(),
        exec_time: 1733402096,
        now: 1733402096,
        remote_address: "127.0.0.1",
        log_ip: String::new(),
        security: &RefCell::new(SecurityAspect::default()),
        form_protection_token: &RefCell::default(),
        events,
    };
    let mut user = BackendUser::new(&context);
    let record = [
        ("uid", Value::Int(7)),
        ("admin", Value::Int(is_admin.into())),
        (
            match source.starts_with("EXT:") {
                true => "tsconfig_includes",
                false => "TSconfig",
            },
            source.into(),
        ),
    ];
    user.user = Some(record.into_iter().collect());
    let result = user.ts_config(&context);
    std::fs::remove_dir_all(&root).unwrap();
    let value = result?
        .get(&Key::from("a"))
        .and_then(|value| value.as_str().map(str::to_string));
    Ok((value.unwrap_or_default(), user.ts_config_reports().len()))
}

#[test]
fn functions_of_extensions_are_not_guessed() {
    let source = "[isIntern()]\na = then\n[else]\na = else\n[end]";
    // No extension has functions: TYPO3 itself does not know it, either
    assert_eq!(ts_config(source, false, None), Ok(("else".into(), 2)));
    // One has, and only PHP knows whether it is true
    for file in ["ExpressionLanguage.php", "ExpressionLanguage.yaml"] {
        let error = ts_config(source, false, Some(file)).unwrap_err();
        let Error::Unsupported(what) = error else {
            panic!("{error}");
        };
        assert!(
            what.contains("extension own") && what.contains("[isIntern()]"),
            "{what}"
        );
    }
    let functions = Some("ExpressionLanguage.php");
    // An administrator can log in to change it
    assert_eq!(ts_config(source, true, functions), Ok(("else".into(), 2)));
    let source = "[intern == 1]\na = then\n[else]\na = else\n[end]";
    assert!(ts_config(source, false, functions).is_err());
    // What no function can change is false
    for condition in ["{$constant}", "1 == ", "(1"] {
        let source = format!("[{condition}]\na = then\n[else]\na = else\n[end]");
        assert_eq!(
            ts_config(&source, false, functions),
            Ok(("else".into(), 2)),
            "{condition}"
        );
    }
    // Other conditions work as ever
    let source = "[backend.user.userId == 7 && getenv(\"OWN_VARIABLE\") == \"set\"]\na = 1\n[end]";
    assert_eq!(ts_config(source, false, functions), Ok(("1".into(), 0)));
}

/// A function with Rust code is no longer unknown; another one of the same extension still is.
#[test]
fn functions_in_rust_are_known() {
    let listener = |event: &mut dyn std::any::Any| {
        let event: &mut ConditionProviders = event.downcast_mut().unwrap();
        // There is no page, and so no site
        assert!((event.site_of_page)(1).is_none());
        let provider = ConditionProvider::new("typoscript")
            .function("isIntern", |_, _| Ok(true.into()))
            .variable("intern", 1.into());
        // Not for conditions in TypoScript
        let other = ConditionProvider::new("site").function("isOther", |_, _| Ok(true.into()));
        event.providers.extend([provider, other]);
        Ok(())
    };
    let class = ConditionProviders::CLASS.to_string();
    let events = Events::new([(class, std::rc::Rc::new(listener) as _)]);
    let result = |condition: &str| {
        let source = format!("[{condition}]\na = then\n[else]\na = else\n[end]");
        ts_config_with(&source, false, Some("ExpressionLanguage.yaml"), &events)
    };
    for condition in ["isIntern()", "intern == 1", "isIntern() && intern == 1"] {
        assert_eq!(result(condition), Ok(("then".into(), 0)), "{condition}");
    }
    assert!(result("isOther()").is_err());
}

#[test]
fn included_files_are_in_their_extension() {
    let included = |path: &str| ts_config(path, false, None).unwrap().0;
    assert_eq!(included("EXT:own/inside.tsconfig"), "inside");
    assert_eq!(
        included("EXT:own/Configuration/../inside.tsconfig"),
        "inside"
    );
    // The file of the extension with the old name is what remains
    assert_eq!(included("EXT:own/../outside.tsconfig"), "package");
    assert_eq!(
        included("EXT:own/Configuration/../../outside.tsconfig"),
        "package"
    );
}
