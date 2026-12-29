//! The state of `ContentObjectRenderer` and its helper methods besides `stdWrap()`,
//! `getData()` and the content objects.

use indexmap::IndexMap;
use typo3_core::php::trim;
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::php::{self, preg::Regex};
use crate::request::{Request, SiteLanguage};
use crate::utility::{self, Num};
use crate::{Array, Error, Value};

/// `ContentObjectRenderer::OBJECTTYPE_USER_INT` and `OBJECTTYPE_USER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserObjectType {
    UserInt,
    User,
}

/// `ContentObjectRenderer` for one record. Borrows the request, whose registers and page
/// parts are shared by all renderers of a page.
pub struct ContentObjectRenderer<'r> {
    pub(crate) request: &'r mut Request,
    /// The current record; `stdWrap.field` reads from it.
    pub data: Array,
    pub(crate) table: String,
    /// Tag parameters of `parseFunc`, read by the `parameters` data type.
    pub parameters: Array,
    pub current_val_key: String,
    /// "table:uid" of the current record.
    pub current_record: String,
    pub parent_record_number: i64,
    /// `currentRecordNumber`, counted by CONTENT and RECORDS.
    pub current_record_number: i64,
    /// `parentRecord` of `setParent()`: the data and "table:uid" of the parent renderer.
    pub parent_record: Option<(Array, String)>,
    pub do_convert_to_user_int_object: bool,
    pub(crate) user_object_type: Option<UserObjectType>,
    pub(crate) stop_rendering: Vec<bool>,
    /// The page record a menu links (`$conf['page']` of `menuTypoLink()`).
    pub(crate) link_page: Option<typo3_page::Record>,
    /// `$conf['queryParameters']` of the link a ViewHelper or record link creates.
    pub(crate) link_query_parameters: Option<typo3_site::Array>,
    /// `getCurrentFile()`: the file `FILES` renders.
    pub(crate) current_file: Option<typo3_fluid_typo3::resource::Resource>,
}

/// `getState()`: a renderer without its request.
#[derive(Debug, Clone)]
pub(crate) struct RendererState {
    data: Array,
    table: String,
    parameters: Array,
    current_val_key: String,
    current_record: String,
    current_record_number: i64,
    parent_record_number: i64,
    parent_record: Option<(Array, String)>,
    do_convert_to_user_int_object: bool,
    user_object_type: Option<UserObjectType>,
    stop_rendering: Vec<bool>,
    current_file: Option<typo3_fluid_typo3::resource::Resource>,
}

impl RendererState {
    /// Files belong to the FAL of the request, all other state outlives it.
    pub fn is_cacheable(&self) -> bool {
        self.current_file.is_none()
    }
}

impl<'r> ContentObjectRenderer<'r> {
    pub fn new(request: &'r mut Request) -> Self {
        ContentObjectRenderer {
            request,
            data: Array::new(),
            table: String::new(),
            parameters: Array::new(),
            current_val_key: "currentValue_kidjls9dksoje".to_string(),
            current_record: String::new(),
            parent_record_number: 0,
            current_record_number: 0,
            parent_record: None,
            do_convert_to_user_int_object: false,
            user_object_type: None,
            stop_rendering: Vec::new(),
            link_page: None,
            link_query_parameters: None,
            current_file: None,
        }
    }

    /// `getState()`.
    pub(crate) fn state(&self) -> RendererState {
        RendererState {
            data: self.data.clone(),
            table: self.table.clone(),
            parameters: self.parameters.clone(),
            current_val_key: self.current_val_key.clone(),
            current_record: self.current_record.clone(),
            current_record_number: self.current_record_number,
            parent_record_number: self.parent_record_number,
            parent_record: self.parent_record.clone(),
            do_convert_to_user_int_object: self.do_convert_to_user_int_object,
            user_object_type: self.user_object_type,
            stop_rendering: self.stop_rendering.clone(),
            current_file: self.current_file.clone(),
        }
    }

    /// A new renderer with `updateState($state)`.
    pub(crate) fn from_state(request: &'r mut Request, state: RendererState) -> Self {
        ContentObjectRenderer {
            request,
            data: state.data,
            table: state.table,
            parameters: state.parameters,
            current_val_key: state.current_val_key,
            current_record: state.current_record,
            parent_record_number: state.parent_record_number,
            current_record_number: state.current_record_number,
            parent_record: state.parent_record,
            do_convert_to_user_int_object: state.do_convert_to_user_int_object,
            user_object_type: state.user_object_type,
            stop_rendering: state.stop_rendering,
            link_page: None,
            link_query_parameters: None,
            current_file: state.current_file,
        }
    }

