//! `TYPO3\HtmlSanitizer\Sanitizer` and `Context`.

use std::rc::Rc;

use crate::Error;
use crate::behavior::Behavior;
use crate::dom::{Document, NodeId};
use crate::html5;
use crate::visitor::Visitor;

/// `Context`: shared by the sanitizer and its visitors. The parser of upstream is the free
/// function [`html5::save_html`] here.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// `(string)$initiator`, used for logging upstream.
    pub initiator: Option<String>,
}

/// `Sanitizer`: parses a fragment, lets the visitors process it and serializes it with the
/// rules of the behavior.
pub struct Sanitizer {
    behavior: Rc<Behavior>,
    visitors: Vec<Box<dyn Visitor>>,
}

impl Sanitizer {
    pub fn new(behavior: Rc<Behavior>, visitors: Vec<Box<dyn Visitor>>) -> Self {
        Self { behavior, visitors }
    }

    pub fn behavior(&self) -> &Behavior {
        &self.behavior
    }

    /// `sanitize($html, $initiator)`.
    pub fn sanitize(&self, html: &[u8], initiator: Option<&str>) -> Result<Vec<u8>, Error> {
        let (mut doc, root) = html5::parse_fragment(html)?;
        let context = Context {
            initiator: initiator.map(str::to_string),
        };
        for visitor in &self.visitors {
            visitor.before_traverse(&context);
        }
        self.traverse_node_list(&mut doc, root, &context)?;
        for visitor in &self.visitors {
            visitor.after_traverse(&context);
        }
        let mut serializer = html5::serializer::Serializer::sanitizer_rules(&doc, &self.behavior);
        serializer.walk(root);
        Ok(serializer.into_output())
    }

    fn traverse(&self, doc: &mut Document, node: NodeId, context: &Context) -> Result<(), Error> {
        crate::with_stack(|| self.traverse_node(doc, node, context))
    }

    fn traverse_node(
        &self,
        doc: &mut Document,
        node: NodeId,
        context: &Context,
    ) -> Result<(), Error> {
        let mut node = node;
        for visitor in &self.visitors {
            let result = visitor.enter_node(doc, node, context)?;
            match replace_node(doc, node, result)? {
                Some(replaced) => node = replaced,
                None => return Ok(()),
            }
        }
        if doc.has_child_nodes(node) {
            self.traverse_node_list(doc, node, context)?;
        }
        for visitor in &self.visitors {
            let result = visitor.leave_node(doc, node, context)?;
            match replace_node(doc, node, result)? {
                Some(replaced) => node = replaced,
                None => return Ok(()),
            }
        }
        Ok(())
    }

    /// `traverseNodeList()`: the children in reverse order. Visitors only replace or remove the
    /// node they visit (or insert before it), so the previous sibling is the next item of the
    /// live node list.
    fn traverse_node_list(
        &self,
        doc: &mut Document,
        parent: NodeId,
        context: &Context,
    ) -> Result<(), Error> {
        let mut current = doc.last_child(parent);
        while let Some(node) = current {
            let previous = doc.previous_sibling(node);
            self.traverse(doc, node, context)?;
            current = previous;
        }
        Ok(())
    }
}

/// `replaceNode()`: `None` removes the source, another node replaces it.
fn replace_node(
    doc: &mut Document,
    source: NodeId,
    target: Option<NodeId>,
) -> Result<Option<NodeId>, Error> {
    match target {
        None => {
            if doc.parent(source).is_none() {
                return Err(Error::exception(
                    "Error",
                    0,
                    "Call to a member function removeChild() on null",
                ));
            }
            doc.remove_child(source);
            Ok(None)
        }
        Some(target) => {
            if target != source {
                doc.replace_child(target, source);
            }
            Ok(Some(target))
        }
    }
}
