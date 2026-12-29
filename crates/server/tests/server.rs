//! Boots the server on a random port with a snapshot built from the backend oracle's
//! environment (plus a site with one page) and requests a frontend page, the backend login,
//! a public resource and files outside the public resources.

#[path = "../../extbase/tests/oracle_extension/mod.rs"]
mod oracle_extension;
mod support;

use std::path::PathBuf;
use std::rc::Rc;

use support::{get, repository, snapshot, start};
use typo3_extbase::Extension;
use typo3_server::Config;
use typo3_server::environment::migrate;
use typo3_server::event::DataHandlerHook;
use typo3_server::local::LocalInstance;

#[test]
fn serves_frontend_backend_and_resources() {
    let directory = tempfile::TempDir::new().unwrap();
    snapshot(directory.path());
    let config = Config {
        instance: directory.path().to_path_buf(),
        repository: repository(),
        extensions: PathBuf::new(),
        register: |registration| {
            registration
                .extensions
                .extend(oracle_extension::extensions());
            registration.user_functions.register(
                "Vendor\\Demo->hello",
                Rc::new(|_, _, _| Ok("hello from a user function".into())),
            );
        },
    };
    let (_runtime, port) = start(config);

    let (status, _, body) = get(port, "/");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("<h1>Hello from Rust</h1>"), "{body}");
    assert!(body.contains("second index"), "{body}");
    assert!(body.contains("hello from a user function"), "{body}");

    let (status, head, body) = get(port, "/typo3/login");
    assert_eq!(status, 200, "{body}");
    assert!(head.contains("set-cookie: typo3nonce_"), "{head}");
    assert!(body.contains("id=\"typo3-login-form\""), "{body}");

    let (status, head, _) = get(
        port,
        "/typo3/sysext/backend/Resources/Public/Css/backend.css?1700000000",
    );
    assert_eq!(status, 200);
    assert!(head.contains("content-type: text/css"), "{head}");

    let (_, _, body) = get(port, "/typo3/sysext/core/Classes/Core/Bootstrap.php");
    assert!(!body.contains("<?php"), "PHP sources are not public");
}

#[test]
fn public_files_stay_below_their_directory() {
    let directory = tempfile::TempDir::new().unwrap();
    let outside = tempfile::TempDir::new().unwrap();
    let secret = outside.path().join("secret.txt");
    std::fs::write(&secret, "a secret").unwrap();
    snapshot(directory.path());
    let temporary = directory.path().join("typo3temp");
    std::fs::create_dir_all(temporary.join("var")).unwrap();
    std::fs::write(temporary.join("var/upload.txt"), "a secret").unwrap();
    std::fs::write(temporary.join("asset.txt"), "an asset").unwrap();
    std::os::unix::fs::symlink(&secret, temporary.join("link.txt")).unwrap();
    let (_runtime, port) = start(Config {
        instance: directory.path().to_path_buf(),
        repository: repository(),
        extensions: PathBuf::new(),
        register: |_| {},
    });

    assert_eq!(get(port, "/typo3temp/asset.txt").2, "an asset");
    let secret = secret.to_string_lossy();
    for path in [
        format!("/typo3temp/{secret}"),
        format!("/typo3temp/%2F{}", secret.trim_start_matches('/')),
        "/typo3temp/../database.sqlite".into(),
        "/typo3temp/%2e%2e/database.sqlite".into(),
        "/typo3temp/link.txt".into(),
        "/typo3temp/var/upload.txt".into(),
        "/typo3temp//var/upload.txt".into(),
        "/typo3temp/VAR/upload.txt".into(),
    ] {
        let (_, _, body) = get(port, &path);
        assert!(!body.contains("a secret"), "{path} is public");
        assert!(!body.contains("SQLite format"), "{path} is public");
    }
}

/// An instance with its own files instead of the recording of PHP.
fn instance() -> (tempfile::TempDir, Config) {
    let directory = tempfile::TempDir::new().unwrap();
    snapshot(directory.path());
    let path = directory.path().join("instance.json");
    let mut environment: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    // Those of the testing framework
    let packages = environment["packages"].as_array_mut().unwrap();
    packages.retain(|package| {
        !["json_response", "private_container"].contains(&package["key"].as_str().unwrap())
    });
    std::fs::write(&path, environment.to_string()).unwrap();
    let config = Config {
        instance: directory.path().to_path_buf(),
        repository: repository(),
        extensions: PathBuf::new(),
        register: |registration| {
            registration
                .extensions
                .extend(oracle_extension::extensions());
        },
    };
    assert!(migrate(&config, &[]).unwrap());
    std::fs::rename(
        directory.path().join("instance.json"),
        directory.path().join("instance.json.old"),
    )
    .unwrap();
    (directory, config)
}

