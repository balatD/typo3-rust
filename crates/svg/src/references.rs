//! The `<use>` references of a document: `ElementReference\Resolver` and `Subject`.

use std::collections::HashMap;

use crate::xml::{Attribute, Element, Node};

const NESTING_LIMIT: usize = 15;
const XLINK_NAMESPACE: &str = "http://www.w3.org/1999/xlink";

/// `Helper::getElementHref()`.
pub fn href(element: &Element) -> Option<&str> {
    if let Some(href) = element.attribute("href") {
        return Some(href);
    }
    let is_xlink = |attribute: &&Attribute| {
        attribute.namespace.as_deref() == Some(XLINK_NAMESPACE) && attribute.local == "href"
    };
    let is_similar = |attribute: &&Attribute| {
        let prefix = attribute.prefix.as_deref().unwrap_or("");
        attribute.local.eq_ignore_ascii_case("href")
            && (prefix.is_empty() || prefix.eq_ignore_ascii_case("xlink"))
    };
    let mut attributes = element.attributes.iter();
    let found = attributes.find(is_xlink);
    let found = found.or_else(|| element.attributes.iter().find(is_similar))?;
    Some(&found.value)
}

/// `Helper::extractIdReferenceFromHref()`.
pub fn referenced_id(href: &str) -> Option<Vec<u8>> {
    let href = href.trim_matches(|character| character <= ' ');
    let href = href.replace(['\t', '\n', '\r'], "");
    let bytes = href.strip_prefix('#')?.as_bytes();
    let mut id = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let digit = |index: usize| char::from(*bytes.get(index)?).to_digit(16);
        match (bytes[index], digit(index + 1), digit(index + 2)) {
            (b'%', Some(high), Some(low)) => {
                id.push((high * 16 + low) as u8);
                index += 3;
            }
            (byte, _, _) => {
                id.push(byte);
                index += 1;
            }
        }
    }
    Some(id)
}

pub fn target(element: &Element) -> Option<Vec<u8>> {
    referenced_id(href(element)?)
}

fn elements(element: &Element) -> impl DoubleEndedIterator<Item = &Element> {
    element.children.iter().filter_map(|child| match child {
        Node::Element(child) => Some(child),
        _ => None,
    })
}

/// An element with an id.
#[derive(Default)]
struct Subject {
    /// The subjects it uses, with the number of times.
    uses: HashMap<usize, u64>,
    /// The next subjects inside of it.
    contained: Vec<usize>,
}

/// What rendering a subject takes.
#[derive(Clone, Copy)]
struct Weight {
    /// The subjects on the longest chain of uses.
    depth: usize,
    /// The number of rendered `<use>` elements.
    uses: u64,
}

pub struct References {
    by_id: HashMap<Vec<u8>, usize>,
    /// `None` with a `<use>` that renders itself or with too many levels. The original compares elements with
    /// `==`, which holds for any two, and so removes every `<use>` of the document.
    weights: Option<Vec<Weight>>,
}

impl References {
    pub fn new(root: &Element) -> Self {
        let mut by_id = HashMap::new();
        let mut subjects: Vec<Subject> = Vec::new();
        collect(root, &mut by_id, &mut subjects);
        let mut seen = vec![false; subjects.len()];
        let mut ancestors = HashMap::new();
        let connected = connect(root, None, &mut ancestors, &by_id, &mut seen, &mut subjects);
        let weights = connected.then(|| weigh(&subjects)).flatten();
        Self { by_id, weights }
    }

    /// Whether a `<use>` with this target has to go: `isUseTagExceedingThreshold()` or an endless reference.
    pub fn is_unsafe(&self, element: &Element) -> bool {
        const THRESHOLD: u64 = 1000;
        let Some(weights) = &self.weights else {
            return true;
        };
        let target = target(element).and_then(|id| self.by_id.get(&id));
        target.is_some_and(|subject| weights[*subject].uses >= THRESHOLD)
    }
}

fn grow<T>(work: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(64 * 1024, 1024 * 1024, work)
}

fn collect(element: &Element, by_id: &mut HashMap<Vec<u8>, usize>, subjects: &mut Vec<Subject>) {
    if let Some(id) = element.attribute("id")
        && !by_id.contains_key(id.as_bytes())
    {
        by_id.insert(id.as_bytes().to_vec(), subjects.len());
        subjects.push(Subject::default());
    }
    elements(element).for_each(|child| grow(|| collect(child, by_id, subjects)));
}

/// `walkReferences()`; `false` if a `<use>` is inside of the element it uses.
fn connect<'a>(
    element: &'a Element,
    nearest: Option<usize>,
    ancestors: &mut HashMap<&'a [u8], usize>,
    by_id: &HashMap<Vec<u8>, usize>,
    seen: &mut [bool],
    subjects: &mut [Subject],
) -> bool {
    let id = element.attribute("id").map(str::as_bytes);
    let mut nearest = nearest;
    if let Some(id) = id {
        // Only the first element with an id counts
        let subject = by_id[id];
        if !std::mem::replace(&mut seen[subject], true) {
            if let Some(nearest) = nearest {
                subjects[nearest].contained.push(subject);
            }
            nearest = Some(subject);
        }
        *ancestors.entry(id).or_default() += 1;
    }
    let mut is_valid = true;
    if element.local == "use"
        && let Some(target) = target(element)
        && let Some(subject) = by_id.get(&target)
    {
        is_valid = !ancestors.contains_key(target.as_slice());
        if let Some(nearest) = nearest
            && is_valid
        {
            *subjects[nearest].uses.entry(*subject).or_default() += 1;
        }
    }
    for child in elements(element) {
        is_valid &= grow(|| connect(child, nearest, ancestors, by_id, seen, subjects));
    }
    if let Some(id) = id
        && let Some(count) = ancestors.get_mut(id)
    {
        *count -= 1;
        if *count == 0 {
            ancestors.remove(id);
        }
    }
    is_valid
}

/// The weights of all subjects; `None` with a loop or a chain over the limit.
fn weigh(subjects: &[Subject]) -> Option<Vec<Weight>> {
    #[derive(Clone, Copy)]
    enum State {
        New,
        Open,
        Done(Weight),
    }
    fn visit(index: usize, subjects: &[Subject], states: &mut [State]) -> Option<Weight> {
        match states[index] {
            State::Done(weight) => return Some(weight),
            State::Open => return None,
            State::New => states[index] = State::Open,
        }
        let mut weight = Weight { depth: 1, uses: 0 };
        for (used, count) in &subjects[index].uses {
            let used = grow(|| visit(*used, subjects, states))?;
            weight.depth = weight.depth.max(1 + used.depth);
            let uses = count.saturating_mul(used.uses.saturating_add(1));
            weight.uses = weight.uses.saturating_add(uses);
        }
        for contained in &subjects[index].contained {
            let contained = grow(|| visit(*contained, subjects, states))?;
            weight.depth = weight.depth.max(contained.depth);
            weight.uses = weight.uses.saturating_add(contained.uses);
        }
        states[index] = State::Done(weight);
        (weight.depth <= NESTING_LIMIT).then_some(weight)
    }
    let mut states = vec![State::New; subjects.len()];
    (0..subjects.len())
        .map(|index| visit(index, subjects, &mut states))
        .collect()
}
