//! The reader for PHP configuration gives what PHP and the converter in Docker give, and names what
//! it does not understand.

mod common;
#[path = "common/recordings.rs"]
mod recordings;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use common::{difference, json, package};
use serde_json::Value as Json;
use typo3_configuration::localconf::{Site, create};
use typo3_configuration::php::scan::{Purpose, scan};
use typo3_configuration::php::{
    Classes, Kind, Translation, read_array, read_settings, translate, write,
};
use typo3_configuration::uncalled::{Registration, registrations, registrations_of};
use typo3_configuration::{Array, Instance, TimeZone, Value, outdated, tca};
use typo3_core::PackageManager;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn classes() -> Classes {
    let mut classes = Classes::default();
    classes.add_all(&repository().join("typo3/sysext"));
    for name in ["test_conversion", "test_conversion_unfinished"] {
        classes.add(&test_extension(name));
    }
    classes
}

fn test_extension(name: &str) -> PathBuf {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/oracle/Extensions");
    Path::new(directory).join(name)
}

fn lines(translation: &Translation) -> Vec<usize> {
    translation
        .unfinished
        .iter()
        .map(|part| part.line)
        .collect()
}

#[test]
fn files_that_return_data_have_the_values_of_php() {
    let files: Json = serde_json::from_str(include_str!("fixtures/files.json")).unwrap();
    let classes = classes();
    let mut understood = 0;
    for (file, expected) in files.as_object().unwrap() {
        let name = file.split_once('/').unwrap().1;
        let path = repository().join(format!("typo3/sysext/{file}.php"));
        let source = std::fs::read(&path).unwrap();
        let translation = translate(&source, Kind::of(name), &classes);
        assert_eq!(translation.unfinished, [], "{file}");
        let difference = difference(&translation.value, &json(expected));
        assert_eq!(difference, None, "{file}");
        understood += 1;
    }
    assert_eq!(understood, 222);
}

#[test]
fn other_files_equal_the_output_of_the_converter() {
    let recording: Json = serde_json::from_str(include_str!("fixtures/converted.json")).unwrap();
    let classes = classes();
    let mut count = 0;
    for (key, extension) in recording.as_object().unwrap() {
        let directory = match key.starts_with("test_") {
            true => test_extension(key),
            false => repository().join("typo3/sysext").join(key),
        };
        for (path, file) in extension["files"].as_object().unwrap() {
            let name = path.strip_suffix(".yaml").unwrap();
            let source = std::fs::read(directory.join(format!("{name}.php"))).unwrap();
            let actual = translate(&source, Kind::of(name), &classes);
            let unfinished = file["unfinished"].as_array().unwrap().iter();
            let unfinished: Vec<&str> = unfinished.map(|entry| entry.as_str().unwrap()).collect();
            let found: Vec<String> = actual
                .unfinished
                .iter()
                .map(|entry| format!("{}: {}", entry.line, entry.message()))
                .collect();
            if name == "ext_localconf" && key == "test_conversion_unfinished" {
                assert_eq!(lines(&actual), [3], "a syntax error");
                continue;
            }
            // The reader has a counterpart for one more method
            let is_understood = |entry: &&str| entry.contains("::addPiFlexFormValue(");
            let more = unfinished.iter().position(is_understood);
            let mut unfinished = unfinished;
            more.map(|index| unfinished.remove(index));
            assert_eq!(found, unfinished, "{key}/{path}");
            if more.is_some() {
                continue;
            }
            let expected = file["yaml"].as_str().unwrap();
            let expected = typo3_site::yaml::parse(expected, false).unwrap();
            // Outdated TCA is migrated by the converter
            if name != "Configuration/TCA/tx_testconversion_item" {
                let difference = difference(&actual.value, &expected);
                assert_eq!(difference, None, "{key}/{path}");
                let yaml = write(&actual.value, true);
                let expected = file["yaml"].as_str().unwrap();
                for (line, expected) in yaml.lines().zip(expected.lines()) {
                    assert_eq!(line, expected, "{key}/{path}");
                }
                assert_eq!(yaml.len(), expected.len(), "{key}/{path}");
            }
            count += 1;
        }
    }
    assert_eq!(count, 222);
}