    pub fn request(&self) -> &Request {
        self.request
    }

    pub fn request_mut(&mut self) -> &mut Request {
        self.request
    }

    /// `start()`: makes `data` the current record of `table`.
    pub fn start(&mut self, data: Array, table: &str) {
        self.data = data;
        self.table = table.to_string();
        self.current_record = if table.is_empty() {
            String::new()
        } else {
            format!(
                "{table}:{}",
                self.data
                    .get("uid")
                    .map(Value::to_php_string)
                    .unwrap_or_default()
            )
        };
        self.parameters = Array::new();
        self.tag_current_record();
    }

    pub fn current_table(&self) -> &str {
        &self.table
    }

    /// `setParent()`.
    pub fn set_parent(&mut self, data: Array, current_record: &str) {
        self.parent_record = Some((data, current_record.to_string()));
    }

    /// The services of the request; content objects that need the database or Fluid fail
    /// without them.
    pub fn services(&self) -> Result<std::rc::Rc<crate::services::Services>, Error> {
        self.request.services.clone().ok_or_else(|| {
            Error::unsupported("content rendering without the services of an instance")
        })
    }

    /// `lastChanged()` of a timestamp.
    pub(crate) fn last_changed(&mut self, item: &Value) {
        if !utility::can_be_interpreted_as_integer(item) {
            return;
        }
        let item = item.to_int();
        if item > self.request.page_parts.last_changed {
            self.request.page_parts.last_changed = item;
        }
    }