#[test]
fn an_instance_runs_without_the_recording_of_php() {
    let (_directory, config) = instance();
    let (_runtime, port) = start(config);
    let (status, _, body) = get(port, "/");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("<h1>Hello from Rust</h1>"), "{body}");
    assert!(body.contains("second index"), "{body}");
    let (status, head, body) = get(port, "/typo3/login");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("id=\"typo3-login-form\""), "{body}");
    assert!(
        head.contains("img-src") && head.contains("*.ytimg.com"),
        "{head}"
    );
}

#[test]
fn a_forged_request_is_no_problem_of_the_site() {
    let (directory, mut config) = instance();
    let typoscript = "config.contentObjectExceptionHandler = 1\npage = PAGE\npage.1 = USER\npage.1.userFunc = Vendor\\Demo->forged\npage.2 = USER\npage.2.userFunc = Vendor\\Demo->broken\n";
    let database = directory.path().join("database.sqlite");
    typo3_database::Connection::open(&database.to_string_lossy())
        .unwrap()
        .execute_batch(&format!("UPDATE sys_template SET config = '{typoscript}'"))
        .unwrap();
    config.register = |registration| {
        registration
            .extensions
            .extend(oracle_extension::extensions());
        for (name, code) in [("forged", 1581862823), ("broken", 1291064151)] {
            let message = name.to_string();
            registration.user_functions.register(
                &format!("Vendor\\Demo->{name}"),
                Rc::new(move |_, _, _| {
                    let message = message.clone();
                    Err(typo3_frontend::Error::Exception { code, message })
                }),
            );
        }
    };
    let response = LocalInstance::boot(&config)
        .unwrap()
        .get("http", "localhost", "/");
    assert_eq!(response.status, 200, "{}", response.body);
    assert_eq!(response.body.matches("Oops, an error").count(), 2);
    assert_eq!(response.problems.len(), 1, "{:?}", response.problems);
    let problem = &response.problems[0];
    assert!(
        problem.ends_with("Exception 1291064151: broken"),
        "{problem}"
    );
}

struct Guard;

impl DataHandlerHook for Guard {}

#[test]
fn the_status_report_knows_the_hooks_with_rust_code() {
    let (directory, mut config) = instance();
    let hooks = "\nSC_OPTIONS:\n  t3lib/class.t3lib_tcemain.php:\n    processDatamapClass:\n      guard: My\\Guard\n      other: My\\Other\n";
    let system = directory.path().join("typo3conf/system");
    std::fs::write(system.join("extensions.yaml"), "- reports\n").unwrap();
    let settings = system.join("settings.yaml");
    let yaml = std::fs::read_to_string(&settings).unwrap();
    std::fs::write(&settings, yaml + hooks).unwrap();
    config.register = |registration| {
        registration
            .extensions
            .extend(oracle_extension::extensions());
        let guarded = Extension::new("guarded").data_handler_hook("My\\Guard", Guard);
        registration.extensions.push(guarded);
    };
    let site = LocalInstance::boot(&config).unwrap();
    let session = site.log_in("admin", "localhost").unwrap();
    let url = session.url("system_reports_status", "").unwrap();
    let response = site.request(&session.request(&url, None));
    assert_eq!(response.status, 200, "{}", response.body);
    assert!(response.body.contains("My\\Other"), "{}", response.body);
    assert!(!response.body.contains("My\\Guard"), "{}", response.body);
}

