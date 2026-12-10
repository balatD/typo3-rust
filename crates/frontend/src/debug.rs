//! `DebugUtility::viewArray()`: the HTML dump of Extbase's `DebuggerUtility::var_dump()`
//! for arrays and scalars (objects are not supported).

use crate::Value;
use crate::php::{self, html::htmlspecialchars};

/// The stylesheet `var_dump()` emits once per process, as built by `cssTreeToString()`.
const STYLESHEET: &str = include_str!("debugger.css");

const MAX_DEPTH: usize = 8;

/// `escapeHtml()`: `htmlspecialchars($text, ENT_HTML5)` leaves quotes alone.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `viewArray()`; `nonce` is the CSP nonce of the request, `with_stylesheet` whether the
/// stylesheet has not been emitted yet.
pub(crate) fn view_array(value: &Value, nonce: &str, with_stylesheet: bool) -> String {
    let mut out = String::new();
    if with_stylesheet {
        out.push_str(&format!(
            "<style nonce=\"{}\">{STYLESHEET}</style>",
            htmlspecialchars(nonce, true, true)
        ));
    }
    out.push_str(
        "<div class=\"extbase-debugger extbase-debugger-inline\"><div class=\"extbase-debugger-top\"></div><div class=\"extbase-debugger-center\"><div class=\"extbase-debugger-inner\">",
    );
    out.push_str(&render_dump(value, 0, ""));
    out.push_str("</div></div></div>");
    typo3_core::php::trim(&out).to_string()
}

fn render_dump(value: &Value, level: usize, prefix: &str) -> String {
    let dump = match value {
        Value::String(s) => {
            let length = php::mb_strlen(s);
            let cropped = if length > 2000 {
                format!("{}...", php::mb_substr(s, 0, Some(2000)))
            } else {
                s.clone()
            };
            let chars: Vec<char> = cropped.chars().collect();
            let lines: Vec<String> = chars
                .chunks(76)
                .map(|line| escape(&line.iter().collect::<String>()))
                .collect();
            format!(
                "<span class=\"extbase-debug-string-container\">'<span class=\"extbase-debug-string\">{}</span>' ({length} chars)</span>",
                lines.join("<br>&nbsp;")
            )
        }
        Value::Int(i) => format!("{i} (integer)"),
        Value::Float(f) => format!("{} (double)", escape(&php::float_to_string(*f))),
        Value::Bool(true) => "TRUE".to_string(),
        Value::Bool(false) => "FALSE".to_string(),
        Value::Null => "NULL".to_string(),
        Value::Array(array) => return render_array(array, level + 1, prefix),
    };
    format!("<div class=\"extbase-debug-header\">{prefix}{dump}</div>")
}

fn render_array(array: &crate::Array, level: usize, prefix: &str) -> String {
    let count = array.len();
    let mut header = format!(
        "{prefix}<span class=\"extbase-debug-expander\"></span><span class=\"extbase-debug-type\">array</span>{}",
        match count {
            0 => "(empty)".to_string(),
            1 => "(1 item)".to_string(),
            n => format!("({n} items)"),
        }
    );
    let mut content = String::new();
    if level >= MAX_DEPTH {
        header.push_str("<span class=\"extbase-debug-filtered\">max depth</span>");
    } else {
        for (key, value) in array {
            let prefix = format!(
                "\n{}<span class=\"extbase-debug-property\">{}</span> =&gt; ",
                "   ".repeat(level),
                escape(key)
            );
            content.push_str(&render_dump(value, level, &prefix));
        }
    }
    if content.is_empty() {
        return format!("<div class=\"extbase-debug-header\">{header}</div>");
    }
    let open = if level > 1 { "" } else { " open=\"\"" };
    format!(
        "<details class=\"extbase-debugger-tree\"{open}><summary class=\"extbase-debug-header\">{header}</summary><div class=\"extbase-debug-content\">{content}</div></details>"
    )
}
