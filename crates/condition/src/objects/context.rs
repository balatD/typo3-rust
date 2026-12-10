//! `Context` with its aspects, `DateTimeImmutable` and `Features`.

use std::rc::Rc;

use typo3_php::datetime::{DateTime, TimeZone};
use typo3_php::{Array, Error, Key, Object, Value};

use crate::exception::throw;
use crate::php::Call;

const PROPERTY_NOT_FOUND: &str =
    "TYPO3\\CMS\\Core\\Context\\Exception\\AspectPropertyNotFoundException";
const ASPECT_NOT_FOUND: &str = "TYPO3\\CMS\\Core\\Context\\Exception\\AspectNotFoundException";

fn property_not_found(name: &[u8], class: &str, code: i64) -> Error {
    throw(
        PROPERTY_NOT_FOUND,
        code,
        format!(
            "Property \"{}\" not found in Aspect \"{class}\".",
            String::from_utf8_lossy(name)
        ),
    )
}

/// `Features`: `$GLOBALS['TYPO3_CONF_VARS']['SYS']['features']`.
pub struct Features {
    features: Array,
}

const ALWAYS_ACTIVE_FEATURES: [&str; 10] = [
    "security.usePasswordPolicyForFrontendUsers",
    "security.backend.enforceContentSecurityPolicy",
    "subrequestPageErrors",
    "yamlImportsFollowDeclarationOrder",
    "security.frontend.htmlSanitizeParseFuncDefault",
    "runtimeDbQuotingOfTcaConfiguration",
    "fluidBasedPageModule",
    "simplifiedControllerActionDispatching",
    "unifiedPageTranslationHandling",
    "felogin.extbase",
];

impl Features {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Configuration\\Features";
    const METHODS: &'static [&'static str] = &["isFeatureEnabled"];

    pub fn new(features: Array) -> Self {
        Self { features }
    }

    /// `isFeatureEnabled()`.
    pub fn is_enabled(&self, name: &[u8]) -> bool {
        ALWAYS_ACTIVE_FEATURES
            .iter()
            .any(|feature| feature.as_bytes() == name)
            || matches!(
                self.features.get(&Key::from_bytes(name)),
                Some(Value::Bool(true))
            )
    }
}

impl Object for Features {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        crate::php::find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        call.expect(1, false)?;
        Ok(Value::Bool(
            self.is_enabled(&call.string(0, "featureName")?),
        ))
    }
}

/// `DateTimeImmutable` in UTC or with a fixed offset.
pub struct DateTimeObject {
    date_time: DateTime,
}

impl DateTimeObject {
    const METHODS: &'static [&'static str] =
        &["format", "getTimestamp", "getOffset", "getTimezone"];

    pub fn new(date_time: DateTime) -> Self {
        Self { date_time }
    }

    pub fn date_time(&self) -> DateTime {
        self.date_time
    }
}

impl Object for DateTimeObject {
    fn class_name(&self) -> &str {
        "DateTimeImmutable"
    }

    fn properties(&self) -> Array {
        let (timezone_type, timezone) = match self.date_time.timezone {
            TimeZone::Utc => (3, "UTC".to_string()),
            zone => (1, zone.name()),
        };
        [
            ("date", Value::from(self.date_time.format(b"Y-m-d H:i:s.u"))),
            ("timezone_type", Value::Int(timezone_type)),
            ("timezone", Value::from(timezone)),
        ]
        .into_iter()
        .collect()
    }

    fn has_method(&self, name: &str) -> bool {
        crate::php::find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new("DateTimeImmutable", Self::METHODS, name, arguments)?;
        match call.method {
            "format" => {
                call.expect_exactly(1)?;
                Ok(Value::from(
                    self.date_time.format(&call.internal_string(0, "format")?),
                ))
            }
            "getTimestamp" => {
                call.expect_exactly(0)?;
                Ok(Value::Int(self.date_time.timestamp))
            }
            "getOffset" => {
                call.expect_exactly(0)?;
                Ok(Value::Int(i64::from(self.date_time.offset())))
            }
            _ => {
                call.expect_exactly(0)?;
                Ok(Value::object(TimeZoneObject(self.date_time.timezone)))
            }
        }
    }
}

