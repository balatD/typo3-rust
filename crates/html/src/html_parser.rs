//! `TYPO3\CMS\Core\Html\HtmlParser` (coercive typing mode).

use std::rc::Rc;

use typo3_php::pcre::{preg_match, preg_quote, preg_replace, preg_split};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::simple_parser::{SimpleNode, SimpleParser};
use crate::utility::{can_be_interpreted_as_integer, force_integer_in_range, trim_explode};
use crate::value::{self, empty, get, get_array, isset, string};

/// `HtmlParser::VOID_ELEMENTS`.
pub const VOID_ELEMENTS: &str =
    "area|base|br|col|command|embed|hr|img|input|keygen|meta|param|source|track|wbr";

/// `GeneralUtility::callUserFunction()` for `fixAttrib.*.userFunc`: the function reference and
/// its parameter (the attribute value, or the `userFunc.` array with `attributeValue`).
pub trait UserFunctions {
    fn call(&self, function: &[u8], parameter: &Value) -> Result<Value, Error>;
}

/// Tag attributes and their meta data (`origTag`, `dashType`) as `get_tag_attributes()`
/// returns them.
pub type TagAttributes = (Array, Array);

/// `HtmlParser`.
#[derive(Clone, Default)]
pub struct HtmlParser {
    pub user_functions: Option<Rc<dyn UserFunctions>>,
}

fn regex_error(error: typo3_php::pcre::PregError) -> Error {
    Error::unsupported(format!("preg error {error:?}"))
}

/// `substr($s, $offset)` for a byte offset that may be beyond the end.
fn tail(s: &[u8], offset: usize) -> &[u8] {
    &s[offset.min(s.len())..]
}

/// `substr($s, $offset, $length)`.
fn slice(s: &[u8], offset: usize, length: usize) -> &[u8] {
    let start = offset.min(s.len());
    let end = (start + length).min(s.len());
    &s[start..end]
}

/// `strcspn($s, $mask)`.
fn strcspn(s: &[u8], mask: &[u8]) -> usize {
    s.iter().take_while(|c| !mask.contains(c)).count()
}

impl HtmlParser {
    pub fn new() -> Self {
        Self::default()
    }

    fn tag_regex_list(tags: &[Vec<u8>]) -> Vec<u8> {
        tags.iter()
            .map(|tag| preg_quote(tag, Some(b'/')))
            .collect::<Vec<_>>()
            .join(&b'|')
    }

