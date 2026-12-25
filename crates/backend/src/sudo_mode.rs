//! Step-up authentication ("sudo mode"): `DataHandlerAuthenticationContext` for writes to fields
//! with an `authenticationContext`, `RouteDispatcher::assertSudoMode()` for routes with the
//! `sudoMode` option, `AccessStorage` with the claims and grants in the user session, the
//! `SudoModeInterceptor` middleware and `SudoModeController`. Also `DestroySessionHook`, as it
//! needs the session of the request.

use typo3_authentication::session::invalidate_all_sessions_by_user_id;
use typo3_datahandler::context::SecurityHooks;
use typo3_frontend::{Response, ServerRequest};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{Application, BackendRequest, Scope};
use crate::data_handler::to_data_handler_error;
use crate::event::{SudoModeRequiredEvent, SudoModeVerifyEvent};
use crate::php::{path, to_int, to_string};
use crate::routing::{ReferenceType, Route};
use crate::security::HashAlgo;
use crate::shell::{Shell, json, json_decode};
use crate::template::ModuleTemplate;
use crate::uri_builder::UriBuilder;

const CLAIM_KEY: &str = "backend.sudo-mode.claim";
const GRANT_KEY: &str = "backend.sudo-mode.grant";
const CLAIM_LIFETIME: i64 = 300;
/// `json_decode()` of the stored items gives up below this depth.
const STORAGE_DEPTH: usize = 16;

const CONTROLLER: &str = "TYPO3\\CMS\\Backend\\Controller\\Security\\SudoModeController";
const VERIFICATION_REQUIRED: &str =
    "TYPO3\\CMS\\Backend\\Security\\SudoMode\\Exception\\VerificationRequiredException";
const REQUEST_GRANTED: &str =
    "TYPO3\\CMS\\Backend\\Security\\SudoMode\\Exception\\RequestGrantedException";
const LABELS: &str = "EXT:backend/Resources/Private/Language/SudoMode.xlf";

/// `RouteAccessSubject` or `TableAccessSubject`.
#[derive(Debug, Clone)]
struct Subject {
    kind: SubjectKind,
    subject: String,
    lifetime: String,
    group: Option<String>,
    once: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubjectKind {
    Route,
    Table,
}

impl Subject {
    fn new(kind: SubjectKind, subject: String, settings: &Array) -> Self {
        let text = |name: &str| {
            settings
                .get(&Key::from(name))
                .filter(|value| !value.is_null())
                .map(to_string)
        };
        Self {
            kind,
            subject,
            lifetime: text("lifetime").unwrap_or_else(|| "veryShort".into()),
            group: text("group"),
            once: settings.get(&Key::from("once")).is_some_and(Value::to_bool),
        }
    }

    fn identity(&self) -> String {
        match self.kind {
            SubjectKind::Route => format!("route:{}", self.subject),
            SubjectKind::Table => format!("table:{}", self.subject),
        }
    }

    /// `AccessLifetime::inSeconds()`.
    fn lifetime_in_seconds(&self) -> Result<i64, Error> {
        Ok(60
            * match self.lifetime.as_str() {
                "veryShort" => 5,
                "short" => 10,
                "medium" => 15,
                "long" => 30,
                "veryLong" => 60,
                other => {
                    return Err(Error::unsupported(format!("the access lifetime {other}")));
                }
            })
    }

    /// `jsonSerialize()`.
    fn to_value(&self) -> Value {
        let class = match self.kind {
            SubjectKind::Route => "RouteAccessSubject",
            SubjectKind::Table => "TableAccessSubject",
        };
        let mut value: Array = [
            (
                "class",
                Value::from(format!(
                    "TYPO3\\CMS\\Backend\\Security\\SudoMode\\Access\\{class}"
                )),
            ),
            ("identity", Value::from(self.identity())),
            ("subject", Value::from(self.subject.as_str())),
            ("lifetime", Value::from(self.lifetime.as_str())),
            (
                "group",
                self.group.as_deref().map_or(Value::Null, Value::from),
            ),
        ]
        .into_iter()
        .collect();
        if self.kind == SubjectKind::Table {
            value.insert("once", self.once);
        }
        Value::Array(value)
    }

