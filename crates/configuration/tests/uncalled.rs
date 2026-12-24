//! The registrations no Rust code calls.

mod common;
#[path = "common/recordings.rs"]
mod recordings;

use std::path::Path;

use common::package;
use recordings::{sysext, with_files};
use tempfile::TempDir;
use typo3_configuration::uncalled::{IMPLEMENTED, registrations, registrations_of};
use typo3_configuration::{Value, load};
use typo3_core::{Package, PackageManager};

fn yaml(source: &str) -> Value {
    typo3_site::yaml::parse(source, false).unwrap()
}

/// All system extensions in the loading order of the recording.
fn all() -> PackageManager {
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/localconf.json")).unwrap();
    let keys = recording["instances"]["all"]["packages"]
        .as_array()
        .unwrap();
    let active: Vec<Package> = keys
        .iter()
        .map(|key| package(key.as_str().unwrap(), &sysext(key.as_str().unwrap())))
        .collect();
    PackageManager { active }
}

fn found(packages: &PackageManager, files: &[(&str, &str)]) -> Vec<String> {
    let localconf = with_files(packages, &Default::default(), files).unwrap();
    let registrations = registrations(&packages.active, &localconf).unwrap();
    registrations.iter().map(ToString::to_string).collect()
}

#[test]
fn system_extensions_report_what_is_missing() {
    let found = found(&all(), &[]);
    let checks: Vec<&str> = found
        .iter()
        .filter_map(|line| line.strip_suffix(": this check does not take place"))
        .collect();
    let datamap = "hook processDatamapClass (t3lib/class.t3lib_tcemain.php)";
    let cmdmap = "hook processCmdmapClass (t3lib/class.t3lib_tcemain.php)";
    let expected = [
        (
            "scheduler",
            datamap,
            "Scheduler\\Hooks\\SchedulerTaskPersistenceValidator",
        ),
        (
            "form",
            datamap,
            "Form\\Hooks\\FormDefinitionDataHandlerHook",
        ),
        (
            "redirects",
            datamap,
            "Redirects\\Hooks\\HandleNewShortUrlRecord",
        ),
        (
            "redirects",
            datamap,
            "Redirects\\Hooks\\DataHandlerPermissionGuardHook",
        ),
        ("workspaces", datamap, "Workspaces\\Hook\\DataHandlerHook"),
        (
            "workspaces",
            datamap,
            "Workspaces\\Hook\\DataHandlerInternalWorkspaceTablesHook",
        ),
        ("form", cmdmap, "Form\\Hooks\\FormDefinitionDataHandlerHook"),
        ("workspaces", cmdmap, "Workspaces\\Hook\\DataHandlerHook"),
        (
            "workspaces",
            cmdmap,
            "Workspaces\\Hook\\DataHandlerInternalWorkspaceTablesHook",
        ),
    ]
    .map(|(extension, kind, class)| format!("{extension}: {kind}: TYPO3\\CMS\\{class}"));
    assert_eq!(checks, expected);
    // The checks come first
    assert!(
        found[expected.len()..]
            .iter()
            .all(|line| !line.contains("this check"))
    );
    assert_eq!(found.len(), 63, "{}", found.join("\n"));
    for line in [
        "redirects: hook processDatamapClass (t3lib/class.t3lib_tcemain.php): TYPO3\\CMS\\Redirects\\Hooks\\DataHandlerSlugUpdateHook",
        "seo: hook generateMetaTags (TYPO3\\CMS\\Frontend\\Page\\PageGenerator): TYPO3\\CMS\\Seo\\Canonical\\CanonicalGenerator",
        "form: evaluation of a field: TYPO3\\CMS\\Form\\Evaluation\\EmailOrFormElementIdentifier",
        "reactions: FormEngine node: TYPO3\\CMS\\Reactions\\Form\\Element\\FieldMapElement",
        "redirects: form data provider: TYPO3\\CMS\\Redirects\\FormDataProvider\\ShortUrlDataProvider",
        "redirects: middleware (frontend): TYPO3\\CMS\\Redirects\\Http\\Middleware\\RedirectHandler",
        "adminpanel: log writer: TYPO3\\CMS\\Adminpanel\\Log\\InMemoryLogWriter",
        "adminpanel: database middleware: TYPO3\\CMS\\Adminpanel\\Log\\DoctrineSqlLoggingMiddleware",
        "recycler: scheduler task: TYPO3\\CMS\\Recycler\\Task\\CleanerTask",
    ] {
        assert!(found.iter().any(|found| found == line), "{line}");
    }

    // Nothing is missing in the extensions of the demo
    let mut demo = all();
    let missing = [
        "core",
        "backend",
        "frontend",
        "extbase",
        "fluid",
        "felogin",
        "rte_ckeditor",
        "tstemplate",
        "belog",
    ];
    demo.active
        .retain(|package| missing.contains(&package.key.as_str()));
    assert_eq!(self::found(&demo, &[]), Vec::<String>::new());
}

