//! What `ContentObjectRenderer` reads from the PSR-7 request, the DI container and PHP
//! globals, as explicit input.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_authentication::FrontendUser;
use typo3_authentication::security::{RequestToken, SecurityAspect};
use typo3_typoscript::TypoScriptArray;

use crate::page_cache::{CacheDataCollector, CacheInstruction};
use crate::renderer::{ContentObjectRenderer, RendererState};
use crate::{Array, Error, Value};

/// `frontend.page.information`. Root lines are keyed like upstream: the local root line
/// from 0 (site root) to the current page, the full root line from the current page
/// (highest key) down to the tree root (key 0).
#[derive(Debug, Clone, Default)]
pub struct PageInformation {
    pub id: i64,
    pub content_from_pid: i64,
    pub page_record: Array,
    pub root_line: Array,
    pub local_root_line: Array,
}

/// `Locale` of a site language.
#[derive(Debug, Clone, Default)]
pub struct Locale {
    /// `getName()`, e.g. "de-DE".
    pub name: String,
    pub language_code: String,
    pub country_code: Option<String>,
    /// `posixFormatted()`, e.g. "de_DE.UTF-8".
    pub posix: String,
}

/// The `language` request attribute.
#[derive(Debug, Clone, Default)]
pub struct SiteLanguage {
    pub typo3_language: String,
    pub locale: Locale,
    /// `toArray()`.
    pub configuration: Array,
}

/// The `site` request attribute.
#[derive(Debug, Clone, Default)]
pub struct Site {
    pub identifier: String,
    /// `getBase()` with base variants resolved.
    pub base: String,
    pub configuration: Array,
    /// What `getSettings()->get($key, '')` returns per key.
    pub settings: Array,
    pub default_language: SiteLanguage,
}

/// The `normalizedParams` request attribute, as far as `getIndpEnv` exposes it.
#[derive(Debug, Clone, Default)]
pub struct NormalizedParams {
    pub http_host: String,
    pub request_host_only: String,
    pub request_port: i64,
    pub path_info: String,
    pub query_string: String,
    pub request_uri: String,
    pub http_referer: String,
    pub request_host: String,
    pub request_url: String,
    pub request_script: String,
    pub request_dir: String,
    pub site_url: String,
    pub site_script: String,
    pub is_https: bool,
    pub is_behind_reverse_proxy: bool,
    pub script_name: String,
    pub document_root: String,
    pub script_filename: String,
    pub remote_address: String,
    pub remote_host: String,
    pub http_user_agent: String,
    pub http_accept_language: String,
    /// `getSitePath()`, the URL path prefix of public resources.
    pub site_path: String,
}

/// `TYPO3\CMS\Core\Context\Context`: aspect name → property → value. Objects (like the
/// `DateTimeImmutable` of `date:full`) are represented as `Value::Null`.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub aspects: IndexMap<String, IndexMap<String, Value>>,
}

/// One entry of `RegisterStack`.
pub type Register = IndexMap<String, Value>;

/// `frontend.register.stack`: never empty.
#[derive(Debug, Clone)]
pub struct RegisterStack {
    stack: Vec<Register>,
}

impl Default for RegisterStack {
    fn default() -> Self {
        RegisterStack {
            stack: vec![Register::new()],
        }
    }
}

impl RegisterStack {
    pub fn current(&self) -> &Register {
        self.stack.last().expect("the stack is never empty")
    }

    pub fn current_mut(&mut self) -> &mut Register {
        self.stack.last_mut().expect("the stack is never empty")
    }

    pub fn push(&mut self, register: Register) {
        self.stack.push(register);
    }

    pub fn pop(&mut self) -> Register {
        let register = self.stack.pop().expect("the stack is never empty");
        if self.stack.is_empty() {
            self.stack.push(Register::new());
        }
        register
    }

    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    /// The register at a depth (0 is the bottom), as long as it is on the stack.
    pub(crate) fn get_mut(&mut self, index: usize) -> Option<&mut Register> {
        self.stack.get_mut(index)
    }
}

/// An element `COA_INT`, `USER_INT` or `postUserFuncInt` hands over for uncached rendering.
#[derive(Debug, Clone)]
pub struct NotCachedElement {
    pub subst_key: String,
    /// "COA", "FUNC" or "POSTUSERFUNC".
    pub kind: String,
    pub conf: TypoScriptArray,
    /// The content `postUserFuncInt` received; empty otherwise.
    pub content: String,
    /// The function name of `postUserFuncInt`; empty otherwise.
    pub post_user_func: String,
    /// `cObjData`: the renderer the element is rendered with.
    pub(crate) state: RendererState,
}

/// `frontend.page.parts`.
#[derive(Debug, Clone, Default)]
pub struct PageParts {
    pub last_changed: i64,
    pub not_cached: Vec<NotCachedElement>,
    /// `getHttpContentType()` once a plugin set it.
    pub http_content_type: Option<String>,
    /// `frontend.response.data`: status and headers of plugins.
    pub response_status: Option<u16>,
    pub response_headers: IndexMap<String, Vec<String>>,
}