#[test]
fn configuration_and_database_are_never_served() {
    let (directory, config) = instance();
    let write = |path: &str, content: &str| {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    let additional = "# TOPSECRET\n- set: {path: [SYS, sitename], value: a}\n";
    write("typo3conf/system/additional.yaml", additional);
    write("database.sqlite.20260101-000000", "SQLite format 3");
    write("fileadmin/a.txt", "a file");
    write("typo3temp/a.txt", "a file");
    let link = |target: &str, name: &str| {
        let target = directory.path().join(target);
        std::os::unix::fs::symlink(target, directory.path().join(name)).unwrap();
    };
    link("typo3conf", "fileadmin/configuration");
    link("database.sqlite", "fileadmin/database");
    let (_runtime, port) = start(config);
    // Otherwise the addresses below prove nothing
    assert_eq!(get(port, "/fileadmin/a.txt").2, "a file");

    let mut paths = Vec::new();
    for file in [
        "typo3conf/system/settings.yaml",
        "typo3conf/system/additional.yaml",
        "typo3conf/system/extensions.yaml",
        "typo3conf/sites/main/config.yaml",
        "database.sqlite",
        "database.sqlite.20260101-000000",
        "instance.json.old",
    ] {
        let (first, rest) = file.split_at(1);
        paths.extend([
            format!("/{file}"),
            format!("//{file}"),
            format!("/./{file}"),
            format!("/%2e/{file}"),
            format!("/{}", file.replace('/', "//")),
            format!("/{}", file.replace('/', "%2f")),
            format!("/{}", file.replace('/', "%252f")),
            format!("/{}", file.replace('.', "%2e")),
            format!("/%{:02x}{rest}", first.as_bytes()[0]),
            format!("/{}", file.to_uppercase()),
            format!("/instance/{file}"),
            format!("/{file}?a=b"),
        ]);
        for directory in [
            "fileadmin",
            "typo3temp",
            "FILEADMIN",
            "typo3/sysext/core/Resources/Public",
        ] {
            let up = "../".repeat(directory.split('/').count());
            for up in [
                up.clone(),
                up.replace("..", "%2e%2e"),
                up.replace("..", ".%2E"),
                up.replace('/', "%2F"),
                up.replace('/', "//"),
            ] {
                paths.push(format!("/{directory}/{up}{file}"));
            }
        }
    }
    paths.extend([
        "/fileadmin/configuration/system/settings.yaml".into(),
        "/fileadmin/database".into(),
        format!(
            "/fileadmin/{}/typo3conf/system/settings.yaml",
            directory.path().display()
        ),
    ]);
    for path in paths {
        let (_, _, body) = get(port, &path);
        for secret in [
            "encryptionKey",
            "TOPSECRET",
            "The active extensions",
            "rootPageId",
            "SQLite format",
        ] {
            assert!(!body.contains(secret), "{path} is public");
        }
    }
}

#[test]
fn only_public_storages_are_served() {
    let (directory, config) = instance();
    let write = |path: &str, content: &str| {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    let database = directory.path().join("database.sqlite");
    let database = typo3_database::Connection::open(&database.to_string_lossy()).unwrap();
    for (path, path_type, is_public, is_online) in [
        ("media/", "relative", 1, 1),
        ("media/deep/", "relative", 1, 1),
        ("private/", "relative", 0, 1),
        ("offline/", "relative", 1, 0),
        ("absolute/", "absolute", 1, 1),
        ("typo3conf/", "relative", 1, 1),
        ("TYPO3CONF/sites/", "relative", 1, 1),
        ("up/../typo3conf/", "relative", 1, 1),
        ("../", "relative", 1, 1),
        ("/", "relative", 1, 1),
        ("snapshots/", "relative", 1, 1),
    ] {
        let xml = typo3_resource::flexform::local_driver_configuration_xml(path, path_type, true);
        let row = [
            ("name", typo3_database::Value::from(path)),
            ("driver", "Local".into()),
            ("configuration", xml.as_str().into()),
            ("is_public", typo3_database::Value::Int(is_public)),
            ("is_online", typo3_database::Value::Int(is_online)),
        ];
        let row = row.map(|(name, value)| (name.to_string(), value));
        database
            .insert("sys_file_storage", &row.into_iter().collect())
            .unwrap();
    }
    drop(database);
    for name in [
        "media",
        "media/deep",
        "private",
        "offline",
        "absolute",
        "typo3conf",
        "typo3conf/sites",
        "up",
        "snapshots",
    ] {
        write(&format!("{name}/a.txt"), "CONTENT");
    }
    write("a.txt", "CONTENT");
    write("media/.htpasswd-test", "CONTENT");
    write("media/.hidden/a.txt", "CONTENT");
    let (_runtime, port) = start(config);
    for (path, is_served) in [
        ("/media/a.txt", true),
        ("/media/deep/a.txt", true),
        ("/media/.htpasswd-test", false),
        ("/media/%2ehtpasswd-test", false),
        ("/media/.hidden/a.txt", false),
        ("/media/../private/a.txt", false),
        ("/private/a.txt", false),
        ("/offline/a.txt", false),
        ("/absolute/a.txt", false),
        ("/typo3conf/a.txt", false),
        ("/TYPO3CONF/sites/a.txt", false),
        ("/typo3conf/sites/a.txt", false),
        ("/up/../typo3conf/a.txt", false),
        ("/snapshots/a.txt", false),
        ("/a.txt", false),
    ] {
        assert_eq!(get(port, path).2.contains("CONTENT"), is_served, "{path}");
    }
}

#[test]
fn a_larger_request_is_refused() {
    use std::io::{Read, Write};
    let (directory, config) = instance();
    let path = directory.path().join("typo3conf/system/settings.yaml");
    let settings = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, settings + "SERVER: {maxRequestSize: 1}\n").unwrap();
    let (_runtime, port) = start(config);
    let post = |size: usize, chunked: bool| {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let length = match chunked {
            true => "Transfer-Encoding: chunked".to_string(),
            false => format!("Content-Length: {size}"),
        };
        let head = format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/x-www-form-urlencoded\r\n{length}\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).unwrap();
        let body = vec![b'a'; size];
        // The server may answer before it has everything
        let _ = match chunked {
            true => write!(stream, "{size:x}\r\n")
                .and_then(|()| stream.write_all(&body))
                .and_then(|()| stream.write_all(b"\r\n0\r\n\r\n")),
            false => stream.write_all(&body),
        };
        let mut response = Vec::new();
        let _ = stream.read_to_end(&mut response);
        String::from_utf8_lossy(&response)
            .split(' ')
            .nth(1)
            .unwrap_or_default()
            .to_string()
    };
    let limit = 1024 * 1024;
    for chunked in [false, true] {
        assert_eq!(post(limit, chunked), "200");
        assert_eq!(post(limit + 1, chunked), "413");
    }
}

