//! Soft reference parsers (`DataHandling\SoftReference`): references found in the content of
//! text fields, for the reference index, with the parts of `LinkService`, its link handlers,
//! `LegacyLinkNotationConverter`, `TypoLinkCodecService` and `HtmlParser::splitTags()` they use.
//!
//! The link handlers are the ones of the default configuration; events have no listeners, so
//! links no handler resolves stay undecided. Files are resolved by their `sys_file` and
//! `sys_file_storage` rows; resolving files or folders by path in a storage or `EXT:` path ends
//! in [`Error::Unsupported`]. Paths without a storage are not looked up in the web root: they
//! resolve as if no such file or folder existed there.

use typo3_php::pcre::{self, Captures};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::context::Ctx;
use crate::php::{self, get, string_at};

/// A matched element of a soft reference parser (`$element` with its `subst` part).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    /// `matchString`.
    pub match_string: String,
    /// `subst.type`: "db" or "string"; empty for elements without substitution.
    pub subst_type: String,
    /// `subst.recordRef` of "db" elements: "table:uid".
    pub record_ref: String,
    /// `subst.tokenID`.
    pub token_id: String,
    /// `subst.tokenValue`.
    pub token_value: String,
    /// `error`: set by `typolink` for links it could not decide on.
    pub error: Option<String>,
}

/// The result of a parser that matched (`SoftReferenceParserResult`): the elements by id and
/// the tokenized content (`None` where it is empty, `hasContent()`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Parsed {
    pub elements: Vec<(String, Element)>,
    pub content: Option<String>,
}

/// `SoftReferenceParserFactory::explodeSoftRefParserList()`: the parser keys of a `softref`
/// list with their parameters (`key[a;b]`), each key once at its first position.
pub fn parsers(list: &str) -> Vec<(String, Vec<String>)> {
    let mut parsers: Vec<(String, Vec<String>)> = Vec::new();
    for entry in php::trim_explode(",", list, true) {
        let (key, parameters) =
            match pcre::preg_match(br"/^([[:alnum:]_-]+)\[(.*)\]$/", entry.as_bytes()) {
                Ok(Some(found)) => (
                    lossy(found.get(1).unwrap_or_default()),
                    php::trim_explode(";", &lossy(found.get(2).unwrap_or_default()), true),
                ),
                _ => (entry, Vec::new()),
            };
        match parsers.iter_mut().find(|(existing, _)| *existing == key) {
            Some(parser) => parser.1 = parameters,
            None => parsers.push((key, parameters)),
        }
    }
    parsers
}

/// The parser keys of a `softref` list, without their parameters.
pub fn parser_keys(list: &str) -> Vec<String> {
    parsers(list).into_iter().map(|(key, _)| key).collect()
}

/// [`parse_with_parameters()`] without parameters.
pub fn parse(
    ctx: &Ctx<'_>,
    key: &str,
    table: &str,
    field: &str,
    uid: i64,
    content: &str,
    structure_path: &str,
) -> Result<Option<Parsed>, Error> {
    parse_with_parameters(ctx, key, &[], table, field, uid, content, structure_path)
}

/// `SoftReferenceParserInterface::parse()` of the parser of a key, set up with the parameters
/// of the `softref` list (see [`parsers()`]): `None` if the parser did not match or there is no
/// parser for the key.
#[allow(clippy::too_many_arguments)]
pub fn parse_with_parameters(
    ctx: &Ctx<'_>,
    key: &str,
    parameters: &[String],
    table: &str,
    field: &str,
    uid: i64,
    content: &str,
    structure_path: &str,
) -> Result<Option<Parsed>, Error> {
    let parser = Parser {
        ctx,
        key,
        parameters,
        table,
        field,
        uid,
        structure_path,
    };
    match key {
        "substitute" => Ok(parser.substitute(content)),
        "typolink" => parser.typolink(content),
        "typolink_tag" => parser.typolink_tag(content),
        "ext_fileref" => Ok(ext_fileref(content)),
        "email" => Ok(parser.email(content)),
        "url" => Ok(parser.url(content)),
        "formPersistenceIdentifier" => parser.form_persistence_identifier(content),
        _ => Ok(None),
    }
}

/// The matched elements of one parse, by id in insertion order like the PHP array.
#[derive(Default)]
struct Elements(Vec<(String, Element)>);

impl Elements {
    /// `$elements[$id]`, created if missing.
    fn entry(&mut self, id: &str) -> &mut Element {
        let position = match self.0.iter().position(|(key, _)| key == id) {
            Some(position) => position,
            None => {
                self.0.push((id.to_string(), Element::default()));
                self.0.len() - 1
            }
        };
        &mut self.0[position].1
    }

    /// `$elements[$id] = ['matchString' => $match]`.
    fn reset(&mut self, id: &str, match_string: &str) -> &mut Element {
        let element = self.entry(id);
        *element = Element {
            match_string: match_string.to_string(),
            ..Element::default()
        };
        element
    }

    fn remove(&mut self, id: &str) {
        self.0.retain(|(key, _)| key != id);
    }
}

impl Element {
    fn substitute(
        &mut self,
        subst_type: &str,
        record_ref: &str,
        token_id: &str,
        token_value: &str,
    ) {
        self.subst_type = subst_type.to_string();
        self.record_ref = record_ref.to_string();
        self.token_id = token_id.to_string();
        self.token_value = token_value.to_string();
    }
}

