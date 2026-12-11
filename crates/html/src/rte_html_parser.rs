//! `TYPO3\CMS\Core\Html\RteHtmlParser` (strict typing mode): the transformations of rich
//! text between the database and the editor.
//!
//! Upstream the parser is a shared service, so options it does not reset (`blockElementList`,
//! the attributes of `<p>`, the tags allowed outside of paragraphs and the recursion counter of
//! `TS_transform_db()`) carry over from one call to the next; an instance here behaves alike.

// Index loops mirror PHP's `foreach ($blocks as $k => $v)` over arrays modified in place.
#![allow(clippy::needless_range_loop)]

use std::rc::Rc;

use typo3_php::pcre::{preg_match, preg_replace};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::html_parser::HtmlParser;
use crate::link_service::{LinkService, UNKNOWN_LINK_HANDLER_EXCEPTION};
use crate::sanitizer::{SanitizerBuilderFactory, builder_of_class};
use crate::utility::{implode_attributes, in_list, trim_explode};
use crate::value::{self, empty, get, get_array, isset, string};

const LF: &[u8] = b"\n";

/// `BrokenLinkAnalysisEvent` listeners (linkvalidator): the reason a link is broken.
pub type BrokenLinkAnalysis = dyn Fn(&[u8], &Array) -> Result<Option<Vec<u8>>, Error>;

/// What `RteHtmlParser` reads besides the processing configuration.
#[derive(Clone)]
pub struct RteEnvironment {
    /// `Features::isFeatureEnabled('security.backend.htmlSanitizeRte')`.
    pub html_sanitize_rte: bool,
    pub sanitizers: SanitizerBuilderFactory,
    pub link_service: LinkService,
    pub broken_link_analysis: Option<Rc<BrokenLinkAnalysis>>,
}

fn list_of(items: &[&str]) -> Array {
    items.iter().map(|item| Value::from(*item)).collect()
}

/// `RteHtmlParser`.
pub struct RteHtmlParser {
    pub parser: HtmlParser,
    pub environment: RteEnvironment,
    block_element_list: Vec<u8>,
    proc_options: Array,
    ts_transform_db_safecounter: i64,
    get_keep_tags_cache: Vec<(Vec<u8>, Array)>,
    allowed_classes: Array,
    allowed_attributes_for_paragraph_tags: Array,
    allowed_tags_outside_of_paragraphs: Array,
}

const DEFAULT_ALLOWED_TAGS_LIST: &[u8] = b"b,i,u,a,img,br,div,center,pre,figure,figcaption,font,hr,sub,sup,p,strong,em,li,ul,ol,blockquote,strike,span,abbr,acronym,dfn,s,mark";

impl RteHtmlParser {
    pub fn new(environment: RteEnvironment) -> Self {
        Self {
            parser: HtmlParser::new(),
            environment,
            block_element_list: b"DIV,TABLE,BLOCKQUOTE,PRE,UL,OL,H1,H2,H3,H4,H5,H6,ADDRESS,DL,DD,HEADER,SECTION,FOOTER,NAV,ARTICLE,ASIDE,FIGURE,FIGCAPTION".to_vec(),
            proc_options: Array::new(),
            ts_transform_db_safecounter: 100,
            get_keep_tags_cache: Vec::new(),
            allowed_classes: Array::new(),
            allowed_attributes_for_paragraph_tags: list_of(&[
                "class", "align", "id", "title", "dir", "lang", "xml:lang", "itemscope", "itemtype",
                "itemprop",
            ]),
            allowed_tags_outside_of_paragraphs: list_of(&[
                "address", "article", "aside", "blockquote", "div", "footer", "figure", "figcaption",
                "header", "hr", "nav", "section",
            ]),
        }
    }

    /// A string parameter in strict mode.
    fn strict(value: Option<&Value>, function: &str) -> Result<Vec<u8>, Error> {
        value::string_parameter(value.unwrap_or(&Value::Null), function, true)
    }

