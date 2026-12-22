//! `DiffUtility` of `typo3/cms-core`: the difference of two texts as HTML, the facade of
//! `lolli42/finediff` (MIT, Raymond Hill, Rob Crowe, Christian Kuhn) ported here.

use std::collections::{BTreeMap, HashMap};

use typo3_php::entities::htmlentities;
use typo3_php::string::{ENT_QUOTES, ENT_SUBSTITUTE};

/// `DiffGranularity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Granularity {
    Word,
    Character,
}

const PARAGRAPH: &[char] = &['\n', '\r'];
const SENTENCE: &[char] = &['.', '\n', '\r'];
const WORD: &[char] = &[' ', '\t', '.', '\n', '\r'];

impl Granularity {
    /// The delimiters of the stages, an empty list compares by character.
    fn stages(self) -> &'static [&'static [char]] {
        match self {
            Granularity::Word => &[PARAGRAPH, SENTENCE, WORD],
            Granularity::Character => &[PARAGRAPH, SENTENCE, WORD, &[]],
        }
    }
}

/// The operations of `Parser\Operations`, lengths in characters.
#[derive(Debug, Clone, PartialEq)]
enum Operation {
    Copy(usize),
    Delete(usize),
    Insert(Vec<char>),
    Replace(usize, Vec<char>),
}

impl Operation {
    fn source_length(&self) -> usize {
        match self {
            Operation::Copy(length) | Operation::Delete(length) | Operation::Replace(length, _) => {
                *length
            }
            Operation::Insert(_) => 0,
        }
    }
}

/// `DiffUtility::diff()`.
pub fn diff(from: &str, to: &str, granularity: Granularity) -> String {
    let from: Vec<char> = from.chars().collect();
    let to: Vec<char> = to.chars().collect();
    let mut parser = Parser {
        from: &from,
        offset: 0,
        edits: Vec::new(),
    };
    parser.process(&from, &to, granularity.stages());
    let mut offset = 0;
    let mut output = String::new();
    for edit in &parser.edits {
        let part = &from[offset..offset + edit.source_length()];
        match edit {
            Operation::Copy(_) => output.push_str(&escape(part)),
            Operation::Delete(_) => output.push_str(&deletion(part)),
            Operation::Insert(text) => output.push_str(&insertion(text)),
            Operation::Replace(_, text) => {
                output.push_str(&deletion(part));
                output.push_str(&insertion(text));
            }
        }
        offset += edit.source_length();
    }
    output
}

fn escape(text: &[char]) -> String {
    let text: String = text.iter().collect();
    String::from_utf8_lossy(&htmlentities(
        text.as_bytes(),
        ENT_QUOTES | ENT_SUBSTITUTE,
        true,
    ))
    .into_owned()
}

fn deletion(text: &[char]) -> String {
    let mut escaped = escape(text);
    if matches!(text.first(), None | Some(' ' | '\n' | '\r')) {
        escaped = escaped.replace('\n', "\\n").replace('\r', "\\r");
    }
    format!("<del>{escaped}</del>")
}

fn insertion(text: &[char]) -> String {
    format!("<ins>{}</ins>", escape(text))
}

/// `Parser`.
struct Parser<'t> {
    from: &'t [char],
    offset: usize,
    edits: Vec<Operation>,
}

impl<'t> Parser<'t> {
    fn process(&mut self, from: &[char], to: &[char], stages: &[&[char]]) {
        let Some((delimiters, next)) = stages.split_first() else {
            return;
        };
        for fragment in differences(from, to, delimiters) {
            let length = fragment.source_length();
            match (&fragment, self.edits.last_mut()) {
                (Operation::Replace(_, text), _) if !next.is_empty() => {
                    let source: &'t [char] = self.from;
                    let end = (self.offset + length).min(source.len());
                    self.process(&source[self.offset..end], text, next);
                }
                (Operation::Copy(_), Some(Operation::Copy(copied))) => {
                    *copied += length;
                    self.offset += length;
                }
                _ => {
                    self.edits.push(fragment);
                    self.offset += length;
                }
            }
        }
    }
}

/// `extractFragments()`: the fragments ending with delimiters by their position.
fn fragments<'t>(text: &'t [char], delimiters: &[char]) -> Vec<Option<&'t [char]>> {
    let mut fragments = vec![None; text.len() + 1];
    let mut start = 0;
    let mut found_delimiter = false;
    for (position, character) in text.iter().enumerate() {
        if delimiters.contains(character) {
            found_delimiter = true;
        } else if found_delimiter {
            found_delimiter = false;
            fragments[start] = Some(&text[start..position]);
            start = position;
        }
    }
    if start < text.len() {
        fragments[start] = Some(&text[start..]);
    }
    fragments[text.len()] = Some(&[]);
    fragments
}