/// `SoftReferenceParserResult::create()`: no result without elements.
fn result(content: String, elements: Elements) -> Option<Parsed> {
    if elements.0.is_empty() {
        return None;
    }
    Some(Parsed {
        elements: elements.0,
        content: (!content.is_empty()).then_some(content),
    })
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn token(token_id: &str) -> String {
    format!("{{softref:{token_id}}}")
}

/// `substr($content, 1, -1)` of the content padded with a space on both sides.
fn unpad(padded: &[u8]) -> String {
    match padded {
        [_, inner @ .., _] => lossy(inner),
        _ => String::new(),
    }
}

/// A parser set up for one field value (`setParserKey()`, `setTokenIdBasePrefix()`).
struct Parser<'p, 'a> {
    ctx: &'p Ctx<'a>,
    key: &'p str,
    parameters: &'p [String],
    table: &'p str,
    field: &'p str,
    uid: i64,
    structure_path: &'p str,
}

impl Parser<'_, '_> {
    /// `makeTokenID()`.
    fn token_id(&self, index: &str) -> String {
        let prefix = [
            self.table,
            &self.uid.to_string(),
            self.field,
            self.structure_path,
            self.key,
        ]
        .join(":");
        php::md5(format!("{prefix}:{index}").as_bytes())
    }

    fn has_parameter(&self, parameter: &str) -> bool {
        self.parameters
            .iter()
            .any(|candidate| candidate == parameter)
    }

    /// `SubstituteSoftReferenceParser`.
    fn substitute(&self, content: &str) -> Option<Parsed> {
        let token_id = self.token_id("");
        let mut elements = Elements::default();
        elements
            .reset("0", content)
            .substitute("string", "", &token_id, content);
        result(token(&token_id), elements)
    }

    /// `EmailSoftReferenceParser`.
    fn email(&self, content: &str) -> Option<Parsed> {
        let padded = format!(" {content} ");
        let mut parts = pcre::preg_split(
            br#"/([\s'":<>]+)([A-Za-z0-9._-]+[^-][@][A-Za-z0-9._-]+[.].[A-Za-z0-9]+)/"#,
            padded.as_bytes(),
            10000,
            pcre::SPLIT_DELIM_CAPTURE,
        )
        .unwrap_or_default();
        let mut elements = Elements::default();
        for index in (2..parts.len()).step_by(3) {
            let value = parts[index].clone();
            if !filter_validate_email(&value) {
                continue;
            }
            let token_id = self.token_id(&index.to_string());
            let element = elements.reset(&index.to_string(), &lossy(&value));
            if self.has_parameter("subst") {
                element.substitute("string", "", &token_id, &lossy(&value));
                parts[index] = token(&token_id).into_bytes();
            }
        }
        result(unpad(&parts.concat()), elements)
    }

    /// `UrlSoftReferenceParser`.
    fn url(&self, content: &str) -> Option<Parsed> {
        let mut modified = format!(" {content} ");
        let matches = pcre::preg_match_all(
            br#"/([^[:alnum:]'"=]+|\s+)((https?|ftp):\/\/[!#$&-;=?-\[\]_\p{L}~](?:[!#$&-;=?-\[\]_\p{L}~]+|%[0-9\p{L}]{2})*)/u"#,
            modified.as_bytes(),
        )
        .unwrap_or_default();
        let mut elements = Elements::default();
        let mut index = 0;
        for found in &matches {
            let prefix = lossy(found.get(1).unwrap_or_default());
            let url = trim_trailing_characters(&lossy(found.get(2).unwrap_or_default()));
            if url.ends_with("://") {
                continue;
            }
            let token_id = self.token_id(&index.to_string());
            let element = elements.reset(&index.to_string(), &url);
            if self.has_parameter("subst") {
                modified = modified.replace(
                    &format!("{prefix}{url}"),
                    &format!("{prefix}{}", token(&token_id)),
                );
                element.substitute("string", "", &token_id, &url);
            }
            index += 1;
        }
        result(unpad(modified.as_bytes()), elements)
    }

    /// `TypolinkSoftReferenceParser`.
    fn typolink(&self, content: &str) -> Result<Option<Parsed>, Error> {
        let mut links: Vec<String> = if self.has_parameter("linkList") {
            content.split(',').map(str::to_string).collect()
        } else {
            vec![content.to_string()]
        };
        let mut elements = Elements::default();
        for (index, link) in links.iter_mut().enumerate() {
            let parts = self.typolink_parts(link)?;
            *link = self.typolink_parts_element(parts, &mut elements, &link.clone(), index)?;
        }
        Ok(result(links.join(","), elements))
    }

    /// `TypolinkSoftReferenceParser::getTypoLinkParts()`.
    fn typolink_parts(&self, typolink: &str) -> Result<Array, Error> {
        let mut parts = typolink_decode(typolink);
        let link = string_at(&parts, "url");
        parts.remove(&Key::from("url"));
        if starts_with_ignore_case(&rawurldecode(php::trim(&link).as_bytes()), b"phar://") {
            return Err(Error::exception(
                "RuntimeException",
                1530030672,
                "phar scheme not allowed as soft reference target",
            ));
        }
        let mut data = match resolve_link(self.ctx, &link) {
            Ok(data) => data,
            Err(error) if exception_class(&error) == Some(UNKNOWN_LINK_HANDLER) => {
                return Ok(parts);
            }
            Err(error) => return Err(error),
        };
        match string_at(&data, "type").as_str() {
            "record" => {
                parts.insert(
                    "table",
                    self.record_link_table(&string_at(&data, "identifier"))?,
                );
                parts.insert("uid", get(&data, "uid").cloned().unwrap_or(Value::Null));
                parts.insert("recordLink", link.as_str());
            }
            "page" => {
                data.insert("pageuid", get(&data, "pageuid").map_or(0, php::int));
                if let Some(page_type) = set(&data, "pagetype").map(php::int) {
                    data.insert("pagetype", page_type);
                }
                if let Some(fragment) = set(&data, "fragment").cloned() {
                    parts.insert("anchor", fragment);
                }
            }
            "file" | "unknown" => {
                if set(&data, "file").is_some() {
                    parts.insert("type", "file");
                } else {
                    let query = parse_url(&link)
                        .and_then(|url| url.query)
                        .unwrap_or_default();
                    if let Some(uid) = set(&parse_str(query.as_bytes()), "uid") {
                        parts.insert("type", "file");
                        parts.insert("file", php::int(uid));
                    }
                }
            }
            _ => {}
        }
        Ok(php::array_merge(&parts, &data))
    }

    /// `TypolinkSoftReferenceParser::setTypoLinkPartsElement()`: the typolink with tokens.
    fn typolink_parts_element(
        &self,
        mut parts: Array,
        elements: &mut Elements,
        content: &str,
        index: usize,
    ) -> Result<String, Error> {
        let token_id = self.token_id(&format!("setTypoLinkPartsElement:{index}"));
        let id = format!("{token_id}:{index}");
        elements.reset(&id, content);
        let mut content = content.to_string();
        match string_at(&parts, "type").as_str() {
            kind @ ("email" | "telephone" | "url") => {
                let value = string_at(&parts, kind);
                elements
                    .entry(&id)
                    .substitute("string", "", &token_id, &value);
                content = token(&token_id);
            }
            "folder" => {
                elements.remove(&id);
                return Ok(content);
            }
            "file" => {
                if let Some(file) = set(&parts, "file") {
                    let file = php::string(file);
                    elements.entry(&id).substitute(
                        "db",
                        &format!("sys_file:{file}"),
                        &token_id,
                        &format!("file:{file}"),
                    );
                    content = token(&token_id);
                } else if get(&parts, "identifier").is_some_and(php::bool) {
                    let identifier = string_at(&parts, "identifier");
                    let Some((_, value)) = php::trim(&identifier).split_once(':') else {
                        return Ok(content);
                    };
                    if !php::is_integer_string(value) {
                        return Ok(content);
                    }
                    elements.entry(&id).substitute(
                        "db",
                        &format!("sys_file:{value}"),
                        &token_id,
                        &identifier,
                    );
                    content = token(&token_id);
                } else {
                    return Ok(content);
                }
            }
            "page" => {
                content = String::new();
                if get(&parts, "pageuid").is_some_and(php::bool) {
                    let page = string_at(&parts, "pageuid");
                    content.push_str(&token(&token_id));
                    elements.entry(&id).substitute(
                        "db",
                        &format!("pages:{page}"),
                        &token_id,
                        &page,
                    );
                }
                let page_type = string_at(&parts, "pagetype");
                if !page_type.is_empty() {
                    content.push_str(&format!(",{page_type}"));
                }
                let anchor = string_at(&parts, "anchor");
                if !anchor.is_empty() {
                    if get(&parts, "anchor").is_some_and(php::can_be_interpreted_as_integer) {
                        let anchor_token_id =
                            self.token_id(&format!("setTypoLinkPartsElement:anchor:{index}"));
                        content.push_str(&format!("#{}", token(&anchor_token_id)));
                        elements
                            .reset(
                                &format!("{anchor_token_id}:{index}"),
                                &format!("Anchor Content Element: {anchor}"),
                            )
                            .substitute(
                                "db",
                                &format!("tt_content:{anchor}"),
                                &anchor_token_id,
                                &anchor,
                            );
                    } else {
                        content.push_str(&format!("#{anchor}"));
                    }
                }
            }
            "record" => {
                let record = format!(
                    "{}:{}",
                    string_at(&parts, "table"),
                    string_at(&parts, "uid")
                );
                let link = string_at(&parts, "recordLink");
                elements
                    .entry(&id)
                    .substitute("db", &record, &token_id, &link);
                content = token(&token_id);
            }
            _ => {
                // AppendLinkHandlerElementsEvent: without listeners nothing resolves the link.
                elements.entry(&id).error = Some("Couldn't decide typolink mode.".to_string());
                return Ok(content);
            }
        }
        parts.insert("url", content);
        Ok(typolink_encode(&parts))
    }

    /// `TypolinkTagSoftReferenceParser`.
    fn typolink_tag(&self, content: &str) -> Result<Option<Parsed>, Error> {
        let mut tags = split_tags(content);
        let mut elements = Elements::default();
        for key in (1..tags.len()).step_by(2) {
            let tag = tags[key].clone();
            let Ok(Some(href)) = pcre::preg_match(br#"/href="([^"]+)"/"#, tag.as_bytes()) else {
                continue;
            };
            let href = lossy(href.get(1).unwrap_or_default());
            match self.typolink_tag_link(&mut tags, &mut elements, key, &tag, &href) {
                // Invalid links are skipped.
                Err(error) if !is_php_exception(&error) => return Err(error),
                _ => {}
            }
        }
        Ok(result(tags.concat(), elements))
    }

    /// The elements and the tokenized tag of one link of `TypolinkTagSoftReferenceParser`.
    fn typolink_tag_link(
        &self,
        tags: &mut [String],
        elements: &mut Elements,
        key: usize,
        tag: &str,
        href: &str,
    ) -> Result<(), Error> {
        let details = resolve_link(self.ctx, href)?;
        let kind = match get(&details, "type") {
            Some(Value::String(kind)) => lossy(kind),
            _ => String::new(),
        };
        let id = key.to_string();
        let file = pcre::preg_match(br"/file\?uid=(\d+)/", href.as_bytes())
            .ok()
            .flatten();
        let page = pcre::preg_match(
            br"/page\?(?:[^#]*?&(?:amp;)?)?uid=(\d+)[^#]*(?:#(\d+)$)?/",
            href.as_bytes(),
        )
        .ok()
        .flatten();
        if let (true, Some(file)) = (kind == "file", file) {
            let token_id = self.token_id(&id);
            elements.entry(&id).match_string = tag.to_string();
            tags[key] = tag.replace(href, &token(&token_id));
            let uid = lossy(file.get(1).unwrap_or_default());
            elements
                .entry(&id)
                .substitute("db", &format!("sys_file:{uid}"), &token_id, href);
        } else if let (true, Some(page)) = (kind == "page", page) {
            self.typolink_tag_page(tags, elements, key, tag, href, &details, &page);
        } else if kind == "record" {
            let token_id = self.token_id(&id);
            elements.entry(&id).match_string = tag.to_string();
            tags[key] = tag.replace(href, &token(&token_id));
            let table = self.record_link_table(&string_at(&details, "identifier"))?;
            let record = format!("{table}:{}", string_at(&details, "uid"));
            elements
                .entry(&id)
                .substitute("db", &record, &token_id, href);
        } else if kind == "url" {
            let token_id = self.token_id(&id);
            elements.entry(&id).match_string = tag.to_string();
            tags[key] = tag.replace(href, &token(&token_id));
            let url = string_at(&details, "url");
            elements
                .entry(&id)
                .substitute("string", "", &token_id, &url);
        } else if kind == "email" || kind == "telephone" {
            let token_id = self.token_id(&id);
            let value = string_at(&details, &kind);
            elements.entry(&id).match_string = tag.to_string();
            tags[key] = tag.replace(href, &tokenize_link_value(href, &value, &token_id));
            elements
                .entry(&id)
                .substitute("string", "", &token_id, &value);
        }
        // Other links go to AppendLinkHandlerElementsEvent, which no listener resolves.
        Ok(())
    }

    /// A page link of `TypolinkTagSoftReferenceParser`: the page uid and a content element uid
    /// in the fragment are tokenized, the rest of the link is kept.
    #[allow(clippy::too_many_arguments)]
    fn typolink_tag_page(
        &self,
        tags: &mut [String],
        elements: &mut Elements,
        key: usize,
        tag: &str,
        href: &str,
        details: &Array,
        found: &Captures,
    ) {
        let id = key.to_string();
        let token_id = self.token_id(&id);
        let mut tokenized = href.to_string();
        let page = get(details, "pageuid").map(php::string);
        let element = elements.entry(&id);
        element.match_string = tag.to_string();
        element.substitute(
            "db",
            &format!("pages:{}", page.clone().unwrap_or_else(|| "0".to_string())),
            &token_id,
            &page.unwrap_or_default(),
        );
        if found.len() > 2
            && let Some((start, end)) = found.span(2)
        {
            let content_element = href[start..end].to_string();
            let anchor_token_id = self.token_id(&format!("setTypoLinkPartsElement:anchor:{key}"));
            tokenized.replace_range(start..end, &token(&anchor_token_id));
            elements
                .reset(
                    &format!("{anchor_token_id}:{key}"),
                    &format!("Anchor Content Element: {content_element}"),
                )
                .substitute(
                    "db",
                    &format!("tt_content:{content_element}"),
                    &anchor_token_id,
                    &content_element,
                );
        }
        if let Some((start, end)) = found.span(1) {
            tokenized.replace_range(start..end, &token(&token_id));
        }
        tags[key] = tag.replace(href, &tokenized);
    }

    /// `FormPersistenceIdentifierSoftReferenceParser` of `typo3/cms-form`.
    fn form_persistence_identifier(&self, content: &str) -> Result<Option<Parsed>, Error> {
        let token_id = self.token_id(content);
        let mut elements = Elements::default();
        let element = elements.reset(&token_id, content);
        if content.starts_with("EXT:") {
            element.substitute("string", "", &token_id, content);
        } else if php::is_integer_string(content) {
            element.substitute(
                "db",
                &format!("form_definition:{content}"),
                &token_id,
                content,
            );
        } else {
            match retrieve_file_or_folder(self.ctx, content) {
                Ok(Some(file)) => {
                    element.substitute("db", &format!("sys_file:{}", file.uid), &token_id, content);
                }
                Err(error) if !is_php_exception(&error) => return Err(error),
                Ok(None) | Err(_) => return Ok(None),
            }
        }
        Ok(result(token(&token_id), elements))
    }

    /// `AbstractSoftReferenceParser::resolveRecordLinkTable()`: the table of a record link
    /// identifier by the link handler configuration in the page TSconfig of the record.
    fn record_link_table(&self, identifier: &str) -> Result<String, Error> {
        let page_id = if self.table == "pages" {
            self.uid
        } else {
            self.ctx
                .db
                .record(self.table, self.uid)?
                .map_or(0, |record| php::int_at(&record, "pid"))
        };
        if page_id == 0 {
            return Ok(identifier.to_string());
        }
        let ts_config = self.ctx.page_ts_config(page_id)?;
        let handler = format!("{identifier}.");
        Ok(php::path(
            &ts_config,
            &[
                "TCEMAIN.",
                "linkHandler.",
                &handler,
                "configuration.",
                "table",
            ],
        )
        .filter(|table| !table.is_null())
        .map_or_else(|| identifier.to_string(), php::string))
    }
}

/// `ExtensionPathSoftReferenceParser`.
fn ext_fileref(content: &str) -> Option<Parsed> {
    let padded = format!(" {content} ");
    let parts = pcre::preg_split(
        br#"/([^[:alnum:]]+)(EXT:[[:alnum:]_]+\/[^[:space:]"',]*)/"#,
        padded.as_bytes(),
        10000,
        pcre::SPLIT_DELIM_CAPTURE,
    )
    .unwrap_or_default();
    let mut elements = Elements::default();
    for index in (2..parts.len()).step_by(3) {
        elements.reset(&index.to_string(), &lossy(&parts[index]));
    }
    result(unpad(&parts.concat()), elements)
}

/// `UrlSoftReferenceParser::trimTrailingCharacters()`: punctuation, unbalanced closing brackets
/// and HTML entities at the end of an URL belong to the surrounding text.
fn trim_trailing_characters(url: &str) -> String {
    let mut url = url.to_string();
    while !url.is_empty() {
        let without_entity =
            pcre::preg_replace(br"/&[a-zA-Z0-9#]{2,8};$/", b"", url.as_bytes(), -1)
                .map(|bytes| lossy(&bytes))
                .unwrap_or_else(|_| url.clone());
        if without_entity != url {
            url = without_entity;
            continue;
        }
        let last = url.as_bytes()[url.len() - 1];
        if b".,;:!?\"'".contains(&last) {
            url.pop();
            continue;
        }
        let opening = match last {
            b')' => Some('('),
            b']' => Some('['),
            _ => None,
        };
        if let Some(opening) = opening
            && url.matches(last as char).count() > url.matches(opening).count()
        {
            url.pop();
            continue;
        }
        break;
    }
    url
}

/// `TypolinkTagSoftReferenceParser::tokenizeLinkValue()`: only the resolved value in the link
/// becomes the token, a scheme like "mailto:" and parameters stay.
fn tokenize_link_value(href: &str, value: &str, token_id: &str) -> String {
    match (!value.is_empty()).then(|| href.find(value)).flatten() {
        Some(position) => {
            let mut tokenized = href.to_string();
            tokenized.replace_range(position..position + value.len(), &token(token_id));
            tokenized
        }
        None => token(token_id),
    }
}

/// `HtmlParser::splitTags('a', $content)`: the content between `<a>` tags at even indexes,
/// the tags at odd ones.
fn split_tags(content: &str) -> Vec<String> {
    let parts = pcre::preg_split(br"/\<(a)(\s[^>]*)?\/?>/si", content.as_bytes(), -1, 0)
        .unwrap_or_default();
    let Some(first) = parts.first() else {
        return Vec::new();
    };
    let bytes = content.as_bytes();
    let mut pointer = first.len();
    let mut tags = vec![lossy(first)];
    for part in &parts[1..] {
        let rest = &bytes[pointer.min(bytes.len())..];
        let length = (rest
            .iter()
            .position(|byte| *byte == b'>')
            .unwrap_or(rest.len())
            + 1)
        .min(rest.len());
        tags.push(lossy(&rest[..length]));
        pointer += length;
        tags.push(lossy(part));
        pointer += part.len();
    }
    tags
}

/// `TypoLinkCodecService::decode()`.
fn typolink_decode(typolink: &str) -> Array {
    let typolink = php::trim(typolink);
    let parts: Vec<String> = if typolink.is_empty() {
        Vec::new()
    } else {
        str_getcsv(typolink.as_bytes(), b' ', b'"', b'\\')
            .into_iter()
            .map(|part| {
                lossy(&part.unwrap_or_default())
                    .replace("\\\\", "\\")
                    .replace("\\\"", "\"")
            })
            .collect()
    };
    let part = |index: usize| {
        parts
            .get(index)
            .filter(|part| index == 0 || part.as_str() != "-")
            .map(|part| php::trim(part).to_string())
    };
    let mut decoded = Array::new();
    for (index, name) in ["url", "target", "class", "title", "additionalParams"]
        .into_iter()
        .enumerate()
    {
        decoded.insert(name, part(index).unwrap_or_default());
    }
    for (index, name) in [(5, "rel"), (6, "download")] {
        if let Some(value) = part(index) {
            decoded.insert(name, value);
        }
    }
    decoded
}

/// `TypoLinkCodecService::encode()`.
fn typolink_encode(parts: &Array) -> String {
    if parts.is_empty() || set(parts, "url").is_none() {
        return String::new();
    }
    let mut names = vec!["additionalParams", "title", "class", "target", "url"];
    let exists = |name: &str| get(parts, name).is_some();
    if exists("rel") || exists("download") {
        names.insert(0, "rel");
    }
    if exists("download") {
        names.insert(0, "download");
    }
    let mut value_was_set = false;
    let mut values: Vec<String> = names
        .into_iter()
        .map(|name| {
            let mut value = string_at(parts, name)
                .replace('\\', "\\\\")
                .replace('"', "\\\"");
            if value.contains(' ') {
                value = format!("\"{value}\"");
            }
            if value.is_empty() && value_was_set {
                value = "-".to_string();
            }
            if !value.is_empty() {
                value_was_set = true;
            }
            value
        })
        .collect();
    values.reverse();
    php::trim(&values.join(" ")).to_string()
}

/// `$array[$key]` if it is set (`isset()`).
fn set<'v>(array: &'v Array, key: &str) -> Option<&'v Value> {
    get(array, key).filter(|value| !value.is_null())
}

fn starts_with_ignore_case(value: &[u8], prefix: &[u8]) -> bool {
    value.len() >= prefix.len() && value[..prefix.len()].eq_ignore_ascii_case(prefix)
}

const UNKNOWN_LINK_HANDLER: &str = "UnknownLinkHandlerException";
const UNKNOWN_URN: &str = "UnknownUrnException";
const FILE_DOES_NOT_EXIST: &str = "FileDoesNotExistException";