/// `DateTimeZone`.
struct TimeZoneObject(TimeZone);

impl Object for TimeZoneObject {
    fn class_name(&self) -> &str {
        "DateTimeZone"
    }

    fn has_method(&self, name: &str) -> bool {
        name.eq_ignore_ascii_case("getName")
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new("DateTimeZone", &["getName"], name, arguments)?;
        call.expect_exactly(0)?;
        Ok(Value::from(self.0.name()))
    }
}

/// `DateTimeAspect`.
pub struct DateTimeAspect {
    date_time: Rc<DateTimeObject>,
}

impl DateTimeAspect {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Context\\DateTimeAspect";
    const METHODS: &'static [&'static str] = &["get", "getDateTime"];

    pub fn new(date_time: DateTime) -> Self {
        Self {
            date_time: Rc::new(DateTimeObject::new(date_time)),
        }
    }

    pub fn date_time(&self) -> DateTime {
        self.date_time.date_time
    }
}

impl Object for DateTimeAspect {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        crate::php::find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        if call.method == "getDateTime" {
            return Ok(Value::Object(self.date_time.clone()));
        }
        call.expect(1, false)?;
        let property = call.string(0, "name")?;
        let date_time = self.date_time.date_time;
        Ok(match property.as_slice() {
            b"timestamp" => Value::Int(date_time.timestamp),
            b"iso" => Value::from(date_time.format(b"c")),
            b"timezone" => Value::from(date_time.format(b"e")),
            b"full" => Value::Object(self.date_time.clone()),
            b"accessTime" => Value::Int(date_time.timestamp - date_time.timestamp % 60),
            _ => return Err(property_not_found(&property, Self::CLASS, 1527778767)),
        })
    }
}

/// `VisibilityAspect`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VisibilityAspect {
    pub include_hidden_pages: bool,
    pub include_hidden_content: bool,
    pub include_deleted_records: bool,
    pub include_scheduled_records: bool,
}

impl VisibilityAspect {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Context\\VisibilityAspect";
    const METHODS: &'static [&'static str] = &[
        "get",
        "includeHidden",
        "includeHiddenPages",
        "includeHiddenContent",
        "includeScheduledRecords",
        "includeDeletedRecords",
    ];
}

impl Object for VisibilityAspect {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        crate::php::find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        Ok(Value::Bool(match call.method {
            "includeHidden" => self.include_hidden_content || self.include_hidden_pages,
            "includeHiddenPages" => self.include_hidden_pages,
            "includeHiddenContent" => self.include_hidden_content,
            "includeScheduledRecords" => self.include_scheduled_records,
            "includeDeletedRecords" => self.include_deleted_records,
            _ => {
                call.expect(1, false)?;
                let property = call.string(0, "name")?;
                match property.as_slice() {
                    b"includeHiddenPages" => self.include_hidden_pages,
                    b"includeHiddenContent" => self.include_hidden_content,
                    b"includeDeletedRecords" => self.include_deleted_records,
                    b"includeScheduledRecords" => self.include_scheduled_records,
                    _ => return Err(property_not_found(&property, Self::CLASS, 1527780439)),
                }
            }
        }))
    }
}

/// `UserAspect` of the frontend or backend user, as its `get()` reports it.
#[derive(Debug, Clone, Default)]
pub struct UserAspect {
    pub id: i64,
    pub username: String,
    pub is_logged_in: bool,
    pub is_admin: bool,
    /// The group ids, a PHP list.
    pub group_ids: Array,
    pub group_names: Vec<String>,
    /// `isUserOrGroupSet()`.
    pub is_user_or_group_set: bool,
}

impl UserAspect {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Context\\UserAspect";
    const METHODS: &'static [&'static str] = &[
        "get",
        "isLoggedIn",
        "isAdmin",
        "getGroupIds",
        "getGroupNames",
        "isUserOrGroupSet",
    ];

    fn group_names(&self) -> Value {
        Value::Array(self.group_names.iter().map(String::as_str).collect())
    }
}