/// Every form of a policy gives the mutations TYPO3 has, with their sources as it writes them.
#[test]
fn policies_are_those_of_the_original() {
    let recording: Json = serde_json::from_str(include_str!("fixtures/policies.json")).unwrap();
    let classes = classes();
    let name = "Configuration/ContentSecurityPolicies";
    let recording = recording.as_object().unwrap();
    assert_eq!(recording.len(), 6);
    for (key, expected) in recording {
        let directory = match key.starts_with("test_") {
            true => test_extension(key),
            false => repository().join("typo3/sysext").join(key),
        };
        let source = std::fs::read(directory.join(format!("{name}.php"))).unwrap();
        let translation = translate(&source, Kind::of(name), &classes);
        assert_eq!(translation.unfinished, [], "{key}");
        let difference = difference(&translation.value, &json(expected));
        assert_eq!(difference, None, "{key}");
        let yaml = write(&translation.value, false);
        assert!(
            typo3_configuration::yaml_has_value(&yaml, expected),
            "{yaml}"
        );
    }
}

/// A policy without one of its rules is another policy: the file is translated as a whole or not.
#[test]
fn policies_are_never_translated_in_part() {
    let classes = classes();
    let policy = |mutation: &str| {
        let source = format!(
            r"<?php
use TYPO3\CMS\Core\Security\ContentSecurityPolicy as P;
return \TYPO3\CMS\Core\Type\Map::fromEntries([P\Scope::frontend(), new P\MutationCollection(
    new P\Mutation(P\MutationMode::Set, P\Directive::ImgSrc, P\SourceKeyword::self),
    {mutation}
)]);"
        );
        let kind = Kind::of("Configuration/ContentSecurityPolicies");
        translate(source.as_bytes(), kind, &classes)
    };
    let mutation = |source: &str| {
        policy(&format!(
            r"new P\Mutation(P\MutationMode::Extend, P\Directive::ScriptSrc, {source})"
        ))
    };
    assert_eq!(
        mutation(r"new P\UriValue('https://a.example')").unfinished,
        []
    );
    for source in [
        r"new P\UriValue($GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS']['x']['host'])",
        r"new P\UriValue('https://a.example; script-src *')",
        r"new P\UriValue('https://a.example, x')",
        r"new P\UriValue('')",
        r#"new P\RawValue("'sha256-x'")"#,
        r"new P\RawValue('*.a.example')",
        r"P\Directive::ImgSrc",
        "'https://a.example'",
        r"P\HashValue::create('x')",
        r"P\HashProxy::urls()",
        r"new \Vendor\Source('x')",
        "foo()",
    ] {
        let translation = mutation(source);
        assert_eq!(translation.unfinished.len(), 1, "{source}");
        let value = translation.value.as_array().unwrap();
        assert!(
            value.contains_key("$unfinished") && value.len() == 1,
            "{source}"
        );
        assert_eq!(translation.partial, None, "{source}");
    }
    let source = r"<?php foo();
return \TYPO3\CMS\Core\Type\Map::fromEntries();";
    let kind = Kind::of("Configuration/ContentSecurityPolicies");
    let translation = translate(source.as_bytes(), kind, &classes);
    assert_eq!(
        (translation.unfinished.len(), translation.partial),
        (1, None)
    );
    for part in [
        r"new P\Mutation(P\MutationMode::Remove, P\Directive::ImgSrc, P\SourceKeyword::self)",
        r"new P\Mutation(P\MutationMode::Set)",
        r"new P\Mutation(P\SourceKeyword::self, P\Directive::ImgSrc)",
        r"new P\UriValue('https://a.example')",
    ] {
        assert_eq!(policy(part).unfinished.len(), 1, "{part}");
    }
}