    /// `AccessFactory::buildSubjectFromArray()`.
    fn from_array(value: &Array) -> Self {
        let is_route = value
            .get(&Key::from("class"))
            .map(to_string)
            .is_some_and(|class| class.ends_with("\\RouteAccessSubject"));
        let kind = if is_route {
            SubjectKind::Route
        } else {
            SubjectKind::Table
        };
        let subject = value.get(&Key::from("subject")).map(to_string);
        Self::new(kind, subject.unwrap_or_default(), value)
    }

    /// `subjectMatchesItem()`.
    fn matches(&self, item: &Value) -> bool {
        let Value::Array(item) = item else {
            return false;
        };
        let stored = |name: &str| {
            path(item, &["subject", name])
                .filter(|value| !value.is_null())
                .map(to_string)
        };
        stored("identity") == Some(self.identity())
            || (self.group.is_some() && stored("group") == self.group)
    }
}

/// `fetchItems()`: the claims or grants of the session that have not expired.
fn fetch_items(scope: &Scope<'_>, key: &str) -> Result<Array, Error> {
    let stored = scope
        .user
        .borrow()
        .as_ref()
        .and_then(|user| user.session_data(key))
        .map(|value| to_string(&value))
        .unwrap_or_default();
    let items = match json_decode(&stored) {
        Some(value) if depth(&value) > STORAGE_DEPTH => Array::new(),
        Some(Value::Array(items)) => items,
        _ => Array::new(),
    };
    let valid: Array = items
        .iter()
        .filter(|(_, item)| {
            let Value::Array(item) = item else {
                return false;
            };
            path(item, &["expiration"]).map_or(0, to_int) >= scope.globals.exec_time
        })
        .map(|(id, item)| (id.clone(), item.clone()))
        .collect();
    if valid.len() < items.len() {
        commit_items(scope, key, &valid)?;
    }
    Ok(valid)
}

fn depth(value: &Value) -> usize {
    match value {
        Value::Array(array) => 1 + array.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

fn commit_items(scope: &Scope<'_>, key: &str, items: &Array) -> Result<(), Error> {
    let items = json(&Value::Array(items.clone()), 0);
    let mut user = scope.user.borrow_mut();
    let user = user.as_mut().expect("logged-in user");
    user.set_and_save_session_data(&scope.auth(), key, Value::from(items))
}

/// `findGrantsBySubject()`: the identities of the grants.
fn grants_of(scope: &Scope<'_>, subject: &Subject) -> Result<Vec<Key>, Error> {
    Ok(fetch_items(scope, GRANT_KEY)?
        .iter()
        .filter(|(_, item)| subject.matches(item))
        .map(|(identity, _)| identity.clone())
        .collect())
}

/// Stores a claim for the request (`addClaim()`) and stops it until the user has confirmed it;
/// [`intercept`] answers instead.
fn verification_required(
    scope: &Scope<'_>,
    request: &BackendRequest,
    origin: &str,
    subjects: &[Subject],
    code: i64,
    message: &str,
) -> Result<(), Error> {
    let server = &request.server;
    let strings = |entries: &mut dyn Iterator<Item = (&String, &String)>| -> Value {
        Value::Array(
            entries
                .map(|(name, value)| (name.as_str(), Value::from(value.as_str())))
                .collect(),
        )
    };
    let headers: Array = server
        .headers
        .all()
        .iter()
        .map(|(name, values)| {
            let values: Array = values.iter().map(|v| Value::from(v.as_str())).collect();
            (name.as_str(), Value::Array(values))
        })
        .collect();
    let instruction: Array = [
        ("method", Value::from(server.method.as_str())),
        ("uri", Value::from(server.uri.to_string())),
        (
            "parsedBody",
            request.body.clone().map_or(Value::Null, Value::Array),
        ),
        ("queryParams", Value::Array(request.query.clone())),
        ("serverParams", strings(&mut server.server_params.iter())),
        ("headers", Value::Array(headers)),
    ]
    .into_iter()
    .collect();
    let id = crate::php::random_hex(40);
    let claim: Array = [
        (
            "subjects",
            Value::Array(subjects.iter().map(Subject::to_value).collect()),
        ),
        ("instruction", Value::Array(instruction)),
        (
            "expiration",
            Value::Int(scope.globals.exec_time + CLAIM_LIFETIME),
        ),
        ("origin", Value::from(origin)),
        ("id", Value::from(id.as_str())),
    ]
    .into_iter()
    .collect();
    let event = scope.instance.events.dispatch(|| SudoModeRequiredEvent {
        claim: claim.clone(),
        verification_required: true,
    })?;
    if event.is_some_and(|event| !event.verification_required) {
        return Ok(());
    }
    *scope.sudo_mode_claim.borrow_mut() = Some(claim);
    Err(Error::exception(VERIFICATION_REQUIRED, code, message))
}

/// Whether the error is the `VerificationRequiredException`, which no controller may catch.
pub(crate) fn is_verification_required(error: &Error) -> bool {
    matches!(error, Error::Exception { class, .. } if class == VERIFICATION_REQUIRED)
}

/// `RouteDispatcher::assertSudoMode()`. The search for a matching claim never finds one, as
/// claims have several subjects upstream while it looks for one.
pub(crate) fn assert_route(
    scope: &Scope<'_>,
    request: &BackendRequest,
    route: &Route,
) -> Result<(), Error> {
    let context = &scope.instance.application_context;
    let Some(settings) = &route.sudo_mode else {
        return Ok(());
    };
    if context == "Development" || context.starts_with("Development/") {
        return Ok(());
    }
    let subject = Subject::new(
        SubjectKind::Route,
        route.path.trim_end_matches('/').to_string(),
        settings,
    );
    if !grants_of(scope, &subject)?.is_empty() {
        return Ok(());
    }
    verification_required(
        scope,
        request,
        "TYPO3\\CMS\\Backend\\Http\\RouteDispatcher",
        &[subject],
        1605812020,
        "Sudo Mode Confirmation Required",
    )
}

/// The hooks of the DataHandler of a backend request.
pub(crate) struct Hooks<'s, 'a> {
    pub shell: &'s Shell<'s, 'a>,
}

impl Hooks<'_, '_> {
    /// `buildSubjects()`: the guarded columns of a record in the order of the TCA.
    fn subjects(&self, table: &str, id: &str) -> Vec<(String, Subject)> {
        let tca = &self.shell.scope.instance.tca;
        let columns = tca.table(table).and_then(|table| table.get("columns"));
        let columns = columns.and_then(serde_json::Value::as_object);
        columns
            .into_iter()
            .flatten()
            .filter_map(|(name, column)| {
                let settings = column.get("authenticationContext")?;
                let Value::Array(settings) = crate::snapshot::php_value(settings) else {
                    return None;
                };
                let subject = format!("{table}.{name}.{id}");
                Some((
                    name.clone(),
                    Subject::new(SubjectKind::Table, subject, &settings),
                ))
            })
            .collect()
    }

    /// `requireVerification()` of the subjects without grant.
    fn require(&self, required: Vec<Subject>) -> Result<(), Error> {
        if required.is_empty() {
            return Ok(());
        }
        verification_required(
            self.shell.scope,
            self.shell.request,
            "TYPO3\\CMS\\Backend\\Hooks\\DataHandlerAuthenticationContext",
            &required,
            1743597646,
            "Authentication Context Confirmation Required",
        )
    }

    fn check_write(&self, table: &str, id: &str, fields: &Array) -> Result<(), Error> {
        let scope = self.shell.scope;
        let mut required = Vec::new();
        let mut used = Vec::new();
        for (column, subject) in self.subjects(table, id) {
            let grants = grants_of(scope, &subject)?;
            if grants.is_empty() {
                let position = fields
                    .keys()
                    .position(|key| *key == Key::from(column.as_str()));
                required.extend(position.map(|position| (position, subject)));
            } else if subject.once {
                used.extend(grants);
            }
        }
        required.sort_by_key(|(position, _)| *position);
        self.require(required.into_iter().map(|(_, subject)| subject).collect())?;
        // consumeNonRepeatableGrants()
        if !used.is_empty() {
            let mut grants = fetch_items(scope, GRANT_KEY)?;
            for identity in used {
                grants.remove(&identity);
            }
            commit_items(scope, GRANT_KEY, &grants)?;
        }
        Ok(())
    }

    fn check_copy(&self, table: &str) -> Result<(), Error> {
        let mut required = Vec::new();
        for (_, subject) in self.subjects(table, "NEW") {
            if grants_of(self.shell.scope, &subject)?.is_empty() {
                required.push(subject);
            }
        }
        self.require(required)
    }

    fn destroy_sessions_of(&self, table: &str, id: i64) -> Result<(), Error> {
        let scope = self.shell.scope;
        let ctx = scope.auth();
        if table == "fe_users" {
            return invalidate_all_sessions_by_user_id(&ctx.database, "fe_sessions", id);
        }
        let mut user = scope.user.borrow_mut();
        user.as_mut()
            .expect("logged-in user")
            .invalidate_sessions(&ctx, id)
    }
}

impl SecurityHooks for Hooks<'_, '_> {
    fn password_changed(&self, table: &str, id: i64) -> Result<(), typo3_datahandler::Error> {
        self.destroy_sessions_of(table, id)
            .map_err(to_data_handler_error)
    }

    fn before_write(
        &self,
        table: &str,
        id: &str,
        fields: &Array,
    ) -> Result<(), typo3_datahandler::Error> {
        let id = if id.starts_with("NEW") { "NEW" } else { id };
        self.check_write(table, id, fields)
            .map_err(to_data_handler_error)
    }

    fn before_copy(&self, table: &str) -> Result<(), typo3_datahandler::Error> {
        self.check_copy(table).map_err(to_data_handler_error)
    }
}

/// `SudoModeInterceptor`.
pub(crate) fn intercept(
    scope: &Scope<'_>,
    request: &BackendRequest,
    error: Error,
) -> Result<Response, Error> {
    let Error::Exception { class, .. } = &error else {
        return Err(error);
    };
    let claim = match class.as_str() {
        VERIFICATION_REQUIRED | REQUEST_GRANTED => scope.sudo_mode_claim.borrow_mut().take(),
        _ => None,
    };
    let Some(claim) = claim else {
        return Err(error);
    };
    if class == REQUEST_GRANTED {
        return replay(scope, request, &claim);
    }
    let id = claim
        .get(&Key::from("id"))
        .map(to_string)
        .unwrap_or_default();
    let mut claims = fetch_items(scope, CLAIM_KEY)?;
    claims.insert(id.as_str(), claim);
    commit_items(scope, CLAIM_KEY, &claims)?;
    let is_ajax = request
        .route
        .as_ref()
        .is_some_and(|result| result.route.ajax);
    if !is_ajax {
        let uri = claim_uri(scope, request, "sudo_mode_module", "module", &id)?;
        return Ok(Response::redirect(&uri, 401, &[]));
    }
    let shell = Shell::new(scope, request)?;
    let initialization: Array = [
        (
            "verifyActionUri",
            Value::from(claim_uri(
                scope,
                request,
                "ajax_sudo_mode_control",
                "verify",
                &id,
            )?),
        ),
        (
            "allowInstallToolPassword",
            Value::Bool(is_system_maintainer(scope)),
        ),
        ("isAjax", Value::Bool(true)),
        ("labels", labels(&shell)?),
    ]
    .into_iter()
    .collect();
    Ok(json_response(
        &[("sudoModeInitialization", Value::Array(initialization))],
        422,
    ))
}

/// `handleRequestGrantedException()`: a redirect to the original URI, or the original request
/// again with the cookies of this one.
fn replay(scope: &Scope<'_>, request: &BackendRequest, claim: &Array) -> Result<Response, Error> {
    let instruction = match claim.get(&Key::from("instruction")) {
        Some(Value::Array(instruction)) => instruction,
        _ => return Err(Error::engine("a claim without instruction")),
    };
    let text = |name: &str| {
        instruction
            .get(&Key::from(name))
            .map(to_string)
            .unwrap_or_default()
    };
    let array = |name: &str| match instruction.get(&Key::from(name)) {
        Some(Value::Array(array)) => Some(array),
        _ => None,
    };
    let method = text("method");
    if method == "GET" {
        return Ok(Response::redirect(&text("uri"), 303, &[]));
    }
    let uri = typo3_site::uri::Uri::parse(&text("uri"))
        .map_err(|error| Error::exception(error.class, error.code, error.message))?;
    let mut headers = typo3_frontend::Headers::default();
    for (name, values) in array("headers").into_iter().flat_map(Array::iter) {
        if let Value::Array(values) = values {
            headers.add(
                &crate::php::key_string(name),
                values.values().map(to_string).collect(),
            );
        }
    }
    let replayed = ServerRequest {
        method,
        uri,
        headers,
        server_params: array("serverParams")
            .into_iter()
            .flat_map(Array::iter)
            .map(|(name, value)| (crate::php::key_string(name), to_string(value)))
            .collect(),
        cookie_params: request.server.cookie_params.clone(),
        query_params: array("queryParams")
            .map(typo3_frontend::php_to_site_array)
            .unwrap_or_default(),
        parsed_body: array("parsedBody").map(typo3_frontend::php_to_site_array),
        report: None,
        uploaded_files: Vec::new(),
    };
    let mut globals = scope.globals.clone();
    globals.uploaded_files = Vec::new();
    Application::new(scope.instance, scope.backend).handle_as_sub_request(
        replayed,
        globals,
        &scope.user,
    )
}

fn is_system_maintainer(scope: &Scope<'_>) -> bool {
    scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(|user| user.is_system_maintainer(&scope.auth()))
}

fn labels(shell: &Shell<'_, '_>) -> Result<Value, Error> {
    let labels = shell
        .language()
        .labels_from_resource(LABELS)
        .map_err(crate::controller::localization_error)?;
    Ok(Value::Array(
        labels
            .into_iter()
            .map(|(key, label)| (key, label.map_or(Value::Null, Value::from)))
            .collect(),
    ))
}

fn json_response(content: &[(&str, Value)], status: u16) -> Response {
    let content: Array = content.iter().cloned().collect();
    crate::controller::json_response(
        &json(&Value::Array(content), crate::tree::JSON_RESPONSE_FLAGS),
        status,
    )
}

/// The signature of a claim id for one action.
fn claim_hash(scope: &Scope<'_>, action: &str, id: &str) -> String {
    let peppers: Array = [CONTROLLER, action].into_iter().map(Value::from).collect();
    scope
        .backend
        .hash
        .hmac(id, &json(&Value::Array(peppers), 0), HashAlgo::Sha3_256)
}

/// The URI of an action of the controller for a claim.
fn claim_uri(
    scope: &Scope<'_>,
    request: &BackendRequest,
    route: &str,
    action: &str,
    id: &str,
) -> Result<String, Error> {
    let parameters: Array = [
        ("claim", Value::from(id)),
        ("hash", Value::from(claim_hash(scope, action, id))),
    ]
    .into_iter()
    .collect();
    UriBuilder::new(scope, request).build_uri_from_route(
        route,
        &parameters,
        ReferenceType::AbsolutePath,
    )
}

/// `resolveClaimFromRequest()`.
fn resolve_claim(
    scope: &Scope<'_>,
    request: &BackendRequest,
    action: &str,
) -> Result<Option<(String, Array)>, Error> {
    let parameter = |name: &str| {
        request
            .query
            .get(&Key::from(name))
            .map(to_string)
            .unwrap_or_default()
    };
    let (id, hash) = (parameter("claim"), parameter("hash"));
    if id.is_empty()
        || !crate::password_hashing::constant_time_eq(
            claim_hash(scope, action, &id).as_bytes(),
            hash.as_bytes(),
        )
    {
        return Ok(None);
    }
    Ok(
        match fetch_items(scope, CLAIM_KEY)?.get(&Key::from(id.as_str())) {
            Some(Value::Array(claim)) => Some((id, claim.clone())),
            _ => None,
        },
    )
}

fn redirect_to_error(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let uri = UriBuilder::new(scope, request).build_uri_from_route(
        "sudo_mode_error",
        &Array::new(),
        ReferenceType::AbsolutePath,
    )?;
    Ok(Response::redirect(&uri, 302, &[]))
}

/// `moduleAction()`: the page asking for the password.
pub(crate) fn module_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let Some((id, _)) = resolve_claim(scope, request, "module")? else {
        return redirect_to_error(scope, request);
    };
    let shell = Shell::new(scope, request)?;
    let username = scope
        .user
        .borrow()
        .as_ref()
        .and_then(|user| user.user_field("username").map(to_string))
        .unwrap_or_default();
    let configuration: Array = [(
        "username",
        Value::from(crate::php::htmlspecialchars(&username)),
    )]
    .into_iter()
    .collect();
    let typo3: Array = [("configuration", Value::Array(configuration))]
        .into_iter()
        .collect();
    shell
        .renderer
        .borrow_mut()
        .java_script_renderer_mut()
        .add_global_assignment([("TYPO3", Value::Array(typo3))].into_iter().collect());
    let variables: Array = [
        (
            "verifyActionUri",
            Value::from(claim_uri(
                scope,
                request,
                "ajax_sudo_mode_control",
                "verify",
                &id,
            )?),
        ),
        (
            "allowInstallToolPassword",
            Value::Bool(is_system_maintainer(scope)),
        ),
        ("labels", labels(&shell)?),
    ]
    .into_iter()
    .collect();
    ModuleTemplate::new(&shell, "")?.render_response(Some("SudoMode/Module"), None, variables)
}

/// `errorAction()`: the claim does not exist or has expired.
pub(crate) fn error_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let variables: Array = [
        (
            "cancelUri",
            Value::from(crate::application::backend_path_from_request(
                scope, request,
            )),
        ),
        ("cancelTarget", Value::from("_top")),
        ("labels", labels(&shell)?),
    ]
    .into_iter()
    .collect();
    ModuleTemplate::new(&shell, "")?.render_response(Some("SudoMode/Error"), None, variables)
}

/// `applyAction()`: the original request runs; its own check looks for the grant.
pub(crate) fn apply_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let Some((id, claim)) = resolve_claim(scope, request, "apply")? else {
        return redirect_to_error(scope, request);
    };
    let mut claims = fetch_items(scope, CLAIM_KEY)?;
    claims.remove(&Key::from(id.as_str()));
    commit_items(scope, CLAIM_KEY, &claims)?;
    *scope.sudo_mode_claim.borrow_mut() = Some(claim);
    Err(Error::exception(
        REQUEST_GRANTED,
        1605873757,
        "Replay request",
    ))
}