impl Object for UserAspect {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        crate::php::find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        Ok(match call.method {
            "isLoggedIn" => Value::Bool(self.is_logged_in),
            "isAdmin" => Value::Bool(self.is_admin),
            "getGroupIds" => Value::Array(self.group_ids.clone()),
            "getGroupNames" => self.group_names(),
            "isUserOrGroupSet" => Value::Bool(self.is_user_or_group_set),
            _ => {
                call.expect(1, false)?;
                let property = call.string(0, "name")?;
                match property.as_slice() {
                    b"id" => Value::Int(self.id),
                    b"username" => Value::from(self.username.as_str()),
                    b"isLoggedIn" => Value::Bool(self.is_logged_in),
                    b"isAdmin" => Value::Bool(self.is_admin),
                    b"groupIds" => Value::Array(self.group_ids.clone()),
                    b"groupNames" => self.group_names(),
                    _ => return Err(property_not_found(&property, Self::CLASS, 1529996567)),
                }
            }
        })
    }
}

/// `WorkspaceAspect`: 0 is the live workspace.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkspaceAspect {
    pub id: i64,
}

impl WorkspaceAspect {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Context\\WorkspaceAspect";
    const METHODS: &'static [&'static str] = &["get", "getId", "isLive"];
}

impl Object for WorkspaceAspect {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        crate::php::find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        Ok(match call.method {
            "getId" => Value::Int(self.id),
            "isLive" => Value::Bool(self.id == 0),
            _ => {
                call.expect(1, false)?;
                let property = call.string(0, "name")?;
                match property.as_slice() {
                    b"id" => Value::Int(self.id),
                    b"isLive" => Value::Bool(self.id == 0),
                    b"isOffline" => Value::Bool(self.id != 0),
                    _ => return Err(property_not_found(&property, Self::CLASS, 1527779447)),
                }
            }
        })
    }
}

/// `LanguageAspect`.
#[derive(Debug, Clone)]
pub struct LanguageAspect {
    pub id: i64,
    /// `getContentId()`.
    pub content_id: i64,
    pub overlay_type: String,
    /// Language ids and markers like "pageNotFound", a PHP list.
    pub fallback_chain: Array,
}

impl Default for LanguageAspect {
    fn default() -> Self {
        Self {
            id: 0,
            content_id: 0,
            overlay_type: "includeFloating".to_string(),
            fallback_chain: Array::new(),
        }
    }
}

impl LanguageAspect {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Context\\LanguageAspect";
    const METHODS: &'static [&'static str] = &[
        "get",
        "getOverlayType",
        "getId",
        "getContentId",
        "getFallbackChain",
        "doOverlays",
        "getLegacyLanguageMode",
        "getLegacyOverlayType",
    ];

    fn legacy_language_mode(&self) -> &'static str {
        let only_off = self.fallback_chain.len() == 1
            && matches!(self.fallback_chain.get(&Key::Int(0)), Some(Value::String(s)) if s == b"off");
        if only_off {
            ""
        } else if self.fallback_chain.is_empty() {
            "strict"
        } else {
            "content_fallback"
        }
    }

    fn legacy_overlay_type(&self) -> &'static str {
        match self.overlay_type.as_str() {
            "includeFloating" | "on" => "hideNonTranslated",
            "mixed" => "1",
            _ => "0",
        }
    }
}

impl Object for LanguageAspect {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        crate::php::find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        Ok(match call.method {
            "getOverlayType" => Value::from(self.overlay_type.as_str()),
            "getId" => Value::Int(self.id),
            "getContentId" => Value::Int(self.content_id),
            "getFallbackChain" => Value::Array(self.fallback_chain.clone()),
            "doOverlays" => Value::Bool(self.content_id > 0 && self.overlay_type != "off"),
            "getLegacyLanguageMode" => Value::from(self.legacy_language_mode()),
            "getLegacyOverlayType" => Value::from(self.legacy_overlay_type()),
            _ => {
                call.expect(1, false)?;
                let property = call.string(0, "name")?;
                match property.as_slice() {
                    b"id" => Value::Int(self.id),
                    b"contentId" => Value::Int(self.content_id),
                    b"fallbackChain" => Value::Array(self.fallback_chain.clone()),
                    b"overlayType" => Value::from(self.overlay_type.as_str()),
                    b"legacyLanguageMode" => Value::from(self.legacy_language_mode()),
                    b"legacyOverlayType" => Value::from(self.legacy_overlay_type()),
                    _ => return Err(property_not_found(&property, Self::CLASS, 1530448504)),
                }
            }
        })
    }
}