fn exception_class(error: &Error) -> Option<&str> {
    match error {
        Error::Exception { class, .. } => Some(class),
        _ => None,
    }
}

fn unknown_urn() -> Error {
    Error::exception(UNKNOWN_URN, 1457177667, "No valid URN to resolve found")
}

/// Whether `catch (\Exception)` catches the error: PHP exceptions and database errors, not
/// `\Error`s like `TypeError` and not the limits of this port.
fn is_php_exception(error: &Error) -> bool {
    match error {
        Error::Exception { class, .. } => !class.ends_with("Error"),
        Error::Database(_) => true,
        Error::Unsupported(_) => false,
    }
}

/// [`resolve_handler_data()`] in `resolveByStringRepresentation()`: whatever a handler throws
/// leaves the result without type, which the finally block turns into an
/// `UnknownUrnException`.
fn handler_data(ctx: &Ctx<'_>, handler: &str, data: Array) -> Result<Array, Error> {
    resolve_handler_data(ctx, handler, data).map_err(|error| match error {
        Error::Unsupported(_) => error,
        _ => unknown_urn(),
    })
}

/// A value of the query data of a link handler: `None` if missing, a `TypeError` for arrays,
/// which the string functions of the handlers reject.
fn data_string(data: &Array, key: &str) -> Result<Option<String>, Error> {
    match set(data, key) {
        None => Ok(None),
        Some(Value::Array(_)) => Err(Error::exception(
            "TypeError",
            0,
            format!("\"{key}\" must be of type string"),
        )),
        Some(value) => Ok(Some(php::string(value))),
    }
}

/// `LinkService::resolve()`: the link details with the `type` of the link, an
/// `UnknownLinkHandlerException` for `t3://` links without a handler.
fn resolve_link(ctx: &Ctx<'_>, link: &str) -> Result<Array, Error> {
    match resolve_by_string_representation(ctx, link) {
        Err(error) if exception_class(&error) == Some(UNKNOWN_URN) => legacy_link(ctx, link),
        resolved => resolved,
    }
}

/// `LinkService::resolveByStringRepresentation()`.
fn resolve_by_string_representation(ctx: &Ctx<'_>, urn: &str) -> Result<Array, Error> {
    let mut result = Array::new();
    let mut resolve_exception = None;
    if starts_with_ignore_case(urn.as_bytes(), b"t3://") {
        let url = parse_url(urn).unwrap_or_default();
        let data = url
            .query
            .as_deref()
            .map(|query| parse_str(&htmlspecialchars_decode(query.as_bytes())))
            .unwrap_or_default();
        let handler = url.host.as_deref().unwrap_or_default();
        match handler {
            "page" | "file" | "folder" | "url" | "email" | "record" | "telephone" => {
                result = handler_data(ctx, handler, data)?;
                result.insert("type", handler);
            }
            _ => {
                resolve_exception = Some(Error::exception(
                    UNKNOWN_LINK_HANDLER,
                    1460581769,
                    format!("LinkHandler for {handler} was not registered"),
                ));
            }
        }
        if let Some(fragment) = url
            .fragment
            .filter(|fragment| php::bool(&Value::from(fragment.as_str())))
        {
            result.insert("fragment", fragment);
        }
    } else if urn.starts_with("//") || urn.find("://").is_some_and(|position| position > 0) {
        result = Array::new();
        result.insert("url", url_with_scheme(urn));
        result.insert("type", "url");
    } else if starts_with_ignore_case(urn.as_bytes(), b"mailto:") {
        let mut data = Array::new();
        data.insert("email", urn);
        result = handler_data(ctx, "email", data)?;
        result.insert("type", "email");
    } else if starts_with_ignore_case(urn.as_bytes(), b"tel:") {
        result = Array::new();
        result.insert("telephone", urn.get(4..).unwrap_or_default());
        result.insert("type", "telephone");
    }
    if php::empty(get(&result, "type")) {
        return Err(resolve_exception.unwrap_or_else(unknown_urn));
    }
    Ok(result)
}

/// `LinkHandlingInterface::resolveHandlerData()` of the link handlers of the default
/// configuration (`$GLOBALS['TYPO3_CONF_VARS']['SYS']['linkHandler']`).
fn resolve_handler_data(ctx: &Ctx<'_>, handler: &str, mut data: Array) -> Result<Array, Error> {
    let mut result = Array::new();
    match handler {
        "page" => {
            if let Some(uid) = set(&data, "uid").cloned() {
                let uid = if php::can_be_interpreted_as_integer(&uid) {
                    Value::Int(php::int(&uid))
                } else {
                    uid
                };
                result.insert("pageuid", uid);
                data.remove(&Key::from("uid"));
            }
            if let Some(page_type) = set(&data, "type").cloned() {
                result.insert("pagetype", page_type);
                data.remove(&Key::from("type"));
            }
            if !data.is_empty() {
                result.insert("parameters", http_build_query(&data));
            }
            if result.is_empty() {
                result.insert("pageuid", "current");
            }
        }
        "file" => {
            let file = match resolve_file(ctx, &data) {
                Ok(file) => file,
                Err(error) if exception_class(&error) == Some(FILE_DOES_NOT_EXIST) => None,
                Err(error) => return Err(error),
            };
            let file = file.filter(|file| {
                valid_file_name(typo3_php::standard::basename(&file.identifier))
                    && valid_file_name(&file.name)
            });
            result.insert(
                "file",
                file.map_or(Value::Null, |file| Value::Int(file.uid)),
            );
            if !php::empty(get(&data, "fragment")) {
                result.insert(
                    "fragment",
                    get(&data, "fragment").cloned().unwrap_or(Value::Null),
                );
            }
        }
        "folder" => {
            let storage = set(&data, "storage").map_or_else(|| "0".to_string(), php::string);
            let combined = format!("{storage}:{}", string_at(&data, "identifier"));
            let parts = php::trim_explode(":", &combined, false);
            let storage = if parts.len() == 2 {
                php::int(&Value::from(parts[0].as_str()))
            } else {
                0
            };
            if !storage_exists(ctx, storage)? {
                return Err(Error::exception(
                    "InvalidArgumentException",
                    1314085992,
                    format!("No storage found for given UID \"{storage}\"."),
                ));
            }
            // The folder itself is not looked up: the parsers only need the type of the link.
            result.insert("folder", Value::Null);
        }
        "url" => {
            let Some(url) = data_string(&data, "url")? else {
                return Err(Error::exception(
                    "TypeError",
                    0,
                    "url must be of type string",
                ));
            };
            result.insert("url", url_with_scheme(&url));
        }
        "email" => {
            let email = data_string(&data, "email")?.unwrap_or_default();
            let url = parse_url(&email).unwrap_or_default();
            data.insert("email", php::trim(url.path.as_deref().unwrap_or_default()));
            if let Some(query) = url.query {
                let query = parse_str(query.as_bytes());
                for name in ["subject", "cc", "bcc", "body"] {
                    if let Some(value) = data_string(&query, name)? {
                        data.insert(name, php::trim(&value));
                    }
                }
            }
            result = data;
        }
        "record" => {
            if php::empty(get(&data, "identifier")) || php::empty(get(&data, "uid")) {
                return Err(Error::exception(
                    "InvalidArgumentException",
                    1486155151,
                    "The RecordLinkHandler expects identifier, uid as $data configuration",
                ));
            }
            result = data.clone();
            data.remove(&Key::from("identifier"));
            data.remove(&Key::from("uid"));
            if !data.is_empty() {
                result.insert("parameters", http_build_query(&data));
            }
        }
        "telephone" => {
            let Some(telephone) = data_string(&data, "telephone")? else {
                return Err(Error::exception(
                    "TypeError",
                    0,
                    "telephone must be of type string",
                ));
            };
            result.insert("telephone", telephone.get(4..).unwrap_or_default());
        }
        _ => {}
    }
    Ok(result)
}

/// `UrlLinkHandler::addHttpSchemeAsFallback()` with the default scheme "http".
fn url_with_scheme(url: &str) -> String {
    if !php::bool(&Value::from(url)) || url.starts_with('/') {
        return url.to_string();
    }
    match parse_url(url)
        .and_then(|parts| parts.scheme)
        .filter(|scheme| php::bool(&Value::from(scheme.as_str())))
    {
        None => format!("http://{url}"),
        Some(scheme) if ["javascript", "data"].contains(&scheme.to_ascii_lowercase().as_str()) => {
            String::new()
        }
        Some(_) => url.to_string(),
    }
}

/// `LegacyLinkNotationConverter::resolve()`.
fn legacy_link(ctx: &Ctx<'_>, link: &str) -> Result<Array, Error> {
    if starts_with_ignore_case(&rawurldecode(php::trim(link).as_bytes()), b"phar://") {
        return Err(Error::exception(
            "RuntimeException",
            1530030673,
            "phar scheme not allowed as soft reference target",
        ));
    }
    let mut result = Array::new();
    if starts_with_ignore_case(link.as_bytes(), b"file:") {
        return mixed_identifier(ctx, &link[5..]);
    }
    if valid_email(
        parse_url(link)
            .and_then(|url| url.path)
            .as_deref()
            .unwrap_or_default(),
    ) {
        result.insert("type", "email");
        result.insert("email", link);
    } else if link.starts_with("tel:") {
        result.insert("type", "telephone");
        result.insert("telephone", link);
    } else if let Some((keyword, value)) = link.split_once(':') {
        let kind = php::trim(keyword).to_ascii_lowercase();
        if value.is_empty() {
            result.insert("type", "unknown");
            result.insert("url", link);
            return Ok(result);
        }
        result.insert("type", kind.as_str());
        result.insert("url", link);
        result.insert("value", value);
        if kind == "record" {
            let Some((identifier, table_and_uid)) = value.split_once(':') else {
                return Err(Error::exception(
                    "TypeError",
                    0,
                    "explode(): Argument #2 ($string) must be of type string, null given",
                ));
            };
            let table_and_uid: Vec<&str> = table_and_uid.split(':').collect();
            let (table, uid) = match table_and_uid.as_slice() {
                [table, uid, ..] => (*table, *uid),
                _ => (identifier, table_and_uid[0]),
            };
            let mut record = Array::new();
            record.insert("identifier", identifier);
            record.insert("table", table);
            record.insert("uid", php::int(&Value::from(uid)));
            result = php::array_merge(&result, &record);
        }
    } else {
        let file_char = link.find('/').unwrap_or(0);
        let url_char = link.find('.').unwrap_or(0);
        let mut link = link.to_string();
        let mut is_id_or_alias = php::is_integer_string(&link);
        if let Ok(Some(found)) =
            pcre::preg_match(br"#../(?:index\.php)?\?id=([^&]+)#", link.as_bytes())
        {
            link = lossy(found.get(1).unwrap_or_default());
            is_id_or_alias = true;
        }
        let mut contains_slash = false;
        let mut is_local_file = 0;
        if !is_id_or_alias {
            let decoded = lossy(&rawurldecode(link.as_bytes()));
            let root_file = decoded.split('?').next().unwrap_or_default();
            contains_slash = root_file.contains('/');
            let extension = typo3_php::standard::basename(root_file)
                .rsplit_once('.')
                .map(|(_, extension)| extension.to_ascii_lowercase())
                .unwrap_or_default();
            if !contains_slash
                && php::bool(&Value::from(php::trim(root_file)))
                && (web_root_file_exists(root_file)
                    || ["php", "html", "htm"].contains(&extension.as_str()))
            {
                is_local_file = 1;
            } else if contains_slash {
                is_local_file = 2;
            }
        }
        if !is_id_or_alias
            && is_local_file != 1
            && url_char != 0
            && (!contains_slash || url_char < file_char)
        {
            result.insert("type", "url");
            result.insert("url", format!("http://{link}"));
        } else if contains_slash || is_local_file != 0 {
            return mixed_identifier(ctx, &link);
        } else {
            return Ok(page_parameters(&link));
        }
    }
    Ok(result)
}

/// `@is_file()` of a path in the web root, which is not looked up: the path is taken for one
/// that does not exist.
fn web_root_file_exists(_path: &str) -> bool {
    false
}

/// `LegacyLinkNotationConverter::resolvePageRelatedParameters()`.
fn page_parameters(data: &str) -> Array {
    let mut result = Array::new();
    result.insert("type", "page");
    let mut data = data.to_string();
    if let Some((rest, fragment)) = data.clone().split_once('#') {
        result.insert("fragment", fragment);
        data = rest.to_string();
    }
    if let Some((rest, parameters)) = data
        .clone()
        .split_once('?')
        .or_else(|| data.split_once('&'))
    {
        result.insert("parameters", parameters);
        data = rest.to_string();
    }
    let data = data.trim_end_matches(',');
    if !php::bool(&Value::from(data)) {
        result.insert("pageuid", "current");
    } else if let Some((page, page_type)) = data.split_once(',') {
        result.insert("pageuid", page);
        result.insert("pagetype", page_type);
    } else if data.contains('/') {
        let segments: Vec<&str> = data.trim_matches('/').split('/').collect();
        result.insert("pageuid", segments[0]);
        let rest = &segments[1..];
        for (index, segment) in rest.iter().enumerate() {
            let next = rest.get(index + 1).copied().unwrap_or_default();
            if php::int(&Value::from(*segment)) % 2 == 0 && php::bool(&Value::from(next)) {
                result.insert(format!("page{segment}"), next);
            }
        }
    } else {
        result.insert("pageuid", data);
    }
    if let Some(page) = get(&result, "pageuid").cloned()
        && php::can_be_interpreted_as_integer(&page)
    {
        result.insert("pageuid", php::int(&page));
    }
    result
}