    fn set_processing_configuration(&mut self, configuration: &Array) -> Result<(), Error> {
        self.proc_options = configuration.clone();
        self.get_keep_tags_cache.clear();
        let options = self.proc_options.clone();
        self.allowed_classes = if isset(get(&options, "allowedClasses.")) {
            value::to_array(get(&options, "allowedClasses.").expect("set"))
        } else {
            let classes = match get(&options, "allowedClasses") {
                None | Some(Value::Null) => Vec::new(),
                some => Self::strict(some, "trimExplode")?,
            };
            value::list(trim_explode(b",", &classes, true))
        };
        if !empty(get(&options, "blockElementList")) {
            let list: Vec<Vec<u8>> = if !isset(get(&options, "blockElementList.")) {
                trim_explode(
                    b",",
                    &Self::strict(get(&options, "blockElementList"), "trimExplode")?,
                    true,
                )
            } else {
                value::strings(&value::to_array(
                    get(&options, "blockElementList.").expect("set"),
                ))
            };
            self.block_element_list = list.join(&b',');
        }
        if isset(get(&options, "allowAttributes.")) {
            self.allowed_attributes_for_paragraph_tags =
                value::to_array(get(&options, "allowAttributes.").expect("set"));
        } else if !empty(get(&options, "allowAttributes")) {
            self.allowed_attributes_for_paragraph_tags = value::list(trim_explode(
                b",",
                &Self::strict(get(&options, "allowAttributes"), "strtolower")?.to_ascii_lowercase(),
                true,
            ));
        }
        if isset(get(&options, "allowTagsOutside")) {
            self.allowed_tags_outside_of_paragraphs = if !isset(get(&options, "allowTagsOutside."))
            {
                value::list(trim_explode(
                    b",",
                    &Self::strict(get(&options, "allowTagsOutside"), "strtolower")?
                        .to_ascii_lowercase(),
                    true,
                ))
            } else {
                value::to_array(get(&options, "allowTagsOutside.").expect("set"))
            };
        }
        Ok(())
    }

    /// `transformTextForRichTextEditor($value, $processingConfiguration)`.
    pub fn transform_text_for_rich_text_editor(
        &mut self,
        value: &[u8],
        configuration: &Array,
    ) -> Result<Vec<u8>, Error> {
        self.set_processing_configuration(configuration)?;
        let modes = self.resolve_applied_transformation_modes(true)?;
        let mut value = streamline_line_breaks_for_processing(value);
        value = self.run_html_parser_if_configured(&value, "entryHTMLparser_rte")?;
        for mode in modes {
            match mode.as_slice() {
                b"detectbrokenlinks" => value = self.mark_broken_links(&value)?,
                b"css_transform" => value = self.ts_transform_rte(&value)?,
                _ => {}
            }
        }
        value = self.run_html_parser_if_configured(&value, "exitHTMLparser_rte")?;
        Ok(streamline_line_breaks_after_processing(&value))
    }

    /// `transformTextForPersistence($value, $processingConfiguration)`.
    pub fn transform_text_for_persistence(
        &mut self,
        value: &[u8],
        configuration: &Array,
    ) -> Result<Vec<u8>, Error> {
        self.set_processing_configuration(configuration)?;
        let modes = self.resolve_applied_transformation_modes(false)?;
        let mut value = streamline_line_breaks_for_processing(value);
        value = self.run_html_parser_if_configured(&value, "entryHTMLparser_db")?;
        for mode in modes {
            match mode.as_slice() {
                b"detectbrokenlinks" => value = self.remove_broken_link_markers(&value)?,
                b"ts_links" => value = self.ts_links_db(&value)?,
                b"css_transform" => {
                    value = typo3_php::string::replace_all(&value, b"<p></p>", b"<p>&nbsp;</p>");
                    if let Ok(replaced) = preg_replace(
                        br"/<p>&nbsp;<\/p>$/",
                        b"<p>&nbsp;</p><p>&nbsp;</p>",
                        &value,
                        -1,
                    ) {
                        value = replaced;
                    }
                    value = self.ts_transform_db(&value)?;
                }
                _ => {}
            }
        }
        let sanitize_configuration = match get(&self.proc_options, "HTMLparser_db.") {
            None | Some(Value::Null) => Array::new(),
            Some(Value::Array(configuration)) => configuration.clone(),
            Some(other) => {
                return Err(Error::type_error(format!(
                    "RteHtmlParser::htmlSanitize(): Argument #2 ($configuration) must be of type array, {} given",
                    typo3_php::php::type_name(other)
                )));
            }
        };
        value = self.html_sanitize(&value, &sanitize_configuration)?;
        value = self.run_html_parser_if_configured(&value, "exitHTMLparser_db")?;
        Ok(streamline_line_breaks_after_processing(&value))
    }

    fn resolve_applied_transformation_modes(&self, rte: bool) -> Result<Vec<Vec<u8>>, Error> {
        let overrule = get(&self.proc_options, "overruleMode");
        let modes: Vec<Vec<u8>> = if !value::string_or_empty(overrule).is_empty() {
            trim_explode(b",", &Self::strict(overrule, "trimExplode")?, false)
        } else {
            vec![value::string_or_empty(get(&self.proc_options, "mode"))]
        };
        let mode_list = typo3_php::string::replace_all(
            &modes.join(&b','),
            b"default",
            b"detectbrokenlinks,css_transform,ts_links",
        );
        let mut unique: Vec<Vec<u8>> = Vec::new();
        for mode in trim_explode(b",", &mode_list, true) {
            if !unique.contains(&mode) {
                unique.push(mode);
            }
        }
        if rte {
            unique.reverse();
        }
        Ok(unique)
    }