#[test]
fn implemented_classes_are_known_to_the_rust_code() {
    fn mentions(directory: &Path, name: &str) -> bool {
        std::fs::read_dir(directory).unwrap().any(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                return mentions(&path, name);
            }
            path.extension().is_some_and(|extension| extension == "rs")
                && std::fs::read_to_string(path).unwrap().contains(name)
        })
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let registered: String = all()
        .active
        .iter()
        .filter_map(|package| load(package, "ext_localconf").unwrap())
        .map(|value| format!("{value:?}"))
        .collect();
    for class in IMPLEMENTED {
        let name = class.rsplit('\\').next().unwrap();
        let is_registered = registered.contains(&class.replace('\\', "\\\\"));
        assert!(is_registered || name == "LocalDriver", "{class}");
        // Uploaded SVG files are refused by typo3-resource
        let name = if name == "SvgHookHandler" {
            "SvgEventListener"
        } else {
            name
        };
        let is_known = std::fs::read_dir(crates).unwrap().any(|entry| {
            let path = entry.unwrap().path();
            !path.ends_with("configuration") && mentions(&path.join("src"), name)
        });
        assert!(is_known, "{class}");
    }
}

const FIRST: &str = r"
- append: {path: [SC_OPTIONS, t3lib/class.t3lib_tcemain.php, processDatamapClass], value: \My\Hook}
- set: {path: [SC_OPTIONS, t3lib/class.t3lib_tcemain.php, processCmdmapClass, mine], value: My\Cmd}
- set: {path: [SC_OPTIONS, t3lib/class.t3lib_tcemain.php, processCmdmapClass, gone], value: My\Gone}
- set: {path: [SC_OPTIONS, t3lib/class.t3lib_tcemain.php, checkModifyAccessList, core], value: TYPO3\CMS\Core\Resource\Security\FilePermissionAspect}
- set: {path: [SC_OPTIONS, setup, accessLevelCheck, a], value: 'My\Level->check'}
- set: {path: [SC_OPTIONS, own/area, hook], value: {a: {b: 'My\Deep::run'}, option: true}}
- set: {path: [SC_OPTIONS, tce, formevals, My\Eval], value: ''}
- set: {path: [SC_OPTIONS, scheduler, tasks, My\OldTask], value: {title: Task}}
- append: {path: [SC_OPTIONS, ext/install/mod/class.tx_install.php, requiredPhpModules], value: gd}
- set: {path: [SYS, Objects, TYPO3\CMS\Core\X], value: {className: My\X}}
- append: {path: [SYS, fal, defaultFilterCallbacks], value: [My\Filter, run]}
- set: {path: [SYS, formEngine, nodeRegistry, 1], value: {nodeName: a, class: My\Node}}
- set: {path: [FE, eID_include, dump], value: 'TYPO3\CMS\Core\Controller\FileDumpController::dumpAction'}
- set: {path: [FE, eID_include, mine], value: 'My\Eid::run'}
- set: {path: [SYS, linkHandler, own], value: TYPO3\CMS\Core\LinkHandling\PageLinkHandler}
- set: {path: [LOG, My, Name, writerConfiguration, error, My\Writer], value: []}
- addService: {extKey: first, serviceType: auth, serviceKey: a, info: {subtype: x, priority: 1, className: My\Auth}}
- when: {extension: missing}
  append: {path: [SC_OPTIONS, a, b], value: My\Never}