/// A call with an unknown part is one unknown value, not two.
#[test]
fn what_is_unknown_is_named_once() {
    let source = "<?php return ['size' => implode(',', ['a', foo()]), 'type' => 'input'];";
    let kind = Kind::of("Configuration/TCA/tx_a");
    let translation = translate(source.as_bytes(), kind, &Classes::default());
    assert_eq!(
        translation.unfinished.len(),
        1,
        "{:?}",
        translation.unfinished
    );
    assert_eq!(translation.value.get("type"), Some(&Value::from("input")));
}

/// PHP fails when it puts together something that is no list.
#[test]
fn only_lists_are_put_together() {
    let translation = |value: &str| {
        let source = format!("<?php\n$GLOBALS['TYPO3_CONF_VARS']['A'] = {value};");
        translate(
            source.as_bytes(),
            Kind::of("ext_localconf"),
            &Classes::default(),
        )
    };
    let list = "$GLOBALS['TYPO3_CONF_VARS']['A'] ?? []";
    for value in [
        format!("array_merge({list}, 'text')"),
        format!("array_replace({list}, 1)"),
        format!("({list}) + 'text'"),
        format!("array_merge({list}, ...$lists)"),
    ] {
        assert_eq!(translation(&value).unfinished.len(), 1, "{value}");
    }
    assert_eq!(translation(&format!("({list}) + ['a']")).unfinished, []);
}

/// What the import keeps of operations.
fn without_unfinished(value: &Value) -> Option<Value> {
    let Value::Array(array) = value else {
        return Some(value.clone());
    };
    if array.contains_key("$unfinished") {
        return None;
    }
    let entries = array.iter();
    let entries =
        entries.filter_map(|(key, value)| Some((key.clone(), without_unfinished(value)?)));
    let rest: Array = entries.collect();
    Some(if array.is_list() {
        rest.to_list().into()
    } else {
        rest.into()
    })
}

/// Every version of b13/container registers its hooks with `array_merge()`, before those of others.
#[test]
fn hooks_of_containers_are_found_in_every_version() {
    let list = ["SC_OPTIONS", "t3lib/class.t3lib_tcemain.php"];
    let directory = repository().join("crates/configuration/tests/fixtures/container");
    let name = "ext_localconf";
    for (version, unfinished, has_restriction) in [
        ("2.3.6", 4, false),
        ("3.0.0", 3, false),
        ("3.1.12", 1, false),
        ("3.2.4", 1, false),
        ("4.1.4", 0, true),
    ] {
        let php = std::fs::read(directory.join(version).join("ext_localconf.php")).unwrap();
        let translation = translate(&php, Kind::of(name), &Classes::default());
        assert_eq!(
            translation.unfinished.len(),
            unfinished,
            "{version}: {:?}",
            translation.unfinished
        );
        let operations = without_unfinished(&translation.value).unwrap();
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("ext_localconf.yaml"),
            write(&operations, true),
        )
        .unwrap();
        std::fs::create_dir(root.path().join("system")).unwrap();
        let packages = PackageManager {
            active: vec![
                package("core", &recordings::sysext("core")),
                package("container", &format!("{}/", root.path().display())),
            ],
        };
        let (env, context) = (HashMap::new(), "Production");
        let localconf = create(Site {
            packages: &packages,
            config_path: root.path().to_str().unwrap(),
            context,
            env: &env,
            now: 0,
        })
        .unwrap();
        let hooks = |hook: &str| -> Vec<String> {
            let hooks = typo3_configuration::array::at(&localconf.conf, &[list[0], list[1], hook]);
            let hooks = hooks.unwrap().as_array().unwrap();
            hooks
                .keys()
                .map(typo3_configuration::Key::to_php_string)
                .collect()
        };
        let mut commands = vec![
            "tx_container-post-process",
            "tx_container-before-start",
            "tx_container-delete",
            "tx_container-after-finish",
        ];
        commands.extend(has_restriction.then_some("contentElementRestriction"));
        assert_eq!(hooks("processCmdmapClass"), commands, "{version}");
        let data = hooks("processDatamapClass");
        let first = [
            "tx_container-before-start",
            "tx_container-pre-process-field-array",
            "0",
        ];
        assert_eq!(data[..3], first, "{version}");
        assert!(data.len() > 8, "{version}: {data:?}");

        let found = registrations(&packages.active, &localconf).unwrap();
        let of = |found: &[Registration]| {
            let found = found.iter().filter(|found| found.may_hold());
            let found = found.filter(|found| found.extension == "container");
            found.count()
        };
        assert_eq!(of(&found), commands.len(), "{version}: {found:?}");
        // Without the configuration of the others
        let alone = registrations_of("container", Some(&operations), None, &[]);
        assert_eq!(of(&alone), commands.len(), "{version}: {alone:?}");
    }
}

