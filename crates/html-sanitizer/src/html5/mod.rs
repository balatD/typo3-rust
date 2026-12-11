//! The parts of masterminds/html5 2.12.0 (MIT) the sanitizer uses: `HTML5::parseFragment()`
//! with the tokenizer of `TYPO3\HtmlSanitizer\Parser\Html5` and `HTML5::saveHTML()`.

pub mod elements;
mod entities;
pub mod scanner;
pub mod serializer;
pub mod tokenizer;
pub mod tree_builder;

use crate::Error;
use crate::dom::{Document, NodeId};

/// `(new Html5($options))->parseFragment($input)` with the options of the sanitizer: the
/// document and its fragment.
pub fn parse_fragment(input: &[u8]) -> Result<(Document, NodeId), Error> {
    let mut builder = tree_builder::TreeBuilder::new_fragment();
    let scanner = scanner::Scanner::new(input);
    tokenizer::Tokenizer::new(scanner, &mut builder).parse()?;
    let fragment = builder.fragment;
    Ok((builder.doc, fragment))
}

/// `HTML5::saveHTML($node)` with plain `OutputRules`.
pub fn save_html(doc: &Document, node: NodeId) -> Vec<u8> {
    let mut serializer = serializer::Serializer::output_rules(doc);
    serializer.walk(node);
    serializer.into_output()
}