/// `verifyAction()`: grants the subjects of the claim for the right password.
pub(crate) fn verify_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let message = |message: &str| ("message", Value::from(message));
    let Some((id, claim)) = resolve_claim(scope, request, "verify")? else {
        return Ok(json_response(&[message("bad-request")], 400));
    };
    let field = |name: &str| request.body.as_ref()?.get(&Key::from(name));
    let password = field("password").map(to_string).unwrap_or_default();
    let use_install_tool_password =
        field("useInstallToolPassword").is_some_and(Value::to_bool) && is_system_maintainer(scope);
    let event = scope.instance.events.dispatch(|| SudoModeVerifyEvent {
        claim: claim.clone(),
        password: password.clone(),
        use_install_tool_password,
        verified: false,
    })?;
    let verified = if event.is_some_and(|event| event.verified) {
        true
    } else if use_install_tool_password {
        verify_install_tool_password(scope, &password)?
    } else {
        let mut user = scope.user.borrow_mut();
        user.as_mut()
            .expect("logged-in user")
            .verify_password(&scope.auth(), &password)?
    };
    if !verified {
        return Ok(json_response(&[message("invalidPassword")], 403));
    }
    let mut grants = fetch_items(scope, GRANT_KEY)?;
    if let Some(Value::Array(subjects)) = claim.get(&Key::from("subjects")) {
        for subject in subjects.values() {
            let Value::Array(subject) = subject else {
                continue;
            };
            let subject = Subject::from_array(subject);
            let expiration = scope.globals.exec_time + subject.lifetime_in_seconds()?;
            let grant: Array = [
                ("subject", subject.to_value()),
                ("expiration", Value::Int(expiration)),
            ]
            .into_iter()
            .collect();
            grants.insert(subject.identity(), grant);
        }
    }
    commit_items(scope, GRANT_KEY, &grants)?;
    let uri = claim_uri(scope, request, "sudo_mode_apply", "apply", &id)?;
    let redirect: Array = [("uri", Value::from(uri))].into_iter().collect();
    Ok(json_response(
        &[
            message("accessGranted"),
            ("redirect", Value::Array(redirect)),
        ],
        200,
    ))
}

/// `PasswordVerification::verifyInstallToolPassword()`.
fn verify_install_tool_password(scope: &Scope<'_>, password: &str) -> Result<bool, Error> {
    let hash = scope.backend.be_string(&["installToolPassword"]);
    if password.is_empty() {
        return Ok(false);
    }
    let ctx = scope.auth();
    let factory = ctx.password_hash_factory();
    match factory.get(&hash, "BE") {
        Ok(instance) => instance.check_password(password.as_bytes(), &hash),
        Err(Error::Exception { class, .. })
            if class.ends_with("\\InvalidPasswordHashException") =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}