/// The aspects of a [`Context`].
pub struct Aspects {
    pub date: DateTimeAspect,
    pub visibility: VisibilityAspect,
    pub frontend_user: UserAspect,
    pub backend_user: UserAspect,
    pub workspace: WorkspaceAspect,
    pub language: LanguageAspect,
}

/// `Context` with the six aspects it always provides.
pub struct Context {
    date: Rc<DateTimeAspect>,
    visibility: Rc<VisibilityAspect>,
    frontend_user: Rc<UserAspect>,
    backend_user: Rc<UserAspect>,
    workspace: Rc<WorkspaceAspect>,
    language: Rc<LanguageAspect>,
}

impl Context {
    const CLASS: &'static str = "TYPO3\\CMS\\Core\\Context\\Context";
    const METHODS: &'static [&'static str] = &[
        "hasAspect",
        "getAspect",
        "getPropertyFromAspect",
        "setAspect",
        "unsetAspect",
    ];

    pub fn new(aspects: Aspects) -> Self {
        Self {
            date: Rc::new(aspects.date),
            visibility: Rc::new(aspects.visibility),
            frontend_user: Rc::new(aspects.frontend_user),
            backend_user: Rc::new(aspects.backend_user),
            workspace: Rc::new(aspects.workspace),
            language: Rc::new(aspects.language),
        }
    }

    /// The "date" aspect object.
    pub fn date(&self) -> Rc<DateTimeAspect> {
        self.date.clone()
    }

    pub fn frontend_user(&self) -> &UserAspect {
        &self.frontend_user
    }

    pub fn backend_user(&self) -> &UserAspect {
        &self.backend_user
    }

    pub fn workspace(&self) -> &WorkspaceAspect {
        &self.workspace
    }

    /// `getAspect()`; `None` stands for an `AspectNotFoundException`.
    pub fn aspect(&self, name: &[u8]) -> Option<Value> {
        Some(match name {
            b"date" => Value::Object(self.date.clone()),
            b"visibility" => Value::Object(self.visibility.clone()),
            b"frontend.user" => Value::Object(self.frontend_user.clone()),
            b"backend.user" => Value::Object(self.backend_user.clone()),
            b"workspace" => Value::Object(self.workspace.clone()),
            b"language" => Value::Object(self.language.clone()),
            _ => return None,
        })
    }
}

impl Object for Context {
    fn class_name(&self) -> &str {
        Self::CLASS
    }

    fn has_method(&self, name: &str) -> bool {
        crate::php::find_method(Self::METHODS, name).is_some()
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let call = Call::new(Self::CLASS, Self::METHODS, name, arguments)?;
        let not_found = |name: &[u8], code| {
            throw(
                ASPECT_NOT_FOUND,
                code,
                format!(
                    "No aspect named \"{}\" found.",
                    String::from_utf8_lossy(name)
                ),
            )
        };
        match call.method {
            "hasAspect" => {
                call.expect(1, false)?;
                Ok(Value::Bool(self.aspect(&call.string(0, "name")?).is_some()))
            }
            "getAspect" => {
                call.expect(1, false)?;
                let name = call.string(0, "name")?;
                self.aspect(&name)
                    .ok_or_else(|| not_found(&name, 1527777641))
            }
            "getPropertyFromAspect" => {
                call.expect(2, true)?;
                let name = call.string(0, "name")?;
                let property = call.string(1, "property")?;
                let aspect = self
                    .aspect(&name)
                    .ok_or_else(|| not_found(&name, 1527777868))?;
                match crate::php::call(&aspect, "get", vec![Value::String(property)]) {
                    Err(error) if error.class.starts_with(PROPERTY_NOT_FOUND) => {
                        Ok(call.arg(2).cloned().unwrap_or(Value::Null))
                    }
                    result => result,
                }
            }
            _ => Err(Error::new(
                "TYPO3\\CMS\\Rust\\NotPortedException",
                format!(
                    "{}::{}() changes the context, which conditions cannot do in the port",
                    Self::CLASS,
                    call.method
                ),
            )),
        }
    }
}
