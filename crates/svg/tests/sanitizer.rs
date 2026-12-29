//! Replays the documents recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/svg/oracle/SvgSanitizerOracleTest.php`.

use std::fmt::Write;

use serde_json::Value;
use sha1::{Digest, Sha1};
use typo3_svg::{SvgDocument, SvgError, Unsupported, sanitize_content};

const OPEN: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"10\" height=\"20\">";

fn sha1(text: &str) -> String {
    let mut out = String::from("sha1:");
    for byte in Sha1::digest(text) {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

/// The documents that are too large for the recording.
fn generated(name: &str) -> String {
    let nested =
        |depth: usize| format!("<svg>{}{}</svg>", "<g>".repeat(depth), "</g>".repeat(depth));
    let attributes = |count: usize| {
        let attributes: Vec<String> = (1..=count).map(|i| format!("data-a{i}=\"1\"")).collect();
        format!("<svg {}/>", attributes.join(" "))
    };
    let uses = |depth: usize, width: usize| {
        let mut content = String::from("<g id=\"l0\"><path d=\"M0\"/></g>");
        for level in 1..=depth {
            let uses = format!("<use xlink:href=\"#l{}\"/>", level - 1).repeat(width);
            write!(content, "<g id=\"l{level}\">{uses}</g>").unwrap();
        }
        format!("{OPEN}{content}<use href=\"#l{depth}\"/></svg>")
    };
    match name {
        "depth 5000" => nested(4999),
        "depth 5001" => nested(5000),
        "many attributes" => attributes(4096),
        "too many attributes" => attributes(4097),
        "threshold 999" => uses(1, 999),
        "threshold 1000" => uses(1, 1000),
        "threshold 1001" => uses(1, 1001),
        "wide" => format!("{OPEN}{}</svg>", "<rect width=\"1\"/>".repeat(20000)),
        "large" => format!(
            "{OPEN}<path d=\"{}\"/><text>{}</text></svg>",
            "M0 0L1 1".repeat(250000),
            "x y ".repeat(250000)
        ),
        "text over the limit" => format!("{OPEN}<text>{}</text></svg>", "x".repeat(10000001)),
        "attribute over the limit" => format!("{OPEN}<path d=\"{}\"/></svg>", "x".repeat(10000001)),
        "long name" => format!("{OPEN}<g data-{}=\"1\"/></svg>", "x".repeat(50001)),
        _ => panic!("{name}"),
    }
}

fn base64(text: &str) -> Vec<u8> {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut bits, mut count) = (0_u32, 0);
    for letter in text.bytes().filter(|letter| *letter != b'=') {
        let value = LETTERS.iter().position(|known| *known == letter).unwrap();
        bits = bits << 6 | value as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

/// The results in the order of the recording: clean, minified, without links as XML, inline, inline without links.
fn results(svg: &[u8]) -> Vec<Result<Value, Unsupported>> {
    let document = |remove_links: bool, is_xml: bool| match SvgDocument::from_string_and_sanitize(
        svg,
        remove_links,
    ) {
        Ok(document) if is_xml => Ok(document.to_xml().into()),
        Ok(document) => Ok(document.to_inline_markup().into()),
        Err(SvgError::Invalid(code)) => Ok(code.into()),
        Err(SvgError::Unsupported(what)) => Err(what),
    };
    vec![
        sanitize_content(svg, false, false).map(Value::from),
        sanitize_content(svg, true, false).map(Value::from),
        document(true, true),
        document(false, false),
        document(true, false),
    ]
}

fn is_equal(actual: &Value, expected: &Value) -> bool {
    match (actual.as_str(), expected.as_str()) {
        (Some(actual), Some(expected)) if expected.starts_with("sha1:") => sha1(actual) == expected,
        _ => actual == expected,
    }
}

/// Documents this port cannot read as the original does. They have to stay errors.
const UNSUPPORTED: &[&str] = &[
    "upstream attlistFixedDosTest.svg",
    "string 44",
    "utf-32",
    "windows-1252",
    "dtd not closed",
    "xxe with a parameter entity",
    "billion laughs",
    "dtd with attributes",
    "typo3/sysext/core/Tests/Functional/Resource/Fixtures/DirtySVG/billion_laughs.svg",
    "typo3/sysext/core/Tests/Functional/Resource/Fixtures/DirtySVG/entity_2.svg",
];

#[test]
fn sanitizes_like_the_original() {
    let recorded = include_str!("fixtures/sanitized.json");
    let recorded: Vec<Vec<Value>> = serde_json::from_str(recorded).unwrap();
    assert!(recorded.len() > 5000);
    let filter = std::env::var("SCENARIO").unwrap_or_default();
    let mut failures = Vec::new();
    let mut unsupported = Vec::new();
    for row in &recorded {
        let (name, input) = (row[0].as_str().unwrap(), row[1].as_str().unwrap());
        if !name.contains(&filter) {
            continue;
        }
        let svg = if name == "file" {
            std::fs::read(format!("{}/../../{input}", env!("CARGO_MANIFEST_DIR"))).unwrap()
        } else if let Some(length) = input.strip_prefix("generated:") {
            let svg = generated(name);
            assert_eq!(svg.len().to_string(), length, "{name}");
            svg.into_bytes()
        } else if let Some(input) = input.strip_prefix("base64:") {
            base64(input)
        } else {
            input.as_bytes().to_vec()
        };
        for (index, (actual, expected)) in results(&svg).iter().zip(&row[2..]).enumerate() {
            match actual {
                Ok(actual) if is_equal(actual, expected) => {}
                Ok(actual) => {
                    let short =
                        |value: &Value| value.to_string().chars().take(900).collect::<String>();
                    failures.push(format!(
                        "{name} {input:?} [{index}]\n  expected {}\n  actual   {}",
                        short(expected),
                        short(actual)
                    ));
                }
                Err(Unsupported(_)) => {
                    unsupported.push(if name == "file" { input } else { name });
                }
            }
        }
    }
    unsupported.dedup();
    let count = failures.len();
    failures.truncate(12);
    assert_eq!(count, 0, "{}", failures.join("\n"));
    if filter.is_empty() {
        assert_eq!(unsupported, UNSUPPORTED);
    }
}
