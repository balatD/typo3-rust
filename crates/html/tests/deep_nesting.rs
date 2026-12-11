//! Deeply nested blocks and links: the transformations recurse per level, PHP keeps its frames
//! on the heap and handles it.

use std::rc::Rc;

use typo3_html::link_service::{LinkService, NoResources};
use typo3_html::rte_html_parser::{RteEnvironment, RteHtmlParser};
use typo3_html::{RequestContext, SanitizerBuilderFactory};
use typo3_php::{Array, Value};

#[test]
fn deeply_nested_rich_text_is_transformed() {
    let context = RequestContext {
        request_host: Some(b"http://localhost".to_vec()),
        ..RequestContext::default()
    };
    let mut parser = RteHtmlParser::new(RteEnvironment {
        html_sanitize_rte: true,
        sanitizers: SanitizerBuilderFactory::with_default_presets(context),
        link_service: LinkService::new(Rc::new(NoResources)),
        broken_link_analysis: None,
    });
    let mut options = Array::new();
    options.insert("overruleMode", Value::from("default"));
    let depth = 600;
    let divs = format!("{}x{}", "<div>".repeat(depth), "</div>".repeat(depth));
    let links = format!(
        "{}x{}",
        "<a href=\"https://example.org/x\">".repeat(depth),
        "</a>".repeat(depth)
    );
    for content in [divs, links] {
        let stored = parser
            .transform_text_for_persistence(content.as_bytes(), &options)
            .unwrap();
        let edited = parser
            .transform_text_for_rich_text_editor(&stored, &options)
            .unwrap();
        assert!(!edited.is_empty());
    }
}
