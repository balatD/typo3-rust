//! Replays the status report recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/StatusReportOracleTest.php`, and
//! tests the checks only the Rust server has.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use std::os::unix::fs::PermissionsExt;

use serde_json::{Value as Json, json};

#[test]
fn replays_recorded_requests() {
    module_requests::replay("status-report.json", &|_, _| {});
}

/// The class, the value and the message of a check in the report of a changed instance.
fn check(title: &str, sql: &[&str], change: impl Fn(&mut Json)) -> [String; 3] {
    let mut fixture = module_requests::fixture("status-report.json");
    let steps = &mut fixture["scenarios"]["files"]["steps"];
    steps.as_array_mut().unwrap().truncate(4);
    steps[3]["request"]["sql"] = json!(sql);
    change(&mut fixture["environment"]);
    let body = module_requests::last_response(&fixture, "files").body;
    let checks = body.split("<div class=\"statusreport\" data-severity=\"");
    for check in checks.skip(1) {
        let (class, rest) = check.split_once('"').unwrap();
        let text = |start: &str, end: &str| {
            let rest = rest.split_once(start).unwrap().1;
            rest.split_once(end).unwrap().0.trim().to_string()
        };
        if text("statusreport-title\">", "</div>") == title {
            let value = text("<strong>", "</strong>");
            return [
                class.into(),
                value,
                text("<br>", "\n                    </div>"),
            ];
        }
    }
    panic!("no check {title} in {body}");
}

fn unchanged(_: &mut Json) {}

fn registration(is_check: bool) -> Json {
    json!({"extension": "my_ext", "kind": "hook <b>", "class": "Vendor\\Guard", "isCheck": is_check})
}

#[test]
fn version_and_server() {
    let version = env!("CARGO_PKG_VERSION");
    let [class, value, message] = check("TYPO3", &[], unchanged);
    assert_eq!((&*class, &*value), ("success", "14.3.13"));
    assert!(message.starts_with(&format!("Rust port {version} of TYPO3 14.3.13.")));
    let [class, value, message] = check("Server", &[], unchanged);
    assert_eq!(
        (&*class, value),
        ("success", format!("typo3-rust {version}"))
    );
    assert!(message.contains("Database: SQLite 3."), "{message}");
}

#[test]
fn registrations_without_rust_code() {
    let with = |entries: Vec<Json>| {
        move |environment: &mut Json| environment["uncalled"] = json!(entries.clone())
    };
    const CHECKS: &str = "Checks of extensions";
    const REGISTRATIONS: &str = "Registrations of extensions";
    let entry = "<ul><li>my_ext: hook &lt;b&gt;: Vendor\\Guard</li></ul>";

    // a recording of PHP does not know
    assert_eq!(check(CHECKS, &[], unchanged)[..2], ["notice", "Unknown"]);
    assert_eq!(
        check(CHECKS, &[], with(vec![]))[..2],
        ["success", "All take place"]
    );
    let only_check = check(REGISTRATIONS, &[], with(vec![registration(true)]));
    assert_eq!(only_check[..2], ["success", "All are called"]);

    let [class, value, message] = check(CHECKS, &[], with(vec![registration(true)]));
    assert_eq!((&*class, &*value), ("danger", "1 do not take place"));
    assert!(message.ends_with(entry), "{message}");
    let [class, value, message] = check(REGISTRATIONS, &[], with(vec![registration(false)]));
    assert_eq!((&*class, &*value), ("warning", "1 without effect"));
    assert!(message.ends_with(entry), "{message}");
}

