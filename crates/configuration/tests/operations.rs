//! The format of `docs/Configuration.md`: operations, conditions, dynamic values and errors.

mod common;

use common::{difference, json, package};
use typo3_configuration::php::{Classes, Kind, translate, write};
use typo3_configuration::{Array, Context, Error, Instance, TimeZone, Value, run, tca};
use typo3_core::PackageManager;

const CONF: &str = "
FE: {enabled: true, disabled: '0', nothing: ~, name: site}
EXTENSIONS: {my_ext: {option: '1', nested: {deep: 0}}}
";
const TCA: &str = "
pages: {columns: {title: {label: Title, items: [a, b], empty: ''}}, 7: seven}
";

fn yaml(source: &str) -> Value {
    typo3_site::yaml::parse(source, false).unwrap()
}

fn with_instance<T>(function: impl FnOnce(Instance) -> T) -> T {
    in_time_zone(TimeZone::Utc, function)
}

fn in_time_zone<T>(timezone: TimeZone, function: impl FnOnce(Instance) -> T) -> T {
    let packages = PackageManager {
        active: vec![package("core", "/missing/"), package("seo", "/missing/")],
    };
    let conf = yaml(CONF).as_array().cloned().unwrap();
    function(Instance {
        packages: &packages,
        conf: &conf,
        now: 1_700_000_000,
        timezone,
        locales: &[],
        env: &Default::default(),
        context: "Development/Local",
    })
}

fn apply(operations: &str) -> Result<Array, Error> {
    with_instance(|instance| {
        let mut context = Context {
            instance,
            tca: yaml(TCA).as_array().cloned().unwrap(),
            localconf: None,
        };
        run(&mut context, &yaml(operations)).map(|()| context.tca)
    })
}

fn assert_result(operations: &str, expected: &str) {
    let actual = apply(operations).unwrap_or_else(|error| panic!("{operations}: {error}"));
    if let Some(difference) = difference(&actual.into(), &yaml(expected)) {
        panic!("{operations}{difference}");
    }
}

fn assert_error(operations: &str, expected: &str) {
    assert_eq!(
        apply(operations).unwrap_err().message,
        expected,
        "{operations}"
    );
}

#[test]
fn operations_change_the_value_at_a_path() {
    let keep = "- unset: {path: [pages]}\n";
    for (operations, expected) in [
        (
            "- set: {path: [a, 5, b], value: {x: [1]}}",
            "a: {5: {b: {x: [1]}}}",
        ),
        (
            "- setIfEmpty: {path: [a], value: 1}\n- setIfEmpty: {path: [a], value: 2}",
            "a: 1",
        ),
        (
            "- set: {path: [a], value: '0'}\n- setIfEmpty: {path: [a], value: 2}",
            "a: 2",
        ),
        (
            "- append: {path: [a, b], value: x}\n- append: {path: [a, b], value: [y]}",
            "a: {b: [x, [y]]}",
        ),
        (
            "- set: {path: [a], value: {b: {c: 1, d: [1, 2]}, e: 1}}\n- merge: {path: [a], value: {b: {d: [3], f: 2}, e: [5]}}",
            "a: {b: {c: 1, d: [3, 2], f: 2}, e: [5]}",
        ),
        (
            "- set: {path: [a], value: x}\n- concat: {path: [a], value: ',y'}\n- concat: {path: [b, c], value: z}",
            "a: x,y\nb: {c: z}",
        ),
        (
            "- set: {path: [a], value: ~}\n- concat: {path: [a], value: '1'}",
            "a: '1'",
        ),
        ("- unset: {path: [a, b, c]}", "{}"),
        (
            "- set: {path: [a, b], value: 1}\n- unset: {path: [a, b]}",
            "a: {}",
        ),
    ] {
        assert_result(&format!("{keep}{operations}"), expected);
    }
    assert_eq!(apply("").unwrap(), yaml(TCA).as_array().cloned().unwrap());
}

