//! `parseFunc()` with `externalBlocks`, `tags`, `makelinks`, `short`, `plainTextStdWrap`,
//! `nonTypoTagStdWrap`, `allowTags`/`denyTags` and `htmlSanitize`.

use indexmap::IndexMap;
use typo3_html::HtmlParser;
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::php::preg::Regex;
use crate::renderer::{ContentObjectRenderer, conf_array, conf_string, conf_truthy};
use crate::{Error, Value};

const URL_OPENING_BRACKETS: &str = "([{";
const URL_TRAILING_PUNCTUATION: &str = ".,;:!?\"'";

fn bytes_to_string(bytes: Vec<u8>) -> Result<String, Error> {
    String::from_utf8(bytes).map_err(|_| Error::NotUtf8)
}

/// `preg_replace('/^[ ]*\r?\n/', '', $s)`.
fn strip_leading_newline(s: &str) -> String {
    let trimmed = s.trim_start_matches(' ');
    if let Some(rest) = trimmed.strip_prefix("\r\n") {
        return rest.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix('\n') {
        return rest.to_string();
    }
    s.to_string()
}

/// `preg_replace('/\r?\n[ ]*$/', '', $s)`.
fn strip_trailing_newline(s: &str) -> String {
    let trimmed = s.trim_end_matches(' ');
    if let Some(rest) = trimmed.strip_suffix("\r\n") {
        return rest.to_string();
    }
    if let Some(rest) = trimmed.strip_suffix('\n') {
        return rest.to_string();
    }
    s.to_string()
}

/// `strcspn($s, $reject)` on bytes.
fn strcspn(s: &[u8], reject: &[u8]) -> usize {
    s.iter().take_while(|b| !reject.contains(b)).count()
}

impl ContentObjectRenderer<'_> {
    /// `parseFunc($theValue, $conf, $ref)`.
    pub fn parse_func(
        &mut self,
        value: &str,
        conf: Option<&TypoScriptArray>,
        reference: Option<&str>,
    ) -> Result<String, Error> {
        let mut conf = conf.cloned();
        if let Some(reference) = reference.filter(|r| !r.is_empty() && *r != "0") {
            let (_, merged) = self.merge_ts_ref(reference, &conf.clone().unwrap_or_default());
            conf = Some(merged);
        }
        let Some(mut conf) = conf.filter(|c| !c.is_empty()) else {
            return Err(Error::exception(
                1641989097,
                "Invoked ContentObjectRenderer::parseFunc without any configuration",
            ));
        };
        let sanitize = match conf.get("htmlSanitize") {
            None => true,
            Some(value) => crate::renderer::ts_value(value).truthy(),
        };
        conf.insert(
            "htmlSanitize".into(),
            ArrayValue::Value(if sanitize { "1" } else { "" }.into()),
        );
        let sanitize_conf = conf_array(&conf, "htmlSanitize.")
            .cloned()
            .unwrap_or_default();
        if conf_string(&conf, "externalBlocks").is_empty() {
            let result = self.parse_func_internal(value, &conf)?;
            return if sanitize {
                self.html_sanitize(&result, &sanitize_conf)
            } else {
                Ok(result)
            };
        }
        let tags = crate::php::strtolower(
            &typo3_core::php::trim_explode(",", &conf_string(&conf, "externalBlocks"), false)
                .join(","),
        );
        let parser = HtmlParser::new();
        let mut parts: Vec<String> = parser
            .split_into_block(tags.as_bytes(), value.as_bytes(), false)
            .into_iter()
            .map(bytes_to_string)
            .collect::<Result<_, _>>()?;
        let blocks = conf_array(&conf, "externalBlocks.")
            .cloned()
            .unwrap_or_default();
        let block_conf = |part: &str| -> Result<TypoScriptArray, Error> {
            let name = crate::php::strtolower(&bytes_to_string(
                parser.get_first_tag_name(part.as_bytes(), false),
            )?);
            Ok(conf_array(&blocks, &format!("{name}."))
                .cloned()
                .unwrap_or_default())
        };
        for k in 0..parts.len() {
            if k % 2 == 1 {
                let cfg = block_conf(&parts[k])?;
                if cfg.is_empty() {
                    continue;
                }
                if conf_truthy(&cfg, "stripNLprev") || conf_truthy(&cfg, "stripNL") {
                    parts[k - 1] = strip_trailing_newline(&parts[k - 1]);
                }
                if conf_truthy(&cfg, "stripNLnext") || conf_truthy(&cfg, "stripNL") {
                    if parts.len() <= k + 1 {
                        parts.push(String::new());
                    }
                    parts[k + 1] = strip_leading_newline(&parts[k + 1]);
                }
            }
        }
        for k in 0..parts.len() {
            if k % 2 == 1 {
                let mut tag = bytes_to_string(parser.get_first_tag(parts[k].as_bytes()))?;
                let mut tag_name = crate::php::strtolower(&bytes_to_string(
                    parser.get_first_tag_name(parts[k].as_bytes(), false),
                )?);
                let cfg = block_conf(&parts[k])?;
                if cfg.is_empty() {
                    continue;
                }
                if conf_truthy(&cfg, "callRecursive") {
                    let inner =
                        bytes_to_string(parser.remove_first_and_last_tag(parts[k].as_bytes()))?;
                    parts[k] = self.parse_func(&inner, Some(&conf), None)?;
                    let recursive = conf_array(&cfg, "callRecursive.")
                        .cloned()
                        .unwrap_or_default();
                    if !conf_truthy(&recursive, "dontWrapSelf") {
                        if conf_truthy(&recursive, "alternativeWrap") {
                            parts[k] = self
                                .wrap(
                                    Value::from(parts[k].as_str()),
                                    &crate::renderer::conf_value(&recursive, "alternativeWrap"),
                                    "|",
                                )?
                                .to_php_string();
                        } else {
                            if let Some(tag_wrap) = conf_array(&recursive, "tagStdWrap.") {
                                tag = self
                                    .std_wrap_internal(tag, Some(tag_wrap))?
                                    .unwrap_or_default();
                                tag_name = crate::php::strtolower(&bytes_to_string(
                                    parser.get_first_tag_name(tag.as_bytes(), false),
                                )?);
                            }
                            parts[k] = format!("{tag}{}</{tag_name}>", parts[k]);
                        }
                    }
                } else if conf_truthy(&cfg, "HTMLtableCells") {
                    parts[k] = self.html_table_cells(&parser, &parts[k], &cfg, &conf)?;
                }
                if let Some(std_wrap) = conf_array(&cfg, "stdWrap.") {
                    parts[k] = self
                        .std_wrap_internal(parts[k].clone(), Some(std_wrap))?
                        .unwrap_or_default();
                }
            } else {
                parts[k] = self.parse_func_internal(&parts[k], &conf)?;
            }
        }
        let result = parts.concat();
        if sanitize {
            return self.html_sanitize(&result, &sanitize_conf);
        }
        Ok(result)
    }

    /// The `HTMLtableCells` part of `parseFunc()`.
    fn html_table_cells(
        &mut self,
        parser: &HtmlParser,
        block: &str,
        cfg: &TypoScriptArray,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        let cells = conf_array(cfg, "HTMLtableCells.")
            .cloned()
            .unwrap_or_default();
        let default = conf_array(&cells, "default.").cloned().unwrap_or_default();
        let mut rows: Vec<String> = parser
            .split_into_block(b"tr", block.as_bytes(), false)
            .into_iter()
            .map(bytes_to_string)
            .collect::<Result<_, _>>()?;
        for row in rows.iter_mut().skip(1).step_by(2) {
            let mut columns: Vec<String> = parser
                .split_into_block(b"td,th", row.as_bytes(), false)
                .into_iter()
                .map(bytes_to_string)
                .collect::<Result<_, _>>()?;
            let mut count = 0;
            for (index, column) in columns.iter_mut().enumerate() {
                if index % 2 == 0 {
                    continue;
                }
                count += 1;
                let mut tag = bytes_to_string(parser.get_first_tag(column.as_bytes()))?;
                let tag_name = crate::php::strtolower(&bytes_to_string(
                    parser.get_first_tag_name(column.as_bytes(), false),
                )?);
                let mut content =
                    bytes_to_string(parser.remove_first_and_last_tag(column.as_bytes()))?;
                let cell = conf_array(&cells, &format!("{count}."))
                    .cloned()
                    .unwrap_or_default();
                let recursive = conf_truthy(&cell, "callRecursive")
                    || (!cell.contains_key("callRecursive")
                        && conf_truthy(&default, "callRecursive"));
                if recursive {
                    if conf_truthy(&cells, "addChr10BetweenParagraphs") {
                        content = content.replace("</p><p>", "</p>\n<p>");
                    }
                    content = self.parse_func(&content, Some(conf), None)?;
                }
                let tag_wrap = conf_array(&cell, "tagStdWrap.")
                    .or_else(|| conf_array(&default, "tagStdWrap."))
                    .cloned();
                if let Some(tag_wrap) = tag_wrap {
                    tag = self
                        .std_wrap_internal(tag, Some(&tag_wrap))?
                        .unwrap_or_default();
                }
                let std_wrap = conf_array(&cell, "stdWrap.")
                    .or_else(|| conf_array(&default, "stdWrap."))
                    .cloned();
                if let Some(std_wrap) = std_wrap {
                    content = self
                        .std_wrap_internal(content, Some(&std_wrap))?
                        .unwrap_or_default();
                }
                *column = format!("{tag}{content}</{tag_name}>");
            }
            *row = columns.concat();
        }
        Ok(rows.concat())
    }

    /// `parseFuncInternal()`.
    fn parse_func_internal(
        &mut self,
        value: &str,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        if let Some(condition) = conf_array(conf, "if.").filter(|c| !c.is_empty())
            && !self.check_if(condition)?
        {
            return Ok(value.to_string());
        }
        let bytes = value.as_bytes();
        let total = bytes.len();
        let mut inside = false;
        let mut pointer = 0usize;
        let mut current_tag: Option<(String, Option<String>)> = None;
        let mut strip_nl = false;
        let mut accum: IndexMap<i64, String> = IndexMap::new();
        let mut accum_p: i64 = 0;
        let list = |key: &str| -> Vec<String> {
            let list: Vec<String> = typo3_core::php::trim_explode(
                ",",
                &crate::php::strtolower(&conf_string(conf, key)),
                true,
            )
            .into_iter()
            .map(str::to_string)
            .collect();
            if list.iter().any(|tag| tag == "*") {
                vec!["*".to_string()]
            } else {
                list
            }
        };
        let allow_tags = list("allowTags");
        let deny_tags = list("denyTags");
        let tags_conf = conf_array(conf, "tags.").cloned();
        loop {
            let len;
            if !inside {
                len = match &current_tag {
                    None => {
                        let mut len_p = 0usize;
                        let mut c = 100;
                        loop {
                            let start = (pointer + len_p).min(total);
                            let l = strcspn(&bytes[start..], b"<");
                            len_p += l + 1;
                            let end_char = bytes
                                .get(pointer + len_p)
                                .map_or(0, |b| b.to_ascii_lowercase());
                            c -= 1;
                            if !(c > 0
                                && end_char != 0
                                && !end_char.is_ascii_lowercase()
                                && end_char != b'/')
                            {
                                break;
                            }
                        }
                        len_p - 1
                    }
                    Some((tag, _)) => content_length_of_current_tag(value, pointer, tag),
                };
                let end = (pointer + len).min(total);
                let mut data =
                    String::from_utf8_lossy(&bytes[pointer.min(total)..end]).into_owned();
                if strip_nl {
                    data = strip_leading_newline(&data);
                }
                if current_tag.is_none() {
                    if let Some(short) = conf_array(conf, "short.") {
                        let mut words: Vec<(&String, &ArrayValue)> = short.iter().collect();
                        words.sort_by(|a, b| crate::php::compare_strings(b.0, a.0));
                        for (key, value) in words {
                            if let ArrayValue::Value(value) = value {
                                data = data.replace(key.as_str(), value);
                            }
                        }
                    }
                    if let Some(plain) = conf_array(conf, "plainTextStdWrap.") {
                        data = self
                            .std_wrap_internal(data, Some(plain))?
                            .unwrap_or_default();
                    }
                    if conf_truthy(conf, "userFunc") {
                        let name = conf_string(conf, "userFunc");
                        let function_conf =
                            conf_array(conf, "userFunc.").cloned().unwrap_or_default();
                        data = self
                            .call_user_function(&name, &function_conf, Value::from(data))?
                            .to_php_string();
                    }
                }
                if data.contains('<')
                    && let Some(tags) = &tags_conf
                {
                    for tag in tags.keys() {
                        let pattern = format!("#<{tag}[\\s/>]#");
                        if Regex::new(&pattern).is_some_and(|regex| regex.is_match(&data)) {
                            data = self.parse_func_internal(&data, conf)?;
                            break;
                        }
                    }
                }
                if current_tag.is_none() && conf_truthy(conf, "makelinks") {
                    let makelinks = conf_array(conf, "makelinks.").cloned().unwrap_or_default();
                    data = self.http_makelinks(
                        &data,
                        &conf_array(&makelinks, "http.").cloned().unwrap_or_default(),
                    )?;
                    data = self.mailto_makelinks(
                        &data,
                        &conf_array(&makelinks, "mailto.")
                            .cloned()
                            .unwrap_or_default(),
                    )?;
                }
                accum.entry(accum_p).or_default().push_str(&data);
                inside = true;
            } else {
                len = strcspn(&bytes[pointer..], b">") + 1;
                let end = (pointer + len).min(total);
                let data = String::from_utf8_lossy(&bytes[pointer..end]).into_owned();
                let tag_content = if data.ends_with("/>") && !data.starts_with("<link ") {
                    crate::php::substr(&data, 1, Some(data.len().saturating_sub(3))).to_string()
                } else {
                    crate::php::substr(&data, 1, Some(data.len().saturating_sub(2))).to_string()
                };
                let trimmed = typo3_core::php::trim(&tag_content);
                let (name, rest) = match trimmed.find(['\t', '\n', '\x0c', ' ']) {
                    Some(position) => (
                        trimmed[..position].to_string(),
                        Some(trimmed[position + 1..].to_string()),
                    ),
                    None => (trimmed.to_string(), None),
                };
                let mut name = crate::php::strtolower(&name);
                let mut out = false;
                if let Some(stripped) = name.strip_prefix('/') {
                    name = stripped.to_string();
                    out = true;
                }
                let configured = tags_conf
                    .as_ref()
                    .is_some_and(|tags| conf_truthy(tags, &name));
                if configured {
                    let tags = tags_conf.as_ref().expect("checked");
                    let mut treated = false;
                    strip_nl = false;
                    if current_tag.is_none() && !out {
                        current_tag = Some((name.clone(), rest.clone()));
                        accum_p += 1;
                        treated = true;
                        let lower = name.to_ascii_lowercase();
                        if matches!(
                            lower.as_str(),
                            "area"
                                | "base"
                                | "br"
                                | "col"
                                | "hr"
                                | "img"
                                | "input"
                                | "meta"
                                | "param"
                        ) {
                            out = true;
                        }
                    }
                    if let Some((current, parameters)) = current_tag.clone()
                        && current == name
                        && out
                    {
                        let object = conf_string(tags, &name);
                        let object_conf = conf_array(tags, &format!("{name}."))
                            .cloned()
                            .unwrap_or_default();
                        strip_nl = conf_truthy(&object_conf, "stripNL");
                        let break_out = conf_truthy(&object_conf, "breakoutTypoTagContent");
                        self.parameters = crate::Array::new();
                        if let Some(parameters) = &parameters {
                            for (option, value) in
                                crate::utility::get_tag_attributes(parameters, true)
                            {
                                self.parameters
                                    .insert(option.to_ascii_lowercase(), Value::from(value));
                            }
                            self.parameters.insert(
                                "allParams".into(),
                                Value::from(typo3_core::php::trim(parameters)),
                            );
                        }
                        if strip_nl {
                            let previous = accum.get(&(accum_p - 1)).cloned().unwrap_or_default();
                            accum.insert(accum_p - 1, strip_trailing_newline(&previous));
                            let current = accum.get(&accum_p).cloned().unwrap_or_default();
                            let current = strip_trailing_newline(&strip_leading_newline(&current));
                            accum.insert(accum_p, current);
                        }
                        let content = accum.get(&accum_p).cloned();
                        let key = self.current_val_key.clone();
                        self.data.insert(key, Value::from(content));
                        let rendered =
                            self.cobj_get_single_internal(&object, Some(&object_conf))?;
                        accum.insert(accum_p, rendered);
                        accum_p += 1;
                        if !break_out {
                            let joined = format!(
                                "{}{}",
                                accum.get(&(accum_p - 1)).cloned().unwrap_or_default(),
                                accum.get(&accum_p).cloned().unwrap_or_default()
                            );
                            accum.entry(accum_p - 2).or_default().push_str(&joined);
                            accum.shift_remove(&accum_p);
                            accum.shift_remove(&(accum_p - 1));
                            accum_p -= 2;
                        }
                        current_tag = None;
                        treated = true;
                    }
                    if !treated {
                        accum.entry(accum_p).or_default().push_str(&data);
                    }
                } else {
                    accum.entry(accum_p).or_default();
                    strip_nl = false;
                    let allowed = (deny_tags.is_empty() && allow_tags.is_empty())
                        || (!allow_tags.is_empty() && allow_tags.contains(&name))
                        || (!deny_tags.is_empty()
                            && deny_tags != ["*"]
                            && !deny_tags.contains(&name))
                        || (allow_tags == ["*"] && !deny_tags.contains(&name));
                    let piece = if allowed {
                        data.clone()
                    } else {
                        crate::php::html::htmlspecialchars(&data, true, true)
                    };
                    accum.entry(accum_p).or_default().push_str(&piece);
                }
                inside = false;
            }
            pointer += len;
            if pointer >= total {
                break;
            }
        }
        let count = accum.len() as i64;
        for a in 0..count {
            if a % 2 == 1 {
                continue;
            }
            if let Some(std_wrap) = conf_array(conf, "nonTypoTagStdWrap.") {
                let content = accum.get(&a).cloned().unwrap_or_default();
                let wrapped = self.std_wrap_internal(content, Some(std_wrap))?;
                accum.insert(a, wrapped.unwrap_or_default());
            }
            if conf_truthy(conf, "nonTypoTagUserFunc") {
                let name = conf_string(conf, "nonTypoTagUserFunc");
                let function_conf = conf_array(conf, "nonTypoTagUserFunc.")
                    .cloned()
                    .unwrap_or_default();
                let content = accum.get(&a).cloned().unwrap_or_default();
                let result =
                    self.call_user_function(&name, &function_conf, Value::from(content))?;
                accum.insert(a, result.to_php_string());
            }
        }
        Ok(accum.into_values().collect())
    }

    /// `http_makelinks()`.
    fn http_makelinks(&mut self, data: &str, conf: &TypoScriptArray) -> Result<String, Error> {
        let mut data = data.to_string();
        let mut result = String::new();
        for scheme in ["http://", "https://"] {
            let pieces: Vec<&str> = data.split(scheme).collect();
            result = pieces[0].to_string();
            for piece in &pieces[1..] {
                let len = strcspn(piece.as_bytes(), b" \t\r\n");
                let before = result.as_bytes().last().copied();
                let before_blank =
                    before.is_none_or(|c| c.is_ascii_whitespace() || c == 0 || c == 0x0b);
                let before_bracket =
                    before.is_some_and(|c| URL_OPENING_BRACKETS.as_bytes().contains(&c));
                if !((before_blank || before_bracket) && len > 0) {
                    result.push_str(scheme);
                    result.push_str(piece);
                    continue;
                }
                let url = trim_trailing_characters(&piece[..len]);
                let len = url.len();
                if len == 0 {
                    result.push_str(scheme);
                    result.push_str(piece);
                    continue;
                }
                let (link, rest) = piece.split_at(len);
                let keep = conf_string(conf, "keep");
                let Some(parts) = typo3_php::url::parse_url(format!("{scheme}{link}").as_bytes())
                else {
                    result.push_str(scheme);
                    result.push_str(piece);
                    continue;
                };
                let part = |value: &Option<Vec<u8>>| {
                    value
                        .as_ref()
                        .map(|v| String::from_utf8_lossy(v).into_owned())
                        .unwrap_or_default()
                };
                let mut text = String::new();
                if keep.contains("scheme") {
                    text.push_str(scheme);
                }
                text.push_str(&part(&parts.host));
                if keep.contains("path") {
                    let path = part(&parts.path);
                    text.push_str(&path);
                    let query = part(&parts.query);
                    if keep.contains("query") && !query.is_empty() && query != "0" {
                        text.push('?');
                        text.push_str(&query);
                    } else if path == "/" {
                        text.pop();
                    }
                }
                let mut typolink = conf.clone();
                typolink.insert(
                    "parameter".into(),
                    ArrayValue::Value(format!("{scheme}{link}")),
                );
                result.push_str(&self.typo_link(&text, &typolink)?);
                result.push_str(rest);
            }
            data = result.clone();
        }
        Ok(result)
    }

    /// `mailto_makelinks()`.
    fn mailto_makelinks(&mut self, data: &str, conf: &TypoScriptArray) -> Result<String, Error> {
        let pieces: Vec<&str> = data.split("mailto:").collect();
        let mut result = pieces[0].to_string();
        for piece in &pieces[1..] {
            let mut len = strcspn(piece.as_bytes(), b" \t\r\n");
            let before_blank = result
                .as_bytes()
                .last()
                .is_none_or(|c| c.is_ascii_whitespace() || *c == 0 || *c == 0x0b);
            if before_blank && len > 0 {
                let last = piece.as_bytes()[len - 1];
                if !last.is_ascii_alphanumeric() {
                    len -= 1;
                }
                let (link, rest) = (
                    String::from_utf8_lossy(&piece.as_bytes()[..len]).into_owned(),
                    String::from_utf8_lossy(&piece.as_bytes()[len..]).into_owned(),
                );
                let text = match link.find('?') {
                    Some(position) => link[..position].to_string(),
                    None => link.clone(),
                };
                let mut typolink = conf.clone();
                typolink.insert(
                    "parameter".into(),
                    ArrayValue::Value(format!("mailto:{link}")),
                );
                result.push_str(&self.typo_link(&text, &typolink)?);
                result.push_str(&rest);
            } else {
                result.push_str("mailto:");
                result.push_str(piece);
            }
        }
        Ok(result)
    }

    /// `HTMLparser_TSbridge()`: `HtmlParser::HTMLcleaner()` with the configuration of
    /// `HTMLparserConfig()`.
    pub(crate) fn html_parser_ts_bridge(
        &mut self,
        content: &str,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        let parser = HtmlParser::new();
        let (tags, keep_all, hsc, additional) = parser
            .html_parser_config(
                &crate::bridge::typoscript_to_php(conf),
                &typo3_php::Array::new(),
            )
            .map_err(crate::typolink::html_error)?;
        let cleaned = parser
            .html_cleaner(
                content.as_bytes(),
                &tags,
                &typo3_php::Value::String(keep_all),
                hsc,
                &additional,
            )
            .map_err(crate::typolink::html_error)?;
        bytes_to_string(cleaned)
    }

    /// `stdWrap_htmlSanitize()`.
    pub(crate) fn html_sanitize(
        &mut self,
        content: &str,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        let build = match conf.get("build") {
            Some(ArrayValue::Value(build)) => build.clone(),
            _ => "default".into(),
        };
        let services = self.services()?;
        let params = &self.request.normalized_params;
        let context = typo3_html::RequestContext {
            request_host: self
                .request
                .global_request
                .then(|| params.request_host.clone().into_bytes()),
            project_path: services.environment.project_path.clone().into_bytes(),
            lock_root_paths: services
                .lock_root_paths
                .iter()
                .map(|path| path.clone().into_bytes())
                .collect(),
        };
        let builder = match typo3_html::sanitizer::builder_of_class(&build, &context) {
            Some(builder) if build.contains('\\') => builder,
            _ => {
                let mut factory =
                    typo3_html::SanitizerBuilderFactory::with_default_presets(context);
                if let Some(typo3_php::Value::Array(presets)) = services.sys(&["htmlSanitizer"]) {
                    factory.presets = presets
                        .iter()
                        .map(|(key, class)| {
                            (
                                crate::instance::key_string(key),
                                crate::bridge::php_string(class),
                            )
                        })
                        .collect();
                }
                factory.build(&build).map_err(crate::typolink::html_error)?
            }
        };
        let sanitizer = builder.build().map_err(crate::typolink::html_error)?;
        let sanitized = sanitizer
            .sanitize(content.as_bytes(), None)
            .map_err(|error| crate::typolink::html_error(error.into()))?;
        String::from_utf8(sanitized).map_err(|_| Error::NotUtf8)
    }
}