";
const SECOND: &str = r"
- unset: {path: [SC_OPTIONS, t3lib/class.t3lib_tcemain.php, processCmdmapClass, gone]}
- set: {path: [SYS, formEngine, nodeRegistry, 1, class], value: Other\Node}
- append: {path: [SC_OPTIONS, t3lib/class.t3lib_tcemain.php, processDatamapClass], value: My\Hook}
";
const DATAMAP: &str = "hook processDatamapClass (t3lib/class.t3lib_tcemain.php)";
const MISSING: &str = ": this check does not take place";

fn extension(root: &TempDir, key: &str, files: &[(&str, &str)]) -> Package {
    for (name, content) in files {
        let path = root.path().join(key).join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    package(key, &format!("{}/{key}/", root.path().display()))
}

#[test]
fn the_extension_that_registered_a_class_is_named() {
    let root = TempDir::new().unwrap();
    let mut active = vec![
        package("core", &sysext("core")),
        package("backend", &sysext("backend")),
        package("frontend", &sysext("frontend")),
    ];
    active.push(extension(
        &root,
        "first",
        &[
            ("ext_localconf.yaml", FIRST),
            (
                "Configuration/RequestMiddlewares.yaml",
                "frontend:\n  first/a: {target: My\\A}\n  first/b: {target: My\\B}\n  first/c: {target: My\\C}\n  first/core: {target: TYPO3\\CMS\\Frontend\\Middleware\\SiteResolver}\n",
            ),
        ],
    ));
    active.push(extension(
        &root,
        "second",
        &[
            ("ext_localconf.yaml", SECOND),
            (
                "Configuration/RequestMiddlewares.yaml",
                "frontend:\n  first/b: {disabled: true}\n  first/c: {target: Other\\C}\n",
            ),
        ],
    ));
    let packages = PackageManager { active };
    let files = [
        (
            "settings.yaml",
            "SC_OPTIONS: {a: {b: [In\\Settings]}}\nMAIL: {validators: [In\\Settings]}\n",
        ),
        (
            "additional.yaml",
            "- append: {path: [SC_OPTIONS, a, b], value: In\\Additional}\n",
        ),
    ];
    let cmdmap = DATAMAP.replace("Datamap", "Cmdmap");
    let expected = [
        format!("first: {DATAMAP}: My\\Hook{MISSING}"),
        format!("second: {DATAMAP}: My\\Hook{MISSING}"),
        format!("first: {cmdmap}: My\\Cmd{MISSING}"),
        format!("first: hook accessLevelCheck (setup): My\\Level{MISSING}"),
        format!("first: file filter: My\\Filter{MISSING}"),
        format!("first: service of type auth: My\\Auth{MISSING}"),
        "system/settings.yaml: hook b (a): In\\Settings".into(),
        "system/additional.yaml: hook b (a): In\\Additional".into(),
        "first: hook hook (own/area): My\\Deep".into(),
        "first: evaluation of a field: My\\Eval".into(),
        "first: scheduler task: My\\OldTask".into(),
        "first: replacement of a class (XCLASS): My\\X".into(),
        "second: FormEngine node: Other\\Node".into(),
        "first: eID script: My\\Eid".into(),
        "system/settings.yaml: mail validator: In\\Settings".into(),
        "first: log writer: My\\Writer".into(),
        "first: middleware (frontend): My\\A".into(),
        "second: middleware (frontend): Other\\C".into(),
    ];
    let mut actual = found(&packages, &files);
    let checks = |lines: &[String]| {
        lines
            .iter()
            .take_while(|line| line.ends_with(MISSING))
            .count()
    };
    assert_eq!(checks(&actual), 6);
    actual.sort();
    let mut expected = expected.to_vec();
    expected.sort();
    assert_eq!(actual, expected);
}

#[test]
fn a_single_extension_is_checked_without_its_conditions() {
    let localconf = yaml(
        r"
- when: {extension: a}
  operations:
    - append: {path: [SC_OPTIONS, t3lib/class.t3lib_tcemain.php, processDatamapClass], value: My\One}
  else:
    - setIfEmpty: {path: [SC_OPTIONS, a, b], value: [My\Two]}
    - merge: {path: [], value: {SC_OPTIONS: {a: {c: My\Three}}}}
- merge: {path: [SYS, Objects], value: {X: {className: My\Four}}}
- $unfinished: {line: 1, reason: a, source: b}
- set: {path: [SC_OPTIONS, a, d], value: {$get: {conf: [x]}}}
- set: {path: [SC_OPTIONS, a, e], value: {$if: {when: {extension: a}, then: My\Five, else: My\Six}}}
- concat: {path: [SC_OPTIONS, a, f], value: x}
- addService: {extKey: my, serviceType: other, serviceKey: k, info: {className: My\Service}}
",
    );
    let middlewares = yaml("backend: {my/a: {target: My\\Middleware}}");
    let task = "{item: {value: My\\Task}, showItemList: '', table: tx_scheduler_task}";
    let overrides = yaml(&format!(
        "- when: {{extension: a}}\n  operations:\n    - addRecordType: {task}\n- addRecordType: {{item: {{value: x}}, showItemList: ''}}"
    ));
    let found = registrations_of("my", Some(&localconf), Some(&middlewares), &[overrides]);
    let found: Vec<String> = found.iter().map(ToString::to_string).collect();
    assert_eq!(
        found,
        [
            &format!("my: {DATAMAP}: My\\One{MISSING}"),
            "my: hook b (a): My\\Two",
            "my: hook c (a): My\\Three",
            "my: hook e (a): My\\Five",
            "my: hook e (a): My\\Six",
            "my: replacement of a class (XCLASS): My\\Four",
            "my: service of type other: My\\Service",
            "my: middleware (backend): My\\Middleware",
            "my: scheduler task: My\\Task",
        ]
    );
    assert!(registrations_of("my", None, None, &[]).is_empty());
}

#[test]
fn hooks_that_decide_about_access_are_marked() {
    let hooks = [
        ("t3lib/class.t3lib_tcemain.php", "processDatamapClass"),
        ("t3lib/class.t3lib_tcemain.php", "processCmdmapClass"),
        ("t3lib/class.t3lib_tcemain.php", "checkModifyAccessList"),
        (r"TYPO3\CMS\Core\Utility\GeneralUtility", "moveUploadedFile"),
        (
            "t3lib/class.t3lib_userauthgroup.php",
            "recordEditAccessInternals",
        ),
        ("t3lib/class.t3lib_userauthgroup.php", "getPagePermsClause"),
        ("t3lib/class.t3lib_userauthgroup.php", "calcPerms"),
        ("t3lib/class.t3lib_userauth.php", "postUserLookUp"),
        ("setup", "accessLevelCheck"),
    ];
    for (area, hook) in hooks {
        let operation =
            format!("- append: {{path: [SC_OPTIONS, '{area}', {hook}], value: Vendor\\Check}}\n");
        let found = found(&all(), &[("additional.yaml", &operation)]);
        assert!(
            found
                .iter()
                .any(|line| line.contains(r"Vendor\Check") && line.ends_with(MISSING)),
            "{area} {hook}: {found:?}"
        );
    }
}