/// A site with the extension `test_reader` as it was recorded, from files read without PHP.
#[test]
fn an_extension_only_the_reader_understands_equals_the_original() {
    let recording: Json = serde_json::from_str(include_str!("fixtures/reader.json")).unwrap();
    let part = |hash: &Json| json(&recording["parts"][hash.as_str().unwrap()]);
    let root = tempfile::tempdir().unwrap();
    let source = test_extension("test_reader");
    std::fs::create_dir_all(root.path().join("Configuration/TCA/Overrides")).unwrap();
    let template = "ext_conf_template.txt";
    std::fs::copy(source.join(template), root.path().join(template)).unwrap();
    for name in ["ext_localconf", "Configuration/TCA/Overrides/tt_content"] {
        let php = std::fs::read(source.join(format!("{name}.php"))).unwrap();
        let translation = translate(&php, Kind::of(name), &Classes::default());
        assert_eq!(translation.unfinished, [], "{name}");
        assert_eq!(
            translation.lines.len(),
            translation.value.as_array().unwrap().len()
        );
        let yaml = typo3_site::yaml_dump::dump(&translation.value, true);
        std::fs::write(root.path().join(format!("{name}.yaml")), yaml).unwrap();
    }
    let cases = recording["cases"].as_object().unwrap();
    assert_eq!(cases.len(), 3);
    for (name, case) in cases {
        let keys = case["packages"].as_array().unwrap().iter();
        let keys = keys.map(|key| key.as_str().unwrap());
        let active = keys.map(|key| match key {
            "test_reader" => package(key, &format!("{}/", root.path().display())),
            key => package(key, &recordings::sysext(key)),
        });
        let packages = PackageManager {
            active: active.collect(),
        };
        let config = tempfile::tempdir().unwrap();
        std::fs::create_dir(config.path().join("system")).unwrap();
        let settings = typo3_site::yaml_dump::dump(&json(&case["settings"]), false);
        std::fs::write(config.path().join("system/settings.yaml"), settings).unwrap();
        let (env, context) = (HashMap::new(), recording["context"].as_str().unwrap());
        let conf = create(Site {
            packages: &packages,
            config_path: config.path().to_str().unwrap(),
            context,
            env: &env,
            now: 0,
        });
        let conf = conf.unwrap_or_else(|error| panic!("{name}: {error}")).conf;
        for (group, hash) in case["conf"].as_object().into_iter().flatten() {
            let actual = conf.get(group.as_str()).cloned().unwrap_or(Value::Null);
            assert_eq!(difference(&actual, &part(hash)), None, "{name}: {group}");
        }
        let tca = tca::create(Instance {
            packages: &packages,
            conf: &conf,
            now: 0,
            timezone: TimeZone::Utc,
            locales: &[],
            env: &env,
            context,
        });
        let tca = tca.unwrap_or_else(|error| panic!("{name}: {error}"));
        for (table, hash) in case["tca"].as_object().into_iter().flatten() {
            let actual = tca.get(table.as_str()).cloned().unwrap_or(Value::Null);
            assert_eq!(difference(&actual, &part(hash)), None, "{name}: {table}");
        }
    }
}