    fn run_html_parser_if_configured(
        &self,
        content: &[u8],
        directive: &str,
    ) -> Result<Vec<u8>, Error> {
        if empty(get(&self.proc_options, directive)) {
            return Ok(content.to_vec());
        }
        let configuration = get_array(&self.proc_options, &format!("{directive}."))
            .cloned()
            .unwrap_or_default();
        let (keep_tags, keep_non_matched, hsc, additional) = self
            .parser
            .html_parser_config(&configuration, &Array::new())?;
        self.parser.html_cleaner(
            content,
            &keep_tags,
            &Value::String(keep_non_matched),
            hsc,
            &additional,
        )
    }

    /// `TS_links_db()`: links stored in the link service syntax.
    fn ts_links_db(&self, value: &[u8]) -> Result<Vec<u8>, Error> {
        crate::with_stack(|| self.ts_links_db_unguarded(value))
    }

    fn ts_links_db_unguarded(&self, value: &[u8]) -> Result<Vec<u8>, Error> {
        let mut blocks = self.parser.split_into_block(b"A", value, false);
        let mut link_information: Option<Array> = None;
        for k in 0..blocks.len() {
            if k % 2 == 0 {
                continue;
            }
            let (mut attributes, _) = self
                .parser
                .get_tag_attributes(&self.parser.get_first_tag(&blocks[k]), true);
            if !isset(get(&attributes, "href")) {
                continue;
            }
            let href = value::string_or_empty(get(&attributes, "href"));
            let link_service = &self.environment.link_service;
            let resolved = link_service.resolve(&href).and_then(|information| {
                link_information = Some(information.clone());
                link_service.as_string(&information)
            });
            match resolved {
                Ok(new_href) => attributes.insert("href", Value::String(new_href)),
                Err(Error::Exception { class, .. }) if class == UNKNOWN_LINK_HANDLER_EXCEPTION => {
                    if let Some(old) = link_information.as_ref().and_then(|info| get(info, "href"))
                        && !old.is_null()
                    {
                        attributes.insert("href", old.clone());
                    }
                }
                Err(error) => return Err(error),
            }
            let inner = self.ts_links_db(&self.parser.remove_first_and_last_tag(&blocks[k]))?;
            let mut out = b"<a ".to_vec();
            out.extend_from_slice(&implode_attributes(&attributes, true, true));
            out.push(b'>');
            out.extend_from_slice(&inner);
            out.extend_from_slice(b"</a>");
            blocks[k] = out;
        }
        Ok(blocks.concat())
    }

    /// `TS_transform_db()`.
    fn ts_transform_db(&mut self, value: &[u8]) -> Result<Vec<u8>, Error> {
        crate::with_stack(|| self.ts_transform_db_unguarded(value))
    }

    fn ts_transform_db_unguarded(&mut self, value: &[u8]) -> Result<Vec<u8>, Error> {
        self.ts_transform_db_safecounter -= 1;
        if self.ts_transform_db_safecounter < 0 {
            return Ok(value.to_vec());
        }
        let mut blocks: Vec<Option<Vec<u8>>> = self
            .parser
            .split_into_block(&self.block_element_list.clone(), value, false)
            .into_iter()
            .map(Some)
            .collect();
        while let Some(Some(last)) = blocks.last() {
            if !typo3_php::string::trim(last).is_empty() {
                break;
            }
            blocks.pop();
        }
        for k in 0..blocks.len() {
            let Some(block) = blocks[k].clone() else {
                continue;
            };
            if k % 2 == 1 {
                let tag = self.parser.get_first_tag(&block);
                let tag_name = self
                    .parser
                    .get_first_tag_name(&block, false)
                    .to_ascii_lowercase();
                match tag_name.as_slice() {
                    b"blockquote" | b"dd" | b"div" | b"header" | b"section" | b"footer"
                    | b"nav" | b"article" | b"aside" => {
                        let inner =
                            self.ts_transform_db(&self.parser.remove_first_and_last_tag(&block))?;
                        blocks[k] = Some(wrap(&tag, &inner, &tag_name));
                    }
                    b"pre" => {}
                    _ => {
                        let content = preg_replace(
                            b"/[\n]+/",
                            b" ",
                            &self.parser.remove_first_and_last_tag(&block),
                            -1,
                        )
                        .unwrap_or_default();
                        let content =
                            self.apply_tag_configuration(&normalize_self_closing_tags(&content))?;
                        blocks[k] = Some(wrap(&tag, &content, &tag_name));
                    }
                }
            } else if !typo3_php::string::trim(&block).is_empty() {
                let mut string = normalize_self_closing_tags(&block);
                string = preg_replace(
                    b"/[\n]+<(hr)(\\s[^>\\/]*)?[[:space:]]*\\/?>/",
                    b"<$1$2/>",
                    &string,
                    -1,
                )
                .unwrap_or_default();
                string = preg_replace(
                    b"/<(hr)(\\s[^>\\/]*)?[[:space:]]*\\/?>[\n]+/",
                    b"<$1$2/>",
                    &string,
                    -1,
                )
                .unwrap_or_default();
                string = preg_replace(b"/[\n]+/", b" ", &string, -1).unwrap_or_default();
                let keep_tags = self.get_keep_tags("db")?;
                let db = get_array(&self.proc_options, "HTMLparser_db.")
                    .cloned()
                    .unwrap_or_default();
                let keep_non_matched = get(&db, "keepNonMatchedTags")
                    .cloned()
                    .unwrap_or(Value::from(""));
                let hsc = value::int(get(&db, "htmlSpecialChars").unwrap_or(&Value::Int(0)));
                string = self.parser.html_cleaner(
                    &string,
                    &keep_tags,
                    &keep_non_matched,
                    hsc,
                    &Array::new(),
                )?;
                blocks[k] = Some(self.divide_into_lines(&string, 5)?.join());
            } else {
                blocks[k] = None;
            }
        }
        self.ts_transform_db_safecounter += 1;
        Ok(blocks.into_iter().flatten().collect::<Vec<_>>().join(LF))
    }