/// `LegacyLinkNotationConverter::getFileOrFolderObjectFromMixedIdentifier()`.
fn mixed_identifier(ctx: &Ctx<'_>, mixed: &str) -> Result<Array, Error> {
    let mut result = Array::new();
    let (identifier, fragment) = match mixed.split_once('#') {
        Some((identifier, fragment)) => (identifier, Some(fragment)),
        None => (mixed, None),
    };
    let file = match retrieve_file_or_folder(ctx, identifier) {
        Ok(file) => file,
        Err(error) if exception_class(&error) == Some(FILE_DOES_NOT_EXIST) => None,
        Err(error) if exception_class(&error) == Some("RuntimeException") => {
            result.insert("type", "unknown");
            result.insert("file", mixed);
            return Ok(result);
        }
        Err(error) => return Err(error),
    };
    match file {
        Some(file) if file.storage == 0 => {
            result.insert("type", "url");
            result.insert("url", mixed);
        }
        Some(file) => {
            result.insert("type", "file");
            result.insert("file", file.uid);
            if let Some(fragment) = fragment.filter(|fragment| php::bool(&Value::from(*fragment))) {
                result.insert("fragment", fragment);
            }
        }
        None if mixed.starts_with('/') => {
            result.insert("type", "url");
            result.insert("url", mixed);
        }
        None => {
            result.insert("type", "unknown");
            result.insert("file", mixed);
        }
    }
    Ok(result)
}

/// A file (`File`) as far as the parsers need it.
struct File {
    uid: i64,
    storage: i64,
    identifier: String,
    name: String,
}

impl From<crate::context::StoredFile> for File {
    fn from(file: crate::context::StoredFile) -> Self {
        File {
            uid: file.uid,
            storage: file.storage,
            identifier: file.identifier,
            name: file.name,
        }
    }
}

/// `ResourceFactory::retrieveFileOrFolderObject()` for what the database answers: files by
/// uid. Combined identifiers and `EXT:` paths need the storages; paths of the web root are
/// taken for ones that do not exist (`null`).
fn retrieve_file_or_folder(ctx: &Ctx<'_>, input: &str) -> Result<Option<File>, Error> {
    if let Some(rest) = input.strip_prefix("file:") {
        return retrieve_file_or_folder(ctx, rest);
    }
    if php::is_integer_string(input) {
        return file_object(ctx, php::int(&Value::from(input))).map(Some);
    }
    if let Some(position) = input.find(':')
        && position > 0
    {
        let prefix = &input[..position];
        if php::is_integer_string(prefix) || prefix == "EXT" {
            if let Some(storages) = ctx.env.files.storages() {
                return storages
                    .retrieve_file_or_folder(input)
                    .map(|file| file.map(File::from));
            }
            return Err(Error::unsupported(format!(
                "resolving the file or folder \"{input}\" in a file storage (soft references)"
            )));
        }
        return Ok(None);
    }
    Ok(None)
}

/// `FileLinkHandler::resolveFile()`.
fn resolve_file(ctx: &Ctx<'_>, data: &Array) -> Result<Option<File>, Error> {
    if let Some(Value::String(uid)) = set(data, "uid")
        && typo3_php::php::is_numeric(uid).is_some()
    {
        return file_object(ctx, php::int(&Value::String(uid.clone()))).map(Some);
    }
    if let Some(Value::String(identifier)) = set(data, "identifier")
        && !identifier.is_empty()
    {
        if let Some(storages) = ctx.env.files.storages() {
            return storages
                .file_by_combined_identifier(&lossy(identifier))
                .map(|file| file.map(File::from));
        }
        return Err(Error::unsupported(format!(
            "resolving the file \"{}\" in a file storage (soft references)",
            lossy(identifier)
        )));
    }
    Ok(None)
}

/// `ResourceFactory::getFileObject()`: a `FileDoesNotExistException` without `sys_file` row, a
/// `RuntimeException` without its storage.
fn file_object(ctx: &Ctx<'_>, uid: i64) -> Result<File, Error> {
    let mut query = ctx.db.query_unrestricted();
    query.select(&["*"]);
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query.from("sys_file", None).and_where(condition);
    let Some(row) = ctx.db.fetch_one(&query)? else {
        return Err(Error::exception(
            FILE_DOES_NOT_EXIST,
            1317178604,
            format!("No file found for given UID: {uid}"),
        ));
    };
    let storage =
        get(&row, "storage").filter(|storage| php::can_be_interpreted_as_integer(storage));
    let storage = match storage {
        Some(storage) if storage_exists(ctx, php::int(storage))? => php::int(storage),
        _ => {
            return Err(Error::exception(
                "RuntimeException",
                1381570997,
                "A file needs to reside in a Storage",
            ));
        }
    };
    Ok(File {
        uid: php::int_at(&row, "uid"),
        storage,
        identifier: string_at(&row, "identifier"),
        name: string_at(&row, "name"),
    })
}

/// Whether `StorageRepository` finds a storage (the fallback storage 0 always exists); without
/// any storage upstream creates the default one, which this port does not.
fn storage_exists(ctx: &Ctx<'_>, uid: i64) -> Result<bool, Error> {
    let mut query = ctx.db.query_deleted();
    query.select(&["uid"]).from("sys_file_storage", None);
    let storages: Vec<i64> = ctx
        .db
        .fetch_all(&query)?
        .iter()
        .map(|row| php::int_at(row, "uid"))
        .filter(|uid| *uid != 0)
        .collect();
    if storages.is_empty() {
        return Err(Error::unsupported(
            "creating the default file storage (StorageRepository::createLocalStorage())",
        ));
    }
    Ok(uid == 0 || storages.contains(&uid))
}

/// `FileNameValidator::isValid()` with the default `fileDenyPattern`.
fn valid_file_name(name: &str) -> bool {
    let pattern: &[u8] = if name.is_empty() {
        br"/[[:cntrl:]]/"
    } else {
        br"/(?:[[:cntrl:]]|\.(php[3-8]?|phpsh|phtml|pht|phar|shtml|cgi)(\..*)?$|\.pl$|^\.htaccess$)/iu"
    };
    matches!(pcre::preg_match(pattern, name.as_bytes()), Ok(None))
}

/// `filter_var($value, FILTER_VALIDATE_EMAIL)`.
fn filter_validate_email(value: &[u8]) -> bool {
    const REGEX: &[u8] = br"/^(?!(?:(?:\x22?\x5C[\x00-\x7E]\x22?)|(?:\x22?[^\x5C\x22]\x22?)){255,})(?!(?:(?:\x22?\x5C[\x00-\x7E]\x22?)|(?:\x22?[^\x5C\x22]\x22?)){65,}@)(?:(?:[\x21\x23-\x27\x2A\x2B\x2D\x2F-\x39\x3D\x3F\x5E-\x7E]+)|(?:\x22(?:[\x01-\x08\x0B\x0C\x0E-\x1F\x21\x23-\x5B\x5D-\x7F]|(?:\x5C[\x00-\x7F]))*\x22))(?:\.(?:(?:[\x21\x23-\x27\x2A\x2B\x2D\x2F-\x39\x3D\x3F\x5E-\x7E]+)|(?:\x22(?:[\x01-\x08\x0B\x0C\x0E-\x1F\x21\x23-\x5B\x5D-\x7F]|(?:\x5C[\x00-\x7F]))*\x22)))*@(?:(?:(?!.*[^.]{64,})(?:(?:(?:xn--)?[a-z0-9]+(?:-+[a-z0-9]+)*\.){1,126}){1,}(?:(?:[a-z][a-z0-9]*)|(?:(?:xn--)[a-z0-9]+))(?:-+[a-z0-9]+)*)|(?:\[(?:(?:IPv6:(?:(?:[a-f0-9]{1,4}(?::[a-f0-9]{1,4}){7})|(?:(?!(?:.*[a-f0-9][:\]]){7,})(?:[a-f0-9]{1,4}(?::[a-f0-9]{1,4}){0,5})?::(?:[a-f0-9]{1,4}(?::[a-f0-9]{1,4}){0,5})?)))|(?:(?:IPv6:(?:(?:[a-f0-9]{1,4}(?::[a-f0-9]{1,4}){5}:)|(?:(?!(?:.*[a-f0-9]:){5,})(?:[a-f0-9]{1,4}(?::[a-f0-9]{1,4}){0,3})?::(?:[a-f0-9]{1,4}(?::[a-f0-9]{1,4}){0,3}:)?)))?(?:(?:25[0-5])|(?:2[0-4][0-9])|(?:1[0-9]{2})|(?:[1-9]?[0-9]))(?:\.(?:(?:25[0-5])|(?:2[0-4][0-9])|(?:1[0-9]{2})|(?:[1-9]?[0-9]))){3}))\]))$/iD";
    value.len() <= 320 && matches!(pcre::preg_match(REGEX, value), Ok(Some(_)))
}

/// `GeneralUtility::validEmail()`: the RFC validation of egulias/email-validator for common
/// addresses, a dot-atom or quoted local part and a domain of labels or an address literal.
fn valid_email(email: &str) -> bool {
    if php::trim(email) != email || !email.contains('@') {
        return false;
    }
    let Some((local, domain)) = email.rsplit_once('@') else {
        return false;
    };
    if local.is_empty() || domain.is_empty() {
        return false;
    }
    let atom = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c))
    };
    let local_valid = (local.len() > 1 && local.starts_with('"') && local.ends_with('"'))
        || local.split('.').all(atom);
    let domain_valid = (domain.starts_with('[') && domain.ends_with(']'))
        || domain.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        });
    local_valid && domain_valid
}

/// The components of an URL that `parse_url()` returns.
#[derive(Debug, Default, PartialEq)]
struct UrlParts {
    scheme: Option<String>,
    host: Option<String>,
    path: Option<String>,
    query: Option<String>,
    fragment: Option<String>,
}

/// `parse_url()` (`php_url_parse_ex2()`): `None` where PHP returns false.
fn parse_url(url: &str) -> Option<UrlParts> {
    let bytes = url.as_bytes();
    let length = bytes.len();
    let component = |range: &[u8]| {
        lossy(
            &range
                .iter()
                .map(|byte| if byte.is_ascii_control() { b'_' } else { *byte })
                .collect::<Vec<u8>>(),
        )
    };
    let find = |from: usize, to: usize, needle: u8| {
        bytes[from..to]
            .iter()
            .position(|b| *b == needle)
            .map(|p| p + from)
    };
    let rfind = |from: usize, to: usize, needle: u8| {
        bytes[from..to]
            .iter()
            .rposition(|b| *b == needle)
            .map(|p| p + from)
    };
    let relative_scheme = |s: usize| s + 1 < length && bytes[s] == b'/' && bytes[s + 1] == b'/';
    enum Next {
        Port(usize),
        Host,
        Path,
    }
    let mut parts = UrlParts::default();
    let mut port_set = false;
    let mut s = 0;
    let next = match find(0, length, b':') {
        Some(e) if e != 0 => {
            let valid_scheme = bytes[..e]
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'));
            if !valid_scheme {
                if e + 1 < length && !bytes[..e].iter().any(|b| matches!(b, b'?' | b'#')) {
                    Next::Port(e)
                } else if relative_scheme(s) {
                    s += 2;
                    Next::Host
                } else {
                    Next::Path
                }
            } else if e + 1 == length {
                parts.scheme = Some(component(&bytes[..e]));
                return Some(parts);
            } else if bytes[e + 1] != b'/' {
                let mut p = e + 1;
                while p < length && bytes[p].is_ascii_digit() {
                    p += 1;
                }
                if (p == length || bytes[p] == b'/') && p - e < 7 {
                    Next::Port(e)
                } else {
                    parts.scheme = Some(component(&bytes[..e]));
                    s = e + 1;
                    Next::Path
                }
            } else {
                parts.scheme = Some(component(&bytes[..e]));
                if e + 2 < length && bytes[e + 2] == b'/' {
                    s = e + 3;
                    if parts
                        .scheme
                        .as_deref()
                        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file"))
                        && e + 3 < length
                        && bytes[e + 3] == b'/'
                    {
                        if e + 5 < length && bytes[e + 5] == b':' {
                            s = e + 4;
                        }
                        Next::Path
                    } else {
                        Next::Host
                    }
                } else {
                    s = e + 1;
                    Next::Path
                }
            }
        }
        Some(e) => Next::Port(e),
        None if relative_scheme(s) => {
            s += 2;
            Next::Host
        }
        None => Next::Path,
    };
    let next = match next {
        Next::Port(e) => {
            let p = e + 1;
            let mut pp = p;
            while pp < length && pp - p < 6 && bytes[pp].is_ascii_digit() {
                pp += 1;
            }
            if pp - p > 0 && pp - p < 6 && (pp == length || bytes[pp] == b'/') {
                if url[p..pp].parse::<u32>().ok()? > 65535 {
                    return None;
                }
                port_set = true;
                if relative_scheme(s) {
                    s += 2;
                }
                Next::Host
            } else if p == pp && pp == length {
                return None;
            } else if relative_scheme(s) {
                s += 2;
                Next::Host
            } else {
                Next::Path
            }
        }
        next => next,
    };
    if let Next::Host = next {
        let mut e = length;
        for needle in *b"/?#" {
            if let Some(p) = find(s, e, needle) {
                e = p;
            }
        }
        if let Some(at) = rfind(s, e, b'@') {
            s = at + 1;
        }
        let port_colon = if s < length && bytes[s] == b'[' && e > 0 && bytes[e - 1] == b']' {
            None
        } else {
            rfind(s.min(e), e, b':')
        };
        let host_end = match port_colon {
            Some(p) => {
                if !port_set {
                    let digits = &url[p + 1..e];
                    if digits.len() > 5 {
                        return None;
                    }
                    if !digits.is_empty() {
                        let trimmed = digits.trim_start();
                        let unsigned = trimmed.strip_prefix(['-', '+']).unwrap_or(trimmed);
                        let count = unsigned.bytes().take_while(u8::is_ascii_digit).count();
                        let negative = trimmed.starts_with('-');
                        match unsigned[..count].parse::<i64>() {
                            Ok(port) if count > 0 && !negative && port <= 65535 => {}
                            Ok(0) if count > 0 => {}
                            _ => return None,
                        }
                    }
                }
                p
            }
            None => e,
        };
        if host_end <= s {
            return None;
        }
        parts.host = Some(component(&bytes[s..host_end]));
        if e == length {
            return Some(parts);
        }
        s = e;
    }
    let mut e = length;
    if let Some(p) = find(s, e, b'#') {
        parts.fragment = Some(component(&bytes[p + 1..e]));
        e = p;
    }
    if let Some(p) = find(s, e, b'?') {
        parts.query = Some(component(&bytes[p + 1..e]));
        e = p;
    }
    if s < e || s == length {
        parts.path = Some(component(&bytes[s..e]));
    }
    Some(parts)
}