#[test]
fn conditions_decide_about_the_operation() {
    for (condition, expected) in [
        ("{extension: seo}", true),
        ("{extension: form}", false),
        ("{context: Development}", true),
        ("{context: Development/Local}", true),
        ("{context: Development/Local/Mine}", false),
        ("{context: Development/Loc}", false),
        ("{context: Production}", false),
        ("{isset: {tca: [pages, columns, title]}}", true),
        ("{isset: {tca: [pages, columns, title, label, x]}}", false),
        ("{isset: {conf: [FE, disabled]}}", true),
        ("{isset: {conf: [FE, nothing]}}", false),
        ("{isArray: {tca: [pages, columns]}}", true),
        ("{isArray: {tca: [pages, 7]}}", false),
        ("{isArray: {tca: [missing]}}", false),
        ("{enabled: {conf: [FE, enabled]}}", true),
        ("{enabled: {conf: [FE, disabled]}}", false),
        ("{enabled: {conf: [FE, missing]}}", false),
        (
            "{enabled: {extensionConfiguration: [my_ext, option]}}",
            true,
        ),
        (
            "{enabled: {extensionConfiguration: [my_ext, nested, deep]}}",
            false,
        ),
        ("{not: {extension: seo}}", false),
        ("{all: [{extension: seo}, {extension: core}]}", true),
        ("{all: [{extension: seo}, {extension: form}]}", false),
        ("{any: [{extension: form}, {extension: seo}]}", true),
        ("{any: [{extension: form}]}", false),
    ] {
        let tca = apply(&format!(
            "- when: {condition}\n  set: {{path: [x], value: 1}}"
        ))
        .unwrap();
        assert_eq!(tca.contains_key("x"), expected, "{condition}");
    }
    for (condition, expected) in [("seo", "x: 1"), ("form", "y: 2\nz: 3")] {
        assert_result(
            &format!(
                "- unset: {{path: [pages]}}\n- when: {{extension: {condition}}}\n  set: {{path: [x], value: 1}}\n  \
                 else:\n    - set: {{path: [y], value: 2}}\n    - set: {{path: [z], value: 3}}"
            ),
            expected,
        );
    }
    // The condition of a group is only checked once
    assert_result(
        "- when: {isset: {tca: [pages]}}\n  operations:\n    - unset: {path: [pages]}\n    - set: {path: [x], value: 1}",
        "x: 1",
    );
}

#[test]
fn dynamic_values_are_replaced_when_the_operation_runs() {
    let get = |value: &str| {
        apply(&format!(
            "- set: {{path: [pages, 7], value: eight}}\n- set: {{path: [x], value: {{y: {value}}}}}"
        ))
        .map(|tca| tca.get("x").unwrap().get("y").unwrap().clone())
    };
    for (value, expected) in [
        ("{$get: {conf: [FE, name]}}", "site"),
        ("{$get: {conf: [FE, missing], default: ''}}", "''"),
        (
            "{$get: {conf: [FE, nothing], default: {a: [1]}}}",
            "{a: [1]}",
        ),
        ("{$get: {conf: [FE, disabled], default: 5}}", "'0'"),
        ("{$get: {tca: [pages, 7]}}", "eight"),
        ("{$get: {tca: [pages, '7']}}", "eight"),
        ("{$get: {rust: time}}", "1700000000"),
        ("{$if: {when: {extension: seo}, then: a, else: b}}", "a"),
        (
            "{$if: {when: {extension: form}, then: a, else: {$get: {conf: [FE, name]}}}}",
            "site",
        ),
        (
            "{$arrayMerge: [{a: 1, 5: x}, {$get: {conf: [FE, missing], default: {a: 2, 7: y}}}, [z]]}",
            "{a: 2, 0: x, 1: y, 2: z}",
        ),
        (
            "{$arrayReplace: [{a: 1, 5: x}, {a: 2, 5: y, 6: {$get: {conf: [FE, name]}}}]}",
            "{a: 2, 5: y, 6: site}",
        ),
        (
            "{$arrayAdd: [{a: 1, 5: x}, {a: 2, 5: y, 6: z}]}",
            "{a: 1, 5: x, 6: z}",
        ),
        ("{$arrayAdd: []}", "[]"),
    ] {
        assert_eq!(get(value).unwrap(), yaml(expected), "{value}");
    }
    for (value, expected) in [
        (
            "{$arrayMerge: [[1], {$get: {conf: [FE, name]}}]}",
            "\"$arrayMerge\" takes a list of lists",
        ),
        (
            "{$arrayMerge: [[1]], a: 1}",
            "\"$arrayMerge\" must be the only key",
        ),
        (
            "{$mktime: [0, 0, 0, 1, 1]}",
            "\"$mktime\" takes hour, minute, second, month, day and year",
        ),
        ("{$arrayMerge: 1}", "\"$arrayMerge\" must be the only key"),
    ] {
        let error = get(value).unwrap_err().message;
        assert!(error.ends_with(expected), "{value}: {error}");
    }
}

