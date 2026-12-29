//! `cObjGet()`, `cObjGetSingle()`, `render()` and the content objects that need neither
//! the database nor Fluid: TEXT, COA, COA_INT, CASE, LOAD_REGISTER, RESTORE_REGISTER,
//! USER and USER_INT. The others live in their own modules.

use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::php;
use crate::renderer::{ContentObjectRenderer, UserObjectType, conf_array, conf_string, conf_value};
use crate::request::{NotCachedElement, Register};
use crate::utility;
use crate::{Error, Value};

const PRODUCTION_EXCEPTION_HANDLER: &str =
    "TYPO3\\CMS\\Frontend\\ContentObject\\Exception\\ProductionExceptionHandler";

/// Codes of `ContentRenderingException`, which `render()` never hands to a handler.
const CONTENT_RENDERING_EXCEPTIONS: [u64; 3] = [1403653369, 1422564295, 1607172972];

/// `IGNORED_HMAC_EXCEPTION_CODES` and `IGNORED_INVALID_REQUEST_EXCEPTION_CODES` of
/// `AbstractExceptionHandler`: forged requests, which are not logged.
const FORGED_REQUEST_EXCEPTIONS: [u64; 7] = [
    1581862822, 1581862823, 1320830018, 1320830276, 1704454157, 1704454152, 1791791661,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContentObject {
    Text,
    Case,
    Coa,
    CoaInt,
    User,
    UserInt,
    LoadRegister,
    RestoreRegister,
    Content,
    Records,
    FluidTemplate,
    PageView,
    Hmenu,
    Files,
    Image,
    ImgResource,
    ExtbasePlugin,
}

impl ContentObject {
    /// `ContentObjectFactory::getContentObject()`: `None` for unregistered names.
    fn get(name: &str) -> Result<Option<ContentObject>, Error> {
        Ok(Some(match name {
            "TEXT" => ContentObject::Text,
            "CASE" => ContentObject::Case,
            "COA" => ContentObject::Coa,
            "COA_INT" => ContentObject::CoaInt,
            "USER" => ContentObject::User,
            "USER_INT" => ContentObject::UserInt,
            "LOAD_REGISTER" => ContentObject::LoadRegister,
            "RESTORE_REGISTER" => ContentObject::RestoreRegister,
            "CONTENT" => ContentObject::Content,
            "RECORDS" => ContentObject::Records,
            "FLUIDTEMPLATE" => ContentObject::FluidTemplate,
            "PAGEVIEW" => ContentObject::PageView,
            "HMENU" => ContentObject::Hmenu,
            "FILES" => ContentObject::Files,
            "IMAGE" => ContentObject::Image,
            "IMG_RESOURCE" => ContentObject::ImgResource,
            "EXTBASEPLUGIN" => ContentObject::ExtbasePlugin,
            "SVG" => {
                return Err(Error::unsupported(format!("content object {name}")));
            }
            _ => return Ok(None),
        }))
    }
}

impl<'r> ContentObjectRenderer<'r> {
    /// `cObjGet()`: renders the numeric keys of `setup` in order.
    pub fn cobj_get(&mut self, setup: &TypoScriptArray) -> Result<String, Error> {
        let mut content = String::new();
        for key in utility::filter_and_sort_by_numeric_keys(setup, false) {
            if key == 0 {
                continue;
            }
            let name = key.to_string();
            let Some(ArrayValue::Value(object)) = setup.get(&name) else {
                continue;
            };
            let object = object.clone();
            content.push_str(
                &self.cobj_get_single_internal(&object, conf_array(setup, &format!("{name}.")))?,
            );
        }
        Ok(content)
    }

    /// `cObjGetSingle()`: renders one content object; "< path" names are resolved against
    /// the setup like the `=<` operator.
    pub fn cobj_get_single(&mut self, name: &str, conf: &TypoScriptArray) -> Result<String, Error> {
        self.cobj_get_single_internal(name, Some(conf))
    }

    pub(crate) fn cobj_get_single_internal(
        &mut self,
        name: &str,
        conf: Option<&TypoScriptArray>,
    ) -> Result<String, Error> {
        let empty = TypoScriptArray::new();
        let (name, conf) = self.merge_ts_ref(typo3_core::php::trim(name), conf.unwrap_or(&empty));
        self.or_leave_out(|renderer| match ContentObject::get(&name)? {
            Some(object) => renderer.render(object, conf),
            None => Ok(String::new()),
        })
    }

    /// `render()`: cache configuration (without a cache backend) and exception handling.
    fn render(
        &mut self,
        object: ContentObject,
        mut conf: TypoScriptArray,
    ) -> Result<String, Error> {
        let cache = match conf.shift_remove("cache.") {
            Some(ArrayValue::Array(cache)) => Some(cache),
            Some(ArrayValue::Value(_)) => Some(TypoScriptArray::new()),
            None => None,
        };
        if let Some(cache) = &cache
            && self.request.cache_instruction.is_caching_allowed()
        {
            self.cache_lookup(&conf_value(cache, "key"), cache)?;
        }
        let content = match self.render_object(object, &conf) {
            Ok(content) => content,
            Err(error @ (Error::Unsupported(_) | Error::Propagate | Error::NotUtf8)) => {
                return Err(error);
            }
            Err(error @ Error::Exception { code, .. })
                if CONTENT_RENDERING_EXCEPTIONS.contains(&code) =>
            {
                return Err(error);
            }
            Err(error) => {
                let content = self.handle_exception(error, &conf)?;
                self.request.cache_instruction.disable_cache();
                content
            }
        };
        if let Some(cache) = &cache
            && self.request.cache_instruction.is_caching_allowed()
        {
            let key = self.cache_key(&conf_value(cache, "key"), cache)?;
            if key.truthy() {
                self.cache_store(
                    &key,
                    &conf_value(cache, "tags"),
                    &conf_value(cache, "lifetime"),
                    cache,
                )?;
            }
        }
        Ok(content)
    }

    fn handle_exception(&mut self, error: Error, conf: &TypoScriptArray) -> Result<String, Error> {
        let config = self.request.config.clone();
        let mut handler = match config.get("contentObjectExceptionHandler") {
            Some(ArrayValue::Value(handler)) => Some(handler.clone()),
            Some(ArrayValue::Array(_)) => Some("Array".to_string()),
            None if self.request.application_context.starts_with("Production") => {
                Some("1".to_string())
            }
            None => None,
        };
        if let Some(local) = conf.get("exceptionHandler") {
            handler = Some(match local {
                ArrayValue::Value(handler) => handler.clone(),
                ArrayValue::Array(_) => "Array".to_string(),
            });
        }
        let handler = match handler.as_deref() {
            Some("1") => PRODUCTION_EXCEPTION_HANDLER.to_string(),
            Some(other) => other.to_string(),
            None => String::new(),
        };
        if !Value::from(handler.as_str()).truthy() {
            return Err(error);
        }
        if handler != PRODUCTION_EXCEPTION_HANDLER {
            return Err(Error::unsupported(format!(
                "content object exception handler {handler}"
            )));
        }
        let mut configuration = conf_array(&config, "contentObjectExceptionHandler.")
            .cloned()
            .unwrap_or_default();
        if let Some(local) = conf_array(conf, "exceptionHandler.").filter(|c| !c.is_empty()) {
            configuration = utility::array_replace_recursive(&configuration, local);
        }
        // A ViewHelper of an extension whose Rust code is missing
        if let Error::Exception {
            code: 1407060572,
            message,
        } = &error
            && self
                .services()
                .is_ok_and(|services| services.left_out.is_some())
        {
            let reason = message
                .split_once("Error: ")
                .map_or(message.as_str(), |(_, reason)| reason);
            return Err(Error::Unsupported(reason.to_string()));
        }
        // Engine errors reach the handler wrapped in an \Exception with this code.
        let error = match error {
            Error::Engine(message) => Error::exception(1698347363, message),
            other => other,
        };
        let (exception_code, reason) = match &error {
            Error::Exception { code, message } => (*code, message.clone()),
            Error::Status { code, message, .. } => (*code as u64, message.clone()),
            other => (0, other.to_string()),
        };
        if let Some(ignore) = conf_array(&configuration, "ignoreCodes.").filter(|c| !c.is_empty())
            && ignore
                .values()
                .any(|v| crate::renderer::ts_value(v).to_int() == exception_code as i64)
        {
            return Err(error);
        }
        let message = match configuration.get("errorMessage") {
            Some(message) => crate::renderer::ts_value(message).to_php_string(),
            None => "Oops, an error occurred! Request: {requestId}".to_string(),
        };
        let random = &self.unique_hash()[..8];
        let code = format!(
            "{}{random}",
            php::date::date("YmdHis", self.request.exec_time, true)
        );
        let message = message
            .replace("%s", "{code}")
            .replace("{code}", &code)
            .replace("{requestId}", &self.request.request_id);
        if let Some(services) = &self.request.services
            && !FORGED_REQUEST_EXCEPTIONS.contains(&exception_code)
        {
            // The code comes first, as long messages are cut
            let problem = format!("{message} Exception {exception_code}: {reason}");
            services.problems.borrow_mut().push(problem);
        }
        Ok(message)
    }

    fn render_object(
        &mut self,
        object: ContentObject,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        match object {
            ContentObject::Text => self.render_text(conf),
            ContentObject::Case => self.render_case(conf),
            ContentObject::Coa => self.render_coa(conf),
            ContentObject::CoaInt => Ok(self.not_cached(conf, "COA")),
            ContentObject::User => self.render_user(conf),
            ContentObject::UserInt => {
                self.user_object_type = Some(UserObjectType::UserInt);
                let marker = self.not_cached(conf, "FUNC");
                self.user_object_type = None;
                Ok(marker)
            }
            ContentObject::LoadRegister => self.render_load_register(conf),
            ContentObject::RestoreRegister => {
                self.request.register_stack.pop();
                Ok(String::new())
            }
            ContentObject::Content => self.render_content(conf),
            ContentObject::Records => self.render_records(conf),
            ContentObject::FluidTemplate => self.render_fluid_template(conf),
            ContentObject::PageView => self.render_page_view(conf),
            ContentObject::Hmenu => self.render_hmenu(conf),
            ContentObject::Files => self.render_files(conf),
            ContentObject::Image => self.render_image(conf),
            ContentObject::ImgResource => self.render_img_resource(conf),
            ContentObject::ExtbasePlugin => self.render_extbase_plugin(conf),
        }
    }

    /// `TextContentObject`.
    fn render_text(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let mut conf = conf.clone();
        let mut content: Option<String> = Some(String::new());
        if let Some(value) = conf.shift_remove("value") {
            content = Some(match value {
                ArrayValue::Value(value) => value,
                ArrayValue::Array(_) => "Array".to_string(),
            });
        }
        if let Some(properties) = conf.shift_remove("value.") {
            let properties = match properties {
                ArrayValue::Array(properties) => Some(properties),
                ArrayValue::Value(_) => None,
            };
            content = self.std_wrap_internal(content.unwrap_or_default(), properties.as_ref())?;
        }
        if !conf.is_empty() {
            content = self.std_wrap_internal(content.unwrap_or_default(), Some(&conf))?;
        }
        Ok(content.unwrap_or_default())
    }

    /// `ContentObjectArrayContentObject` (COA).
    fn render_coa(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        if conf.is_empty() {
            return Ok(String::new());
        }
        if let Some(condition) = conf_array(conf, "if.").filter(|c| !c.is_empty())
            && !self.check_if(condition)?
        {
            return Ok(String::new());
        }
        let content = self.cobj_get(conf)?;
        let wrap = self.std_wrap_value("wrap", conf, Value::from(""))?;
        let mut content = Value::String(content);
        if wrap.truthy() {
            content = self.wrap(content, &wrap, "|")?;
        }
        if let Some(properties) = conf.get("stdWrap.") {
            let properties = match properties {
                ArrayValue::Array(properties) => Some(properties),
                ArrayValue::Value(_) => None,
            };
            return Ok(self
                .std_wrap_internal(content.to_php_string(), properties)?
                .unwrap_or_default());
        }
        Ok(content.to_php_string())
    }

    /// `CaseContentObject`.
    fn render_case(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        if let Some(condition) = conf_array(conf, "if.").filter(|c| !c.is_empty())
            && !self.check_if(condition)?
        {
            return Ok(String::new());
        }
        let set_current = self.std_wrap_value("setCurrent", conf, Value::from(""))?;
        if set_current.truthy() {
            self.set_current_val(set_current);
        }
        let key = self.std_wrap_value("key", conf, Value::Null)?;
        let key = match &key {
            Value::Array(_) => return Err(Error::type_error("Illegal offset type")),
            Value::Float(f) => php::float_to_int(*f).to_string(),
            Value::Bool(b) => i64::from(*b).to_string(),
            other => other.to_php_string(),
        };
        let key = match conf.get(&key) {
            Some(value) if crate::renderer::ts_value(value).to_php_string() != "" => key,
            _ => "default".to_string(),
        };
        let mut content = if key == "default" && !conf.contains_key("default") {
            Some(String::new())
        } else {
            let name = match conf.get(&key) {
                Some(ArrayValue::Value(name)) => name.clone(),
                _ => {
                    return Err(Error::type_error(
                        "cObjGetSingle(): Argument #1 ($name) must be of type string",
                    ));
                }
            };
            Some(self.cobj_get_single_internal(&name, conf_array(conf, &format!("{key}.")))?)
        };
        if let Some(properties) = conf.get("stdWrap.") {
            let properties = match properties {
                ArrayValue::Array(properties) => Some(properties),
                ArrayValue::Value(_) => None,
            };
            content = self.std_wrap_internal(content.unwrap_or_default(), properties)?;
        }
        Ok(content.unwrap_or_default())
    }

    /// `UserContentObject`.
    fn render_user(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        if conf.is_empty() {
            return Ok(String::new());
        }
        if self.user_object_type.is_none() {
            self.user_object_type = Some(UserObjectType::User);
        }
        let name = conf_string(conf, "userFunc");
        let result = self.call_user_function(&name, conf, Value::from(""))?;
        let content = if self.do_convert_to_user_int_object {
            self.do_convert_to_user_int_object = false;
            self.cobj_get_single("USER_INT", conf)?
        } else {
            let content = result.to_php_string();
            match conf.get("stdWrap.") {
                Some(ArrayValue::Array(properties)) => self
                    .std_wrap_internal(content, Some(properties))?
                    .unwrap_or_default(),
                Some(ArrayValue::Value(_)) => content,
                None => content,
            }
        };
        self.user_object_type = None;
        Ok(content)
    }

    /// `LoadRegisterContentObject`.
    fn render_load_register(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let mut register: Register = self.request.register_stack.current().clone();
        let mut executed = std::collections::HashSet::new();
        for (key, value) in conf {
            let name = key.trim_end_matches('.').to_string();
            if !executed.insert(name.clone()) {
                continue;
            }
            let properties_key = format!("{name}.");
            let mut value = crate::renderer::ts_value(value);
            if conf.contains_key(&name) && conf.contains_key(&properties_key) {
                let current = conf_string(conf, &name);
                value = Value::from(
                    self.std_wrap_internal(current, conf_array(conf, &properties_key))?,
                );
            } else if conf.contains_key(&properties_key) {
                value = Value::from(
                    self.std_wrap_internal(String::new(), conf_array(conf, &properties_key))?,
                );
            }
            if !value.is_scalar() {
                return Err(Error::type_error(
                    "Register::set(): Argument #2 ($value) must be of type string|int|bool|float",
                ));
            }
            register.insert(name, value);
        }
        self.request.register_stack.push(register);
        Ok(String::new())
    }

    /// `COA_INT` and `USER_INT`: hands the configuration over for uncached rendering.
    pub(crate) fn not_cached(&mut self, conf: &TypoScriptArray, kind: &str) -> String {
        if kind == "COA" && conf.is_empty() {
            return String::new();
        }
        let subst_key = format!("INT_SCRIPT.{}", self.unique_hash());
        self.request.page_parts.not_cached.push(NotCachedElement {
            subst_key: subst_key.clone(),
            kind: kind.to_string(),
            conf: conf.clone(),
            content: String::new(),
            post_user_func: String::new(),
            state: self.state(),
        });
        format!("<!--{subst_key}-->")
    }
}