    /// `applyTagConfiguration()`: `HTMLparser_db.tags` applied inside blocks.
    fn apply_tag_configuration(&self, content: &[u8]) -> Result<Vec<u8>, Error> {
        let Some(tag_configuration) =
            get_array(&self.proc_options, "HTMLparser_db.").and_then(|db| get_array(db, "tags."))
        else {
            return Ok(content.to_vec());
        };
        let mut configuration = Array::new();
        configuration.insert("tags.", Value::Array(tag_configuration.clone()));
        let (tags, ..) = self
            .parser
            .html_parser_config(&configuration, &Array::new())?;
        let tags: Array = tags
            .iter()
            .filter(|(_, tag)| matches!(tag, Value::Array(_)))
            .map(|(key, tag)| (key.clone(), tag.clone()))
            .collect();
        if tags.is_empty() {
            return Ok(content.to_vec());
        }
        self.parser
            .html_cleaner(content, &tags, &Value::Int(1), 0, &Array::new())
    }

    /// `TS_transform_rte()`.
    fn ts_transform_rte(&mut self, value: &[u8]) -> Result<Vec<u8>, Error> {
        crate::with_stack(|| self.ts_transform_rte_unguarded(value))
    }

    fn ts_transform_rte_unguarded(&mut self, value: &[u8]) -> Result<Vec<u8>, Error> {
        let block_list = self.block_element_list.clone();
        let original = self.parser.split_into_block(&block_list, value, false);
        let count = original.len();
        let mut blocks: Vec<Option<Vec<u8>>> = original.into_iter().map(Some).collect();
        for k in 0..count {
            if k % 2 == 1 {
                let block = blocks[k].clone().unwrap_or_default();
                let tag = self.parser.get_first_tag(&block);
                let tag_name = self
                    .parser
                    .get_first_tag_name(&block, false)
                    .to_ascii_lowercase();
                if matches!(
                    tag_name.as_slice(),
                    b"blockquote"
                        | b"dd"
                        | b"div"
                        | b"header"
                        | b"section"
                        | b"footer"
                        | b"nav"
                        | b"article"
                        | b"aside"
                ) {
                    let inner =
                        self.ts_transform_rte(&self.parser.remove_first_and_last_tag(&block))?;
                    blocks[k] = Some(wrap(&tag, &inner, &tag_name));
                }
                if blocks.get(k + 1).is_none_or(Option::is_none) {
                    if k + 1 >= blocks.len() {
                        blocks.push(Some(Vec::new()));
                    } else {
                        blocks[k + 1] = Some(Vec::new());
                    }
                }
                let next = blocks[k + 1].clone().unwrap_or_default();
                blocks[k + 1] =
                    Some(preg_replace(b"/^[ ]*\n/", b"", &next, -1).unwrap_or_default());
            } else {
                let current = blocks[k].clone().unwrap_or_default();
                let next = blocks.get(k + 1).cloned().flatten();
                let next_first_tag_name = self
                    .parser
                    .get_first_tag_name(next.as_deref().unwrap_or_default(), false);
                let only_line_breaks =
                    matches!(preg_match(b"/^[ ]*\n+[ ]*$/", &current), Ok(Some(_)));
                let mut current = current;
                if in_list(&block_list, &next_first_tag_name) || next.is_none() {
                    current = if !only_line_breaks {
                        preg_replace(b"/(\n*)\n[ ]*$/", b"$1", &current, -1).unwrap_or_default()
                    } else {
                        preg_replace(b"/^[ ]*\n/", b"", &current, -1).unwrap_or_default()
                    };
                }
                if current.is_empty() && !only_line_breaks {
                    blocks[k] = None;
                } else {
                    blocks[k] = Some(self.set_div_tags(&current)?);
                }
            }
        }
        Ok(blocks.into_iter().flatten().collect::<Vec<_>>().join(LF))
    }