#[test]
fn event_listeners_are_those_the_converter_finds() {
    let recording: Json = serde_json::from_str(include_str!("fixtures/converted.json")).unwrap();
    let classes = classes();
    let mut count = 0;
    for (key, extension) in recording.as_object().unwrap() {
        let directory = match key.starts_with("test_") {
            true => test_extension(key),
            false => repository().join("typo3/sysext").join(key),
        };
        let code = scan(key, &directory, &classes);
        let found: Vec<Json> = code
            .listeners
            .iter()
            .map(|listener| {
                serde_json::json!({
                    "event": listener.event, "class": listener.class, "method": listener.method,
                    "before": listener.before, "after": listener.after,
                })
            })
            .collect();
        assert_eq!(Json::Array(found), extension["listeners"], "{key}");
        count += code.listeners.len();
    }
    assert!(count > 130, "{count}");
    let code = scan("x", &test_extension("test_conversion_unfinished"), &classes);
    let expected = [
        "Classes/Syntax.php: not checked for event listeners: line 3: ",
        "Classes/Broken.php:9: an event listener that is not in the list: no event for ",
        "Classes/Broken.php:12: an event listener that is not in the list: ",
        "Configuration/Services.yaml does not exist",
    ];
    assert_eq!(code.notes.len(), expected.len(), "{:#?}", code.notes);
    for (note, expected) in code.notes.iter().zip(expected) {
        assert!(note.starts_with(expected), "{note}");
    }
}

#[test]
fn classes_are_found_by_their_purpose() {
    let classes = classes();
    let sysext = repository().join("typo3/sysext");
    let count = |key: &str, purpose: Purpose| {
        let code = scan(key, &sysext.join(key), &classes);
        let found = code.classes.iter().filter(|class| class.purpose == purpose);
        found.count()
    };
    assert!(count("fluid", Purpose::ViewHelper) > 60);
    assert!(count("frontend", Purpose::DataProcessor) > 8);
    assert!(count("frontend", Purpose::Middleware) > 10);
    assert_eq!(count("scheduler", Purpose::Command), 3);
    assert!(count("felogin", Purpose::Controller) >= 2);
}

/// Everything the upstream migration changes or complains about is found.
#[test]
fn outdated_tca_is_found() {
    let recording: Json = serde_json::from_str(include_str!("fixtures/migrations.json")).unwrap();
    let mut others = 0;
    for case in recording.as_array().unwrap() {
        let tables = json(&case["tca"]);
        let found = outdated(tables.as_array().unwrap());
        if case["isOutdated"] == true {
            assert_ne!(found, [""; 0], "{}", case["tca"]);
        } else {
            others += usize::from(found.is_empty());
        }
    }
    // Two of the other eight have an option without effect
    assert_eq!(others, 6);
    // The converter agrees that these are up to date
    let files: Json = serde_json::from_str(include_str!("fixtures/files.json")).unwrap();
    let mut tables = typo3_configuration::Array::new();
    for (file, value) in files.as_object().unwrap() {
        if let Some((_, table)) = file.split_once("/Configuration/TCA/") {
            tables.insert(table, json(value));
        }
    }
    assert_eq!(tables.len(), 104);
    assert_eq!(outdated(&tables), [""; 0]);
}

fn error(source: &str) -> String {
    read_array(source.as_bytes()).unwrap_err().to_string()
}

fn value(literal: &str) -> Value {
    let source = format!("<?php\nreturn {literal};\n");
    read_array(source.as_bytes()).unwrap_or_else(|error| panic!("{literal}: {error}"))
}