    /// `getCurrentVal()`.
    pub fn current_val(&self) -> Value {
        self.data
            .get(&self.current_val_key)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `setCurrentVal()`.
    pub fn set_current_val(&mut self, value: Value) {
        let key = self.current_val_key.clone();
        self.data.insert(key, value);
    }

    pub fn user_object_type(&self) -> Option<UserObjectType> {
        self.user_object_type
    }

    pub fn set_user_object_type(&mut self, user_object_type: Option<UserObjectType>) {
        self.user_object_type = user_object_type;
    }

    /// `convertToUserIntObject()`: lets a `USER` function turn itself into `USER_INT`.
    pub fn convert_to_user_int_object(&mut self) {
        if self.user_object_type == Some(UserObjectType::User) {
            self.do_convert_to_user_int_object = true;
        }
    }

    /// `stdWrapValue()`.
    pub fn std_wrap_value(
        &mut self,
        key: &str,
        conf: &TypoScriptArray,
        default: Value,
    ) -> Result<Value, Error> {
        let value = conf_value(conf, key);
        let properties = conf_array(conf, &format!("{key}."));
        self.std_wrap_value_of(&value, properties, default)
    }

    /// `stdWrapValue()` for a property given as value and properties.
    pub(crate) fn std_wrap_value_of(
        &mut self,
        value: &Value,
        properties: Option<&TypoScriptArray>,
        default: Value,
    ) -> Result<Value, Error> {
        let value = match (value.is_null(), properties) {
            (false, None) => return Ok(value.clone()),
            (false, Some(_)) => value.to_php_string(),
            (true, Some(_)) => String::new(),
            (true, None) => return Ok(default),
        };
        let wrapped = self.std_wrap_internal(value, properties)?;
        Ok(match wrapped {
            Some(s) if s.is_empty() => default,
            other => other.into(),
        })
    }

    /// `wrap()`.
    pub fn wrap(&self, content: Value, wrap: &Value, split_char: &str) -> Result<Value, Error> {
        if !wrap.truthy() {
            return Ok(content);
        }
        let wrap = wrap.to_php_string();
        let parts = php::explode(split_char, &wrap, i64::MAX)?;
        Ok(Value::String(format!(
            "{}{}{}",
            trim(parts[0]),
            content.to_php_string(),
            trim(parts.get(1).copied().unwrap_or(""))
        )))
    }

    /// `noTrimWrap()`.
    pub fn no_trim_wrap(
        &self,
        content: Value,
        wrap: &Value,
        split_char: &str,
    ) -> Result<Value, Error> {
        if !wrap.truthy() {
            return Ok(content);
        }
        let wrap = wrap.to_php_string();
        let parts = php::explode(split_char, &wrap, 4)?;
        Ok(Value::String(format!(
            "{}{}{}",
            parts.get(1).copied().unwrap_or(""),
            content.to_php_string(),
            parts.get(2).copied().unwrap_or("")
        )))
    }

    /// `dataWrap()`.
    pub fn data_wrap(&mut self, content: Value, wrap: &str) -> Result<Value, Error> {
        let wrap = self.insert_data(wrap)?;
        self.wrap(content, &Value::String(wrap), "|")
    }

    /// `insertData()`: replaces "{type:key}" with `getData()`, keeps "{#field}".
    pub fn insert_data(&mut self, s: &str) -> Result<String, Error> {
        let b = s.as_bytes();
        let mut out = String::new();
        let mut inside = false;
        let mut pointer = 0;
        loop {
            let len;
            if !inside {
                let mut l = php::strcspn(php::substr(s, pointer, None), b"{");
                out.push_str(php::substr(s, pointer, Some(l)));
                inside = true;
                if b.get(pointer + l + 1) == Some(&b'#') {
                    let l2 = php::strcspn(php::substr(s, pointer + l, None), b"}");
                    out.push_str(php::substr(s, pointer + l, Some(l2)));
                    l += l2;
                    inside = false;
                }
                len = l;
            } else {
                len = php::strcspn(php::substr(s, pointer, None), b"}") + 1;
                let inner = php::substr(s, pointer + 1, Some(len.saturating_sub(2)));
                let data = self.data.clone();
                out.push_str(&self.get_data(inner, Some(&data))?.to_php_string());
                inside = false;
            }
            pointer += len;
            if pointer >= s.len() {
                break;
            }
        }
        Ok(out)
    }

    /// `listNum()`.
    pub fn list_num(
        &self,
        content: &str,
        list_num: &str,
        delimiter: &str,
    ) -> Result<String, Error> {
        let mut delimiter = if Value::from(delimiter).truthy() {
            delimiter.as_bytes().to_vec()
        } else {
            b",".to_vec()
        };
        if utility::str_is_integer(std::str::from_utf8(&delimiter).unwrap_or_default()) {
            let code = php::string_to_int(std::str::from_utf8(&delimiter).unwrap_or_default());
            delimiter = vec![code.rem_euclid(256) as u8];
        }
        // explode() works on bytes: chr() delimiters above 127 may split characters.
        let items = split_bytes(content.as_bytes(), &delimiter);
        if items == [b""] {
            return Ok(String::new());
        }
        let last = (items.len() - 1).to_string();
        let list_num = if list_num == "rand" {
            (pseudo_random(&mut 0u64) % items.len() as u64).to_string()
        } else {
            list_num.to_string()
        };
        let index = self.calc(&php::str_ireplace("last", &last, &list_num))?;
        let item = usize::try_from(index)
            .ok()
            .and_then(|i| items.get(i))
            .copied()
            .unwrap_or_default();
        String::from_utf8(item.to_vec()).map_err(|_| Error::NotUtf8)
    }

    /// `calc()`: left-to-right integer arithmetic.
    pub fn calc(&self, value: &str) -> Result<i64, Error> {
        let mut result = Num::Int(0);
        for (sign, part) in utility::split_calc(value, b"+-*/") {
            let value = if php::string_to_int(&part).to_string() == part {
                php::string_to_int(&part)
            } else {
                0
            };
            match sign.as_str() {
                "-" => result = result.sub(Num::Int(value)),
                "+" => result = result.add(Num::Int(value)),
                "/" if value != 0 => result = result.div(Num::Int(value)),
                "*" => result = result.mul(Num::Int(value)),
                _ => {}
            }
        }
        result.to_int_return()
    }

    /// `checkIf()`.
    pub fn check_if(&mut self, conf: &TypoScriptArray) -> Result<bool, Error> {
        if let Some(direct) = conf.get("directReturn") {
            return Ok(ts_value(direct).truthy());
        }
        let mut flag = true;
        if let Some(is_null) = conf.get("isNull.") {
            let result = match is_null {
                ArrayValue::Array(properties) => {
                    self.std_wrap_internal(String::new(), Some(properties))?
                }
                ArrayValue::Value(_) => Some(String::new()),
            };
            if result.is_some() {
                flag = false;
            }
        }
        let has = |key: &str| conf.contains_key(key) || conf.contains_key(&format!("{key}."));
        if has("isTrue") {
            let value = trim(
                &self
                    .std_wrap_value("isTrue", conf, Value::from(""))?
                    .to_php_string(),
            )
            .to_string();
            if !Value::from(value).truthy() {
                flag = false;
            }
        }
        if has("isFalse") {
            let value = trim(
                &self
                    .std_wrap_value("isFalse", conf, Value::from(""))?
                    .to_php_string(),
            )
            .to_string();
            if Value::from(value).truthy() {
                flag = false;
            }
        }
        if has("isPositive") {
            let value = self
                .std_wrap_value("isPositive", conf, Value::from(""))?
                .to_php_string();
            if self.calc(&value)? < 1 {
                flag = false;
            }
        }
        if flag {
            let comparison = trim(
                &self
                    .std_wrap_value("value", conf, Value::from(""))?
                    .to_php_string(),
            )
            .to_string();
            let operand = |this: &mut Self, key: &str| -> Result<String, Error> {
                Ok(trim(
                    &this
                        .std_wrap_value(key, conf, Value::from(""))?
                        .to_php_string(),
                )
                .to_string())
            };
            if has("isGreaterThan")
                && php::compare_strings(&operand(self, "isGreaterThan")?, &comparison).is_le()
            {
                flag = false;
            }
            if has("isLessThan")
                && php::compare_strings(&operand(self, "isLessThan")?, &comparison).is_ge()
            {
                flag = false;
            }
            if has("equals") && !php::loose_equals(&operand(self, "equals")?, &comparison) {
                flag = false;
            }
            if has("contains") && !comparison.contains(operand(self, "contains")?.as_str()) {
                flag = false;
            }
            if has("startsWith") && !comparison.starts_with(operand(self, "startsWith")?.as_str()) {
                flag = false;
            }
            if has("endsWith") && !comparison.ends_with(operand(self, "endsWith")?.as_str()) {
                flag = false;
            }
            if has("isInList") && !utility::in_list(&comparison, &operand(self, "isInList")?) {
                flag = false;
            }
            if has("bitAnd") {
                let number = php::string_to_int(&operand(self, "bitAnd")?);
                let index = php::string_to_int(&comparison);
                if index & number != index {
                    flag = false;
                }
            }
        }
        if conf
            .get("negate")
            .is_some_and(|negate| ts_value(negate).truthy())
        {
            flag = !flag;
        }
        Ok(flag)
    }

    /// `splitObj()`.
    pub(crate) fn split_obj(
        &mut self,
        value: Value,
        conf: &TypoScriptArray,
    ) -> Result<Value, Error> {
        let token = match conf_array(conf, "token.") {
            Some(properties) => {
                let token = conf_value(conf, "token").to_php_string();
                Value::from(self.std_wrap_internal(token, Some(properties))?)
            }
            None => match conf.get("token") {
                Some(ArrayValue::Value(token)) => Value::from(token.as_str()),
                _ => Value::from(""),
            },
        };
        if token == Value::from("") {
            return Ok(value);
        }
        let token = token.to_php_string();
        let subject = value.to_php_string();
        let parts: Vec<String> = php::explode(&token, &subject, i64::MAX)?
            .into_iter()
            .map(str::to_string)
            .collect();
        let only_empty = parts.len() == 1 && parts[0].is_empty();
        let return_key = conf_value(conf, "returnKey");
        if !only_empty
            && (utility::can_be_interpreted_as_integer(&return_key)
                || conf_truthy(conf, "returnKey."))
        {
            let key = self
                .std_wrap_value("returnKey", conf, Value::from(""))?
                .to_int();
            return Ok(Value::String(
                usize::try_from(key)
                    .ok()
                    .and_then(|k| parts.get(k))
                    .cloned()
                    .unwrap_or_default(),
            ));
        }
        if !only_empty && (conf_truthy(conf, "returnCount") || conf_truthy(conf, "returnCount.")) {
            let count = self
                .std_wrap_value("returnCount", conf, Value::from(""))?
                .truthy();
            return Ok(Value::Int(if count { parts.len() as i64 } else { 0 }));
        }
        let mut split_count = parts.len();
        let max = self.std_wrap_value("max", conf, Value::from(""))?.to_int();
        if max != 0 && split_count as i64 > max {
            split_count = max.max(0) as usize;
        }
        let min = self.std_wrap_value("min", conf, Value::from(""))?.to_int();
        if min != 0 && (split_count as i64) < min {
            split_count = min as usize;
        }
        let wrap = self
            .std_wrap_value("wrap", conf, Value::from(""))?
            .to_php_string();
        let cobj_num = match conf_array(conf, "cObjNum.") {
            Some(properties) => {
                let value = conf_value(conf, "cObjNum").to_php_string();
                self.std_wrap_internal(value, Some(properties))?
            }
            None => Some(conf_value(conf, "cObjNum").to_php_string()),
        };
        let split_configuration = if !wrap.is_empty() || cobj_num.as_deref() != Some("") {
            utility::explode_option_split(
                &[("wrap", Some(&wrap)), ("cObjNum", cobj_num.as_deref())],
                split_count,
            )
        } else {
            Vec::new()
        };
        let mut content = String::new();
        for a in 0..split_count {
            self.request
                .register_stack
                .current_mut()
                .insert("SPLIT_COUNT".to_string(), Value::Int(a as i64));
            // A missing part (min > count) is a warning and null in PHP.
            let mut value = parts
                .get(a)
                .map_or(Value::Null, |part| Value::String(part.clone()));
            self.set_current_val(value.clone());
            let entry = split_configuration.get(a);
            if let Some(number) = entry
                .and_then(|e| e.get("cObjNum"))
                .filter(|n| Value::from(n.as_str()).truthy())
            {
                let name = format!("{}.", php::string_to_int(number));
                value = Value::String(match conf_array(conf, &name) {
                    Some(object_conf) => {
                        let rendered = self.cobj_get(object_conf)?;
                        self.std_wrap_internal(rendered, Some(object_conf))?
                            .unwrap_or_default()
                    }
                    None => String::new(),
                });
            }
            let wrap = entry
                .and_then(|e| e.get("wrap"))
                .cloned()
                .unwrap_or_default();
            if Value::from(wrap.as_str()).truthy() {
                value = self.wrap(value, &Value::String(wrap), "|")?;
            }
            content.push_str(&value.to_php_string());
        }
        Ok(Value::String(content))
    }

    /// `numberFormat()`.
    pub(crate) fn number_format(
        &mut self,
        content: f64,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        let decimals = self
            .std_wrap_value("decimals", conf, Value::Int(0))?
            .to_int();
        let dec_point = self
            .std_wrap_value("dec_point", conf, Value::from("."))?
            .to_php_string();
        let thousands = self
            .std_wrap_value("thousands_sep", conf, Value::from(","))?
            .to_php_string();
        Ok(php::number::number_format(
            content, decimals, &dec_point, &thousands,
        ))
    }

    /// `encaps_lineSplit()`.
    pub(crate) fn encaps_line_split(
        &mut self,
        value: &Value,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        let value = value.to_php_string();
        if value.is_empty() {
            return Ok(String::new());
        }
        let mut lines: Vec<String> = value.split('\n').map(str::to_string).collect();
        let last = lines.len() - 1;
        if lines[last].is_empty() && last >= 1 && php::trim_chars(&lines[last - 1], "\r").is_empty()
        {
            lines.pop();
        }
        let encaps_tags: Vec<String> = typo3_core::php::trim_explode(
            ",",
            &php::strtolower(&conf_string(conf, "encapsTagList")),
            true,
        )
        .into_iter()
        .map(str::to_string)
        .collect();
        let default_align = trim(
            &self
                .std_wrap_value("defaultAlign", conf, Value::from(""))?
                .to_php_string(),
        )
        .to_string();
        let mut str_content = String::new();
        for slot in lines.iter_mut() {
            let mut same_begin_end = false;
            let mut empty_tag = false;
            let line = trim(slot).to_string();
            let mut attributes: IndexMap<String, String> = IndexMap::new();
            let mut non_wrapped = false;
            let mut tag_name = String::new();
            if line.starts_with('<') && line.ends_with('>') {
                let inner = &line[1..];
                let (head, tail) = match inner.split_once('>') {
                    Some((head, tail)) => (head, Some(tail)),
                    None => (inner, None),
                };
                tag_name = head.split(' ').next().unwrap_or("").to_string();
                if !tail.is_some_and(|t| Value::from(t).truthy()) {
                    if tag_name.ends_with('/') {
                        tag_name.pop();
                    }
                    if let Some(head) = head.strip_suffix('/') {
                        same_begin_end = true;
                        empty_tag = true;
                        attributes = utility::get_tag_attributes(&format!("<{head}>"), true);
                    }
                } else {
                    let tail = tail.unwrap_or("");
                    let back = utility::rev_explode_2("<", &tail[..tail.len() - 1]);
                    attributes = utility::get_tag_attributes(&format!("<{head}>"), true);
                    str_content = back[0].to_string();
                    if let Some(closing) = back.get(1) {
                        same_begin_end =
                            php::strtolower(php::substr(closing, 1, Some(tag_name.len())))
                                == php::strtolower(&tag_name);
                    }
                }
            }
            let mut tag = if same_begin_end && encaps_tags.contains(&php::strtolower(&tag_name)) {
                let upper = php::strtoupper(&tag_name);
                let remap = conf_array(conf, "remapTag.")
                    .and_then(|remap| remap.get(&upper))
                    .map(ts_value);
                php::strtoupper(&remap.map_or(upper, |r| r.to_php_string()))
            } else {
                empty_tag = false;
                str_content = slot.clone();
                non_wrapped = true;
                attributes = IndexMap::new();
                php::strtoupper(&conf_string(conf, "nonWrappedTag"))
            };
            if let Some(inner) = conf_array(conf, "innerStdWrap_all.") {
                str_content = self
                    .std_wrap_internal(str_content, Some(inner))?
                    .unwrap_or_default();
            }
            if !tag.is_empty() && tag != "0" {
                if let Some(add) = conf_array(conf, "addAttributes.")
                    .and_then(|a| conf_array(a, &format!("{tag}.")))
                {
                    for (name, value) in add {
                        let ArrayValue::Value(value) = value else {
                            continue;
                        };
                        let set_only = conf_array(add, &format!("{name}."))
                            .map(|c| conf_string(c, "setOnly"))
                            .unwrap_or_default();
                        if set_only == "blank" {
                            if attributes.get(name).is_none_or(String::is_empty) {
                                attributes.insert(name.clone(), value.clone());
                            }
                        } else if set_only == "exists" {
                            attributes
                                .entry(name.clone())
                                .or_insert_with(|| value.clone());
                        } else {
                            attributes.insert(name.clone(), value.clone());
                        }
                    }
                }
                if let Some(wrap) = conf_array(conf, "encapsLinesStdWrap.")
                    .and_then(|e| conf_array(e, &format!("{tag}.")))
                {
                    str_content = self
                        .std_wrap_internal(str_content, Some(wrap))?
                        .unwrap_or_default();
                }
                if !attributes
                    .get("align")
                    .is_some_and(|a| Value::from(a.as_str()).truthy())
                    && Value::from(default_align.as_str()).truthy()
                {
                    attributes.insert("align".to_string(), default_align.clone());
                }
                let params = utility::implode_attributes(&attributes);
                let keep_single_tag = conf_array(conf, "removeWrapping.")
                    .map(|c| conf_value(c, "keepSingleTag"))
                    .unwrap_or(Value::Null);
                if !conf_truthy(conf, "removeWrapping") || (empty_tag && keep_single_tag.truthy()) {
                    let self_closing = [
                        "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen",
                        "link", "meta", "param", "source", "track", "wbr",
                    ];
                    tag = php::strtolower(&tag);
                    let params = trim(&params);
                    let params = if params.is_empty() {
                        String::new()
                    } else {
                        format!(" {params}")
                    };
                    str_content = if empty_tag && self_closing.contains(&tag.as_str()) {
                        format!("<{tag}{params} />")
                    } else {
                        format!("<{tag}{params}>{str_content}</{tag}>")
                    };
                }
            }
            if non_wrapped && conf_truthy(conf, "wrapNonWrappedLines") {
                str_content = self
                    .wrap(
                        Value::String(str_content),
                        &conf_value(conf, "wrapNonWrappedLines"),
                        "|",
                    )?
                    .to_php_string();
            }
            *slot = str_content.clone();
        }
        Ok(lines.join("\n"))
    }

    /// `keywords()`.
    pub fn keywords(&self, content: &str) -> String {
        content
            .split([',', ';', '\n'])
            .map(trim)
            .collect::<Vec<_>>()
            .join(",")
    }

    /// `caseshift()`.
    pub fn caseshift(&self, value: &str, case: &str) -> String {
        match php::strtolower(case).as_str() {
            "upper" => php::case::upper(value),
            "lower" => php::case::lower(value),
            "capitalize" => php::case::title(value),
            "ucfirst" | "lcfirst" => {
                let first = php::mb_substr(value, 0, Some(1));
                let first = if case.eq_ignore_ascii_case("ucfirst") {
                    php::case::upper(&first)
                } else {
                    php::case::lower(&first)
                };
                format!("{first}{}", php::mb_substr(value, 1, None))
            }
            "uppercamelcase" => {
                php::ucwords(&php::strtolower(value).replace('_', " ")).replace(' ', "")
            }
            "lowercamelcase" => php::lcfirst(
                &php::ucwords(&php::strtolower(value).replace('_', " ")).replace(' ', ""),
            ),
            _ => value.to_string(),
        }
    }

    /// `HTMLcaseshift()`: changes case outside of tags.
    pub fn html_caseshift(&self, value: &str, case: &str) -> String {
        let mut out = String::new();
        let mut inside = false;
        let mut pointer = 0;
        loop {
            let rest = php::substr(value, pointer, None);
            let len;
            if !inside {
                len = php::strcspn(rest, b"<");
                out.push_str(&self.caseshift(php::substr(value, pointer, Some(len)), case));
                inside = true;
            } else {
                len = php::strcspn(rest, b">") + 1;
                out.push_str(php::substr(value, pointer, Some(len)));
                inside = false;
            }
            pointer += len;
            if pointer >= value.len() {
                break;
            }
        }
        out
    }

    /// `calcAge()`.
    pub fn calc_age(&self, seconds: i64, labels: &Value) -> String {
        let now = self.request.exec_time;
        let then = now - seconds;
        let sign = if then > now { "-" } else { "" };
        let labels = if labels.is_null() || utility::can_be_interpreted_as_integer(labels) {
            "min|hrs|days|yrs|min|hour|day|year".to_string()
        } else {
            labels.to_php_string().replace('"', "")
        };
        let (years, days, hours, minutes) = php::date::diff(now, then);
        format!(
            "{sign}{}",
            format_date_interval(years, days, hours, minutes, &labels)
        )
    }

    /// `prefixComment()`.
    pub fn prefix_comment(&mut self, s: &str, content: &str) -> Result<String, Error> {
        if !Value::from(s).truthy() {
            return Ok(content.to_string());
        }
        let parts: Vec<&str> = s.split('|').collect();
        let indent = php::string_to_int(parts[0]).max(0) as usize;
        let comment = php::html::htmlspecialchars(
            &self.insert_data(parts.get(1).copied().unwrap_or(""))?,
            true,
            true,
        );
        let tabs = |n: usize| "\t".repeat(n);
        Ok(format!(
            "\n{}<!-- {comment} [begin] -->\n{}{content}\n{}<!-- {comment} [end] -->\n{}",
            tabs(indent),
            tabs(indent + 1),
            tabs(indent),
            tabs(indent + 1)
        ))
    }

    /// `callUserFunction()`: calls a registered Rust callback; unknown names leave the
    /// content untouched, as upstream does for missing classes and functions.
    pub fn call_user_function(
        &mut self,
        name: &str,
        conf: &TypoScriptArray,
        content: Value,
    ) -> Result<Value, Error> {
        if name == crate::extbase::BOOTSTRAP {
            return self.run_extbase(conf).map(Value::String);
        }
        match self.request.user_functions.get(name) {
            Some(function) => function(self, content, conf),
            None => {
                self.report(format!("{}the user function {name}", crate::LEFT_OUT));
                Ok(content)
            }
        }
    }

    /// Adds a problem to those of the page, once.
    pub(crate) fn report(&self, problem: String) {
        if let Some(services) = &self.request.services {
            let mut problems = services.problems.borrow_mut();
            if !problems.contains(&problem) {
                problems.push(problem);
            }
        }
    }

    /// `mergeTSRef()` for a content object name and its configuration.
    pub fn merge_ts_ref(&self, name: &str, conf: &TypoScriptArray) -> (String, TypoScriptArray) {
        let (mut name, mut conf) = (name.to_string(), conf.clone());
        let Some(setup) = &self.request.setup else {
            return (name, conf);
        };
        // PHP recurses without limit on cyclic references; stop after a sane depth.
        for _ in 0..100 {
            if !name.starts_with('<') {
                break;
            }
            let identifier = trim(&name[1..]).to_string();
            let mut resolved_value = identifier.clone();
            let mut resolved_conf: Option<&TypoScriptArray> = Some(setup);
            for part in utility::explode_escaped(".", &identifier) {
                if let Some(ArrayValue::Value(value)) = resolved_conf.and_then(|c| c.get(&part)) {
                    resolved_value = value.clone();
                }
                resolved_conf = resolved_conf.and_then(|c| conf_array(c, &format!("{part}.")));
            }
            conf = utility::array_replace_recursive(
                resolved_conf.unwrap_or(&TypoScriptArray::new()),
                &conf,
            );
            name = resolved_value;
        }
        (name, conf)
    }

    /// `getLocaleDependencies()` of `Locales`.
    pub(crate) fn locale_dependencies(&self, locale: &str) -> Vec<String> {
        let mut dependencies: Vec<String> = Vec::new();
        let configured = |locale: &str| -> Option<Vec<String>> {
            match locale {
                "lb" if !self.request.locale_dependencies.contains_key("lb") => {
                    Some(vec!["de".to_string()])
                }
                _ => self.request.locale_dependencies.get(locale).cloned(),
            }
        };
        if let Some(direct) = configured(locale) {
            dependencies = direct.clone();
            for dependency in &direct {
                if configured(dependency).is_some() {
                    dependencies.extend(self.locale_dependencies(dependency));
                }
            }
        }
        if dependencies.is_empty() {
            for separator in ['_', '-'] {
                if locale.contains(separator) {
                    let language = locale.split(separator).next().unwrap_or("");
                    if language != "en" {
                        dependencies.push(language.to_string());
                        dependencies.extend(self.locale_dependencies(language));
                    }
                    break;
                }
            }
        }
        let mut unique = Vec::new();
        for dependency in dependencies {
            if !unique.contains(&dependency) {
                unique.push(dependency);
            }
        }
        unique
    }

    pub(crate) fn site_language(&self) -> Result<&SiteLanguage, Error> {
        self.request.site_language().ok_or_else(|| {
            Error::type_error("Call to a member function getDefaultLanguage() on null")
        })
    }

    /// A unique key like `md5(StringUtility::getUniqueId())`.
    pub(crate) fn unique_hash(&mut self) -> String {
        static UNIQUE_IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = UNIQUE_IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let seed = format!("{}{}{id}", self.request.request_id, self.request.exec_time);
        php::hash::hash("md5", seed.as_bytes()).unwrap_or_default()
    }
}

/// `DateFormatter::formatDateInterval()`.
fn format_date_interval(years: i64, days: i64, hours: i64, minutes: i64, labels: &str) -> String {
    let mut labels: Vec<&str> = typo3_core::php::trim_explode("|", labels, true);
    if labels.len() == 4 {
        labels.extend(labels.clone());
    } else if labels.len() != 8 {
        labels = vec!["min", "hrs", "days", "yrs", "min", "hour", "day", "year"];
    }
    let label = |count: i64, singular: usize, plural: usize| {
        format!(
            "{count} {}",
            if count == 1 {
                labels[singular]
            } else {
                labels[plural]
            }
        )
    };
    if years > 0 {
        return label(years, 7, 3);
    }
    if days > 0 {
        return label(days, 6, 2);
    }
    if hours > 0 {
        return label(hours, 5, 1);
    }
    label(minutes, 4, 0)
}

/// `explode()` on bytes with a non-empty delimiter.
fn split_bytes<'a>(s: &'a [u8], delimiter: &[u8]) -> Vec<&'a [u8]> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i + delimiter.len() <= s.len() {
        if &s[i..i + delimiter.len()] == delimiter {
            parts.push(&s[start..i]);
            i += delimiter.len();
            start = i;
        } else {
            i += 1;
        }
    }
    parts.push(&s[start..]);
    parts
}