    /// `HTMLcleaner_db()`.
    fn html_cleaner_db(&mut self, content: &[u8]) -> Result<Vec<u8>, Error> {
        let keep_tags = self.get_keep_tags("db")?;
        self.parser
            .html_cleaner(content, &keep_tags, &Value::Bool(false), 0, &Array::new())
    }

    /// `getKeepTags($direction)`.
    fn get_keep_tags(&mut self, direction: &str) -> Result<Array, Error> {
        if let Some((_, cached)) = self
            .get_keep_tags_cache
            .iter()
            .find(|(cached, _)| cached == direction.as_bytes())
        {
            return Ok(cached.clone());
        }
        let options = self.proc_options.clone();
        let keep_tags_list: Vec<u8> = match get(&options, "allowTags.") {
            Some(Value::Array(list)) => value::strings(list).join(&b','),
            _ => match get(&options, "allowTags") {
                None | Some(Value::Null) => Vec::new(),
                some => some
                    .cloned()
                    .map(|v| value::string_parameter(&v, "strtolower", true))
                    .transpose()?
                    .unwrap_or_default(),
            },
        };
        let mut combined = DEFAULT_ALLOWED_TAGS_LIST.to_vec();
        combined.push(b',');
        combined.extend_from_slice(&keep_tags_list.to_ascii_lowercase());
        let mut keep_tags = Array::new();
        for (index, tag) in trim_explode(b",", &combined, true).into_iter().enumerate() {
            keep_tags.insert(value::key(&tag), Value::Int(index as i64));
        }
        let deny_tags: Vec<Value> = if !isset(get(&options, "denyTags.")) {
            let deny = match get(&options, "denyTags") {
                None | Some(Value::Null) => Vec::new(),
                some => Self::strict(some, "trimExplode")?,
            };
            trim_explode(b",", &deny, true)
                .into_iter()
                .map(Value::String)
                .collect()
        } else {
            match get(&options, "denyTags.") {
                Some(Value::Array(list)) => list.values().cloned().collect(),
                _ => {
                    return Err(Error::unsupported("denyTags. that is not an array"));
                }
            }
        };
        for deny in deny_tags {
            let key = match deny {
                Value::Int(i) => Key::Int(i),
                other => value::key(&string(&other)),
            };
            keep_tags.remove(&key);
        }
        match direction {
            "rte" => {
                let configuration = match get(&options, "HTMLparser_rte.") {
                    Some(Value::Array(configuration)) => configuration.clone(),
                    None | Some(Value::Null) => Array::new(),
                    Some(_) => {
                        return Err(Error::unsupported("HTMLparser_rte. that is not an array"));
                    }
                };
                keep_tags = self
                    .parser
                    .html_parser_config(&configuration, &keep_tags)?
                    .0;
            }
            _ => {
                if isset(keep_tags.get(&Key::from("span"))) {
                    let mut class = Array::new();
                    class.insert("removeIfFalse", Value::Int(1));
                    if !self.allowed_classes.is_empty() {
                        class.insert("list", Value::Array(self.allowed_classes.clone()));
                    }
                    let mut fix_attrib = Array::new();
                    fix_attrib.insert("class", Value::Array(class));
                    let mut span = Array::new();
                    span.insert(
                        "allowedAttribs",
                        "id,class,style,title,lang,xml:lang,dir,itemscope,itemtype,itemprop",
                    );
                    span.insert("fixAttrib", Value::Array(fix_attrib));
                    span.insert("rmTagIfNoAttrib", Value::Int(1));
                    keep_tags.insert("span", Value::Array(span));
                }
                let mut ts_config = match get(&options, "HTMLparser_db.") {
                    Some(Value::Array(configuration)) => configuration.clone(),
                    None | Some(Value::Null) => Array::new(),
                    Some(_) => {
                        return Err(Error::unsupported("HTMLparser_db. that is not an array"));
                    }
                };
                if empty(get(&ts_config, "globalNesting")) {
                    ts_config.insert(
                        "globalNesting",
                        "b,i,u,a,center,font,sub,sup,strong,em,strike,span",
                    );
                }
                if empty(get(&ts_config, "noAttrib")) {
                    ts_config.insert(
                        "noAttrib",
                        "b,i,u,br,center,hr,sub,sup,strong,em,li,ul,ol,blockquote,strike",
                    );
                }
                keep_tags = self.parser.html_parser_config(&ts_config, &keep_tags)?.0;
            }
        }
        self.get_keep_tags_cache
            .push((direction.as_bytes().to_vec(), keep_tags.clone()));
        Ok(keep_tags)
    }

    /// `divideIntoLines($value, $count, $returnArray)`.
    fn divide_into_lines(&mut self, value: &[u8], count: i64) -> Result<Lines, Error> {
        crate::with_stack(|| self.divide_into_lines_unguarded(value, count))
    }