/// `rawurldecode()` (`urldecode()` with `plus_as_space`).
fn url_decode(bytes: &[u8], plus_as_space: bool) -> Vec<u8> {
    let hex = |byte: u8| (byte as char).to_digit(16).map(|digit| digit as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'+' && plus_as_space {
            out.push(b' ');
        } else if byte == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            out.push(high * 16 + low);
            index += 2;
        } else {
            out.push(byte);
        }
        index += 1;
    }
    out
}

fn rawurldecode(bytes: &[u8]) -> Vec<u8> {
    url_decode(bytes, false)
}

/// `htmlspecialchars_decode()` with the default flags (`ENT_QUOTES | ENT_HTML401`).
fn htmlspecialchars_decode(value: &[u8]) -> Vec<u8> {
    let entity = |rest: &[u8]| -> Option<(u8, usize)> {
        for (name, character) in [
            (&b"amp;"[..], b'&'),
            (b"lt;", b'<'),
            (b"gt;", b'>'),
            (b"quot;", b'"'),
        ] {
            if rest.starts_with(name) {
                return Some((character, name.len()));
            }
        }
        let (hexadecimal, start) = match rest {
            [b'#', b'x' | b'X', ..] => (true, 2),
            [b'#', ..] => (false, 1),
            _ => return None,
        };
        let digits = rest[start..]
            .iter()
            .take_while(|byte| {
                if hexadecimal {
                    byte.is_ascii_hexdigit()
                } else {
                    byte.is_ascii_digit()
                }
            })
            .count();
        if digits == 0 || rest.get(start + digits) != Some(&b';') {
            return None;
        }
        let code = u32::from_str_radix(
            std::str::from_utf8(&rest[start..start + digits]).ok()?,
            if hexadecimal { 16 } else { 10 },
        )
        .ok()?;
        matches!(code, 34 | 38 | 39 | 60 | 62).then_some((code as u8, start + digits + 1))
    };
    let mut out = Vec::with_capacity(value.len());
    let mut index = 0;
    while index < value.len() {
        if value[index] == b'&'
            && let Some((character, length)) = entity(&value[index + 1..])
        {
            out.push(character);
            index += 1 + length;
            continue;
        }
        out.push(value[index]);
        index += 1;
    }
    out
}

/// `parse_str()`: `php_default_treat_data()` with `php_register_variable_ex()`.
fn parse_str(query: &[u8]) -> Array {
    let mut result = Array::new();
    for pair in query
        .split(|byte| *byte == b'&')
        .filter(|pair| !pair.is_empty())
    {
        let (name, value) = match pair.iter().position(|byte| *byte == b'=') {
            Some(position) => (&pair[..position], &pair[position + 1..]),
            None => (pair, &b""[..]),
        };
        let value = value.split(|byte| *byte == 0).next().unwrap_or_default();
        let mut name = url_decode(name, true);
        if let Some(nul) = name.iter().position(|byte| *byte == 0) {
            name.truncate(nul);
        }
        register_variable(&mut result, &name, Value::String(url_decode(value, true)));
    }
    result
}

/// `php_register_variable_ex()`: "a[b][]" names nest arrays.
fn register_variable(track: &mut Array, name: &[u8], value: Value) {
    let start = name.iter().take_while(|byte| **byte == b' ').count();
    let mut buffer = name[start..].to_vec();
    buffer.push(0);
    let c_length = |buffer: &[u8], from: usize| {
        buffer[from..]
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(0)
    };
    let mut is_array = false;
    let mut ip = 0;
    let mut p = 0;
    while buffer[p] != 0 {
        if buffer[p] == b' ' || buffer[p] == b'.' {
            buffer[p] = b'_';
        } else if buffer[p] == b'[' {
            is_array = true;
            ip = p;
            buffer[p] = 0;
            break;
        }
        p += 1;
    }
    let variable_length = p;
    if variable_length == 0 {
        return;
    }
    let mut index: Option<(usize, usize)> = Some((0, variable_length));
    let mut path: Vec<Option<Vec<u8>>> = Vec::new();
    if is_array {
        let mut nest_level = 0;
        loop {
            nest_level += 1;
            if nest_level > 64 {
                track.remove(&Key::from_bytes(&buffer[..variable_length]));
                return;
            }
            ip += 1;
            let mut index_start = Some(ip);
            if buffer[ip] == b' ' {
                ip += 1;
            }
            let mut new_index_length = 0;
            if buffer[ip] == b']' {
                index_start = None;
            } else {
                let end = ip + c_length(&buffer, ip);
                match buffer[ip..end].iter().position(|byte| *byte == b']') {
                    None => {
                        let begin = index_start.unwrap_or(ip);
                        buffer[begin - 1] = b'_';
                        let mut q = begin;
                        while buffer[q] != 0 {
                            if matches!(buffer[q], b' ' | b'.' | b'[') {
                                buffer[q] = b'_';
                            }
                            q += 1;
                        }
                        index = index.map(|(from, _)| (from, c_length(&buffer, from)));
                        break;
                    }
                    Some(offset) => {
                        ip += offset;
                        buffer[ip] = 0;
                        new_index_length = c_length(&buffer, index_start.unwrap_or(ip));
                    }
                }
            }
            path.push(index.map(|(from, length)| buffer[from..from + length].to_vec()));
            index = index_start.map(|from| (from, new_index_length));
            ip += 1;
            if buffer[ip] == b'[' {
                buffer[ip] = 0;
            } else {
                break;
            }
        }
    }
    let key = index.map(|(from, length)| buffer[from..from + length].to_vec());
    insert_at(track, &path, key, value);
}

/// Sets a value below a path of keys (`None`: the next index), creating arrays on the way.
fn insert_at(array: &mut Array, path: &[Option<Vec<u8>>], key: Option<Vec<u8>>, value: Value) {
    let next_key = |array: &mut Array, key: &Option<Vec<u8>>, value: Value| -> Key {
        match key {
            Some(key) => {
                let key = Key::from_bytes(key);
                array.insert(key.clone(), value);
                key
            }
            None => {
                array.push(value);
                array
                    .iter()
                    .last()
                    .map(|(key, _)| key.clone())
                    .unwrap_or(Key::Int(0))
            }
        }
    };
    match path.split_first() {
        None => {
            next_key(array, &key, value);
        }
        Some((first, rest)) => {
            let mut inner = match first
                .as_ref()
                .and_then(|first| array.get(&Key::from_bytes(first)))
            {
                Some(Value::Array(inner)) => inner.clone(),
                _ => Array::new(),
            };
            insert_at(&mut inner, rest, key, value);
            match first {
                Some(_) => {
                    next_key(array, first, Value::Array(inner));
                }
                None => {
                    next_key(array, &None, Value::Array(inner));
                }
            }
        }
    }
}

/// `http_build_query($data, '', '&', PHP_QUERY_RFC3986)`.
fn http_build_query(data: &Array) -> String {
    fn build(parts: &mut Vec<String>, data: &Array, prefix: Option<&str>) {
        for (key, value) in data.iter() {
            let encoded = match key {
                Key::Int(int) => int.to_string(),
                Key::String(string) => lossy(&typo3_php::string::rawurlencode(string)),
            };
            let name = match prefix {
                Some(prefix) => format!("{prefix}%5B{encoded}%5D"),
                None => encoded,
            };
            match value {
                Value::Array(nested) => build(parts, nested, Some(&name)),
                Value::Null | Value::Object(_) => {}
                Value::Bool(bool) => parts.push(format!("{name}={}", i32::from(*bool))),
                value => parts.push(format!(
                    "{name}={}",
                    lossy(&typo3_php::string::rawurlencode(&php::bytes(value)))
                )),
            }
        }
    }
    let mut parts = Vec::new();
    build(&mut parts, data, None);
    parts.join("&")
}

