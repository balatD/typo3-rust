//! The files `typo3-rust new-extension` writes register the table and the plugin.

mod common;

use std::collections::HashMap;

use common::package;
use typo3_configuration::array::at;
use typo3_configuration::localconf::{Site, create};
use typo3_configuration::{Instance, TimeZone, Value, tca};
use typo3_core::PackageManager;

macro_rules! template {
    ($file:literal) => {
        include_str!(concat!("../../server/src/tool/template/", $file))
    };
}

#[test]
fn the_template_registers_a_table_and_a_plugin() {
    let directory = tempfile::tempdir().unwrap();
    for (path, content) in [
        ("ext_localconf.yaml", template!("ext_localconf.yaml")),
        ("Configuration/TCA/tx_item.yaml", template!("item.yaml")),
        (
            "Configuration/TCA/Overrides/tt_content.yaml",
            template!("tt_content.yaml"),
        ),
    ] {
        let path = directory.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let content = content.replace("__key__", "book_list");
        std::fs::write(path, content.replace("__Name__", "BookList")).unwrap();
    }
    let mut active: Vec<_> = ["core", "extbase", "fluid", "frontend"]
        .iter()
        .map(|key| package(key, "/missing/"))
        .collect();
    active.push(package(
        "book_list",
        &format!("{}/", directory.path().display()),
    ));
    let packages = PackageManager { active };
    let env = HashMap::new();
    let conf = create(Site {
        packages: &packages,
        config_path: "/missing",
        context: "Production",
        env: &env,
        now: 0,
    })
    .unwrap()
    .conf;
    let class = "Vendor\\BookList\\Controller\\ItemController";
    let extensions = ["EXTCONF", "extbase", "extensions", "BookList"];
    let controller = ["plugins", "Items", "controllers", class, "alias"];
    let path = [&extensions[..], &controller].concat();
    assert_eq!(at(&conf, &path), Some(&"Item".into()));

    let tca = tca::create(Instance {
        packages: &packages,
        conf: &conf,
        now: 0,
        timezone: TimeZone::Utc,
        locales: &[],
        env: &env,
        context: "Production",
    })
    .unwrap();
    assert!(at(&tca, &["tt_content", "types", "booklist_items"]).is_some());
    let allowed = at(&tca, &["pages", "ctrl", "defaultAllowedRecordTypes"]);
    let allowed = allowed.and_then(Value::as_array).unwrap();
    assert!(
        allowed
            .values()
            .any(|table| table.as_str() == Some("tx_item"))
    );
    let label = at(&tca, &["tx_item", "columns", "title", "label"]);
    let expected = "LLL:EXT:book_list/Resources/Private/Language/locallang.xlf:item.title";
    assert_eq!(label, Some(&expected.into()));
}