    fn divide_into_lines_unguarded(&mut self, value: &[u8], count: i64) -> Result<Lines, Error> {
        let blocks = self.parser.split_into_block(b"p", value, true);
        if blocks.len() <= 1 || count <= 0 {
            return Ok(Lines::Content(sanitize_line_breaks_for_content_only(value)));
        }
        let mut blocks: Vec<Option<Vec<u8>>> = blocks.into_iter().map(Some).collect();
        for k in 0..blocks.len() {
            let block = blocks[k].clone().unwrap_or_default();
            if k % 2 == 1 {
                let inner = self.parser.remove_first_and_last_tag(&block);
                let mut line = match self.divide_into_lines(&inner, count - 1)? {
                    Lines::Lines(lines) => lines.into_iter().flatten().collect::<Vec<_>>().join(LF),
                    Lines::Content(content) => {
                        self.process_content_within_paragraph(&content, &block)?
                    }
                };
                let stripped = typo3_php::string::strip_tags(&line, None);
                if typo3_php::string::trim(&stripped) == b"&nbsp;"
                    && !matches!(
                        preg_match(
                            br"/\<(img|picture|source|audio|video|iframe|embed|object|svg|canvas)(\s[^>]*)?\/?>/si",
                            &line
                        ),
                        Ok(Some(_))
                    )
                    && !matches!(
                        preg_match(
                            br"/\<([^>]*)?( align| class| style| id| title| dir| lang| xml:lang)([^>]*)?>/si",
                            typo3_php::string::trim(&line)
                        ),
                        Ok(Some(_))
                    )
                {
                    line = Vec::new();
                }
                blocks[k] = Some(line);
            } else {
                let mut allowed = b"<".to_vec();
                allowed.extend_from_slice(
                    &value::strings(&self.allowed_tags_outside_of_paragraphs).join(&b"><"[..]),
                );
                allowed.push(b'>');
                let stripped = typo3_php::string::strip_tags(&block, Some(&allowed));
                let line =
                    sanitize_line_breaks_for_content_only(typo3_php::string::trim(&stripped));
                if line.is_empty() {
                    blocks[k] = None;
                } else {
                    let text = typo3_php::string::strip_tags(&line, None);
                    let mut wrapped = b"<p>".to_vec();
                    wrapped.extend_from_slice(&text);
                    wrapped.extend_from_slice(b"</p>");
                    blocks[k] = Some(typo3_php::string::replace_all(&line, &text, &wrapped));
                }
            }
        }
        Ok(Lines::Lines(blocks))
    }

    /// `processContentWithinParagraph($content, $fullContentWithTag)`.
    fn process_content_within_paragraph(
        &mut self,
        content: &[u8],
        full: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let content = self.html_cleaner_db(content)?;
        let first_tag = self.parser.get_first_tag(full);
        let mut attributes = Array::new();
        if !self.allowed_attributes_for_paragraph_tags.is_empty() {
            let (all, _) = self.parser.get_tag_attributes(&first_tag, false);
            let mut allowed: Vec<Key> = Vec::new();
            for name in self.allowed_attributes_for_paragraph_tags.values() {
                match name {
                    Value::Int(i) => allowed.push(Key::Int(*i)),
                    Value::String(s) => allowed.push(value::key(s)),
                    _ => {}
                }
            }
            attributes = all
                .iter()
                .filter(|(key, _)| allowed.contains(key))
                .map(|(key, v)| (key.clone(), v.clone()))
                .collect();
            if let Some(class) = get(&attributes, "class").cloned()
                && !class.is_null()
            {
                let class = string(&class);
                if !typo3_php::string::trim(&class).is_empty()
                    && !self.allowed_classes.is_empty()
                    && !self
                        .allowed_classes
                        .values()
                        .any(|allowed| value::identical(allowed, &Value::String(class.clone())))
                {
                    let allowed_strings = value::strings(&self.allowed_classes);
                    let classes: Vec<Vec<u8>> = trim_explode(b" ", &class, true)
                        .into_iter()
                        .filter(|candidate| allowed_strings.contains(candidate))
                        .collect();
                    if !classes.is_empty() {
                        attributes.insert("class", Value::String(classes.join(&b' ')));
                    } else {
                        attributes.remove(&Key::from("class"));
                    }
                }
            }
        }
        let content = typo3_php::string::replace_all(&content, LF, b"");
        let mut inner = b"p ".to_vec();
        inner.extend_from_slice(&self.parser.compile_tag_attribs(&attributes, &Array::new()));
        let end = inner.len()
            - inner
                .iter()
                .rev()
                .take_while(|c| typo3_php::string::TRIM_CHARACTERS.contains(c))
                .count();
        let mut out = b"<".to_vec();
        out.extend_from_slice(&inner[..end]);
        out.push(b'>');
        out.extend_from_slice(&content);
        out.extend_from_slice(b"</p>");
        Ok(out)
    }