/// `str_getcsv($input, $delimiter, $enclosure, $escape)` of a single line; `None` stands for
/// the `[null]` PHP returns for an empty line.
fn str_getcsv(input: &[u8], delimiter: u8, enclosure: u8, escape: u8) -> Vec<Option<Vec<u8>>> {
    let without_line_end = |s: &[u8]| match s {
        [.., b'\r', b'\n'] => s.len() - 2,
        [.., b'\n' | b'\r'] => s.len() - 1,
        _ => s.len(),
    };
    let limit = without_line_end(input);
    let line_end = &input[limit..];
    let mut values = Vec::new();
    let mut b = 0;
    let mut first = true;
    loop {
        let mut field = Vec::new();
        if b < limit {
            let mut t = b;
            while t < input.len()
                && input[t] != delimiter
                && matches!(input[t], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
            {
                t += 1;
            }
            if t < limit && input[t] == enclosure {
                b = t;
            }
        }
        if first && b == limit {
            return vec![None];
        }
        first = false;
        let more;
        if b < limit && input[b] == enclosure {
            b += 1;
            let mut hunk = b;
            let mut state = 0;
            loop {
                if b >= limit {
                    if state == 2 {
                        field.extend_from_slice(&input[hunk..b - 1]);
                    } else {
                        field.extend_from_slice(&input[hunk..b]);
                        field.extend_from_slice(line_end);
                    }
                    hunk = b;
                    break;
                }
                match state {
                    1 => {
                        b += 1;
                        state = 0;
                    }
                    2 if input[b] != enclosure => {
                        field.extend_from_slice(&input[hunk..b - 1]);
                        hunk = b;
                        break;
                    }
                    2 => {
                        field.extend_from_slice(&input[hunk..b]);
                        b += 1;
                        hunk = b;
                        state = 0;
                    }
                    _ => {
                        if input[b] == enclosure {
                            state = 2;
                        } else if input[b] == escape {
                            state = 1;
                        }
                        b += 1;
                    }
                }
            }
            while b < limit && input[b] != delimiter {
                b += 1;
            }
            field.extend_from_slice(&input[hunk..b]);
            more = b < limit;
            if more {
                b += 1;
            }
        } else {
            let hunk = b;
            while b < limit && input[b] != delimiter {
                b += 1;
            }
            field.extend_from_slice(&input[hunk..b]);
            field.truncate(without_line_end(&field));
            more = b < limit;
            if b < input.len() && input[b] == delimiter {
                b += 1;
            }
        }
        values.push(Some(field));
        if !more {
            return values;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{Environment, NoFiles, NoLabels, PageTsConfigProvider};
    use crate::records::Db;

    /// The page TSconfig of the `TSconfig` field of a page, lines of `a.b.c = value`.
    struct PageTsConfigField;

    impl PageTsConfigProvider for PageTsConfigField {
        fn page_ts_config(&self, page_id: i64, db: &Db<'_>) -> Result<Array, Error> {
            fn set_path(mut array: Array, segments: &[&str], value: &str) -> Array {
                match segments {
                    [last] => array.insert(*last, value),
                    [first, rest @ ..] => {
                        let key = format!("{first}.");
                        let inner = match get(&array, &key) {
                            Some(Value::Array(inner)) => inner.clone(),
                            _ => Array::new(),
                        };
                        array.insert(key.as_str(), set_path(inner, rest, value));
                    }
                    [] => {}
                }
                array
            }
            let mut config = Array::new();
            if let Some(page) = db.record_fields("pages", page_id, &["TSconfig"])? {
                for line in string_at(&page, "TSconfig").lines() {
                    if let Some((path, value)) = line.split_once('=') {
                        let segments: Vec<&str> = php::trim(path).split('.').collect();
                        config = set_path(config, &segments, php::trim(value));
                    }
                }
            }
            Ok(config)
        }
    }

    const TCA: &str = r#"{
        "pages": {"ctrl": {"delete": "deleted"}, "columns": {}},
        "tt_content": {"ctrl": {"delete": "deleted"}, "columns": {}},
        "sys_file_storage": {"ctrl": {"delete": "deleted"}, "columns": {}}
    }"#;

    const SCHEMA: &str = "
        CREATE TABLE pages (
            uid INTEGER PRIMARY KEY, pid INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0,
            title TEXT NOT NULL DEFAULT '', TSconfig TEXT
        );
        CREATE TABLE tt_content (
            uid INTEGER PRIMARY KEY, pid INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0,
            CType TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE sys_file_storage (
            uid INTEGER PRIMARY KEY, pid INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0,
            name TEXT NOT NULL DEFAULT '', driver TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE sys_file (
            uid INTEGER PRIMARY KEY, pid INTEGER NOT NULL DEFAULT 0, storage INTEGER NOT NULL DEFAULT 0,
            identifier TEXT NOT NULL DEFAULT '', name TEXT NOT NULL DEFAULT ''
        );
    ";

    /// `RecordLinkPages.csv` of the functional tests, a file storage and the file the unit
    /// tests mock (uid 42, storage 1).
    const FIXTURES: &str = "
        INSERT INTO pages (uid, pid, title, TSconfig)
            VALUES (1, 0, 'Root', 'TCEMAIN.linkHandler.news.configuration.table = tx_news_domain_model_news');
        INSERT INTO tt_content (uid, pid, CType) VALUES (1, 1, 'text');
        INSERT INTO sys_file_storage (uid, name, driver) VALUES (1, 'fileadmin', 'Local');
        INSERT INTO sys_file (uid, storage, identifier, name) VALUES (42, 1, 'fileadmin/download.jpg', 'download.jpg');
    ";

    fn with_ctx(test: impl FnOnce(&Ctx<'_>)) {
        let connection = typo3_database::Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection.execute_batch(FIXTURES).unwrap();
        let tca = typo3_core::Tca::from_json(TCA).unwrap();
        let env = Environment {
            connection: &connection,
            tca: &tca,
            exec_time: 0,
            workspaces_loaded: false,
            page_ts_config: &PageTsConfigField,
            labels: &NoLabels,
            files: &NoFiles,
            items_processor: &crate::NoItemsProcessors,
            content_restrictions: &crate::NoContentRestrictions,
            richtext: &crate::NoRichtextProcessor,
            password_hashing: Array::new(),
            password_policies: Array::new(),
            system_maintainers: Vec::new(),
            sites: Default::default(),
            default_permissions: Array::new(),
            timezone: "UTC".to_string(),
            page_caches: None,
            security: None,
            hooks: None,
            hook_host: None,
            events: Default::default(),
        };
        let user = typo3_authentication::BackendUser::from_state(
            Array::new(),
            Default::default(),
            Vec::new(),
            0,
            0,
            Array::new(),
            Array::new(),
        );
        test(&Ctx::new(&env, &user));
    }

    #[allow(clippy::too_many_arguments)]
    fn run(
        ctx: &Ctx<'_>,
        key: &str,
        parameters: &[&str],
        table: &str,
        field: &str,
        uid: i64,
        content: &str,
        structure_path: &str,
    ) -> Option<Parsed> {
        let parameters: Vec<String> = parameters
            .iter()
            .map(|parameter| parameter.to_string())
            .collect();
        parse_with_parameters(
            ctx,
            key,
            &parameters,
            table,
            field,
            uid,
            content,
            structure_path,
        )
        .unwrap()
    }

    /// Content, expected content and expected elements (id, `matchString`).
    type Case<'c> = (&'c str, &'c str, &'c [(&'c str, &'c str)]);

    fn matched(match_string: &str) -> Element {
        Element {
            match_string: match_string.to_string(),
            ..Element::default()
        }
    }

    fn substituted(
        match_string: &str,
        subst_type: &str,
        record_ref: &str,
        token_value: &str,
    ) -> Element {
        Element {
            match_string: match_string.to_string(),
            subst_type: subst_type.to_string(),
            record_ref: record_ref.to_string(),
            token_value: token_value.to_string(),
            ..Element::default()
        }
    }

    /// The elements without their token ids, which the upstream tests do not verify.
    fn without_tokens(parsed: &Parsed) -> Vec<(String, Element)> {
        parsed
            .elements
            .iter()
            .map(|(id, element)| {
                let mut element = element.clone();
                element.token_id.clear();
                (id.clone(), element)
            })
            .collect()
    }

    fn element<'p>(parsed: &'p Parsed, id: &str) -> &'p Element {
        &parsed.elements.iter().find(|(key, _)| key == id).unwrap().1
    }

    #[test]
    fn parser_lists_are_exploded_with_parameters() {
        assert_eq!(
            parsers("typolink_tag, email[subst], url[subst; foo],typolink[linkList]"),
            [
                ("typolink_tag".to_string(), vec![]),
                ("email".to_string(), vec!["subst".to_string()]),
                (
                    "url".to_string(),
                    vec!["subst".to_string(), "foo".to_string()]
                ),
                ("typolink".to_string(), vec!["linkList".to_string()]),
            ]
        );
        assert_eq!(parser_keys("email[subst],url,email"), ["email", "url"]);
        assert_eq!(
            parsers("email[subst],url,email"),
            [("email".to_string(), vec![]), ("url".to_string(), vec![])]
        );
        assert!(parsers("").is_empty());
    }

    #[test]
    fn token_ids_are_the_md5_of_record_field_structure_path_parser_and_index() {
        with_ctx(|ctx| {
            let parsed = run(
                ctx,
                "typolink",
                &[],
                "tt_content",
                "bodytext",
                1,
                "t3://page?uid=42",
                "",
            )
            .unwrap();
            assert_eq!(parsed.elements[0].0, "8695f308356bcca1acac2749152a44a9:0");
            assert_eq!(
                parsed.elements[0].1.token_id,
                "8695f308356bcca1acac2749152a44a9"
            );
            assert_eq!(
                parsed.content.as_deref(),
                Some("{softref:8695f308356bcca1acac2749152a44a9}")
            );
        });
    }

    // EmailSoftReferenceParserTest

    #[test]
    fn email_soft_reference_parser() {
        let cases: [Case<'_>; 4] = [
            ("foo@bar.baz", "foo@bar.baz", &[("2", "foo@bar.baz")]),
            (
                "This is my first email: foo@bar.baz and this is my second email: foo-_2@bar.baz",
                "This is my first email: foo@bar.baz and this is my second email: foo-_2@bar.baz",
                &[("2", "foo@bar.baz"), ("5", "foo-_2@bar.baz")],
            ),
            (
                "abc-@mail.com
                 abc..def@mail.com
                 .abc@mail.com
                 abc#def@mail.com
                 abc.def@mail.c
                 abc.def@mail#archive.com
                 abc.def@mail
                 abc.def@mail..com",
                "",
                &[],
            ),
            (
                r#"<a href="mailto:foo@bar.de">foo@bar.baz</a>"#,
                r#"<a href="mailto:foo@bar.de">foo@bar.baz</a>"#,
                &[("2", "foo@bar.de"), ("5", "foo@bar.baz")],
            ),
        ];
        with_ctx(|ctx| {
            for (content, expected_content, expected_elements) in cases {
                let parsed = run(ctx, "email", &[], "be_users", "email", 1, content, "");
                let expected: Vec<(String, Element)> = expected_elements
                    .iter()
                    .map(|(id, value)| (id.to_string(), matched(value)))
                    .collect();
                match parsed {
                    Some(parsed) => {
                        assert_eq!(
                            parsed.content.as_deref(),
                            Some(expected_content),
                            "{content}"
                        );
                        assert_eq!(parsed.elements, expected, "{content}");
                    }
                    None => assert!(
                        expected.is_empty() && expected_content.is_empty(),
                        "{content}"
                    ),
                }
            }
        });
    }

    #[test]
    fn email_soft_reference_parser_substitute() {
        with_ctx(|ctx| {
            let parsed = run(
                ctx,
                "email",
                &["subst"],
                "be_users",
                "email",
                1,
                "My email is: foo@bar.baz",
                "",
            )
            .unwrap();
            assert!(!element(&parsed, "2").token_id.is_empty());
            assert_eq!(
                without_tokens(&parsed),
                [(
                    "2".to_string(),
                    substituted("foo@bar.baz", "string", "", "foo@bar.baz")
                )]
            );
            let token_id = &element(&parsed, "2").token_id;
            assert_eq!(
                parsed.content,
                Some(format!("My email is: {{softref:{token_id}}}"))
            );
        });
    }

    // ExtensionPathSoftReferenceParserTest

    #[test]
    fn extension_path_soft_reference_parser() {
        let multiple = "
                    @import 'EXT:foobar/Configuration/TypoScript/setup1.typoscript'
                    foo = bar
                    @import \"EXT:foobar/Configuration/TypoScript/setup2.typoscript\"
                    # some comment
                ";
        let cases: [Case<'_>; 3] = [
            (
                "EXT:foobar/Configuration/TypoScript/setup.typoscript",
                "EXT:foobar/Configuration/TypoScript/setup.typoscript",
                &[("2", "EXT:foobar/Configuration/TypoScript/setup.typoscript")],
            ),
            (
                multiple,
                multiple,
                &[
                    ("2", "EXT:foobar/Configuration/TypoScript/setup1.typoscript"),
                    ("5", "EXT:foobar/Configuration/TypoScript/setup2.typoscript"),
                ],
            ),
            ("/foobar/Configuration/TypoScript/setup.typoscript", "", &[]),
        ];
        with_ctx(|ctx| {
            for (text, expected_content, expected_elements) in cases {
                let parsed = run(
                    ctx,
                    "ext_fileref",
                    &[],
                    "sys_template",
                    "include_static_file",
                    1,
                    text,
                    "",
                );
                let expected: Vec<(String, Element)> = expected_elements
                    .iter()
                    .map(|(id, value)| (id.to_string(), matched(value)))
                    .collect();
                match parsed {
                    Some(parsed) => {
                        assert_eq!(parsed.content.as_deref(), Some(expected_content));
                        assert_eq!(parsed.elements, expected);
                    }
                    None => assert!(expected.is_empty() && expected_content.is_empty()),
                }
            }
        });
    }

    // SubstituteSoftReferenceParserTest

    #[test]
    fn substitute_soft_reference_parser() {
        with_ctx(|ctx| {
            let parsed = run(ctx, "substitute", &[], "aTable", "aField", 1, "fooBar", "").unwrap();
            assert_eq!(
                without_tokens(&parsed),
                [(
                    "0".to_string(),
                    substituted("fooBar", "string", "", "fooBar")
                )]
            );
        });
    }

    // UrlSoftReferenceParserTest

    #[test]
    fn url_soft_reference_parser() {
        let rfc = "http://ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~:/?#[]@!$&'()*+,;=.foo";
        let tags = r#"<a href="t3://page?uid=1">https://domain.tld/aaa/</a><a href="t3://page?uid=2">https://www.domain.tl/bbb/ccc/</a><ul><li>Foo <a href="t3://page?uid=3">ftp://domain.tld/</a></li></ul>Foo"#;
        let list = "Domain list: https://domain.tld/aaa/ https://www.domain.tl/bbb/ccc/ aaa https://www.domain.tl/ddd/ <b>https://www.domain.tl/eee/</b>    https://www.domain.tl/fff/";
        let entities = r#"<p>lorem https://example.com&nbsp; &nbsp; dolor</p><p>Fonts (<a class="external" href="https://www.example.org">https://www.example.org</a>)<br /> Icons (<a class="external" href="https://example.net">https://example.net</a>) (CC BY-SA 4.0) by (<a class="external" href="https://example.edu">https://example.edu</a>)</p>"#;
        let cases: Vec<(&str, &str, Vec<&str>)> = vec![
            (
                "https://foo-bar.baz",
                "https://foo-bar.baz",
                vec!["https://foo-bar.baz"],
            ),
            (rfc, rfc, vec![rfc]),
            (
                "Lorem ipsum https://foo-bar.baz dolor sit",
                "Lorem ipsum https://foo-bar.baz dolor sit",
                vec!["https://foo-bar.baz"],
            ),
            (
                "ftp://foo-bar.baz",
                "ftp://foo-bar.baz",
                vec!["ftp://foo-bar.baz"],
            ),
            (
                "https://foo-bar.baz?foo=bar&baz=fizz#anchor",
                "https://foo-bar.baz?foo=bar&baz=fizz#anchor",
                vec!["https://foo-bar.baz?foo=bar&baz=fizz#anchor"],
            ),
            (
                "https://foo-bar.baz?foo%3Dbar%26baz%3Dfi%20zz%23anchor",
                "https://foo-bar.baz?foo%3Dbar%26baz%3Dfi%20zz%23anchor",
                vec!["https://foo-bar.baz?foo%3Dbar%26baz%3Dfi%20zz%23anchor"],
            ),
            (
                "<p>Lorem Ipsum<br> https://foo.bar.baz/abc/def/ghi/.</p>",
                "<p>Lorem Ipsum<br> https://foo.bar.baz/abc/def/ghi/.</p>",
                vec!["https://foo.bar.baz/abc/def/ghi/"],
            ),
            (
                "Lorem ipsum https://foo-bar.baz/blah, dolor https://foo-bar.baz/fizz; sit https://foo-bar.baz/buzz!",
                "Lorem ipsum https://foo-bar.baz/blah, dolor https://foo-bar.baz/fizz; sit https://foo-bar.baz/buzz!",
                vec![
                    "https://foo-bar.baz/blah",
                    "https://foo-bar.baz/fizz",
                    "https://foo-bar.baz/buzz",
                ],
            ),
            (
                "Lorem ipsum (https://foo-bar.baz/blah) dolor [https://foo-bar.baz/fizz] sit",
                "Lorem ipsum (https://foo-bar.baz/blah) dolor [https://foo-bar.baz/fizz] sit",
                vec!["https://foo-bar.baz/blah", "https://foo-bar.baz/fizz"],
            ),
            (
                "Lorem ipsum https://foo-bar.baz/TYPO3_(CMS) dolor",
                "Lorem ipsum https://foo-bar.baz/TYPO3_(CMS) dolor",
                vec!["https://foo-bar.baz/TYPO3_(CMS)"],
            ),
            (
                "Lorem ipsum (https://foo-bar.baz/TYPO3_(CMS)) dolor",
                "Lorem ipsum (https://foo-bar.baz/TYPO3_(CMS)) dolor",
                vec!["https://foo-bar.baz/TYPO3_(CMS)"],
            ),
            (
                "Lorem ipsum (https://foo-bar.baz/blah). Dolor sit",
                "Lorem ipsum (https://foo-bar.baz/blah). Dolor sit",
                vec!["https://foo-bar.baz/blah"],
            ),
            (
                "Lorem ipsum (https://foo-bar.baz/blah&nbsp;). Dolor https://foo-bar.baz/fizz.&nbsp; sit",
                "Lorem ipsum (https://foo-bar.baz/blah&nbsp;). Dolor https://foo-bar.baz/fizz.&nbsp; sit",
                vec!["https://foo-bar.baz/blah", "https://foo-bar.baz/fizz"],
            ),
            ("Lorem ipsum (http://.) dolor", "", vec![]),
            (r#"<a href="https://foo-bar.baz">some link</a>"#, "", vec![]),
            (
                r#"<link href="https://foo-bar.baz/style.css" rel="stylesheet">"#,
                "",
                vec![],
            ),
            (
                "https://fö-bar.baz/blah",
                "https://fö-bar.baz/blah",
                vec!["https://fö-bar.baz/blah"],
            ),
            (
                "https://fö-bÄr.baz/blah",
                "https://fö-bÄr.baz/blah",
                vec!["https://fö-bÄr.baz/blah"],
            ),
            (
                "abc https://fö-bar.baz/blah hello",
                "abc https://fö-bar.baz/blah hello",
                vec!["https://fö-bar.baz/blah"],
            ),
            (
                "https://xn--f-bar-jua.baz/blah",
                "https://xn--f-bar-jua.baz/blah",
                vec!["https://xn--f-bar-jua.baz/blah"],
            ),
            ("http://", "", vec![]),
            ("\"http://\"", "", vec![]),
            (
                tags,
                tags,
                vec![
                    "https://domain.tld/aaa/",
                    "https://www.domain.tl/bbb/ccc/",
                    "ftp://domain.tld/",
                ],
            ),
            (
                list,
                list,
                vec![
                    "https://domain.tld/aaa/",
                    "https://www.domain.tl/bbb/ccc/",
                    "https://www.domain.tl/ddd/",
                    "https://www.domain.tl/eee/",
                    "https://www.domain.tl/fff/",
                ],
            ),
            (
                entities,
                entities,
                vec![
                    "https://example.com",
                    "https://www.example.org",
                    "https://example.net",
                    "https://example.edu",
                ],
            ),
        ];
        with_ctx(|ctx| {
            for (content, expected_content, expected_urls) in cases {
                let expected: Vec<(String, Element)> = expected_urls
                    .iter()
                    .enumerate()
                    .map(|(index, url)| (index.to_string(), matched(url)))
                    .collect();
                match run(ctx, "url", &[], "pages", "url", 1, content, "") {
                    Some(parsed) => {
                        assert_eq!(
                            parsed.content.as_deref(),
                            Some(expected_content),
                            "{content}"
                        );
                        assert_eq!(parsed.elements, expected, "{content}");
                    }
                    None => assert!(
                        expected.is_empty() && expected_content.is_empty(),
                        "{content}"
                    ),
                }
            }
        });
    }

    #[test]
    fn url_soft_reference_parser_substitute() {
        with_ctx(|ctx| {
            let content = "My website is: https://www.foo-bar.baz";
            let parsed = run(ctx, "url", &["subst"], "pages", "url", 1, content, "").unwrap();
            assert!(!element(&parsed, "0").token_id.is_empty());
            assert_eq!(
                without_tokens(&parsed),
                [(
                    "0".to_string(),
                    substituted(
                        "https://www.foo-bar.baz",
                        "string",
                        "",
                        "https://www.foo-bar.baz"
                    )
                )]
            );
        });
    }

    #[test]
    fn token_id_depends_on_the_parsed_record_and_field() {
        with_ctx(|ctx| {
            let content = "My website is: https://www.foo-bar.baz";
            let token_id = |table: &str, field: &str, uid: i64, structure_path: &str| {
                let parsed = run(
                    ctx,
                    "url",
                    &["subst"],
                    table,
                    field,
                    uid,
                    content,
                    structure_path,
                )
                .unwrap();
                element(&parsed, "0").token_id.clone()
            };
            let token_ids = [
                token_id("pages", "url", 1, ""),
                token_id("pages", "url", 2, ""),
                token_id("pages", "description", 1, ""),
                token_id("tt_content", "url", 1, ""),
                token_id("pages", "url", 1, "sDEF/lDEF/url/vDEF/"),
            ];
            assert_eq!(php::unique(token_ids.to_vec()), token_ids);
            assert_eq!(token_ids[0], token_id("pages", "url", 1, ""));
        });
    }

    // TypoLinkSoftReferenceParserTest

    #[test]
    fn typolink_find_ref_returns_parsed_elements() {
        let element_key = "8695f308356bcca1acac2749152a44a9:0";
        let cases = [
            (
                "t3://page?uid=42",
                substituted("t3://page?uid=42", "db", "pages:42", "42"),
            ),
            ("42", substituted("42", "db", "pages:42", "42")),
            ("42,100", substituted("42,100", "db", "pages:42", "42")),
            (
                "www.example.com",
                substituted("www.example.com", "string", "", "http://www.example.com"),
            ),
            (
                "https://www.example.com",
                substituted(
                    "https://www.example.com",
                    "string",
                    "",
                    "https://www.example.com",
                ),
            ),
            (
                "mailto:test@example.com",
                substituted("mailto:test@example.com", "string", "", "test@example.com"),
            ),
            (
                "test@example.com",
                substituted("test@example.com", "string", "", "test@example.com"),
            ),
            (
                "tel:0123456789",
                substituted("tel:0123456789", "string", "", "0123456789"),
            ),
            (
                "Email: andrew@example.com",
                Element {
                    error: Some("Couldn't decide typolink mode.".to_string()),
                    ..matched("Email: andrew@example.com")
                },
            ),
        ];
        with_ctx(|ctx| {
            for (content, expected) in cases {
                let parsed = run(
                    ctx,
                    "typolink",
                    &[],
                    "tt_content",
                    "bodytext",
                    1,
                    content,
                    "",
                )
                .unwrap();
                let elements = without_tokens(&parsed);
                let found = elements.iter().find(|(id, _)| id == element_key);
                assert_eq!(
                    found.map(|(_, element)| element),
                    Some(&expected),
                    "{content}"
                );
            }
        });
    }

    #[test]
    fn typolink_find_ref_returns_parsed_elements_with_file() {
        let element_key = "8695f308356bcca1acac2749152a44a9:0";
        // The cases "t3://file?identifier=42" and "fileadmin/download.jpg" of upstream mock the
        // file storage, which this port does not look up (see below).
        with_ctx(|ctx| {
            for content in ["t3://file?uid=42", "file:42"] {
                let parsed = run(
                    ctx,
                    "typolink",
                    &[],
                    "tt_content",
                    "bodytext",
                    1,
                    content,
                    "",
                )
                .unwrap();
                let elements = without_tokens(&parsed);
                let found = elements.iter().find(|(id, _)| id == element_key);
                assert_eq!(
                    found.map(|(_, element)| element),
                    Some(&substituted(content, "db", "sys_file:42", "file:42")),
                    "{content}"
                );
            }
            let parameters: Vec<String> = Vec::new();
            let identifier = "t3://file?identifier=42";
            let error = parse_with_parameters(
                ctx,
                "typolink",
                &parameters,
                "tt_content",
                "bodytext",
                1,
                identifier,
                "",
            );
            assert!(matches!(error, Err(Error::Unsupported(_))));
        });
    }

    #[test]
    fn typolink_find_ref_returns_null_with_folder() {
        with_ctx(|ctx| {
            let content = "t3://folder?storage=1&amp;identifier=%2Ffoo%2Fbar%2Fbaz";
            assert_eq!(
                run(
                    ctx,
                    "typolink",
                    &[],
                    "tt_content",
                    "bodytext",
                    1,
                    content,
                    ""
                ),
                None
            );
        });
    }

    #[test]
    fn typolink_get_typolink_parts_throw_exception_with_phar_references() {
        with_ctx(|ctx| {
            for link in [
                "phar%3a//some-file.jpg",
                "phar%3a///path/some-file.jpg",
                "phar://some-file.jpg",
                "phar:///path/some-file.jpg",
            ] {
                let error =
                    parse(ctx, "typolink", "tt_content", "bodytext", 1, link, "").unwrap_err();
                assert_eq!(exception_class(&error), Some("RuntimeException"), "{link}");
                assert_eq!(error.code(), 1530030672, "{link}");
            }
        });
    }

    // TypoLinkTagSoftReferenceParserTest

    #[test]
    fn typolink_tag_find_ref_returns_parsed_elements() {
        let cases = [
            (
                r#"<p><a href="t3://page?uid=42">Click here</a></p>"#,
                substituted(r#"<a href="t3://page?uid=42">"#, "db", "pages:42", "42"),
                1,
            ),
            (
                r#"<p><a class="link-page" href="t3://page?uid=42" target="_top" title="Foo">Click here</a></p>"#,
                substituted(
                    r#"<a class="link-page" href="t3://page?uid=42" target="_top" title="Foo">"#,
                    "db",
                    "pages:42",
                    "42",
                ),
                1,
            ),
            (
                r#"<p><a class="link-page" href="t3://page?uid=42&L=13&type=123" target="_top" title="Foo">Click here</a></p>"#,
                substituted(
                    r#"<a class="link-page" href="t3://page?uid=42&L=13&type=123" target="_top" title="Foo">"#,
                    "db",
                    "pages:42",
                    "42",
                ),
                1,
            ),
            (
                r#"<p><a class="link-page" href="t3://page?uid=42&L=13&type=123#953" target="_top" title="Foo">Click here</a></p>"#,
                substituted(
                    r#"<a class="link-page" href="t3://page?uid=42&L=13&type=123#953" target="_top" title="Foo">"#,
                    "db",
                    "pages:42",
                    "42",
                ),
                2,
            ),
            (
                r#"<p><a class="link-page" href="www.example.com" target="_top" title="Foo">Click here</a></p>"#,
                substituted(
                    r#"<a class="link-page" href="www.example.com" target="_top" title="Foo">"#,
                    "string",
                    "",
                    "http://www.example.com",
                ),
                1,
            ),
            (
                r#"<p><a class="link-page" href="https://www.example.com" target="_top" title="Foo">Click here</a></p>"#,
                substituted(
                    r#"<a class="link-page" href="https://www.example.com" target="_top" title="Foo">"#,
                    "string",
                    "",
                    "https://www.example.com",
                ),
                1,
            ),
            (
                r#"<p><a href="mailto:test@example.com">Click here</a></p>"#,
                substituted(
                    r#"<a href="mailto:test@example.com">"#,
                    "string",
                    "",
                    "test@example.com",
                ),
                1,
            ),
            (
                r#"<p><a href="test@example.com">Click here</a></p>"#,
                substituted(
                    r#"<a href="test@example.com">"#,
                    "string",
                    "",
                    "test@example.com",
                ),
                1,
            ),
            (
                r#"<p><a href="tel:0123456789">Click here</a></p>"#,
                substituted(r#"<a href="tel:0123456789">"#, "string", "", "0123456789"),
                1,
            ),
            (
                r#"<p><a href="Email: hans@example.com">Click here</a></p>"#,
                substituted(r#"<a href="Email: hans@example.com">"#, "string", "", ""),
                1,
            ),
        ];
        with_ctx(|ctx| {
            for (content, expected, amount) in cases {
                let parsed = run(
                    ctx,
                    "typolink_tag",
                    &[],
                    "tt_content",
                    "bodytext",
                    1,
                    content,
                    "",
                )
                .unwrap();
                assert_eq!(parsed.elements.len(), amount, "{content}");
                let elements = without_tokens(&parsed);
                assert_eq!(
                    elements.iter().find(|(id, _)| id == "1").map(|(_, e)| e),
                    Some(&expected),
                    "{content}"
                );
            }
        });
    }

    #[test]
    fn typolink_tag_find_ref_keeps_link_scheme_outside_of_token() {
        let cases = [
            (
                r#"<p><a href="mailto:info@example.org">Click here</a></p>"#,
                r#"<p><a href="mailto:{softref:###TOKEN###}">Click here</a></p>"#,
            ),
            (
                r#"<p><a href="info@example.org">Click here</a></p>"#,
                r#"<p><a href="{softref:###TOKEN###}">Click here</a></p>"#,
            ),
            (
                r#"<p><a href="mailto:info@example.org?subject=Hello">Click here</a></p>"#,
                r#"<p><a href="mailto:{softref:###TOKEN###}?subject=Hello">Click here</a></p>"#,
            ),
            (
                r#"<p><a href="tel:0123456789">Click here</a></p>"#,
                r#"<p><a href="tel:{softref:###TOKEN###}">Click here</a></p>"#,
            ),
            (
                r#"<p><a href="t3://page?uid=42">Click here</a></p>"#,
                r#"<p><a href="t3://page?uid={softref:###TOKEN###}">Click here</a></p>"#,
            ),
            (
                r#"<p><a href="t3://page?uid=42&amp;L=1#top">Click here</a></p>"#,
                r#"<p><a href="t3://page?uid={softref:###TOKEN###}&amp;L=1#top">Click here</a></p>"#,
            ),
            (
                r#"<p><a href="t3://page?my-uid=5&amp;uid=42">Click here</a></p>"#,
                r#"<p><a href="t3://page?my-uid=5&amp;uid={softref:###TOKEN###}">Click here</a></p>"#,
            ),
            (
                r#"<p><a href="t3://page?uid=42&amp;my-uid=5">Click here</a></p>"#,
                r#"<p><a href="t3://page?uid={softref:###TOKEN###}&amp;my-uid=5">Click here</a></p>"#,
            ),
            (
                r#"<p><a href="https://example.org/foo">Click here</a></p>"#,
                r#"<p><a href="{softref:###TOKEN###}">Click here</a></p>"#,
            ),
        ];
        with_ctx(|ctx| {
            for (content, expected) in cases {
                let parsed = run(
                    ctx,
                    "typolink_tag",
                    &[],
                    "tt_content",
                    "bodytext",
                    1,
                    content,
                    "",
                )
                .unwrap();
                let token_id = &element(&parsed, "1").token_id;
                assert_eq!(
                    parsed.content,
                    Some(expected.replace("###TOKEN###", token_id)),
                    "{content}"
                );
            }
        });
    }

    #[test]
    fn typolink_tag_find_ref_tokenizes_page_uid_and_content_element_of_page_link_with_numeric_fragment()
     {
        with_ctx(|ctx| {
            let content = r#"<p><a href="t3://page?uid=42&amp;L=1#953">Click here</a></p>"#;
            let parsed = run(
                ctx,
                "typolink_tag",
                &[],
                "tt_content",
                "bodytext",
                1,
                content,
                "",
            )
            .unwrap();
            let page_token_id = element(&parsed, "1").token_id.clone();
            let (_, content_element) = parsed.elements.iter().find(|(id, _)| id != "1").unwrap();
            assert_eq!(content_element.record_ref, "tt_content:953");
            assert_eq!(
                parsed.content,
                Some(format!(
                    r#"<p><a href="t3://page?uid={{softref:{page_token_id}}}&amp;L=1#{{softref:{}}}">Click here</a></p>"#,
                    content_element.token_id
                ))
            );
        });
    }

    #[test]
    fn typolink_tag_find_ref_returns_parsed_elements_with_file() {
        with_ctx(|ctx| {
            let content = r#"<p><a href="t3://file?uid=42">Click here</a></p>"#;
            let parsed = run(
                ctx,
                "typolink_tag",
                &[],
                "tt_content",
                "bodytext",
                1,
                content,
                "",
            )
            .unwrap();
            assert_eq!(
                without_tokens(&parsed),
                [(
                    "1".to_string(),
                    substituted(
                        r#"<a href="t3://file?uid=42">"#,
                        "db",
                        "sys_file:42",
                        "t3://file?uid=42"
                    )
                )]
            );
        });
    }

    #[test]
    fn typolink_tag_find_ref_returns_null_with_folder() {
        with_ctx(|ctx| {
            for content in [
                r#"<p><a href="t3://folder?storage=1&amp;identifier=%2Ffoo%2Fbar%2Fbaz">Click here</a></p>"#,
                r#"<p><a class="link-page" href="t3://folder?storage=1&amp;identifier=%2Ffoo%2Fbar%2Fbaz" target="_top" title="Foo">Click here</a></p>"#,
            ] {
                assert_eq!(
                    run(
                        ctx,
                        "typolink_tag",
                        &[],
                        "tt_content",
                        "bodytext",
                        1,
                        content,
                        ""
                    ),
                    None
                );
            }
        });
    }

    // Functional TypolinkSoftReferenceParserRecordLinkTest, TypolinkSoftReferenceParserTest

    #[test]
    fn typolink_record_links_are_parsed() {
        let cases = [
            (
                1,
                "t3://record?identifier=news&uid=99",
                "tx_news_domain_model_news:99",
            ),
            (1, "t3://record?identifier=tx_other&uid=5", "tx_other:5"),
            (999, "t3://record?identifier=tx_other&uid=5", "tx_other:5"),
        ];
        with_ctx(|ctx| {
            for (uid, link, expected) in cases {
                let parsed = run(
                    ctx,
                    "typolink",
                    &[],
                    "tt_content",
                    "header_link",
                    uid,
                    link,
                    "",
                )
                .unwrap();
                assert_eq!(parsed.elements.len(), 1);
                assert_eq!(parsed.elements[0].1.subst_type, "db");
                assert_eq!(parsed.elements[0].1.record_ref, expected);
            }
        });
    }

    #[test]
    fn typolink_record_link_is_tokenized_without_further_typolink_parts() {
        with_ctx(|ctx| {
            let link = r#"t3://record?identifier=news&uid=99 _blank - "Title""#;
            let parsed = run(
                ctx,
                "typolink",
                &[],
                "tt_content",
                "header_link",
                1,
                link,
                "",
            )
            .unwrap();
            let element = &parsed.elements[0].1;
            assert_eq!(element.token_value, "t3://record?identifier=news&uid=99");
            assert_eq!(
                parsed
                    .content
                    .unwrap()
                    .replace(&token(&element.token_id), &element.token_value),
                "t3://record?identifier=news&uid=99 _blank - Title"
            );
        });
    }

    #[test]
    fn typolink_adds_error_for_links_no_handler_resolves() {
        with_ctx(|ctx| {
            let parsed = run(
                ctx,
                "typolink",
                &[],
                "tt_content",
                "bodytext",
                1,
                "customhandler:123",
                "",
            )
            .unwrap();
            let errors: Vec<&Element> = parsed
                .elements
                .iter()
                .map(|(_, element)| element)
                .filter(|element| element.error.is_some())
                .collect();
            assert_eq!(errors.len(), 1);
            assert_eq!(
                errors[0].error.as_deref(),
                Some("Couldn't decide typolink mode.")
            );
        });
    }

    // Functional TypolinkTagSoftReferenceParserRecordLinkTest, TypolinkTagSoftReferenceParserTest

    #[test]
    fn typolink_tag_record_links_are_parsed() {
        let cases = [
            (
                1,
                "t3://record?identifier=news&amp;uid=99",
                "tx_news_domain_model_news:99",
            ),
            (1, "t3://record?identifier=tx_other&amp;uid=5", "tx_other:5"),
            (
                999,
                "t3://record?identifier=tx_other&amp;uid=5",
                "tx_other:5",
            ),
        ];
        with_ctx(|ctx| {
            for (uid, href, expected) in cases {
                let content = format!(r#"<p><a href="{href}">Link</a></p>"#);
                let parsed = run(
                    ctx,
                    "typolink_tag",
                    &[],
                    "tt_content",
                    "bodytext",
                    uid,
                    &content,
                    "",
                )
                .unwrap();
                assert_eq!(parsed.elements.len(), 1);
                let element = &parsed.elements[0].1;
                assert_eq!(element.subst_type, "db");
                assert_eq!(element.record_ref, expected);
                assert_eq!(
                    element.token_value.replace("&amp;", "&"),
                    href.replace("&amp;", "&")
                );
                assert!(parsed.content.unwrap().contains(&token(&element.token_id)));
            }
        });
    }

    #[test]
    fn typolink_tag_several_record_links_are_parsed_individually() {
        with_ctx(|ctx| {
            let content = r#"<p><a href="t3://record?identifier=news&amp;uid=42">One</a><a href="t3://record?identifier=news&amp;uid=43">Two</a></p>"#;
            let parsed = run(
                ctx,
                "typolink_tag",
                &[],
                "tt_content",
                "bodytext",
                1,
                content,
                "",
            )
            .unwrap();
            let records: Vec<&str> = parsed
                .elements
                .iter()
                .map(|(_, element)| element.record_ref.as_str())
                .collect();
            assert_eq!(
                records,
                [
                    "tx_news_domain_model_news:42",
                    "tx_news_domain_model_news:43"
                ]
            );
        });
    }

    #[test]
    fn typolink_tag_skips_links_no_handler_resolves() {
        with_ctx(|ctx| {
            let content = r#"<p><a href="customhandler:123">Click here</a></p>"#;
            assert_eq!(
                run(
                    ctx,
                    "typolink_tag",
                    &[],
                    "tt_content",
                    "bodytext",
                    1,
                    content,
                    ""
                ),
                None
            );
        });
    }

    // Port specifics

    /// `ReferenceIndex::getRelations()` of `tt_content.bodytext` for the values recorded in
    /// `tests/fixtures/DataHandler-Security.json` (sys_refindex rows of tests 22 and 23).
    #[test]
    fn bodytext_soft_references_match_the_recorded_reference_index() {
        let cases = [
            (
                r#"<p><a href="https://typo3.org" target="_blank" rel="noreferrer" role="button">text</a></p>"#,
                ("string", "", "https://typo3.org"),
            ),
            (
                r#"<p><a href="t3://page?uid=1" target="_blank" rel="noreferrer" role="button">text</a></p>"#,
                ("db", "pages:1", "1"),
            ),
        ];
        with_ctx(|ctx| {
            for (bodytext, (subst_type, record_ref, token_value)) in cases {
                let mut content = bodytext.to_string();
                let mut rows = Vec::new();
                for (key, parameters) in parsers("typolink_tag,email[subst],url") {
                    let parameters: Vec<&str> = parameters.iter().map(String::as_str).collect();
                    let parsed = run(
                        ctx,
                        &key,
                        &parameters,
                        "tt_content",
                        "bodytext",
                        1,
                        &content,
                        "",
                    );
                    if let Some(parsed) = parsed {
                        for (id, element) in &parsed.elements {
                            if !element.subst_type.is_empty() {
                                rows.push((key.clone(), id.clone(), element.clone()));
                            }
                        }
                        if let Some(tokenized) = parsed.content {
                            content = tokenized;
                        }
                    }
                }
                assert_eq!(rows.len(), 1, "{bodytext}");
                let (key, id, element) = &rows[0];
                assert_eq!((key.as_str(), id.as_str()), ("typolink_tag", "1"));
                assert_eq!(
                    (
                        element.subst_type.as_str(),
                        element.record_ref.as_str(),
                        element.token_value.as_str()
                    ),
                    (subst_type, record_ref, token_value)
                );
            }
        });
    }

    #[test]
    fn typolink_link_lists_are_parsed_per_link() {
        with_ctx(|ctx| {
            let parsed = run(
                ctx,
                "typolink",
                &["linkList"],
                "tt_content",
                "image_link",
                1,
                "42,https://example.org",
                "",
            )
            .unwrap();
            assert_eq!(parsed.elements.len(), 2);
            assert_eq!(parsed.elements[0].1.record_ref, "pages:42");
            assert_eq!(parsed.elements[1].1.token_value, "https://example.org");
            assert!(parsed.elements[1].0.ends_with(":1"));
            let content = parsed.content.unwrap();
            assert_eq!(content.matches("{softref:").count(), 2);
            assert_eq!(content.matches(',').count(), 1);
        });
    }

    #[test]
    fn typolink_page_links_keep_type_and_anchor() {
        with_ctx(|ctx| {
            let parsed = run(
                ctx,
                "typolink",
                &[],
                "tt_content",
                "header_link",
                1,
                "t3://page?uid=42&type=3#953 _blank",
                "",
            )
            .unwrap();
            assert_eq!(parsed.elements.len(), 2);
            assert_eq!(parsed.elements[1].1.record_ref, "tt_content:953");
            let page_token = token(&parsed.elements[0].1.token_id);
            let anchor_token = token(&parsed.elements[1].1.token_id);
            assert_eq!(
                parsed.content,
                Some(format!("{page_token},3#{anchor_token} _blank"))
            );
        });
    }

    #[test]
    fn form_persistence_identifiers_are_parsed() {
        with_ctx(|ctx| {
            let parsed = run(
                ctx,
                "formPersistenceIdentifier",
                &[],
                "tt_content",
                "pi_flexform",
                1,
                "EXT:site/form.yaml",
                "",
            )
            .unwrap();
            assert_eq!(parsed.elements[0].1.subst_type, "string");
            let parsed = run(
                ctx,
                "formPersistenceIdentifier",
                &[],
                "tt_content",
                "pi_flexform",
                1,
                "12",
                "",
            )
            .unwrap();
            assert_eq!(parsed.elements[0].1.record_ref, "form_definition:12");
            let parsed = run(
                ctx,
                "formPersistenceIdentifier",
                &[],
                "tt_content",
                "pi_flexform",
                1,
                "file:42",
                "",
            )
            .unwrap();
            assert_eq!(parsed.elements[0].1.record_ref, "sys_file:42");
            assert_eq!(
                run(
                    ctx,
                    "formPersistenceIdentifier",
                    &[],
                    "tt_content",
                    "pi_flexform",
                    1,
                    "file:7",
                    ""
                ),
                None
            );
            let parameters: Vec<String> = Vec::new();
            let stored = "1:/form_definitions/contact.form.yaml";
            let error = parse_with_parameters(
                ctx,
                "formPersistenceIdentifier",
                &parameters,
                "tt_content",
                "pi_flexform",
                1,
                stored,
                "",
            );
            assert!(matches!(error, Err(Error::Unsupported(_))));
        });
    }

    #[test]
    fn unknown_parser_keys_do_not_match() {
        with_ctx(|ctx| {
            assert_eq!(
                run(
                    ctx,
                    "notify",
                    &[],
                    "tt_content",
                    "bodytext",
                    1,
                    "foo@bar.baz",
                    ""
                ),
                None
            );
        });
    }

    #[test]
    fn php_helpers_follow_php() {
        assert_eq!(
            parse_url("customhandler:123"),
            Some(UrlParts {
                host: Some("customhandler".into()),
                ..UrlParts::default()
            })
        );
        let parsed = parse_str(b"a[b][]=1&a[b][]=2&c.d=3&e[=4&f=%41+b");
        let expected =
            php::json_decode(r#"{"a": {"b": ["1", "2"]}, "c_d": "3", "e_": "4", "f": "A b"}"#)
                .unwrap();
        assert!(php::identical(&Value::Array(parsed), &expected));
        assert_eq!(
            htmlspecialchars_decode(b"a&amp;b&#039;&#x27;&lt;&apos;&#65;"),
            b"a&b''<&apos;&#65;"
        );
        assert_eq!(
            typolink_decode(r#"t3://page?uid=1 "_blank" - "a \"title\"" - rel"#)
                .values()
                .map(php::string)
                .collect::<Vec<_>>(),
            ["t3://page?uid=1", "_blank", "", "a \"title\"", "", "rel"]
        );
        let mut parts = Array::new();
        parts.insert("url", "x");
        parts.insert("title", "a \"b\"");
        assert_eq!(typolink_encode(&parts), r#"x - - "a \"b\"""#);
        assert!(filter_validate_email(b"foo-_2@bar.baz"));
        assert!(!filter_validate_email(b"abc.def@mail..com"));
        assert!(valid_email("test@example.com"));
        assert!(!valid_email(" hans@example.com"));
        assert!(!valid_email_like_typo3("Email:"));
    }

    fn valid_email_like_typo3(value: &str) -> bool {
        valid_email(
            parse_url(value)
                .and_then(|url| url.path)
                .as_deref()
                .unwrap_or_default(),
        )
    }
}
