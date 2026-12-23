//! Boots the server on a random port with a snapshot built from the backend oracle's
//! environment (plus a site with one page) and requests a frontend page, the backend login,
//! a public resource and files outside the public resources.

#[path = "../../extbase/tests/oracle_extension/mod.rs"]
mod oracle_extension;
mod support;

use std::path::PathBuf;
use std::rc::Rc;

use support::{get, repository, snapshot, start};
use typo3_server::Config;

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