#[test]
fn differences_of_the_database() {
    const TITLE: &str = "Database schema";
    assert_eq!(check(TITLE, &[], unchanged), ["success", "Up to date", ""]);
    let with_cache = |environment: &mut Json| {
        environment["confVars"]["SYS"]["caching"]["cacheConfigurations"]["own"] = json!({});
    };
    let [class, value, message] = check(TITLE, &[], with_cache);
    assert_eq!((&*class, &*value), ("danger", "Out of date"));
    assert!(
        message.contains("<li>new table cache_own</li>"),
        "{message}"
    );
    assert!(message.contains("typo3-rust update"), "{message}");
    assert!(!message.contains("only you can decide"), "{message}");

    let sql = [
        "ALTER TABLE pages ADD COLUMN \"<b>own\" TEXT",
        "CREATE TABLE own (a TEXT)",
    ];
    let [class, value, message] = check(TITLE, &sql, unchanged);
    assert_eq!((&*class, &*value), ("notice", "Complete, with differences"));
    assert!(
        message.contains("<li>unused field pages.&lt;b&gt;own</li>"),
        "{message}"
    );
    assert!(message.contains("<li>unused table own</li>"), "{message}");
    assert!(!message.contains("typo3-rust update"), "{message}");
    assert_eq!(
        check(TITLE, &sql, with_cache)[..2],
        ["danger", "Out of date"]
    );
}

#[test]
fn users_with_the_password_of_the_demo() {
    const TITLE: &str = "Well-known password";
    let [class, value, message] = check(
        TITLE,
        &["UPDATE be_users SET username = '<b>' WHERE uid = 2"],
        unchanged,
    );
    assert_eq!((&*class, &*value), ("danger", "2 users"));
    assert!(
        message.ends_with("<ul><li>admin</li><li>&lt;b&gt;</li></ul>"),
        "{message}"
    );
    // nobody can log in as a disabled user, or with an unknown or empty hash
    let sql = [
        "UPDATE be_users SET disable = 1 WHERE uid = 2",
        "UPDATE be_users SET password = 'password' WHERE uid = 1",
    ];
    let [class, value, message] = check(TITLE, &sql, unchanged);
    assert_eq!(
        [&*class, &*value, &*message],
        ["success", "Nobody uses it", ""]
    );

    let many: String = (100..111)
        .map(|uid| format!("INSERT INTO be_users (uid, username, password) VALUES ({uid}, 'user{uid}', '$2y$04${uid}');"))
        .collect();
    let sql = [sql[0], sql[1], &many];
    let [class, value, message] = check(TITLE, &sql, unchanged);
    assert_eq!((&*class, &*value), ("notice", "Not complete"));
    assert!(
        message.starts_with("2 users are not checked yet"),
        "{message}"
    );
}

#[test]
fn image_library() {
    let set = |name: &'static str, value: Json| {
        move |environment: &mut Json| environment["confVars"]["GFX"][name] = value.clone()
    };
    let disabled = check("Image library", &[], set("processor_enabled", json!(false)));
    assert_eq!(disabled[..2], ["info", "Disabled"]);
    let missing = check(
        "Image library",
        &[],
        set("processor_path", json!("/nowhere/")),
    );
    assert_eq!(missing[..2], ["danger", "Not usable"]);

    // GraphicsMagick knows "-version" only as the first option of a command
    let folder = std::env::temp_dir().join(format!("typo3-rust-gm-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let script =
        "#!/bin/sh\n[ \"$2\" = -version ] && echo 'GraphicsMagick 1.3.50 2026-12-02 Q16'\n";
    let binary = folder.join("gm");
    std::fs::write(&binary, script).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = json!(format!("{}/", folder.display()));
    let found = check("Image library", &[], |environment| {
        environment["confVars"]["GFX"]["processor"] = json!("GraphicsMagick");
        environment["confVars"]["GFX"]["processor_path"] = path.clone();
    });
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(found, ["success", "GraphicsMagick 1.3.50", ""]);
}

#[test]
fn folders_that_cannot_be_written() {
    assert_eq!(
        check("File System", &[], unchanged),
        ["success", "Writable", ""]
    );
    // a file where the folder should be
    let optional = check("File System", &[], |environment| {
        environment["files"]["other"] = "".into();
        environment["confVars"]["BE"]["fileadminDir"] = "other/".into();
    });
    let message = "<ul><li>other/ should be writable.</li></ul>";
    assert_eq!(optional, ["warning", "Not writable", message]);
    let [class, _, message] = check("File System", &[], |environment| {
        environment["files"]["typo3temp/assets"] = "".into();
    });
    assert_eq!(class, "danger");
    assert_eq!(
        message,
        "<ul><li>typo3temp/assets/ has to be writable.</li></ul>"
    );
}