/// The reader calculates calls with fixed arguments, and dates when the time zone is known.
#[test]
fn functions_give_the_values_of_php() {
    let recording: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/functions.json")).unwrap();
    let recording = recording.as_object().unwrap();
    assert_eq!(recording.len(), 5);
    for (zone, calls) in recording {
        let calls = calls.as_object().unwrap();
        assert!(calls.len() > 40);
        for (call, expected) in calls {
            let source = format!("<?php\n$GLOBALS['TCA']['x']['y'] = {call};");
            let kind = Kind::of("Configuration/TCA/Overrides/x");
            let translation = translate(source.as_bytes(), kind, &Classes::default());
            assert_eq!(translation.unfinished, [], "{call}");
            // As from the file
            let operations = yaml(&write(&translation.value, true));
            let timezone = TimeZone::parse(zone).unwrap();
            let actual = in_time_zone(timezone, |instance| {
                let mut context = Context {
                    instance,
                    tca: Default::default(),
                    localconf: None,
                };
                run(&mut context, &operations).unwrap();
                context.tca.get("x").unwrap().get("y").unwrap().clone()
            });
            assert_eq!(difference(&actual, &json(expected)), None, "{zone}: {call}");
        }
    }
    for call in [
        "mktime()",
        "mktime(0, 0, 0)",
        "mktime(0, 0, 0, 1, 1, '2038')",
        "strtotime('tomorrow')",
        "strtotime('2025-02-31')",
        "strtotime('2025-01-01', 5)",
        "date('l')",
        "gmdate('Y')",
    ] {
        let source = format!("<?php\n$GLOBALS['TCA']['x']['y'] = {call};");
        let kind = Kind::of("Configuration/TCA/Overrides/x");
        let translation = translate(source.as_bytes(), kind, &Classes::default());
        assert_eq!(translation.unfinished.len(), 1, "{call}");
    }
}

#[test]
fn errors_name_the_entry() {
    for (operations, expected) in [
        ("a: 1", "expected a list of operations"),
        (
            "- set: {path: [a], value: 1}\n- ste: {}",
            "entry 2: ste: unknown operation for the TCA",
        ),
        (
            "- set: {}\n  unset: {}",
            "entry 1: an operation needs exactly one name",
        ),
        (
            "- set: {path: [a]}",
            "entry 1: set: parameter \"value\" is missing",
        ),
        (
            "- set: {path: [], value: 1}",
            "entry 1: set: the path is empty",
        ),
        (
            "- set: {path: [a, b], value: 5}\n- concat: {path: [a, b], value: x}",
            "entry 2: concat: [a, b] is of type integer",
        ),
        (
            "- concat: {path: [pages], value: x}",
            "entry 1: concat: [pages] is of type array",
        ),
        (
            "- concat: {path: [pages, 7, x], value: x}",
            "entry 1: concat: cannot write into a value of type string",
        ),
        (
            "- concat: {path: [a], value: 1}",
            "entry 1: concat: parameter \"value\" must be a string",
        ),
        ("- unset: {path: []}", "entry 1: unset: the path is empty"),
        (
            "- unset: {path: a/b}",
            "entry 1: unset: a path is a list of strings and integers",
        ),
        (
            "- set: {path: [pages, 7, x], value: 1}",
            "entry 1: set: cannot write into a value of type string",
        ),
        (
            "- merge: {path: [x, y], value: {}}",
            "entry 1: merge: [x, y] does not exist",
        ),
        (
            "- merge: {path: [pages, 7], value: {}}",
            "entry 1: merge: [pages, 7] is not an array",
        ),
        (
            "- addToAllTCAtypes: {table: pages, fields: x}",
            "entry 1: addToAllTCAtypes: unknown parameter \"fields\"",
        ),
        (
            "- addToAllTCAtypes: {table: pages, newFieldsString: 1}",
            "entry 1: addToAllTCAtypes: parameter \"newFieldsString\" must be a string",
        ),
        (
            "- rust: nothing",
            "entry 1: rust: unknown Rust function \"nothing\"",
        ),
        (
            "- when: {if: 1}\n  rust: x",
            "entry 1: when: unknown condition \"if\"",
        ),
        (
            "- when: {context: development}\n  rust: x",
            "entry 1: when: \"context\" needs Development, Production or Testing, or a sub-context",
        ),
        (
            "- when: {isset: {foo: [a]}}\n  rust: x",
            "entry 1: when: unknown reference \"foo\"",
        ),
        (
            "- when: {enabled: {extensionConfiguration: [my_ext, x]}}\n  rust: x",
            "entry 1: when: extension configuration [my_ext, x] does not exist",
        ),
        (
            "- set: {path: [a], value: {$get: {conf: [FE, missing]}}}",
            "entry 1: set: conf [FE, missing] is missing and has no default",
        ),
        (
            "- set: {path: [a], value: {$get: {rust: x}}}",
            "entry 1: set: unknown Rust function \"x\"",
        ),
        (
            "- set: {path: [a], value: {$get: {conf: [FE]}, x: 1}}",
            "entry 1: set: \"$get\" must be the only key",
        ),
    ] {
        assert_error(operations, expected);
    }
}