    /// `setDivTags($value)`.
    fn set_div_tags(&mut self, value: &[u8]) -> Result<Vec<u8>, Error> {
        let keep_tags = self.get_keep_tags("rte")?;
        let mut parts = self.divide_into_lines_outside_of_paragraphs(value);
        for part in parts.iter_mut() {
            if typo3_php::string::trim(part).is_empty() {
                *part = b"&nbsp;".to_vec();
            } else {
                let cleaned = self.parser.html_cleaner(
                    part,
                    &keep_tags,
                    &Value::from("protect"),
                    0,
                    &Array::new(),
                )?;
                *part = typo3_php::string::replace_all(&cleaned, b"&amp;nbsp;", b"&nbsp;");
            }
            let first = self
                .parser
                .get_first_tag_name(part, false)
                .to_ascii_lowercase();
            let outside = self
                .allowed_tags_outside_of_paragraphs
                .values()
                .any(|tag| value::identical(tag, &Value::String(first.clone())));
            let hr = matches!(
                preg_match(br"/<(hr)(\s[^>\/]*)?[[:space:]]*\/?>/i", &first),
                Ok(Some(_))
            );
            if !outside && !hr {
                let test = typo3_php::string::trim(part).to_ascii_lowercase();
                let div = test.starts_with(b"<div") && test.ends_with(b"</div>");
                let p = test.starts_with(b"<p") && test.ends_with(b"</p>");
                if !div && !p {
                    let mut wrapped = b"<p>".to_vec();
                    wrapped.extend_from_slice(part);
                    wrapped.extend_from_slice(b"</p>");
                    *part = wrapped;
                }
            }
        }
        Ok(parts.join(LF))
    }

    /// `divideIntoLinesOutsideOfParagraphs($value)`.
    fn divide_into_lines_outside_of_paragraphs(&self, value: &[u8]) -> Vec<Vec<u8>> {
        let mut lines: Vec<Vec<u8>> = vec![Vec::new()];
        for (key, part) in self
            .parser
            .split_into_block(b"p,div", value, false)
            .into_iter()
            .enumerate()
        {
            if key % 2 == 1 {
                lines.last_mut().expect("one line").extend_from_slice(&part);
            } else {
                let mut part_lines = part.split(|c| *c == b'\n');
                if let Some(first) = part_lines.next() {
                    lines.last_mut().expect("one line").extend_from_slice(first);
                }
                lines.extend(part_lines.map(<[u8]>::to_vec));
            }
        }
        lines
    }

    /// `markBrokenLinks()`: `data-rte-error` on links the listeners or the link service report.
    fn mark_broken_links(&self, content: &[u8]) -> Result<Vec<u8>, Error> {
        crate::with_stack(|| self.mark_broken_links_unguarded(content))
    }

    fn mark_broken_links_unguarded(&self, content: &[u8]) -> Result<Vec<u8>, Error> {
        let mut blocks = self.parser.split_into_block(b"A", content, false);
        for position in 0..blocks.len() {
            if position % 2 == 0 {
                continue;
            }
            let (mut attributes, _) = self
                .parser
                .get_tag_attributes(&self.parser.get_first_tag(&blocks[position]), true);
            if empty(get(&attributes, "href")) {
                continue;
            }
            let href = string(get(&attributes, "href").expect("set"));
            match self.environment.link_service.resolve(&href) {
                Ok(information) => {
                    if let Some(analysis) = &self.environment.broken_link_analysis {
                        let kind = value::string_or_empty(get(&information, "type"));
                        if let Some(reason) = analysis(&kind, &information)? {
                            attributes.insert("data-rte-error", Value::String(reason));
                        }
                    }
                }
                Err(Error::Exception { class, message, .. })
                    if class == UNKNOWN_LINK_HANDLER_EXCEPTION =>
                {
                    attributes.insert("data-rte-error", Value::String(message.into_bytes()));
                }
                Err(Error::Exception { class, .. })
                    if class
                        == "TYPO3\\CMS\\Core\\Resource\\Exception\\InsufficientFolderAccessPermissionsException" =>
                    {}
                Err(error) => return Err(error),
            }
            let inner =
                self.mark_broken_links(&self.parser.remove_first_and_last_tag(&blocks[position]))?;
            let mut out = b"<a ".to_vec();
            out.extend_from_slice(&implode_attributes(&attributes, true, true));
            out.push(b'>');
            out.extend_from_slice(&inner);
            out.extend_from_slice(b"</a>");
            blocks[position] = out;
        }
        Ok(blocks.concat())
    }

    /// `removeBrokenLinkMarkers()`.
    fn remove_broken_link_markers(&self, content: &[u8]) -> Result<Vec<u8>, Error> {
        crate::with_stack(|| self.remove_broken_link_markers_unguarded(content))
    }

