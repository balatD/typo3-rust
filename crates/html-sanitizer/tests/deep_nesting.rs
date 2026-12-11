//! Markup nested deeper than the default stack of a thread would allow for recursive
//! traversal and serialization; PHP keeps its frames on the heap and handles it.

#[test]
fn deeply_nested_markup_is_sanitized() {
    let depth = 20_000;
    let html = format!("{}x{}", "<div>".repeat(depth), "</div>".repeat(depth));
    let sanitizer = typo3_html_sanitizer::CommonBuilder::new().build().unwrap();
    let out = sanitizer.sanitize(html.as_bytes(), None).unwrap();
    assert_eq!(out, html.as_bytes());
}