#[test]
fn an_extension_adds_tables_overrides_and_commands() {
    let directory = tempfile::tempdir().unwrap();
    let write = |name: &str, content: &str| {
        let path = directory.path().join("Configuration").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    write(
        "TCA/my_table.yaml",
        "ctrl: {title: {$get: {conf: [SYS, sitename]}}, languageField: lang}\ncolumns: {}\n",
    );
    write(
        "TCA/Overrides/a-b.yaml",
        "- append: {path: [my_table, order], value: first}\n",
    );
    write(
        "TCA/Overrides/a.yaml",
        "- append: {path: [my_table, order], value: second}\n",
    );
    write("SchedulableCommands.yaml", "'my:command': Text\n");
    let create = || {
        let packages = PackageManager {
            active: vec![
                package("core", "/missing/"),
                package("scheduler", "/missing/"),
                package("my_ext", &format!("{}/", directory.path().display())),
            ],
        };
        let conf = yaml("SYS: {sitename: Site}").as_array().cloned().unwrap();
        tca::create(Instance {
            packages: &packages,
            conf: &conf,
            now: 0,
            timezone: TimeZone::Utc,
            locales: &[],
            env: &Default::default(),
            context: "Development/Local",
        })
    };
    let tca = create().unwrap();
    let table = tca.get("my_table").unwrap();
    assert_eq!(
        table.get("ctrl").unwrap().get("title"),
        Some(&"Site".into())
    );
    assert_eq!(table.get("order"), Some(&yaml("[first, second]")));
    let columns = table.get("columns").unwrap().as_array().unwrap();
    assert!(columns.contains_key("lang") && columns.contains_key("l10n_parent"));
    let types = tca.get("tx_scheduler_task").unwrap().get("types").unwrap();
    assert!(types.get("my:command").is_some());

    write(
        "TCA/Overrides/b.yaml",
        "- addStaticFile: {extKey: '', path: x, title: y}\n",
    );
    let error = create().unwrap_err();
    assert_eq!(error.code, 1507321291);
    assert_eq!(
        error.message,
        "EXT:my_ext/Configuration/TCA/Overrides/b.yaml: entry 1: addStaticFile: No extension key given."
    );
    std::fs::remove_file(directory.path().join("Configuration/TCA/Overrides/b.yaml")).unwrap();
    write("TCA/Overrides/c.php", "<?php\n");
    assert_eq!(
        create().unwrap_err().message,
        "unsupported: EXT:my_ext/Configuration/TCA/Overrides/c.php has no YAML file"
    );
}