/// `trimTrailingCharactersFromUrl()`.
fn trim_trailing_characters(url: &str) -> &str {
    let mut url = url;
    while let Some(last) = url.chars().last() {
        if URL_TRAILING_PUNCTUATION.contains(last) {
            url = &url[..url.len() - last.len_utf8()];
            continue;
        }
        let opening = match last {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => None,
        };
        if let Some(opening) = opening
            && url.matches(last).count() > url.matches(opening).count()
        {
            url = &url[..url.len() - 1];
            continue;
        }
        break;
    }
    url
}

/// `getContentLengthOfCurrentTag()`.
fn content_length_of_current_tag(value: &str, pointer: usize, tag: &str) -> usize {
    let mut content = crate::php::strtolower(crate::php::substr(value, pointer, None));
    let start_tag = format!("<{tag}");
    let end_tag = format!("</{tag}>");
    let pattern = Regex::new(&format!(
        "#{}[\\s/>]#",
        crate::php::preg::quote(&start_tag, Some('#'))
    ));
    let mut offset = 0;
    let mut end_position;
    loop {
        end_position = content.find(&end_tag);
        let same_type = pattern.as_ref().and_then(|regex| {
            regex
                .captures(content.as_bytes())
                .ok()
                .flatten()
                .and_then(|captures| captures.first().copied().flatten())
                .map(|(start, _)| start)
        });
        match (end_position, same_type) {
            (Some(end), Some(same)) if same < end => {
                let last_opening = content[..end].rfind(&start_tag).unwrap_or(0);
                let closing_end = end + end_tag.len();
                offset += closing_end - last_opening;
                content = format!("{}{}", &content[..last_opening], &content[closing_end..]);
            }
            _ => break,
        }
    }
    match end_position {
        Some(end) => end + offset,
        None => content.len(),
    }
}
