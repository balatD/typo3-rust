//! The reader for PHP configuration gives what PHP and the converter in Docker give, and names what
//! it does not understand.

mod common;

use std::path::{Path, PathBuf};

use common::{difference, json};
use serde_json::Value as Json;
use typo3_configuration::Value;
use typo3_configuration::php::{Classes, Kind, Translation, read_array, read_settings, translate};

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
        let translation = translate(&source, Kind::of(name).unwrap(), &classes);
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
            let actual = translate(&source, Kind::of(name).unwrap(), &classes);
            let unfinished = file["unfinished"].as_array().unwrap().iter();
            let unfinished: Vec<&str> = unfinished.map(|entry| entry.as_str().unwrap()).collect();
            let found: Vec<String> = actual
                .unfinished
                .iter()
                .map(|entry| format!("{}: {}", entry.line, entry.reason))
                .collect();
            if name == "ext_localconf" && key == "test_conversion_unfinished" {
                assert_eq!(lines(&actual), [3], "a syntax error");
                continue;
            }
            assert_eq!(found, unfinished, "{key}/{path}");
            let expected = file["yaml"].as_str().unwrap();
            let expected = typo3_site::yaml::parse(expected, false).unwrap();
            // Outdated TCA is migrated by the converter
            if name != "Configuration/TCA/tx_testconversion_item" {
                let difference = difference(&actual.value, &expected);
                assert_eq!(difference, None, "{key}/{path}");
            }
            count += 1;
        }
    }
    assert_eq!(count, 223);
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