    fn remove_broken_link_markers_unguarded(&self, content: &[u8]) -> Result<Vec<u8>, Error> {
        let mut blocks = self.parser.split_into_block(b"A", content, false);
        for position in 0..blocks.len() {
            if position % 2 == 0 {
                continue;
            }
            let (mut attributes, _) = self
                .parser
                .get_tag_attributes(&self.parser.get_first_tag(&blocks[position]), true);
            if empty(get(&attributes, "href")) {
                continue;
            }
            attributes.remove(&Key::from("data-rte-error"));
            if let Some(style) = get(&attributes, "style").cloned()
                && !style.is_null()
            {
                let replaced = typo3_php::string::replace_all(
                    &string(&style),
                    b"background-color: yellow; border:2px red solid; color: black;",
                    b"",
                );
                let trimmed = typo3_php::string::trim(&replaced).to_vec();
                if Value::String(trimmed.clone()).to_bool() {
                    attributes.insert("style", Value::String(trimmed));
                } else {
                    attributes.remove(&Key::from("style"));
                }
            }
            let inner = self.remove_broken_link_markers(
                &self.parser.remove_first_and_last_tag(&blocks[position]),
            )?;
            let mut out = b"<a ".to_vec();
            out.extend_from_slice(&implode_attributes(&attributes, true, true));
            out.push(b'>');
            out.extend_from_slice(&inner);
            out.extend_from_slice(b"</a>");
            blocks[position] = out;
        }
        Ok(blocks.concat())
    }

    /// `htmlSanitize($content, $configuration)`.
    fn html_sanitize(&self, content: &[u8], configuration: &Array) -> Result<Vec<u8>, Error> {
        let disabled = configuration.get(&Key::from("htmlSanitize")).is_some()
            && empty(get(configuration, "htmlSanitize"));
        if disabled || !self.environment.html_sanitize_rte {
            return Ok(content.to_vec());
        }
        let build = match get_array(configuration, "htmlSanitize.")
            .and_then(|options| get(options, "build"))
        {
            Some(build) if !build.is_null() => build.clone(),
            _ => Value::from("default"),
        };
        let Value::String(build) = build else {
            return Err(Error::type_error(
                "class_exists(): Argument #1 ($class) must be of type string",
            ));
        };
        let build = String::from_utf8_lossy(&build).into_owned();
        let builder = match builder_of_class(&build, &self.environment.sanitizers.context) {
            Some(builder) => builder,
            None => {
                let known_preset = self
                    .environment
                    .sanitizers
                    .presets
                    .iter()
                    .any(|(name, _)| *name == build);
                if !known_preset && build.contains('\\') {
                    return Err(Error::unsupported(format!(
                        "HTML sanitizer builder class {build}"
                    )));
                }
                self.environment.sanitizers.build(&build)?
            }
        };
        let sanitizer = builder.build()?;
        Ok(sanitizer.sanitize(content, Some("TYPO3\\CMS\\Core\\Html\\RteHtmlParser"))?)
    }
}

/// The lines of `divideIntoLines()`: an array with holes, or the content without paragraphs.
enum Lines {
    Lines(Vec<Option<Vec<u8>>>),
    Content(Vec<u8>),
}

impl Lines {
    fn join(self) -> Vec<u8> {
        match self {
            Lines::Lines(lines) => lines.into_iter().flatten().collect::<Vec<_>>().join(LF),
            Lines::Content(content) => content,
        }
    }
}

fn wrap(tag: &[u8], content: &[u8], tag_name: &[u8]) -> Vec<u8> {
    let mut out = tag.to_vec();
    out.extend_from_slice(content);
    out.extend_from_slice(b"</");
    out.extend_from_slice(tag_name);
    out.push(b'>');
    out
}

/// `normalizeSelfClosingTags()`.
fn normalize_self_closing_tags(content: &[u8]) -> Vec<u8> {
    preg_replace(b"#<([a-z]+)/>#", b"<$1 />", content, -1).unwrap_or_default()
}

/// `sanitizeLineBreaksForContentOnly()`.
fn sanitize_line_breaks_for_content_only(content: &[u8]) -> Vec<u8> {
    let mut content = preg_replace(
        br"/<(hr)(\s[^>\/]*)?[[:space:]]*\/?>/i",
        b"\n<$1$2/>\n",
        content,
        -1,
    )
    .unwrap_or_else(|_| content.to_vec());
    content = typo3_php::string::replace_all(&content, b"\n\n", b"\n");
    preg_replace(b"/(^\n)|(\n$)/i", b"", &content, -1).unwrap_or(content)
}

/// `streamlineLineBreaksForProcessing()`.
fn streamline_line_breaks_for_processing(content: &[u8]) -> Vec<u8> {
    typo3_php::string::replace_all(content, b"\r", b"")
}

/// `streamlineLineBreaksAfterProcessing()`.
fn streamline_line_breaks_after_processing(content: &[u8]) -> Vec<u8> {
    typo3_php::string::replace_all(
        &streamline_line_breaks_for_processing(content),
        b"\n",
        b"\r\n",
    )
}