/// The settings name the database: a file of SQLite elsewhere, or a server. Without them it
/// is `database.sqlite` of the instance.
#[test]
fn the_database_of_the_settings_is_opened() {
    use typo3_server::local::LocalInstance;
    let (directory, config) = instance();
    let settings = directory.path().join("typo3conf/system/settings.yaml");
    let original = std::fs::read_to_string(&settings).unwrap();
    let with =
        |database: &str| std::fs::write(&settings, format!("{original}\n{database}\n")).unwrap();

    std::fs::create_dir(directory.path().join("data")).unwrap();
    let moved = directory.path().join("data/site.sqlite");
    std::fs::rename(directory.path().join("database.sqlite"), &moved).unwrap();
    with("DB: {Connections: {Default: {driver: pdo_sqlite, path: data/site.sqlite}}}");
    let site = LocalInstance::boot(&config).unwrap_or_else(|error| panic!("{error}"));
    let response = site.get("http", "localhost", "/");
    assert_eq!(response.status, 200);
    drop(site);
    assert!(!directory.path().join("database.sqlite").exists());

    // A server nobody runs: the error says where it was looked for, and no credentials. The
    // password comes from the environment, as the documentation recommends.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    with(&format!(
        "DB: {{Connections: {{Default: {{driver: pdo_pgsql, host: 127.0.0.1, port: {port}, dbname: site, \
         user: secret-user, password: {{$get: {{env: PATH}}}}, sslmode: disable}}}}}}"
    ));
    let error = LocalInstance::boot(&config)
        .err()
        .expect("no server")
        .to_string();
    assert!(
        error.contains(&format!(
            "PostgreSQL at 127.0.0.1:{port}, database \"site\""
        )),
        "{error}"
    );
    assert!(!error.contains("secret-user"), "{error}");
    assert!(!error.contains(&std::env::var("PATH").unwrap()), "{error}");

    // Tests run on a copy, and there is no copy of the database of a server: nothing is booted
    // that would write into the one of the instance.
    let copy = typo3_server::testing::TestInstance::boot_copy(&config, |_| Ok(()));
    let error = copy.err().expect("no copy").to_string();
    assert!(
        error.starts_with("unsupported: a copy of an instance whose database is on a server"),
        "{error}"
    );
    assert!(!error.contains("secret-user"), "{error}");

    // A password alone chooses no database: that is said, and not answered with the file.
    with("DB: {Connections: {Default: {password: SECRET-unused, port: 3306}}}");
    let error = typo3_server::database::parameters(&config)
        .expect_err("no driver")
        .to_string();
    assert!(
        error.contains("DB.Connections.Default has password, port but no `driver`"),
        "{error}"
    );
    assert!(!error.contains("SECRET-unused"), "{error}");
    // Nothing set is the file.
    with("DB: {Connections: {Default: {}}}");
    let chosen = typo3_server::database::parameters(&config).unwrap();
    assert_eq!(chosen.path, Some(directory.path().join("database.sqlite")));

    // A setting this port does not have is named.
    with("DB: {Connections: {Default: {driver: mysqli, host: db, persistent: true}}}");
    let error = LocalInstance::boot(&config)
        .err()
        .expect("unsupported")
        .to_string();
    assert!(
        error.contains("DB.Connections.Default.persistent"),
        "{error}"
    );
}

/// An instance that is dropped lets go of its database connection and of itself.
#[test]
fn a_dropped_instance_is_gone() {
    use typo3_server::local::LocalInstance;
    let (_directory, config) = instance();
    let site = LocalInstance::boot(&config).unwrap();
    assert_eq!(site.get("http", "localhost", "/").status, 200);
    assert_eq!(site.get("http", "localhost", "/typo3/login").status, 200);
    let connection = std::rc::Rc::downgrade(&site.instance.connection);
    // Nothing a request built still refers to the instance.
    assert_eq!(connection.strong_count(), 1);
    drop(site);
    assert!(
        connection.upgrade().is_none(),
        "{} still hold the connection",
        connection.strong_count()
    );
}