/// A segment to compare: start and end in both texts.
type Job = (usize, usize, usize, usize);

/// `Parser::diff()`.
fn differences(from: &[char], to: &[char], delimiters: &[char]) -> Vec<Operation> {
    if delimiters.is_empty() {
        return character_differences(from, to);
    }
    let from_fragments = fragments(from, delimiters);
    let to_fragments = fragments(to, delimiters);
    let mut positions: HashMap<&[char], Vec<usize>> = HashMap::new();
    for (position, fragment) in to_fragments.iter().enumerate() {
        if let Some(fragment) = fragment {
            positions.entry(fragment).or_default().push(position);
        }
    }
    let mut result: BTreeMap<usize, Operation> = BTreeMap::new();
    let mut jobs: Vec<Job> = vec![(0, from.len(), 0, to.len())];
    while let Some((from_start, from_end, to_start, to_end)) = jobs.pop() {
        if easy_case(&mut result, to, (from_start, from_end, to_start, to_end)) {
            continue;
        }
        let from_length = from_end - from_start;
        let mut best = (0, 0, 0);
        let mut base = from_start;
        while base < from_end {
            let fragment = from_fragments[base].unwrap_or_default();
            for &to_base in positions
                .get(fragment)
                .into_iter()
                .flatten()
                .filter(|position| (to_start..to_end).contains(*position))
            {
                let mut length = fragment.len();
                while base + length < from_end
                    && to_base + length < to_end
                    && from_fragments[base + length] == to_fragments[to_base + length]
                {
                    length += from_fragments[base + length].map_or(0, <[char]>::len);
                }
                if length > best.0 {
                    best = (length, base, to_base);
                }
            }
            base += fragment.len();
            if best.0 * 2 >= from_length || base + best.0 >= from_end {
                break;
            }
        }
        split(
            &mut result,
            &mut jobs,
            to,
            (from_start, from_end, to_start, to_end),
            best,
        );
    }
    result.into_values().collect()
}

/// Deletes or inserts a segment that is empty on the other side.
fn easy_case(
    result: &mut BTreeMap<usize, Operation>,
    to: &[char],
    (from_start, from_end, to_start, to_end): Job,
) -> bool {
    match (from_end - from_start, to_end - to_start) {
        (0, 0) => {}
        (length, 0) => {
            result.insert(from_start * 4, Operation::Delete(length));
        }
        (0, _) => {
            result.insert(
                from_start * 4 + 1,
                Operation::Insert(to[to_start..to_end].to_vec()),
            );
        }
        _ => return false,
    }
    true
}

/// Copies the best match (length, start in both texts) and queues the segments around it, or
/// replaces the segment.
fn split(
    result: &mut BTreeMap<usize, Operation>,
    jobs: &mut Vec<Job>,
    to: &[char],
    (from_start, from_end, to_start, to_end): Job,
    (length, best_from, best_to): (usize, usize, usize),
) {
    if length == 0 {
        result.insert(
            from_start * 4,
            Operation::Replace(from_end - from_start, to[to_start..to_end].to_vec()),
        );
        return;
    }
    jobs.push((from_start, best_from, to_start, best_to));
    result.insert(best_from * 4 + 2, Operation::Copy(length));
    jobs.push((best_from + length, from_end, best_to + length, to_end));
}

fn position_of(haystack: &[char], needle: &[char]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// `Parser::charDiff()`.
fn character_differences(from: &[char], to: &[char]) -> Vec<Operation> {
    let mut result: BTreeMap<usize, Operation> = BTreeMap::new();
    let mut jobs: Vec<Job> = vec![(0, from.len(), 0, to.len())];
    while let Some(job) = jobs.pop() {
        if easy_case(&mut result, to, job) {
            continue;
        }
        let (from_start, from_end, to_start, to_end) = job;
        let (source, target) = (&from[from_start..from_end], &to[to_start..to_end]);
        // the longest part of the shorter text found in the longer one
        let swapped = source.len() < target.len();
        let (long, short) = if swapped {
            (target, source)
        } else {
            (source, target)
        };
        let best = (1..=short.len()).rev().find_map(|length| {
            (0..=short.len() - length).find_map(|start| {
                position_of(long, &short[start..start + length])
                    .map(|position| (length, position, start))
            })
        });
        let best = match best {
            Some((length, long_start, short_start)) if swapped => {
                (length, from_start + short_start, to_start + long_start)
            }
            Some((length, long_start, short_start)) => {
                (length, from_start + long_start, to_start + short_start)
            }
            None => (0, 0, 0),
        };
        split(&mut result, &mut jobs, to, job, best);
    }
    result.into_values().collect()
}