    /// `splitIntoBlock($tag, $content, $eliminateExtraEndTags)`: even items are outside the
    /// blocks, odd items are the blocks with their start and end tags.
    pub fn split_into_block(
        &self,
        tag: &[u8],
        content: &[u8],
        eliminate_extra_end_tags: bool,
    ) -> Vec<Vec<u8>> {
        let mut tags: Vec<Vec<u8>> = Vec::new();
        for tag in trim_explode(b",", tag, true) {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        let mut regex = br"/\<\/?(".to_vec();
        regex.extend_from_slice(&Self::tag_regex_list(&tags));
        regex.extend_from_slice(br")(\s*\>|\s[^\>]*\>)/si");
        let Ok(parts) = preg_split(&regex, content, -1, 0) else {
            return Vec::new();
        };
        if parts.is_empty() {
            return Vec::new();
        }
        let mut new_parts = Vec::new();
        let mut pointer = parts[0].len();
        let mut buffer = parts[0].clone();
        let mut nested: i64 = 0;
        for v in &parts[1..] {
            let is_end_tag = slice(content, pointer, 2) == b"</";
            let tag_length = strcspn(tail(content, pointer), b">") + 1;
            if !is_end_tag {
                if nested == 0 {
                    new_parts.push(std::mem::take(&mut buffer));
                }
                nested += 1;
                let mbuffer = slice(content, pointer, v.len() + tag_length).to_vec();
                pointer += mbuffer.len();
                buffer.extend_from_slice(&mbuffer);
            } else {
                nested -= 1;
                let mut eliminated = false;
                if eliminate_extra_end_tags && nested < 0 {
                    nested = 0;
                    eliminated = true;
                } else {
                    buffer.extend_from_slice(slice(content, pointer, tag_length));
                }
                pointer += tag_length;
                if nested == 0 && !eliminated {
                    new_parts.push(std::mem::take(&mut buffer));
                }
                let mbuffer = slice(content, pointer, v.len()).to_vec();
                pointer += mbuffer.len();
                buffer.extend_from_slice(&mbuffer);
            }
        }
        new_parts.push(buffer);
        new_parts
    }

    /// `splitIntoBlockRecursiveProc()` with callbacks for content and tags.
    #[allow(clippy::type_complexity)]
    pub fn split_into_block_recursive_proc(
        &self,
        tag: &[u8],
        content: &[u8],
        callback_content: Option<&dyn Fn(&[u8], usize) -> Vec<u8>>,
        callback_tags: Option<&dyn Fn(Array, usize) -> Array>,
        level: usize,
    ) -> Vec<u8> {
        let mut parts = self.split_into_block(tag, content, true);
        for (k, part) in parts.iter_mut().enumerate() {
            if k % 2 == 1 {
                let first_tag_name = self.get_first_tag_name(part, true);
                let mut tags = Array::new();
                tags.insert("tag_start", Value::String(self.get_first_tag(part)));
                let mut end = b"</".to_vec();
                end.extend_from_slice(&first_tag_name);
                end.push(b'>');
                tags.insert("tag_end", Value::String(end));
                tags.insert(
                    "tag_name",
                    Value::String(first_tag_name.to_ascii_lowercase()),
                );
                let inner = self.split_into_block_recursive_proc(
                    tag,
                    &self.remove_first_and_last_tag(part),
                    callback_content,
                    callback_tags,
                    level + 1,
                );
                tags.insert("content", Value::String(inner));
                if let Some(callback) = callback_tags {
                    tags = callback(tags, level);
                }
                let mut joined = value::string_or_empty(get(&tags, "tag_start"));
                joined.extend_from_slice(&value::string_or_empty(get(&tags, "content")));
                joined.extend_from_slice(&value::string_or_empty(get(&tags, "tag_end")));
                *part = joined;
            } else if let Some(callback) = callback_content {
                *part = callback(part, level);
            }
        }
        parts.concat()
    }

    /// `splitTags($tag, $content)`: even items are content, odd items the (single) tags.
    pub fn split_tags(&self, tag: &[u8], content: &[u8]) -> Vec<Vec<u8>> {
        let tags = trim_explode(b",", tag, true);
        let mut regex = br"/\<(".to_vec();
        regex.extend_from_slice(&Self::tag_regex_list(&tags));
        regex.extend_from_slice(br")(\s[^>]*)?\/?>/si");
        let Ok(parts) = preg_split(&regex, content, -1, 0) else {
            return Vec::new();
        };
        if parts.is_empty() {
            return Vec::new();
        }
        let mut pointer = parts[0].len();
        let mut new_parts = vec![parts[0].clone()];
        for v in &parts[1..] {
            let tag_length = strcspn(tail(content, pointer), b">") + 1;
            let tag = slice(content, pointer, tag_length).to_vec();
            pointer += tag.len();
            new_parts.push(tag);
            new_parts.push(v.clone());
            pointer += v.len();
        }
        new_parts
    }

    /// `removeFirstAndLastTag($str)`: the markup between the first and the last element.
    pub fn remove_first_and_last_tag(&self, string: &[u8]) -> Vec<u8> {
        let parser = SimpleParser::from_string(string);
        let first = parser.first_node(Some(SimpleNode::TYPE_ELEMENT));
        let last = parser.last_node(Some(SimpleNode::TYPE_ELEMENT));
        let (Some(first), Some(last)) = (first, last) else {
            return Vec::new();
        };
        if first.index == last.index {
            return Vec::new();
        }
        let nodes = parser.all_nodes();
        let end = last.index.min(nodes.len());
        let start = (first.index + 1).min(end);
        nodes[start..end]
            .iter()
            .flat_map(|node| node.string.iter().copied())
            .collect()
    }

    /// `getFirstTag($str)`: everything up to and including the first element.
    pub fn get_first_tag(&self, string: &[u8]) -> Vec<u8> {
        let parser = SimpleParser::from_string(string);
        let Some(first) = parser.first_node(Some(SimpleNode::TYPE_ELEMENT)) else {
            return Vec::new();
        };
        parser.all_nodes()[..=first.index]
            .iter()
            .flat_map(|node| node.string.iter().copied())
            .collect()
    }

    /// `getFirstTagName($str, $preserveCase)`: uppercase unless the case is preserved.
    pub fn get_first_tag_name(&self, string: &[u8], preserve_case: bool) -> Vec<u8> {
        let parser = SimpleParser::from_string(string);
        for element in parser.nodes(&[SimpleNode::TYPE_ELEMENT]) {
            if let Some(name) = element.element_name() {
                return if preserve_case {
                    name
                } else {
                    name.to_ascii_uppercase()
                };
            }
        }
        Vec::new()
    }

    /// `get_tag_attributes($tag, $deHSC)`: attributes by lowercase name and their meta data.
    pub fn get_tag_attributes(&self, tag: &[u8], de_hsc: bool) -> TagAttributes {
        let (components, meta) = self.split_tag_attributes(tag);
        let mut name: Vec<u8> = Vec::new();
        let mut value_mode = false;
        let mut attributes = Array::new();
        let mut attributes_meta = Array::new();
        for (index, component) in components.iter().enumerate() {
            if component != b"=" {
                if value_mode {
                    if Value::String(name.clone()).to_bool() {
                        let decoded = if de_hsc {
                            typo3_php::string::htmlspecialchars_decode(
                                component,
                                typo3_php::string::ENT_QUOTES | typo3_php::string::ENT_HTML5,
                            )
                        } else {
                            component.clone()
                        };
                        attributes.insert(value::key(&name), Value::String(decoded));
                        let key = value::key(&name);
                        let mut entry = match attributes_meta.get(&key) {
                            Some(Value::Array(entry)) => entry.clone(),
                            _ => Array::new(),
                        };
                        entry.insert("dashType", Value::String(meta[index].clone()));
                        attributes_meta.insert(key, Value::Array(entry));
                        name.clear();
                    }
                } else {
                    let name_key = preg_replace(br"/[^[:alnum:]_\:\-]/", b"", component, -1)
                        .unwrap_or_default();
                    if Value::String(name_key.clone()).to_bool() {
                        name = name_key.to_ascii_lowercase();
                        let mut entry = Array::new();
                        entry.insert("origTag", Value::String(name_key));
                        attributes_meta.insert(value::key(&name), Value::Array(entry));
                        attributes.insert(value::key(&name), Value::String(Vec::new()));
                    }
                }
                value_mode = false;
            } else {
                value_mode = true;
            }
        }
        (attributes, attributes_meta)
    }

    /// `split_tag_attributes($tag)`: the components and whether they were quoted.
    pub fn split_tag_attributes(&self, tag: &[u8]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let Ok(Some(matches)) = preg_match(br"/(\<[^\s]+\s+)?(.*?)\s*(\>)?$/s", tag) else {
            return (Vec::new(), Vec::new());
        };
        let tag_tmp = matches.get(2).unwrap_or_default().to_vec();
        let mut values = Vec::new();
        let mut meta = Vec::new();
        if let Ok(all) =
            typo3_php::pcre::preg_match_all(br#"/("[^"]*"|'[^']*'|[^\s"'\=]+|\=)/s"#, &tag_tmp)
        {
            for found in all {
                let part = found.get(1).unwrap_or_default();
                match part.first() {
                    Some(quote @ (b'"' | b'\'')) => {
                        meta.push(vec![*quote]);
                        values.push(typo3_php::standard::substr(part, 1, Some(-1)).to_vec());
                    }
                    _ => {
                        meta.push(Vec::new());
                        values.push(part.to_vec());
                    }
                }
            }
        }
        (values, meta)
    }

    /// `bidir_htmlspecialchars($value, $dir)`.
    pub fn bidir_htmlspecialchars(&self, value: &[u8], dir: i64) -> Vec<u8> {
        let mut warnings = Vec::new();
        let mut w = typo3_php::Warnings(&mut warnings);
        match dir {
            1 => typo3_php::string::htmlspecialchars(
                value,
                typo3_php::string::ENT_DEFAULT,
                b"UTF-8",
                true,
                &mut w,
            ),
            2 => typo3_php::string::htmlspecialchars(
                value,
                typo3_php::string::ENT_COMPAT,
                b"UTF-8",
                false,
                &mut w,
            ),
            -1 => typo3_php::string::htmlspecialchars_decode(value, typo3_php::string::ENT_QUOTES),
            _ => value.to_vec(),
        }
    }

    /// `compileTagAttribs($tagAttrib, $meta)`.
    pub fn compile_tag_attribs(&self, attributes: &Array, meta: &Array) -> Vec<u8> {
        let mut accu: Vec<Vec<u8>> = Vec::new();
        for (key, attribute_value) in attributes.iter() {
            let entry = match meta.get(key) {
                Some(Value::Array(entry)) => Some(entry),
                _ => None,
            };
            let mut attribute = match entry.and_then(|entry| get(entry, "origTag")) {
                Some(orig) if !orig.is_null() => string(orig),
                _ => string(&key.to_value()),
            };
            let v = string(attribute_value);
            let dash_type = entry.and_then(|entry| get(entry, "dashType"));
            if !v.is_empty() || isset(dash_type) {
                let dash = match dash_type {
                    Some(dash) if !dash.is_null() => string(dash),
                    _ => {
                        if can_be_interpreted_as_integer(attribute_value) {
                            Vec::new()
                        } else {
                            b"\"".to_vec()
                        }
                    }
                };
                attribute.push(b'=');
                attribute.extend_from_slice(&dash);
                attribute.extend_from_slice(&v);
                attribute.extend_from_slice(&dash);
            }
            accu.push(attribute);
        }
        accu.join(&b' ')
    }

    /// `HTMLcleaner($content, $tags, $keepAll, $hSC, $addConfig)`.
    pub fn html_cleaner(
        &self,
        content: &[u8],
        tags: &Array,
        keep_all: &Value,
        hsc: i64,
        add_config: &Array,
    ) -> Result<Vec<u8>, Error> {
        let tokens = typo3_php::string::explode(b"<", content, i64::MAX).unwrap_or_default();
        let mut new_content: Vec<Option<Vec<u8>>> = Vec::new();
        new_content.push(Some(self.bidir_htmlspecialchars(&tokens[0], hsc)));
        let mut tag_register: Vec<(Vec<u8>, Vec<usize>)> = Vec::new();
        let mut tag_stack: Vec<Vec<u8>> = Vec::new();
        let mut in_comment = false;
        let mut in_cdata = false;
        let mut skip_tag = false;
        let set = |new_content: &mut Vec<Option<Vec<u8>>>, value: Vec<u8>| {
            new_content.push(Some(value));
        };
        let prefixed = |tok: &[u8]| {
            let mut out = b"<".to_vec();
            out.extend_from_slice(tok);
            out
        };
        for tok in &tokens[1..] {
            let mut tok = tok.clone();
            if in_comment {
                let Some(end) = typo3_php::string::find(&tok, b"-->", 0) else {
                    set(&mut new_content, prefixed(&tok));
                    continue;
                };
                set(&mut new_content, prefixed(&tok[..end + 3]));
                tok = tok[end + 3..].to_vec();
                in_comment = false;
                skip_tag = true;
            } else if in_cdata {
                let Some(end) = typo3_php::string::find(&tok, b"/*]]>*/", 0) else {
                    set(&mut new_content, prefixed(&tok));
                    continue;
                };
                set(&mut new_content, prefixed(slice(&tok, 0, end + 10)));
                tok = tail(&tok, end + 10).to_vec();
                in_cdata = false;
                skip_tag = true;
            } else if tok.starts_with(b"!--") {
                let Some(end) = typo3_php::string::find(&tok, b"-->", 0) else {
                    set(&mut new_content, prefixed(&tok));
                    in_comment = true;
                    continue;
                };
                set(&mut new_content, prefixed(&tok[..end + 3]));
                tok = tok[end + 3..].to_vec();
                skip_tag = true;
            } else if tok.starts_with(b"![CDATA[*/") {
                let Some(end) = typo3_php::string::find(&tok, b"/*]]>*/", 0) else {
                    set(&mut new_content, prefixed(&tok));
                    in_cdata = true;
                    continue;
                };
                set(&mut new_content, prefixed(slice(&tok, 0, end + 10)));
                tok = tail(&tok, end + 10).to_vec();
                skip_tag = true;
            }
            let first_char = tok.first().copied();
            if !skip_tag && first_char.is_some_and(|c| c.is_ascii_alphanumeric() || c == b'/') {
                let tag_end = typo3_php::string::find(&tok, b">", 0).filter(|end| *end > 0);
                let Some(tag_end) = tag_end else {
                    set(
                        &mut new_content,
                        self.bidir_htmlspecialchars(&prefixed(&tok), hsc),
                    );
                    continue;
                };
                let end_tag = first_char == Some(b'/');
                let offset = usize::from(end_tag);
                let tag_content = tok[offset..tag_end].to_vec();
                let mut tag_parts =
                    preg_split(br"/\s+/s", &tag_content, 2, 0).map_err(regex_error)?;
                let tag_name = rtrim_slash(&tag_parts[0]).to_ascii_lowercase();
                let tag_key = value::key(&tag_name);
                match tags.get(&tag_key) {
                    Some(config) if !config.is_null() => {
                        if let Value::Array(config) = config {
                            self.process_configured_tag(
                                config,
                                &tag_name,
                                end_tag,
                                &mut tag_parts,
                                &mut new_content,
                                &mut tag_register,
                                &mut tag_stack,
                            )?;
                        } else {
                            let mut out = b"<".to_vec();
                            if end_tag {
                                out.push(b'/');
                            }
                            out.extend_from_slice(&tag_content);
                            out.push(b'>');
                            set(&mut new_content, out);
                        }
                    }
                    _ => {
                        if keep_all.to_bool() {
                            let protect = matches!(keep_all, Value::String(s) if s == b"protect");
                            let (lt, gt): (&[u8], &[u8]) = if protect {
                                (b"&lt;", b"&gt;")
                            } else {
                                (b"<", b">")
                            };
                            let mut out = lt.to_vec();
                            if end_tag {
                                out.push(b'/');
                            }
                            out.extend_from_slice(&tag_content);
                            out.extend_from_slice(gt);
                            set(&mut new_content, out);
                        }
                    }
                }
                set(
                    &mut new_content,
                    self.bidir_htmlspecialchars(&tok[tag_end + 1..], hsc),
                );
            } else {
                let text = if skip_tag {
                    tok.clone()
                } else {
                    prefixed(&tok)
                };
                set(&mut new_content, self.bidir_htmlspecialchars(&text, hsc));
                skip_tag = false;
            }
        }
        for (_, positions) in &tag_register {
            for position in positions {
                if let Some(entry) = new_content.get_mut(*position) {
                    *entry = None;
                }
            }
        }
        let content: Vec<u8> = new_content.into_iter().flatten().flatten().collect();
        self.strip_empty_tags_if_configured(&content, add_config)
    }

    #[allow(clippy::too_many_arguments)]
    fn process_configured_tag(
        &self,
        config: &Array,
        tag_name: &[u8],
        end_tag: bool,
        tag_parts: &mut [Vec<u8>],
        new_content: &mut Vec<Option<Vec<u8>>>,
        tag_register: &mut Vec<(Vec<u8>, Vec<usize>)>,
        tag_stack: &mut Vec<Vec<u8>>,
    ) -> Result<(), Error> {
        let mut regex = b"/^(".to_vec();
        regex.extend_from_slice(VOID_ELEMENTS.as_bytes());
        regex.extend_from_slice(b" )$/i");
        let empty_tag = matches!(preg_match(&regex, tag_name), Ok(Some(_)));
        // `$tagParts[1]` may be a value of the configuration (overrideAttribs)
        let mut attributes: Option<Value> = tag_parts.get(1).cloned().map(Value::String);
        if !end_tag {
            if let Some(override_attribs) = get(config, "overrideAttribs")
                && !string(override_attribs).is_empty()
                && !override_attribs.is_null()
            {
                attributes = Some(override_attribs.clone());
            }
            let allowed_array = get(config, "allowedAttribs.");
            let allowed_list = get(config, "allowedAttribs");
            let array_set = matches!(allowed_array, Some(Value::Array(a)) if !a.is_empty());
            if array_set || !value::string_or_empty(allowed_list).is_empty() {
                let zero_array = match allowed_array {
                    Some(Value::Array(a)) if a.len() == 1 => {
                        let first = a.get(&Key::Int(0));
                        matches!(first, Some(Value::Int(0)))
                            || matches!(first, Some(Value::String(s)) if s == b"0")
                    }
                    _ => false,
                };
                let zero_list = matches!(allowed_list, Some(Value::String(s)) if s == b"0");
                if zero_array || zero_list {
                    attributes = Some(Value::String(Vec::new()));
                } else if let Some(current) = &attributes
                    && trimmed_truthy(current)?
                {
                    let current = coerce(current, "trim")?;
                    let (tag_attrib, meta) = self.get_tag_attributes(&current, false);
                    let allowed: Vec<Vec<u8>> = match allowed_array {
                        Some(Value::Array(list)) => list
                            .values()
                            .map(|v| coerce(v, "strtolower").map(|s| s.to_ascii_lowercase()))
                            .collect::<Result<_, _>>()?,
                        _ => trim_explode(
                            b",",
                            &coerce(allowed_list.unwrap_or(&Value::Null), "strtolower")?
                                .to_ascii_lowercase(),
                            true,
                        ),
                    };
                    let mut new_attributes = Array::new();
                    for allowed_name in allowed {
                        let key = value::key(&allowed_name);
                        if let Some(found) = tag_attrib.get(&key)
                            && !found.is_null()
                        {
                            new_attributes.insert(key, found.clone());
                        }
                    }
                    attributes = Some(Value::String(
                        self.compile_tag_attribs(&new_attributes, &meta),
                    ));
                }
            }
            if let Some(fix) = get_array(config, "fixAttrib") {
                let current = match &attributes {
                    Some(current) => coerce(current, "preg_match")?,
                    None => Vec::new(),
                };
                let (mut tag_attrib, meta) = self.get_tag_attributes(&current, false);
                for (attr_key, params) in fix.iter() {
                    let empty_params = Array::new();
                    let params = match params {
                        Value::Array(params) => params,
                        _ => &empty_params,
                    };
                    self.fix_attribute(&mut tag_attrib, attr_key, params)?;
                }
                attributes = Some(Value::String(self.compile_tag_attribs(&tag_attrib, &meta)));
            }
        } else {
            attributes = Some(Value::String(Vec::new()));
        }
        let protect = !empty(get(config, "protect"));
        let (lt, gt): (&[u8], &[u8]) = if protect {
            (b"&lt;", b"&gt;")
        } else {
            (b"<", b">")
        };
        let mut name = tag_parts[0].clone();
        if !empty(get(config, "remap")) {
            name = string(get(config, "remap").unwrap_or(&Value::Null));
        }
        let attributes_text = match &attributes {
            Some(attributes) => coerce(attributes, "trim")?,
            None => Vec::new(),
        };
        if end_tag
            || empty(get(config, "rmTagIfNoAttrib"))
            || Value::String(typo3_php::string::trim(&attributes_text).to_vec()).to_bool()
        {
            let mut set_tag = true;
            if end_tag
                && matches!(get(config, "allowedAttribs"), Some(Value::Int(0)))
                && matches!(get(config, "rmTagIfNoAttrib"), Some(Value::Int(1)))
            {
                set_tag = false;
            }
            if isset(get(config, "nesting")) {
                let nesting = get(config, "nesting").expect("set");
                let global = matches!(nesting, Value::String(s) if s == b"global");
                let position = tag_register.iter().position(|(name, _)| name == tag_name);
                let register_index = match position {
                    Some(index) => index,
                    None => {
                        tag_register.push((tag_name.to_vec(), Vec::new()));
                        tag_register.len() - 1
                    }
                };
                if end_tag {
                    let mut correct_tag = true;
                    if global {
                        let mut last = tag_stack.last().cloned();
                        if last.as_deref() != Some(tag_name) {
                            if tag_stack.iter().any(|candidate| candidate == tag_name) {
                                while !tag_stack.is_empty() && last.as_deref() != Some(tag_name) {
                                    let last_name = last.clone().unwrap_or_default();
                                    if let Some((_, positions)) =
                                        tag_register.iter_mut().find(|(name, _)| *name == last_name)
                                        && let Some(position) = positions.pop()
                                        && let Some(entry) = new_content.get_mut(position)
                                    {
                                        *entry = None;
                                    }
                                    tag_stack.pop();
                                    last = tag_stack.last().cloned();
                                }
                            } else {
                                correct_tag = false;
                            }
                        }
                    }
                    if tag_register[register_index].1.is_empty() || !correct_tag {
                        set_tag = false;
                    } else {
                        tag_register[register_index].1.pop();
                        if global {
                            tag_stack.pop();
                        }
                    }
                } else {
                    tag_register[register_index].1.push(new_content.len());
                    if global {
                        tag_stack.push(tag_name.to_vec());
                    }
                }
            }
            if set_tag {
                let mut inner = name;
                inner.push(b' ');
                inner.extend_from_slice(&attributes_text);
                let mut out = lt.to_vec();
                if end_tag {
                    out.push(b'/');
                }
                out.extend_from_slice(typo3_php::string::trim(&inner));
                if empty_tag {
                    out.extend_from_slice(b" /");
                }
                out.extend_from_slice(gt);
                new_content.push(Some(out));
            }
        }
        Ok(())
    }

    /// One entry of `fixAttrib` applied to the attributes.
    fn fix_attribute(
        &self,
        attributes: &mut Array,
        attr_key: &Key,
        params: &Array,
    ) -> Result<(), Error> {
        let attr = attr_key.clone();
        if let Some(set) = get(params, "set")
            && !set.is_null()
            && !matches!(set, Value::String(s) if s.is_empty())
        {
            attributes.insert(attr.clone(), set.clone());
        }
        if !empty(get(params, "unset")) {
            attributes.remove(&attr);
        }
        if !empty(get(params, "default")) && !isset(attributes.get(&attr)) {
            attributes.insert(
                attr.clone(),
                get(params, "default").cloned().unwrap_or(Value::Null),
            );
        }
        if !(value::truthy(get(params, "always")) || isset(attributes.get(&attr))) {
            return Ok(());
        }
        let current = |attributes: &Array| attributes.get(&attr).cloned().unwrap_or(Value::Null);
        if value::truthy(get(params, "trim")) {
            let trimmed = typo3_php::string::trim(&coerce(&current(attributes), "trim")?).to_vec();
            attributes.insert(attr.clone(), Value::String(trimmed));
        }
        if value::truthy(get(params, "intval")) {
            attributes.insert(attr.clone(), Value::Int(value::int(&current(attributes))));
        }
        if value::truthy(get(params, "lower")) {
            let lower = coerce(&current(attributes), "strtolower")?.to_ascii_lowercase();
            attributes.insert(attr.clone(), Value::String(lower));
        }
        if value::truthy(get(params, "upper")) {
            let upper = coerce(&current(attributes), "strtoupper")?.to_ascii_uppercase();
            attributes.insert(attr.clone(), Value::String(upper));
        }
        if value::truthy(get(params, "range")) {
            let range = match get(params, "range") {
                Some(Value::Array(range)) => range.clone(),
                _ => {
                    return Err(Error::unsupported(
                        "fixAttrib.range given as string (offset access on a string)",
                    ));
                }
            };
            let low = value::int(range.get(&Key::Int(0)).unwrap_or(&Value::Null));
            let high = match range.get(&Key::Int(1)) {
                Some(high) if !high.is_null() => value::int(high),
                _ => 2_000_000_000,
            };
            attributes.insert(
                attr.clone(),
                Value::Int(force_integer_in_range(&current(attributes), low, high, 0)),
            );
        }
        if let Some(Value::Array(list)) = get(params, "list") {
            if attr == Key::from("class") {
                let classes = trim_explode(b" ", &coerce(&current(attributes), "explode")?, true);
                let kept: Vec<Vec<u8>> = classes
                    .into_iter()
                    .filter(|class| value::in_array(&Value::String(class.clone()), list))
                    .collect();
                if !kept.is_empty() {
                    attributes.insert(attr.clone(), Value::String(kept.join(&b' ')));
                } else {
                    attributes.insert(
                        attr.clone(),
                        list.get(&Key::Int(0)).cloned().unwrap_or(Value::Null),
                    );
                }
            } else {
                let case_sensitive = value::truthy(get(params, "casesensitiveComp"));
                let search = attributes.get(&attr).cloned().unwrap_or(Value::from(""));
                let (word, words): (Value, Vec<Value>) = if case_sensitive {
                    (search, list.values().cloned().collect())
                } else {
                    (
                        Value::String(string(&search).to_ascii_uppercase()),
                        list.values()
                            .map(|v| {
                                coerce(v, "strtoupper")
                                    .map(|s| Value::String(s.to_ascii_uppercase()))
                            })
                            .collect::<Result<_, _>>()?,
                    )
                };
                if !words
                    .iter()
                    .any(|candidate| value::identical(&word, candidate))
                {
                    attributes.insert(
                        attr.clone(),
                        list.get(&Key::Int(0)).cloned().unwrap_or(Value::Null),
                    );
                }
            }
        }
        let remove_if_false = get(params, "removeIfFalse");
        if value::truthy(remove_if_false) {
            let blank = matches!(remove_if_false, Some(Value::String(s)) if s == b"blank");
            let current_value = current(attributes);
            if (!blank && !current_value.to_bool()) || (blank && string(&current_value).is_empty())
            {
                attributes.remove(&attr);
            }
        }
        if !value::string_or_empty(get(params, "removeIfEquals")).is_empty() {
            let mut attribute = current(attributes);
            let mut remove_if = get(params, "removeIfEquals")
                .cloned()
                .unwrap_or(Value::Null);
            if !value::truthy(get(params, "casesensitiveComp")) {
                attribute = Value::String(coerce(&attribute, "strtoupper")?.to_ascii_uppercase());
                remove_if = Value::String(coerce(&remove_if, "strtoupper")?.to_ascii_uppercase());
            }
            if value::identical(&attribute, &remove_if) {
                attributes.remove(&attr);
            }
        }
        if value::truthy(get(params, "prefixRelPathWith")) {
            let current_value = coerce(&current(attributes), "parse_url")?;
            if let Some(parts) = typo3_php::url::parse_url(&current_value)
                && parts
                    .scheme
                    .as_deref()
                    .is_none_or(|s| !Value::String(s.to_vec()).to_bool())
                && parts
                    .path
                    .as_deref()
                    .is_some_and(|p| Value::String(p.to_vec()).to_bool())
                && !parts.path.as_deref().unwrap_or_default().starts_with(b"/")
            {
                let mut prefixed = string(get(params, "prefixRelPathWith").expect("set"));
                prefixed.extend_from_slice(&current_value);
                attributes.insert(attr.clone(), Value::String(prefixed));
            }
        }
        if value::truthy(get(params, "userFunc")) {
            let parameter = match get(params, "userFunc.") {
                Some(Value::Array(user_params)) => {
                    let mut user_params = user_params.clone();
                    user_params.insert("attributeValue", current(attributes));
                    Value::Array(user_params)
                }
                _ => current(attributes),
            };
            let function = string(get(params, "userFunc").expect("set"));
            let Some(user_functions) = &self.user_functions else {
                return Err(Error::unsupported(format!(
                    "user function {} in fixAttrib",
                    String::from_utf8_lossy(&function)
                )));
            };
            let result = user_functions.call(&function, &parameter)?;
            attributes.insert(attr.clone(), result);
        }
        Ok(())
    }

    /// `prefixResourcePath($main_prefix, $content, $alternatives, $suffix)`.
    pub fn prefix_resource_path(
        &self,
        main_prefix: &[u8],
        content: &[u8],
        alternatives: &Array,
        suffix: &[u8],
    ) -> Vec<u8> {
        let mut parts = self.split_tags(
            b"embed,td,table,body,img,input,form,link,script,a,param,source",
            content,
        );
        for (k, part) in parts.iter_mut().enumerate() {
            if k % 2 == 0 {
                continue;
            }
            let (mut params, meta) = self.get_tag_attributes(part, false);
            let tag_end: &[u8] = if part.ends_with(b"/>") { b" />" } else { b">" };
            let first_tag_name = self.get_first_tag_name(part, false);
            let prefix = match value::get_bytes(alternatives, &first_tag_name.to_ascii_uppercase())
            {
                Some(alternative) if !alternative.is_null() => string(alternative),
                _ => main_prefix.to_vec(),
            };
            let mut prefixed = false;
            let mut prefix_key = |params: &mut Array, key: &str| {
                if let Some(found) = get(params, key)
                    && !found.is_null()
                {
                    let new = self.prefix_rel_path(&prefix, &string(found), suffix);
                    params.insert(key, Value::String(new));
                    prefixed = true;
                }
            };
            match first_tag_name.to_ascii_lowercase().as_slice() {
                b"td" | b"body" | b"table" => prefix_key(&mut params, "background"),
                b"img" | b"input" | b"script" | b"embed" => prefix_key(&mut params, "src"),
                b"link" | b"a" => prefix_key(&mut params, "href"),
                b"form" => prefix_key(&mut params, "action"),
                b"param" => {
                    if matches!(get(&params, "name"), Some(Value::String(s)) if s == b"movie")
                        && isset(get(&params, "value"))
                    {
                        prefix_key(&mut params, "value");
                    }
                }
                b"source" => {
                    if let Some(srcset) = get(&params, "srcset")
                        && !srcset.is_null()
                    {
                        let paths: Vec<Vec<u8>> = trim_explode(b",", &string(srcset), false)
                            .into_iter()
                            .map(|path| self.prefix_rel_path(&prefix, &path, suffix))
                            .collect();
                        params.insert("srcset", Value::String(paths.join(&b", "[..])));
                        prefixed = true;
                    }
                }
                _ => {}
            }
            if prefixed {
                let attributes = self.compile_tag_attribs(&params, &meta);
                let mut out = b"<".to_vec();
                let mut inner = first_tag_name.to_ascii_lowercase();
                inner.push(b' ');
                inner.extend_from_slice(&attributes);
                out.extend_from_slice(typo3_php::string::trim(&inner));
                out.extend_from_slice(tag_end);
                *part = out;
            }
        }
        let mut content = parts.concat();
        let prefix = match get(alternatives, "style") {
            Some(alternative) if !alternative.is_null() => string(alternative),
            _ => main_prefix.to_vec(),
        };
        if !prefix.is_empty() {
            let mut parts = self.split_into_block(b"style", &content, false);
            let mut replacement = b"\\1".to_vec();
            replacement.extend_from_slice(&prefix);
            replacement.extend_from_slice(b"\\2");
            replacement.extend_from_slice(suffix);
            replacement.extend_from_slice(b"\\3");
            for (k, part) in parts.iter_mut().enumerate() {
                if k % 2 == 1 {
                    *part = preg_replace(
                        br#"/(url[[:space:]]*\([[:space:]]*["']?)([^"')]*)(["']?[[:space:]]*\))/i"#,
                        &replacement,
                        part,
                        -1,
                    )
                    .unwrap_or_default();
                }
            }
            content = parts.concat();
        }
        content
    }

    /// `prefixRelPath($prefix, $srcVal, $suffix)`.
    pub fn prefix_rel_path(&self, prefix: &[u8], src: &[u8], suffix: &[u8]) -> Vec<u8> {
        let first = src.first().copied();
        if first != Some(b'/') && first != Some(b'#') {
            let has_scheme =
                typo3_php::url::parse_url(src).is_some_and(|parts| parts.scheme.is_some());
            if !has_scheme {
                let mut out = prefix.to_vec();
                out.extend_from_slice(src);
                out.extend_from_slice(suffix);
                return out;
            }
        }
        src.to_vec()
    }

    /// `HTMLparserConfig($TSconfig, $keepTags)`: tags for the cleaner, `keepNonMatchedTags`,
    /// `htmlSpecialChars` and the additional configuration.
    pub fn html_parser_config(
        &self,
        ts_config: &Array,
        keep_tags: &Array,
    ) -> Result<(Array, Vec<u8>, i64, Array), Error> {
        let allow_tags = coerce(
            get(ts_config, "allowTags").unwrap_or(&Value::Null),
            "strtolower",
        )?;
        let mut flipped = Array::new();
        for (index, tag) in trim_explode(b",", &allow_tags.to_ascii_lowercase(), true)
            .into_iter()
            .enumerate()
        {
            flipped.insert(value::key(&tag), Value::Int(index as i64));
        }
        let mut keep_tags = typo3_php::array::array_merge(&[&flipped, keep_tags]);
        if let Some(tags) = get_array(ts_config, "tags.") {
            for (key, tag_config) in tags.iter() {
                let key_string = string(&key.to_value());
                if !matches!(tag_config, Value::Array(_)) && loosely_lowercase(key) {
                    let config_string = string(tag_config);
                    if config_string == b"0" {
                        keep_tags.remove(key);
                    }
                    if config_string == b"1" && !isset(keep_tags.get(key)) {
                        keep_tags.insert(key.clone(), Value::Int(1));
                    }
                }
                let _ = key_string;
            }
            for (key, tag_config) in tags.iter() {
                let Value::Array(tag_config) = tag_config else {
                    continue;
                };
                if !loosely_lowercase(key) {
                    continue;
                }
                let name =
                    typo3_php::standard::substr(&string(&key.to_value()), 0, Some(-1)).to_vec();
                let name_key = value::key(&name);
                let mut entry = match keep_tags.get(&name_key) {
                    Some(Value::Array(entry)) => entry.clone(),
                    _ => Array::new(),
                };
                let mut tag_config = tag_config.clone();
                if let Some(fix) = get_array(&tag_config, "fixAttrib.") {
                    let mut fix_attrib = match get(&entry, "fixAttrib") {
                        Some(Value::Array(fix_attrib)) => fix_attrib.clone(),
                        _ => Array::new(),
                    };
                    for (attribute_name, attribute_config) in fix.iter() {
                        let Value::Array(attribute_config) = attribute_config else {
                            continue;
                        };
                        let attribute_name = typo3_php::standard::substr(
                            &string(&attribute_name.to_value()),
                            0,
                            Some(-1),
                        )
                        .to_vec();
                        let attribute_key = value::key(&attribute_name);
                        let existing = match fix_attrib.get(&attribute_key) {
                            Some(Value::Array(existing)) => existing.clone(),
                            _ => Array::new(),
                        };
                        let mut merged =
                            typo3_php::array::array_merge(&[&existing, attribute_config]);
                        for directive in ["range", "list"] {
                            if !empty(get(&merged, directive)) {
                                let dotted = format!("{directive}.");
                                let converted = match get(&merged, &dotted) {
                                    Some(dotted) if !dotted.is_null() => dotted.clone(),
                                    _ => Value::Array(value::list(trim_explode(
                                        b",",
                                        &coerce(get(&merged, directive).expect("set"), "explode")?,
                                        false,
                                    ))),
                                };
                                merged.insert(directive, converted);
                            }
                        }
                        fix_attrib.insert(attribute_key, Value::Array(merged));
                    }
                    entry.insert("fixAttrib", Value::Array(fix_attrib));
                }
                tag_config.remove(&Key::from("fixAttrib."));
                tag_config.remove(&Key::from("fixAttrib"));
                if !empty(get(&tag_config, "rmTagIfNoAttrib")) && empty(get(&tag_config, "nesting"))
                {
                    tag_config.insert("nesting", Value::Int(1));
                }
                entry = typo3_php::array::array_merge(&[&entry, &tag_config]);
                keep_tags.insert(name_key, Value::Array(entry));
            }
        }
        let mark =
            |keep_tags: &mut Array, list: &str, apply: &dyn Fn(&mut Array)| -> Result<(), Error> {
                if empty(get(ts_config, list)) {
                    return Ok(());
                }
                let names = trim_explode(
                    b",",
                    &coerce(get(ts_config, list).expect("set"), "strtolower")?.to_ascii_lowercase(),
                    true,
                );
                for name in names {
                    let key = value::key(&name);
                    if isset(keep_tags.get(&key)) {
                        let mut entry = match keep_tags.get(&key) {
                            Some(Value::Array(entry)) => entry.clone(),
                            _ => Array::new(),
                        };
                        apply(&mut entry);
                        keep_tags.insert(key, Value::Array(entry));
                    }
                }
                Ok(())
            };
        mark(&mut keep_tags, "localNesting", &|entry| {
            entry.insert("nesting", Value::Int(1));
        })?;
        mark(&mut keep_tags, "globalNesting", &|entry| {
            entry.insert("nesting", Value::from("global"));
        })?;
        mark(&mut keep_tags, "rmTagIfNoAttrib", &|entry| {
            entry.insert("rmTagIfNoAttrib", Value::Int(1));
            if empty(get(entry, "nesting")) {
                entry.insert("nesting", Value::Int(1));
            }
        })?;
        mark(&mut keep_tags, "noAttrib", &|entry| {
            entry.insert("allowedAttribs", Value::Int(0));
        })?;
        let remove_tags: Vec<Value> = match get(ts_config, "removeTags.") {
            Some(Value::Array(list)) => list.values().cloned().collect(),
            _ => trim_explode(
                b",",
                &coerce(
                    get(ts_config, "removeTags").unwrap_or(&Value::Null),
                    "strtolower",
                )?
                .to_ascii_lowercase(),
                true,
            )
            .into_iter()
            .map(Value::String)
            .collect(),
        };
        for remove in remove_tags {
            let Value::String(name) = remove else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let mut entry = Array::new();
            entry.insert("allowedAttribs", Value::Int(0));
            entry.insert("rmTagIfNoAttrib", Value::Int(1));
            keep_tags.insert(value::key(&name), Value::Array(entry));
        }
        let mut add_config = Array::new();
        if isset(get(ts_config, "stripEmptyTags")) {
            add_config.insert(
                "stripEmptyTags",
                get(ts_config, "stripEmptyTags")
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            if isset(get(ts_config, "stripEmptyTags.")) {
                add_config.insert(
                    "stripEmptyTags.",
                    get(ts_config, "stripEmptyTags.")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            }
        }
        Ok((
            keep_tags,
            value::string_or_empty(get(ts_config, "keepNonMatchedTags")),
            value::int(get(ts_config, "htmlSpecialChars").unwrap_or(&Value::Null)),
            add_config,
        ))
    }

    /// `stripEmptyTags($content, $tagList, $treatNonBreakingSpaceAsEmpty, $keepTags)`.
    pub fn strip_empty_tags(
        &self,
        content: &[u8],
        tag_list: &[u8],
        treat_nbsp_as_empty: bool,
        keep_tags: bool,
    ) -> Vec<u8> {
        let tag_regex = if Value::String(tag_list.to_vec()).to_bool() {
            let joined = trim_explode(b",", tag_list, true).join(&b'|');
            if keep_tags {
                let mut regex = b"(?!".to_vec();
                regex.extend_from_slice(&joined);
                regex.extend_from_slice(b")[^ >]+");
                regex
            } else {
                joined
            }
        } else {
            b"[^ >]+".to_vec()
        };
        let nbsp: &[u8] = if treat_nbsp_as_empty {
            b"|(&nbsp;)"
        } else {
            b""
        };
        let mut regex = b"/<(".to_vec();
        regex.extend_from_slice(&tag_regex);
        regex.extend_from_slice(b")[^>]*>( ");
        regex.extend_from_slice(nbsp);
        regex.extend_from_slice(b")*<\\/\\1[^>]*>/i");
        let mut content = content.to_vec();
        loop {
            let Ok(matches) = typo3_php::pcre::preg_match_all(&regex, &content) else {
                return content;
            };
            if matches.is_empty() {
                return content;
            }
            match preg_replace(&regex, b"", &content, -1) {
                Ok(replaced) => content = replaced,
                Err(_) => return content,
            }
        }
    }

    fn strip_empty_tags_if_configured(
        &self,
        value: &[u8],
        configuration: &Array,
    ) -> Result<Vec<u8>, Error> {
        if empty(get(configuration, "stripEmptyTags")) {
            return Ok(value.to_vec());
        }
        let options = get_array(configuration, "stripEmptyTags.")
            .cloned()
            .unwrap_or_default();
        let (tags, keep) = if !empty(get(&options, "keepTags")) {
            (get(&options, "keepTags").cloned(), true)
        } else if !empty(get(&options, "tags")) {
            (get(&options, "tags").cloned(), false)
        } else {
            (None, false)
        };
        let tags = match tags {
            Some(tags) => coerce(&tags, "stripEmptyTags")?,
            None => Vec::new(),
        };
        let nbsp = !empty(get(&options, "treatNonBreakingSpaceAsEmpty"));
        Ok(self.strip_empty_tags(value, &tags, nbsp, keep))
    }
}

/// `$key == strtolower($key)` with PHP 8 comparison: integer keys compare numerically with
/// their string, strings are compared as strings (numeric strings numerically).
fn loosely_lowercase(key: &Key) -> bool {
    let key_value = key.to_value();
    let lower = Value::String(string(&key_value).to_ascii_lowercase());
    value::equals(&key_value, &lower)
}

/// `rtrim($s, '/')`.
fn rtrim_slash(s: &[u8]) -> &[u8] {
    let end = s.len() - s.iter().rev().take_while(|c| **c == b'/').count();
    &s[..end]
}

/// A value passed to a string parameter in coercive mode.
fn coerce(value: &Value, function: &str) -> Result<Vec<u8>, Error> {
    value::string_parameter(value, function, false)
}

/// `trim($value)` in a condition.
fn trimmed_truthy(value: &Value) -> Result<bool, Error> {
    let trimmed = typo3_php::string::trim(&coerce(value, "trim")?).to_vec();
    Ok(Value::String(trimmed).to_bool())
}