#[test]
fn literals_are_those_of_php() {
    for (literal, expected) in [
        (
            "[1, '1' => 'b', true => 'c', 'x' => null, 5 => 1.5, 2]",
            r#"{"0":1,"1":"c","x":null,"5":1.5,"6":2}"#,
        ),
        ("array('a' => array(), 'b' => -5)", r#"{"a":[],"b":-5}"#),
        (r#"'it\'s \n \\'"#, r#""it's \\n \\""#),
        (r#""a\tb\x41\u{e9}\101 \q \$x""#, r#""a\tbA\u00e9A \\q $x""#),
        ("0x1F + 0b11 + 017 + 0o17 + 1_000", "1064"),
        ("'a' . 1 . 'b' . 1.0", r#""a1b1""#),
        ("2 + 3 * 4 - 6 / 4", "12.5"),
        ("'n' . 1 + 2 . 'x'", r#""n3x""#),
        ("!true || false ? 'a' : 'b'", r#""b""#),
        ("false ?: 'c'", r#""c""#),
        ("-2 + (int)'12abc'", "10"),
        ("\\Vendor\\Some\\Name::class", r#""Vendor\\Some\\Name""#),
        ("[...['a' => 1, 5], ...[6]]", r#"{"a":1,"0":5,"1":6}"#),
        ("<<<'X'\n  a $b\n    c\n  X . 'd'", r#""a $b\n  cd""#),
        ("<<<X\na\\tb\n\nX", r#""a\tb\n""#),
        ("9223372036854775807", "9223372036854775807"),
        ("[1,2,][1]", "2"),
    ] {
        let expected: Json = serde_json::from_str(expected).unwrap();
        assert_eq!(
            difference(&value(literal), &json(&expected)),
            None,
            "{literal}"
        );
    }
    let big = value("9223372036854775808");
    assert_eq!(big, Value::Float(9223372036854775808.0));
    assert_eq!(value("PHP_INT_MAX"), Value::Int(i64::MAX));
}

#[test]
fn code_is_named_with_its_line_and_never_guessed() {
    for (code, expected) in [
        (
            "return [\n'a' => foo()];",
            "line 3: the result of the function is only known in PHP",
        ),
        (
            "return ['p' => $secret];",
            "line 2: the variable has no value that is known here",
        ),
        (
            "return ['a' => \\Vendor\\A::B];",
            "line 2: the class Vendor\\A was not found",
        ),
        (
            "return ['a' => \"x $b\"];",
            "line 2: the variable has no value that is known here",
        ),
        (
            "return ['a' => getenv('X')];",
            "line 2: the result of the function is only known in PHP",
        ),
        (
            "return ['a' => $_ENV['X']];",
            "line 2: the value is only known in PHP",
        ),
        (
            "return ['a' => include 'x.php'];",
            "line 2: the value is only known in PHP",
        ),
        (
            "return ['a' => `ls`];",
            "line 2: syntax that is not understood",
        ),
        (
            "return ['a' => 1",
            "line 2: syntax that is not understood, \",\" is missing",
        ),
        (
            "return ['$get' => 1];",
            "line 2: the key has a meaning in YAML",
        ),
        (
            "return [-5 => 1, 2];",
            "line 2: no counterpart for this array",
        ),
        (
            "return 'a' == 'b' == 'c';",
            "line 2: syntax that is not understood",
        ),
        (
            "return 1 / 0;",
            "line 2: no counterpart for this calculation",
        ),
        (
            "return 9223372036854775807 + 1;",
            "line 2: no counterpart for this calculation",
        ),
        (
            "return 1 <=> 2;",
            "line 2: no counterpart for this calculation",
        ),
        ("return \"\\xff\";", "line 2: a string is not UTF-8"),
        (
            "phpinfo(); return [];",
            "line 2: no counterpart for a call of this function",
        ),
        ("$a = 1;", "line 1: the file returns nothing"),
        (
            "return PHP_VERSION;",
            "line 2: the constant is only known in PHP",
        ),
        (
            "return UNKNOWN;",
            "line 2: the constant is only known in PHP",
        ),
        (
            "return (string)[];",
            "line 2: no counterpart for this conversion",
        ),
    ] {
        assert_eq!(error(&format!("<?php\n{code}")), expected, "{code}");
    }
    let broken = read_array(b"<?php\n\nreturn '\xff';").unwrap_err();
    assert_eq!(broken.to_string(), "line 3: the file is not UTF-8");
}

/// Runs in a thread with the smallest usual stack, that of a test.
#[test]
fn hostile_files_end_with_an_error() {
    let nested = |open: &str, close: &str, count: usize| {
        format!(
            "<?php return {}1{};",
            open.repeat(count),
            close.repeat(count)
        )
    };
    let deep = [
        nested("[", "]", 100_000),
        nested("(", ")", 100_000),
        nested("-", "", 100_000),
        nested("!", "", 100_000),
        nested("(int)", "", 100_000),
        nested("1 ?: ", "", 100_000),
        nested("1 ** ", "", 100_000),
        nested("'a' . ", "", 100_000),
        nested("$a = ", "", 100_000),
        nested("$a", "[1]", 1) + &"[1]".repeat(100_000),
        nested("function() { return ", "; }", 100_000),
        nested("f(", ")", 100_000),
        nested("$a->b", "", 100_000),
        format!("<?php {}", "{".repeat(100_000)),
        format!("<?php {}", "if (1) ".repeat(100_000)),
        format!("<?php if (1) {{}} {}", "elseif (1) {} ".repeat(100_000)),
        format!("<?php return {}", "\"{$a[".repeat(100_000)),
        format!("<?php $a = []; {} return $a;", "$a = [$a];".repeat(100_000)),
        format!("<?php $a = []; {} return $a;", "$a = [$a];".repeat(150)),
        format!("<?php $a = 'x'; {} return $a;", "$a .= $a;".repeat(60)),
        format!("<?php $a = [1]; {} return $a;", "$a = [$a, $a];".repeat(60)),
        "<?php return str_repeat('a', 9000000000);".to_string(),
        "<?php return sprintf('%099999999d', 1);".to_string(),
    ];
    for source in deep {
        let start: String = source.chars().take(60).collect();
        let error = read_array(source.as_bytes()).expect_err(&start);
        assert!(error.line >= 1, "{start}");
        // Operations take the same way
        translate(source.as_bytes(), Kind::Localconf, &Classes::default());
    }
    let large = vec![b' '; 4 * 1024 * 1024 + 1];
    assert!(read_array(&large).is_err());
    // As deep as allowed
    assert!(read_array(nested("[", "]", 45).as_bytes()).is_ok());
}

/// Each prefix of a file with all kinds of code ends without a panic.
#[test]
fn files_that_end_anywhere_are_no_panic() {
    let source = std::fs::read(test_extension("test_conversion").join("ext_localconf.php"));
    let source = source.unwrap();
    let classes = Classes::default();
    for end in (0..source.len()).step_by(7) {
        translate(&source[..end], Kind::Localconf, &classes);
        translate(&source[end..], Kind::Localconf, &classes);
    }
}

#[test]
fn settings_refer_to_the_environment() {
    let settings = |code: &str| {
        let source = format!("<?php\nreturn ['a' => {code}];");
        read_settings(source.as_bytes()).map(|value| value.get("a").cloned().unwrap())
    };
    for (code, expected) in [
        ("getenv('X')", r#"{"$get":{"env":"X","default":false}}"#),
        ("$_ENV['X']", r#"{"$get":{"env":"X"}}"#),
        (
            "$_SERVER['X'] ?? 'y'",
            r#"{"$get":{"env":"X","default":"y"}}"#,
        ),
        (
            "getenv('X') ?: 'y'",
            r#"{"$if":{"when":{"enabled":{"env":"X"}},"then":{"$get":{"env":"X"}},"else":"y"}}"#,
        ),
    ] {
        let expected: Json = serde_json::from_str(expected).unwrap();
        let actual = settings(code).unwrap();
        assert_eq!(difference(&actual, &json(&expected)), None, "{code}");
    }
    let error = settings("$_SERVER['HTTP_HOST']").unwrap_err();
    assert_eq!(error.to_string(), "line 2: the value is only known in PHP");
}