/// A xorshift step for `listNum = rand`.
fn pseudo_random(state: &mut u64) -> u64 {
    if *state == 0 {
        *state = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9E37_79B9, |d| d.as_nanos() as u64)
            | 1;
    }
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// `$conf[$key]` as a PHP value: the string, or null if missing (or an array).
pub(crate) fn conf_value(conf: &TypoScriptArray, key: &str) -> Value {
    match conf.get(key) {
        Some(ArrayValue::Value(value)) => Value::String(value.clone()),
        Some(ArrayValue::Array(array)) => ts_array_to_value(array),
        None => Value::Null,
    }
}

/// `(string)($conf[$key] ?? '')`.
pub(crate) fn conf_string(conf: &TypoScriptArray, key: &str) -> String {
    conf_value(conf, key).to_php_string()
}

/// `$conf[$key]` if it is an array.
pub(crate) fn conf_array<'a>(conf: &'a TypoScriptArray, key: &str) -> Option<&'a TypoScriptArray> {
    match conf.get(key) {
        Some(ArrayValue::Array(array)) => Some(array),
        _ => None,
    }
}

/// Truthiness of `$conf[$key] ?? null`.
pub(crate) fn conf_truthy(conf: &TypoScriptArray, key: &str) -> bool {
    conf_value(conf, key).truthy()
}

pub(crate) fn ts_value(value: &ArrayValue) -> Value {
    match value {
        ArrayValue::Value(value) => Value::String(value.clone()),
        ArrayValue::Array(array) => ts_array_to_value(array),
    }
}

pub(crate) fn ts_array_to_value(array: &TypoScriptArray) -> Value {
    Value::Array(
        array
            .iter()
            .map(|(key, value)| (key.clone(), ts_value(value)))
            .collect(),
    )
}

/// A compiled `preg_*` pattern for user input; `None` if PHP would warn and fail.
pub(crate) fn user_regex(pattern: &str) -> Option<Regex> {
    Regex::new(pattern)
}