/// A user function for `USER`, `preUserFunc` and `postUserFunc`: receives the renderer,
/// the content and the function's TypoScript configuration.
pub type UserFunction =
    Rc<dyn Fn(&mut ContentObjectRenderer<'_>, Value, &TypoScriptArray) -> Result<Value, Error>>;

/// Rust callbacks standing in for PHP callables like "Vendor\Class->method".
#[derive(Clone, Default)]
pub struct UserFunctions {
    functions: HashMap<String, UserFunction>,
}

impl UserFunctions {
    pub fn register(&mut self, name: &str, function: UserFunction) {
        self.functions.insert(name.to_string(), function);
    }

    pub(crate) fn get(&self, name: &str) -> Option<UserFunction> {
        self.functions.get(name).cloned()
    }
}

impl std::fmt::Debug for UserFunctions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.functions.keys()).finish()
    }
}

/// Resolves "LLL:" references for the `lll` data type; receives the reference and the
/// current site language.
pub type LabelResolver = Rc<dyn Fn(&str, Option<&SiteLanguage>) -> Result<Value, Error>>;

/// The request-scoped and global state a renderer works with.
#[derive(Clone, Default)]
pub struct Request {
    /// `$GLOBALS['EXEC_TIME']`.
    pub exec_time: i64,
    /// `time()` while the page is rendered.
    pub now: i64,
    pub page: PageInformation,
    /// The setup of `frontend.typoscript`, `None` if it has none.
    pub setup: Option<TypoScriptArray>,
    /// The settings (constants) tree of `frontend.typoscript` as array.
    pub settings: Option<TypoScriptArray>,
    /// `getConfigArray()` of `frontend.typoscript`.
    pub config: TypoScriptArray,
    pub site: Option<Site>,
    pub language: Option<SiteLanguage>,
    pub normalized_params: NormalizedParams,
    pub query_params: Array,
    pub parsed_body: Array,
    /// The `routing` attribute: what its getters return, by the lowercase name without "get".
    pub routing: IndexMap<String, Value>,
    /// `getMethod()`.
    pub method: String,
    /// The uploaded files with the names of their form fields.
    pub uploaded_files: Vec<(String, typo3_resource::UploadedFile)>,
    pub context: Context,
    /// `$GLOBALS` for the `global` data type.
    pub globals: Array,
    /// The process environment for `getenv`.
    pub env: IndexMap<String, String>,
    /// `Environment::getContext()`, e.g. "Production" or "Testing".
    pub application_context: String,
    /// `setlocale(LC_TIME, 0)`: that of the language, as if the system had all of them.
    pub system_locale: String,
    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS']['localization']['locales']['dependencies']`.
    pub locale_dependencies: IndexMap<String, Vec<String>>,
    /// `RequestId`, used by the production exception handler.
    pub request_id: String,
    /// The CSP nonce of `RequestId`, used by the debug output's stylesheet.
    pub nonce: String,
    /// Whether the debug output's stylesheet was emitted (a process-wide flag upstream).
    pub debugger_stylesheet_echoed: bool,
    pub register_stack: RegisterStack,
    pub page_parts: PageParts,
    /// `frontend.cache.collector`.
    pub cache_collector: Rc<RefCell<CacheDataCollector>>,
    /// `frontend.cache.instruction`.
    pub cache_instruction: CacheInstruction,
    /// `frontend.user`; `None` outside of the request pipeline.
    pub frontend_user: Option<Rc<RefCell<FrontendUser>>>,
    /// The `security` aspect with the nonces of the request.
    pub security: Option<Rc<RefCell<SecurityAspect>>>,
    pub user_functions: UserFunctions,
    pub labels: Option<LabelResolver>,
    /// Database, sites, routing and Fluid; `None` renders without an instance.
    pub services: Option<Rc<crate::services::Services>>,
    /// Whether `$GLOBALS['TYPO3_REQUEST']` holds the request, as in the request pipeline; the
    /// HTML sanitizer reads it.
    pub global_request: bool,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("exec_time", &self.exec_time)
            .field("page", &self.page)
            .field("site", &self.site)
            .field("language", &self.language)
            .field("register_stack", &self.register_stack)
            .field("user_functions", &self.user_functions)
            .finish_non_exhaustive()
    }
}

impl Request {
    /// A request token of `scope` with `params`, signed with the nonce of the request
    /// (`$token->toHashSignedJwt(SecurityAspect::provideIn($context)->provideNonce())`).
    pub fn request_token(&self, scope: &str, params: typo3_php::Array) -> Option<String> {
        let mut security = self.security.as_ref()?.borrow_mut();
        let mut token = RequestToken::create(scope, self.now);
        token.params = params;
        let nonce = security.nonce_pool.provide_signing_secret(self.now);
        Some(token.to_hash_signed_jwt(&nonce))
    }

    /// The language attribute, falling back to the site's default language.
    pub(crate) fn site_language(&self) -> Option<&SiteLanguage> {
        self.language
            .as_ref()
            .or(self.site.as_ref().map(|site| &site.default_language))
    }

    /// `DocType::createFromRequest()->isXmlCompliant()`.
    pub(crate) fn is_xml_compliant(&self) -> bool {
        let doctype = match self.config.get("doctype") {
            Some(typo3_typoscript::ArrayValue::Value(doctype)) => doctype.as_str(),
            _ => "html5",
        };
        matches!(
            doctype,
            "xhtml_trans" | "xhtml_strict" | "xhtml_basic" | "xhtml_11" | "xhtml+rdfa_10"
        )
    }
}
