//! `BackendUserAuthentication` with the parts of `AbstractUserAuthentication` and the core
//! `AuthenticationService` a backend login runs through, the groups and permissions of
//! `fetchGroupData()`, and `writelog()` into `sys_log`.

use indexmap::IndexMap;
use typo3_database::{Restriction, Restrictions, Row, Value as DbValue};
use typo3_php::{Array, Key, Value};

use crate::database::database_error;
use crate::event::{
    AfterUserLoggedInEvent, BeforeLoadedUserTsConfigEvent, BeforeRequestTokenProcessedEvent,
    BeforeUserLogoutEvent, EventRequest, LoginAttemptFailedEvent, User,
};
use crate::mfa::{Properties, Provider};
use crate::php::{path, to_int, to_string};
use crate::security::ReceivedRequestToken;
use crate::service::{self, AuthResult};
use crate::session::{CookieScope, SetCookieBehavior, UserSession};
use crate::{Context, Error};

/// `SystemLogType::LOGIN`.
const LOG_TYPE_LOGIN: i64 = 255;
const LOGIN_ACTION_LOGIN: i64 = 1;
const LOGIN_ACTION_LOGOUT: i64 = 2;
const LOGIN_ACTION_ATTEMPT: i64 = 3;
const ERROR_MESSAGE: i64 = 0;
const ERROR_SECURITY_NOTICE: i64 = 3;

/// The values of a login form (`getLoginFormData()`).
#[derive(Debug, Clone, Default)]
pub struct LoginData {
    pub status: Option<String>,
    pub uname: String,
    pub uident: String,
    pub uident_text: String,
}

/// What `start()` reads of the request: the cookies, the login form fields and the scope of
/// the session cookie.
pub struct LoginRequest<'r> {
    pub cookies: &'r IndexMap<String, String>,
    pub query: &'r Array,
    pub body: Option<&'r Array>,
    pub cookie_scope: CookieScope,
}

/// `Permission`: the bits of the page permissions.
pub struct Permission;

impl Permission {
    pub const NOTHING: i64 = 0;
    pub const PAGE_SHOW: i64 = 1;
    pub const PAGE_EDIT: i64 = 2;
    pub const PAGE_DELETE: i64 = 4;
    pub const PAGE_NEW: i64 = 8;
    pub const CONTENT_EDIT: i64 = 16;
    pub const ALL: i64 = 31;
}

/// `$this->groupData`: the comma separated lists of the user and its groups.
#[derive(Debug, Clone, Default)]
pub struct GroupData {
    lists: IndexMap<String, String>,
    /// `workspace_perms`, a bit field.
    pub workspace_perms: i64,
}

impl GroupData {
    /// The lists in assembly order.
    pub fn lists(&self) -> impl Iterator<Item = (&str, &str)> {
        self.lists
            .iter()
            .map(|(kind, list)| (kind.as_str(), list.as_str()))
    }

    /// `$this->groupData[$type]`, if set.
    pub fn get(&self, kind: &str) -> Option<&str> {
        self.lists.get(kind).map(String::as_str)
    }

    pub fn set(&mut self, kind: &str, list: String) {
        self.lists.insert(kind.to_string(), list);
    }

    fn append(&mut self, kind: &str, list: &str) {
        let entry = self.lists.entry(kind.to_string()).or_default();
        entry.push(',');
        entry.push_str(list);
    }
}

/// `$GLOBALS['BE_USER']`.
#[derive(Clone)]
pub struct BackendUser {
    /// The cookie name.
    pub name: String,
    /// Whether login form fields are read (`FrontendBackendUserAuthentication` has none).
    pub login_form_fields: bool,
    /// `$this->user`.
    pub user: Option<Array>,
    pub uc: Array,
    pub session: UserSession,
    pub set_cookie: SetCookieBehavior,
    pub login_session_started: bool,
    is_on_command_line: bool,
    failed_login: Option<Box<BackendUser>>,
    /// `-99` until the workspace is initialized.
    pub workspace: i64,
    pub user_groups_uid: Vec<i64>,
    pub user_groups: IndexMap<i64, Array>,
    pub group_data: GroupData,
    /// `$this->firstMainGroup`.
    pub first_main_group: i64,
    ts_config: Option<Array>,
}

pub fn row_to_array(row: &Row) -> Array {
    row.iter()
        .map(|(column, value)| {
            let value = match value {
                DbValue::Null => Value::Null,
                DbValue::Int(i) => Value::Int(*i),
                DbValue::Float(f) => Value::Float(*f),
                DbValue::Text(s) => Value::from(s.as_str()),
                DbValue::Bool(b) => Value::Bool(*b),
                DbValue::Blob(b) => Value::String(b.clone()),
            };
            (column.as_str(), value)
        })
        .collect()
}

pub(crate) fn field<'a>(record: &'a Array, name: &str) -> Option<&'a Value> {
    record.get(&Key::from(name))
}

/// `StringUtility::filter()`: strings pass, anything else becomes the default.
pub(crate) fn string_filter(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(bytes)) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

pub(crate) fn php_trim(value: &str) -> String {
    String::from_utf8_lossy(typo3_php::string::trim(value.as_bytes())).into_owned()
}

impl BackendUser {
    /// `new BackendUserAuthentication()` with an anonymous session.
    pub fn new(ctx: &Context<'_>) -> Self {
        Self {
            name: Self::cookie_name(ctx),
            login_form_fields: true,
            user: None,
            uc: Array::new(),
            session: ctx.session_manager().create_anonymous_session(),
            set_cookie: SetCookieBehavior::None,
            login_session_started: false,
            is_on_command_line: false,
            failed_login: None,
            workspace: -99,
            user_groups_uid: Vec::new(),
            user_groups: IndexMap::new(),
            group_data: GroupData::default(),
            first_main_group: 0,
            ts_config: None,
        }
    }

    /// A user of a known state without a session, for code acting on behalf of a user outside
    /// of a backend request (the DataHandler in scripts and tests): the user record, the group
    /// data `fetchGroupData()` assembled, the workspace, the user configuration and TSconfig.
    #[allow(clippy::too_many_arguments)]
    pub fn from_state(
        user: Array,
        group_data: GroupData,
        user_groups_uid: Vec<i64>,
        workspace: i64,
        first_main_group: i64,
        uc: Array,
        ts_config: Array,
    ) -> Self {
        Self {
            name: "be_typo_user".to_string(),
            login_form_fields: false,
            user: Some(user),
            uc,
            session: UserSession::non_fixated(String::new(), 0),
            set_cookie: SetCookieBehavior::None,
            login_session_started: false,
            is_on_command_line: false,
            failed_login: None,
            workspace,
            user_groups_uid,
            user_groups: IndexMap::new(),
            group_data,
            first_main_group,
            ts_config: Some(ts_config),
        }
    }

    /// The user TSconfig once `ts_config()` has assembled it (or `from_state()` set it).
    pub fn cached_ts_config(&self) -> Option<&Array> {
        self.ts_config.as_ref()
    }

    /// Replaces the assembled user TSconfig.
    pub fn set_ts_config(&mut self, ts_config: Array) {
        self.ts_config = Some(ts_config);
    }

    /// `BackendUserAuthentication::getCookieName()`.
    pub fn cookie_name(ctx: &Context<'_>) -> String {
        let name = ctx.be_string(&["cookieName"]).trim().to_string();
        if name.is_empty() {
            "be_typo_user".to_string()
        } else {
            name
        }
    }

    /// `new FrontendBackendUserAuthentication()`: no login form fields, no login logs.
    pub fn for_frontend(ctx: &Context<'_>) -> Self {
        Self {
            login_form_fields: false,
            ..Self::new(ctx)
        }
    }

    pub fn user_id(&self) -> Option<i64> {
        self.user
            .as_ref()
            .and_then(|user| field(user, "uid"))
            .map(to_int)
    }

    /// `!empty($this->user['uid'])`.
    pub fn is_logged_in(&self) -> bool {
        self.user
            .as_ref()
            .and_then(|user| field(user, "uid"))
            .is_some_and(Value::to_bool)
    }

    pub fn user_field(&self, name: &str) -> Option<&Value> {
        self.user.as_ref().and_then(|user| field(user, name))
    }

    pub fn is_admin(&self) -> bool {
        self.user_field("admin")
            .is_some_and(|admin| to_int(admin) & 1 == 1)
    }

    /// `getLoginFormData()`.
    pub fn login_form_data(&self, request: &LoginRequest<'_>) -> LoginData {
        if !self.login_form_fields {
            return LoginData::default();
        }
        let body = request.body;
        let body_field = |name: &str| body.and_then(|body| body.get(&Key::from(name)));
        let status =
            body_field("login_status").or_else(|| request.query.get(&Key::from("login_status")));
        let mut data = LoginData {
            status: string_filter(status),
            uname: string_filter(body_field("username")).unwrap_or_default(),
            uident: string_filter(body_field("userident")).unwrap_or_default(),
            uident_text: String::new(),
        };
        if data.status.as_deref() == Some("login") {
            data.status = data.status.as_deref().map(php_trim);
            data.uname = php_trim(&data.uname);
            data.uident = php_trim(&data.uident);
            data.uident_text = data.uident.clone();
        }
        data
    }

    /// `isActiveLogin()`.
    pub fn is_active_login(request: &LoginRequest<'_>) -> bool {
        let status = request
            .body
            .and_then(|body| body.get(&Key::from("login_status")))
            .or_else(|| request.query.get(&Key::from("login_status")));
        status.is_some_and(|status| to_string(status) == "login")
    }

    /// `start()`.
    pub fn start(&mut self, ctx: &Context<'_>, request: &LoginRequest<'_>) -> Result<(), Error> {
        self.user = None;
        let cookie = request.cookies.get(&self.name).cloned().unwrap_or_default();
        let manager = ctx.session_manager();
        self.session = manager.create_from_cookie_or_anonymous(
            &cookie,
            &request.cookie_scope,
            &ctx.hash.encryption_key,
        )?;
        let result = self.check_authentication(ctx, request);
        // The session of the first step lasts until the second one.
        if result.is_ok() || result.as_ref().is_err_and(Error::is_mfa_required) {
            self.set_cookie = SetCookieBehavior::Send;
        }
        result
    }

    fn check_authentication(
        &mut self,
        ctx: &Context<'_>,
        request: &LoginRequest<'_>,
    ) -> Result<(), Error> {
        let login_data = self.login_form_data(request);
        let status = login_data.status.as_deref();
        let mut active_login = false;
        let mut authenticated = false;
        if status == Some("logout") {
            let username = self
                .user_field("username")
                .map(to_string)
                .unwrap_or_default();
            self.writelog(
                ctx,
                LOG_TYPE_LOGIN,
                LOGIN_ACTION_LOGOUT,
                ERROR_MESSAGE,
                "User %s logged out",
                vec![Value::from(username)],
            )?;
            self.logoff(ctx)?;
        }
        let skip_session_update = request
            .query
            .get(&Key::from("skipSessionUpdate"))
            .is_some_and(Value::to_bool);
        let mut is_existing_session = false;
        let mut anonymous_session = false;
        let mut authenticated_user_from_session: Option<Array> = None;
        if !self.session.is_new() {
            if self.session.user_id().unwrap_or(0) > 0 {
                authenticated_user_from_session = self
                    .fetch_valid_user_from_session_or_destroy_session(ctx, skip_session_update)?;
            }
            is_existing_session = !self.session.is_new();
            anonymous_session = is_existing_session && self.session.is_anonymous();
        }
        if status == Some("login") {
            if !is_existing_session {
                active_login = true;
                if !login_data.uident.is_empty()
                    && login_data.uident != "0"
                    && !login_data.uname.is_empty()
                    && login_data.uname != "0"
                {
                    self.logoff(ctx)?;
                }
                if login_data.uname.to_ascii_lowercase().starts_with("_cli_") {
                    return Err(Error::exception(
                        "RuntimeException",
                        1270853931,
                        "TYPO3 Fatal Error: You have tried to login using a CLI user. Access prohibited!",
                    ));
                }
            }
            if anonymous_session {
                active_login = true;
            }
        }
        if active_login {
            let mut received = ctx.security.borrow().received_request_token.clone();
            let event = ctx.events.dispatch(|| BeforeRequestTokenProcessedEvent {
                user: User::Backend(Box::new(self.clone())),
                request: EventRequest::new(request, ctx.remote_address),
                request_token: received.clone(),
            })?;
            if let Some(event) = event {
                received = event.request_token;
            }
            let token = match received {
                ReceivedRequestToken::Token(token) => Some(token),
                _ => None,
            };
            if token.as_ref().map(|token| token.scope.as_str()) != Some("core/user-auth/be") {
                active_login = false;
                self.login_attempt_failed(ctx, request, &login_data)?;
            } else if let Some(identifier) = token.and_then(|token| token.signing_secret_identifier)
                && identifier.type_ == "nonce"
            {
                let mut security = ctx.security.borrow_mut();
                security.nonce_pool.revoke_signing_secret(&identifier.name);
            }
        }
        let mut possible_users: Vec<Array> = Vec::new();
        if active_login && let Some(user) = self.auth_service_get_user(ctx, &login_data)? {
            possible_users.push(user);
        }
        let mut candidate: Option<Array> = None;
        if possible_users.is_empty()
            && is_existing_session
            && !anonymous_session
            && let Some(user) = authenticated_user_from_session.clone()
        {
            possible_users.push(user.clone());
            candidate = Some(user);
            authenticated = true;
        }
        if !possible_users.is_empty() && !authenticated {
            for user in &possible_users {
                candidate = Some(user.clone());
                let result = self.auth_service_auth_user(ctx, &login_data, user)?;
                if result > 0 {
                    if result >= 200 {
                        authenticated = true;
                        break;
                    }
                    if result < 100 {
                        authenticated = true;
                    }
                } else {
                    authenticated = false;
                    break;
                }
                if authenticated {
                    break;
                }
            }
        } else if active_login {
            service::mimic_auth_user(ctx, "BE");
        }
        if authenticated {
            let candidate = candidate.unwrap_or_default();
            let candidate_uid = field(&candidate, "uid").map(to_int).unwrap_or(0);
            if !is_existing_session
                || anonymous_session
                || Some(candidate_uid) != self.session.user_id()
            {
                let session_data = self.session.data().clone();
                self.session = self.create_user_session(ctx, &candidate)?;
                if anonymous_session || is_existing_session {
                    self.session.override_data(session_data);
                }
                let mut merged = candidate.clone();
                if let Some(user) = &self.user {
                    for (key, value) in user.iter() {
                        merged.insert(key.clone(), value.clone());
                    }
                }
                self.user = Some(merged);
                self.login_session_started = true;
            } else {
                self.user = authenticated_user_from_session;
            }
            if active_login && !self.session.is_new() {
                self.session = ctx
                    .session_manager()
                    .regenerate_session(self.session.identifier())?;
            }
            self.unpack_uc();
            if active_login {
                let username = field(&candidate, "username")
                    .cloned()
                    .unwrap_or(Value::Null);
                self.writelog(
                    ctx,
                    LOG_TYPE_LOGIN,
                    LOGIN_ACTION_LOGIN,
                    ERROR_MESSAGE,
                    "User %s logged in from ###IP###",
                    vec![username],
                )?;
            }
            self.evaluate_mfa_requirements()?;
        } else if active_login {
            self.login_attempt_failed(ctx, request, &login_data)?;
        }
        Ok(())
    }

    /// `LoginAttemptFailedEvent`.
    fn login_attempt_failed(
        &mut self,
        ctx: &Context<'_>,
        request: &LoginRequest<'_>,
        login_data: &LoginData,
    ) -> Result<(), Error> {
        ctx.events.dispatch(|| LoginAttemptFailedEvent {
            user: User::Backend(Box::new(self.clone())),
            request: EventRequest::new(request, ctx.remote_address),
            login_data: login_data.without_password(),
        })?;
        self.failed_login = Some(Box::new(self.clone()));
        Ok(())
    }

    /// The user of a login that failed in `start()`, once. The backend sends the mail of the core.
    pub fn take_failed_login(&mut self) -> Option<Box<BackendUser>> {
        self.failed_login.take()
    }

    /// `fetchValidUserFromSessionOrDestroySession()`.
    fn fetch_valid_user_from_session_or_destroy_session(
        &mut self,
        ctx: &Context<'_>,
        skip_session_update: bool,
    ) -> Result<Option<Array>, Error> {
        if self.session.is_anonymous() {
            return Ok(None);
        }
        let Some(mut user) = service::raw_user_by_uid(
            ctx,
            "be_users",
            Self::user_restrictions(ctx),
            self.session.user_id().unwrap_or(0),
        )?
        else {
            return Ok(None);
        };
        user.insert("is_online", self.session.last_updated());
        let manager = ctx.session_manager();
        if !manager.has_expired(&self.session) {
            if !skip_session_update {
                self.session = manager.update_session_timestamp(self.session.clone())?;
            }
            Ok(Some(user))
        } else {
            self.logoff(ctx)?;
            self.session = manager.create_anonymous_session();
            Ok(None)
        }
    }

    /// `userConstraints()` of the backend: deleted, disabled, start/end time, root level and
    /// the storage page 0.
    fn user_restrictions(ctx: &Context<'_>) -> Restrictions {
        let mut restrictions = Restrictions::default_container(ctx.access_time());
        restrictions.add(Restriction::RootLevel {
            table_names: vec!["be_users".into()],
        });
        restrictions.add(Restriction::PageIdList {
            table_names: vec!["be_users".into()],
            page_ids: vec![0],
        });
        restrictions
    }

    /// `AuthenticationService::getUser()`.
    fn auth_service_get_user(
        &mut self,
        ctx: &Context<'_>,
        login: &LoginData,
    ) -> Result<Option<Array>, Error> {
        if login.status.as_deref() != Some("login") {
            return Ok(None);
        }
        if login.uident_text.is_empty() {
            self.writelog(
                ctx,
                LOG_TYPE_LOGIN,
                LOGIN_ACTION_ATTEMPT,
                ERROR_SECURITY_NOTICE,
                "Login-attempt from ###IP### for username '%s' with an empty password!",
                vec![Value::from(login.uname.as_str())],
            )?;
            return Ok(None);
        }
        let user = service::fetch_user_record(
            ctx,
            "be_users",
            Self::user_restrictions(ctx),
            &login.uname,
        )?;
        if user.is_none() {
            self.writelog(
                ctx,
                LOG_TYPE_LOGIN,
                LOGIN_ACTION_ATTEMPT,
                ERROR_SECURITY_NOTICE,
                "Login-attempt from ###IP###, username '%s' not found!",
                vec![Value::from(login.uname.as_str())],
            )?;
        }
        Ok(user)
    }

    /// `AuthenticationService::authUser()`.
    fn auth_service_auth_user(
        &mut self,
        ctx: &Context<'_>,
        login: &LoginData,
        user: &Array,
    ) -> Result<i64, Error> {
        let result = service::auth_user(ctx, "BE", "be_users", login, user)?;
        let details = match result {
            AuthResult::NoHashMethod => {
                "Login-attempt from ###IP###, username '%s', no suitable hash method found!"
            }
            AuthResult::WrongPassword => {
                "Login-attempt from ###IP###, username '%s', password not accepted!"
            }
            _ => return Ok(result.status()),
        };
        self.writelog(
            ctx,
            LOG_TYPE_LOGIN,
            LOGIN_ACTION_ATTEMPT,
            ERROR_SECURITY_NOTICE,
            details,
            vec![Value::from(login.uname.as_str())],
        )?;
        Ok(result.status())
    }

    /// `PasswordVerification::verifyBackendUserPassword()`: whether it is the password of the
    /// logged-in user; a wrong one is logged like a failed login.
    pub fn verify_password(&mut self, ctx: &Context<'_>, password: &str) -> Result<bool, Error> {
        let user = self.user.clone().unwrap_or_default();
        let login = LoginData {
            status: Some("sudo-mode".into()),
            uname: field(&user, "username").map(to_string).unwrap_or_default(),
            uident: password.to_string(),
            uident_text: php_trim(password),
        };
        Ok(self.auth_service_auth_user(ctx, &login, &user)? >= 200)
    }

    /// `SessionManager::invalidateAllSessionsByUserId()` of a user after a password change: the
    /// session of the request continues with a new identifier.
    pub fn invalidate_sessions(&mut self, ctx: &Context<'_>, uid: i64) -> Result<(), Error> {
        let sessions = ctx.session_manager();
        if self.user_id() != Some(uid) {
            return crate::session::invalidate_all_sessions_by_user_id(
                &ctx.database,
                "be_sessions",
                uid,
            );
        }
        self.session = sessions.regenerate_session(self.session.identifier())?;
        self.set_cookie = SetCookieBehavior::Send;
        sessions.remove_other_sessions(&self.session)
    }

    /// `createUserSession()` with `updateLoginTimestamp()`.
    fn create_user_session(
        &mut self,
        ctx: &Context<'_>,
        candidate: &Array,
    ) -> Result<UserSession, Error> {
        let uid = field(candidate, "uid").map(to_int).unwrap_or(0);
        let session =
            ctx.session_manager()
                .elevate_to_fixated_user_session(&self.session, uid, false)?;
        let mut values = Row::new();
        values.insert("lastlogin".into(), DbValue::Int(ctx.exec_time));
        ctx.database
            .update("be_users", &values, &[("uid", DbValue::Int(uid))])?;
        self.user
            .get_or_insert_with(Array::new)
            .insert("lastlogin", ctx.exec_time);
        Ok(session)
    }

    /// `unpack_uc()`.
    fn unpack_uc(&mut self) {
        let uc = self.user_field("uc").map(to_string).unwrap_or_default();
        if !uc.is_empty()
            && let Some(Value::Array(uc)) = typo3_php::serialize::unserialize(uc.as_bytes())
        {
            self.uc = uc;
        }
    }

    /// `evaluateMfaRequirements()`: an error for which [`Error::is_mfa_required`] is true until the
    /// user has passed the second step.
    fn evaluate_mfa_requirements(&self) -> Result<(), Error> {
        let has_passed = self.session.get("mfa").is_some_and(Value::to_bool);
        if !has_passed && self.first_mfa_provider().is_some() {
            return Err(crate::mfa::required());
        }
        Ok(())
    }

    /// The provider to ask for the second step.
    pub fn first_mfa_provider(&self) -> Option<Provider> {
        let user = self.user.as_ref()?;
        Provider::first_authentication_aware(&Properties::of(user), &self.uc)
    }

    /// `logoff()` (backend variant): form protection token, locked records, the session.
    pub fn logoff(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        if self.is_logged_in() {
            crate::form_protection::clean(ctx, self)?;
            if let Some(uid) = self.user_id().filter(|uid| *uid > 0) {
                ctx.database
                    .delete("sys_lockedrecords", &[("userid", DbValue::Int(uid))])?;
            }
        }
        let event = ctx.events.dispatch(|| BeforeUserLogoutEvent {
            user: User::Backend(Box::new(self.clone())),
            user_session: self.session.clone(),
            should_logout: true,
        })?;
        if event.is_some_and(|event| !event.should_logout) {
            return Ok(());
        }
        ctx.session_manager().remove_session(&self.session)?;
        self.session = ctx.session_manager().create_anonymous_session();
        self.user = None;
        if self.is_cookie_set(ctx) {
            self.set_cookie = SetCookieBehavior::Remove;
        }
        Ok(())
    }

    /// `isCookieSet()`: a new session with a session cookie, or the request's cookie.
    fn is_cookie_set(&self, ctx: &Context<'_>) -> bool {
        let lifetime = ctx.be_int(&["lifetime"]);
        lifetime > 0 || (self.session.is_new() && lifetime == 0)
    }

    /// `writelog()` through `LogEntryRepository::writeLogEntryForBackendUser()`.
    pub fn writelog(
        &self,
        ctx: &Context<'_>,
        log_type: i64,
        action: i64,
        error: i64,
        details: &str,
        data: Vec<Value>,
    ) -> Result<(), Error> {
        self.writelog_data(
            ctx,
            log_type,
            action,
            error,
            details,
            data.into_iter().collect(),
        )
    }

    pub fn writelog_data(
        &self,
        ctx: &Context<'_>,
        log_type: i64,
        action: i64,
        error: i64,
        details: &str,
        data: Array,
    ) -> Result<(), Error> {
        self.writelog_of_table(ctx, log_type, action, error, details, data, "")
    }

    /// `writelog()` with a table name.
    #[allow(clippy::too_many_arguments)]
    pub fn writelog_of_table(
        &self,
        ctx: &Context<'_>,
        log_type: i64,
        action: i64,
        error: i64,
        details: &str,
        mut data: Array,
        table: &str,
    ) -> Result<(), Error> {
        if let Some(original) = self.original_user_id_when_in_switch_user_mode() {
            data.insert("originalUser", original);
        }
        let log_data = if data.is_empty() {
            String::new()
        } else {
            typo3_php::format::json_encode(&Value::Array(data), 0)
                .map(|json| String::from_utf8_lossy(&json).into_owned())
                .unwrap_or_default()
        };
        let mut row = Row::new();
        row.insert("userid".into(), DbValue::Int(self.user_id().unwrap_or(0)));
        row.insert("type".into(), DbValue::Int(log_type));
        row.insert(
            "channel".into(),
            DbValue::Text(log_channel(log_type).into()),
        );
        row.insert(
            "level".into(),
            DbValue::Text(log_level(log_type, error).into()),
        );
        row.insert("action".into(), DbValue::Int(action));
        row.insert("error".into(), DbValue::Int(error));
        row.insert("details".into(), DbValue::Text(details.into()));
        row.insert("log_data".into(), DbValue::Text(log_data));
        row.insert("tablename".into(), DbValue::Text(table.into()));
        row.insert("recuid".into(), DbValue::Int(0));
        row.insert("IP".into(), DbValue::Text(ctx.log_ip.clone()));
        row.insert("tstamp".into(), DbValue::Int(ctx.exec_time));
        row.insert("event_pid".into(), DbValue::Int(-1));
        row.insert("workspace".into(), DbValue::Int(self.workspace));
        ctx.database.insert("sys_log", &row)
    }

    /// `isUserAllowedToLogin()`.
    pub fn is_user_allowed_to_login(&self, ctx: &Context<'_>) -> bool {
        ctx.be_int(&["adminOnly"]) == 0 || self.is_admin()
    }

    /// `initializeBackendLogin()`: groups and user configuration; whether the user logged in with
    /// this request, which calls for [`BackendUser::handle_user_logged_in`].
    pub fn initialize_backend_login(&mut self, ctx: &Context<'_>) -> Result<bool, Error> {
        self.fetch_group_data(ctx)?;
        self.backend_set_uc(ctx)?;
        let has_mfa = self.session.get("mfa").is_some_and(Value::to_bool);
        Ok(self.login_session_started && !has_mfa)
    }

    /// `new CommandLineUserAuthentication()`, nobody is logged in yet.
    pub fn on_command_line(ctx: &Context<'_>) -> Result<Self, Error> {
        if ![0, 2].contains(&ctx.be_int(&["adminOnly"])) {
            return Err(Error::exception(
                "RuntimeException",
                1483971855,
                "Login Error: TYPO3 is in maintenance mode at the moment. Only administrators are allowed access.",
            ));
        }
        let mut user = Self::new(ctx);
        user.is_on_command_line = true;
        Ok(user)
    }

    /// `CommandLineUserAuthentication::authenticate()`: the administrator `_cli_`, which is created if
    /// there is none. One that is hidden or not valid now is no user.
    pub fn log_in_on_command_line(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        const NAME: &str = "_cli_";
        let find = || {
            let restrictions = Self::user_restrictions(ctx);
            service::fetch_user_record(ctx, "be_users", restrictions, NAME)
        };
        self.user = find()?;
        if !self.is_logged_in() {
            let mut query = ctx.database.query_builder(Restrictions::default());
            query.restrictions.add(Restriction::Deleted);
            let name = query.create_named_parameter(NAME);
            let condition = query.expr().eq("username", &name);
            query.select(&["uid"]).from("be_users", None);
            query.and_where(condition);
            if !query.fetch_all().map_err(database_error)?.is_empty() {
                return Err(Error::exception(
                    "RuntimeException",
                    1484050401,
                    "No backend user named \"_cli_\" could be authenticated, maybe this user is \"hidden\"?",
                ));
            }
            let hash = ctx.password_hash_factory().default_hash_instance("BE")?;
            let password = hash.hashed_password(&crate::php::random_bytes(20))?;
            let mut row = Row::new();
            row.insert("username".into(), DbValue::Text(NAME.into()));
            row.insert(
                "password".into(),
                DbValue::Text(password.unwrap_or_default()),
            );
            row.insert("admin".into(), DbValue::Int(1));
            row.insert("tstamp".into(), DbValue::Int(ctx.exec_time));
            row.insert("crdate".into(), DbValue::Int(ctx.exec_time));
            ctx.database.insert("be_users", &row)?;
            self.user = find()?;
        }
        if !self.is_logged_in() {
            return Err(Error::exception(
                "RuntimeException",
                1476107195,
                "No backend user named \"_cli_\" could be created.",
            ));
        }
        self.unpack_uc();
        self.fetch_group_data(ctx)?;
        self.backend_set_uc(ctx)
    }

    /// `handleUserLoggedIn()`: a login ends the link to reset the password. What listeners of the
    /// event change stays. The backend sends the mails of the core afterwards.
    pub fn handle_user_logged_in(
        &mut self,
        ctx: &Context<'_>,
        request: &LoginRequest<'_>,
    ) -> Result<(), Error> {
        let token = self.user_field("password_reset_token");
        if token.is_some_and(Value::to_bool) {
            let mut values = Row::new();
            values.insert("password_reset_token".into(), DbValue::Text(String::new()));
            let user = [("uid", DbValue::Int(self.user_id().unwrap_or(0)))];
            ctx.database.update("be_users", &values, &user)?;
        }
        let event = ctx.events.dispatch(|| AfterUserLoggedInEvent {
            user: User::Backend(Box::new(self.clone())),
            request: EventRequest::new(request, ctx.remote_address),
        })?;
        if let Some(AfterUserLoggedInEvent {
            user: User::Backend(user),
            ..
        }) = event
        {
            *self = *user;
        }
        Ok(())
    }

    /// `fetchGroupData()`: the groups (with subgroups) and the accumulated permission lists,
    /// the user TSconfig, the valid web mounts and the workspace.
    pub fn fetch_group_data(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        if !self.user_field("uid").is_some_and(Value::to_bool) {
            return Ok(());
        }
        self.user_groups_uid.clear();
        self.user_groups.clear();
        self.ts_config = None;
        let user_string = |name: &str| self.user_field(name).map(to_string).unwrap_or_default();
        let mut data = GroupData::default();
        data.set("modules", user_string("userMods"));
        data.set("available_widgets", user_string("available_widgets"));
        data.set("mfa_providers", user_string("mfa_providers"));
        data.set("allowed_languages", user_string("allowed_languages"));
        data.workspace_perms = self.user_field("workspace_perms").map(to_int).unwrap_or(0);
        data.set("webmounts", user_string("db_mountpoints"));
        data.set("filemounts", user_string("file_mountpoints"));
        data.set("file_permissions", user_string("file_permissions"));
        data.set("category_perms", user_string("category_perms"));
        let mount_options = self.user_field("options").map(to_int).unwrap_or(0);
        let user = self.user.clone().unwrap_or_default();
        let groups = service::resolve_groups_for_user(ctx, "be_groups", &user)?;
        let group_string =
            |group: &Array, name: &str| field(group, name).map(to_string).unwrap_or_default();
        for group in groups {
            let uid = field(&group, "uid").map(to_int).unwrap_or(0);
            self.user_groups_uid.push(uid);
            self.user_groups.insert(uid, group.clone());
            if mount_options & 1 != 0 {
                data.append("webmounts", &group_string(&group, "db_mountpoints"));
            }
            if mount_options & 2 != 0 {
                data.append("filemounts", &group_string(&group, "file_mountpoints"));
            }
            for (kind, column) in [
                ("modules", "groupMods"),
                ("available_widgets", "availableWidgets"),
                ("mfa_providers", "mfa_providers"),
                ("tables_select", "tables_select"),
                ("tables_modify", "tables_modify"),
                ("pagetypes_select", "pagetypes_select"),
                ("non_exclude_fields", "non_exclude_fields"),
                ("explicit_allowdeny", "explicit_allowdeny"),
                ("allowed_languages", "allowed_languages"),
                ("custom_options", "custom_options"),
                ("file_permissions", "file_permissions"),
                ("category_perms", "category_perms"),
            ] {
                data.append(kind, &group_string(&group, column));
            }
            data.workspace_perms |= field(&group, "workspace_perms").map(to_int).unwrap_or(0);
            if self.first_main_group == 0 {
                self.first_main_group = uid;
            }
        }
        // array_reverse(array_unique(array_reverse())): the last occurrence of each group wins
        let mut unique: Vec<i64> = Vec::new();
        for uid in self.user_groups_uid.iter().rev() {
            if !unique.contains(uid) {
                unique.push(*uid);
            }
        }
        unique.reverse();
        self.user_groups_uid = unique;
        self.group_data = data;
        let ts_config = self.ts_config(ctx)?;
        let mut data = std::mem::take(&mut self.group_data);
        if self.is_admin()
            && !path(&ts_config, &["options.", "dontMountAdminMounts"]).is_some_and(Value::to_bool)
        {
            let webmounts = data.get("webmounts").unwrap_or_default().to_string();
            data.set("webmounts", format!("0,{webmounts}"));
        }
        for kind in ["webmounts", "filemounts", "pagetypes_select"] {
            let list = unique_list(data.get(kind).unwrap_or_default());
            data.set(kind, list);
        }
        let tables_select = unique_list(&format!(
            "{},{}",
            data.get("tables_modify").unwrap_or_default(),
            data.get("tables_select").unwrap_or_default()
        ));
        data.set("tables_select", tables_select);
        for kind in [
            "tables_modify",
            "non_exclude_fields",
            "explicit_allowdeny",
            "allowed_languages",
            "custom_options",
            "modules",
            "available_widgets",
            "mfa_providers",
            "file_permissions",
            "category_perms",
        ] {
            let list = unique_list(data.get(kind).unwrap_or_default());
            data.set(kind, list);
        }
        self.group_data = data;
        if !self
            .group_data
            .get("webmounts")
            .unwrap_or_default()
            .trim()
            .is_empty()
        {
            let valid = self.filter_valid_web_mounts(
                ctx,
                self.group_data.get("webmounts").unwrap_or_default(),
            )?;
            self.group_data.set("webmounts", valid.join(","));
        }
        self.set_workspace(ctx)?;
        if let Some(languages) = path(
            &ts_config,
            &[
                "options.",
                "workspaces.",
                "allowed_languages.",
                &self.workspace.to_string(),
            ],
        )
        .map(to_string)
        .filter(|languages| !languages.is_empty())
        {
            self.group_data
                .set("allowed_languages", unique_list(&languages));
        }
        Ok(())
    }

    /// `filterValidWebMounts()`: mounts the user may read, "0" and empty entries are kept.
    fn filter_valid_web_mounts(&self, ctx: &Context<'_>, list: &str) -> Result<Vec<String>, Error> {
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        let mut query = ctx.database.query_builder(restrictions);
        let placeholders = query.create_named_parameter_array(int_explode(list));
        let condition = query.expr().in_list("uid", &placeholders);
        query
            .select(&["uid"])
            .from("pages", None)
            .and_where(self.page_perms_clause(Permission::PAGE_SHOW))
            .and_where(condition);
        let readable: Vec<i64> = query
            .fetch_all()
            .map_err(crate::database::database_error)?
            .iter()
            .filter_map(|row| row.get("uid").map(DbValue::as_int))
            .collect();
        Ok(list
            .split(',')
            .filter(|uid| {
                let id = crate::php::bytes_to_int(uid.as_bytes());
                !php_numeric_greater_than_zero(uid) || readable.contains(&id)
            })
            .map(str::to_string)
            .collect())
    }

    /// `getPagePermsClause()` as SQL for SQLite: " 1=1" for admins.
    pub fn page_perms_clause(&self, perms: i64) -> String {
        if self.user.is_none() {
            return " 1=0".into();
        }
        if self.is_admin() {
            return " 1=1".into();
        }
        let uid = self.user_id().unwrap_or(0);
        let mut parts = vec![
            format!("((pages.perms_everybody & {perms}) = {perms})"),
            format!("((pages.perms_userid = {uid}) AND ((pages.perms_user & {perms}) = {perms}))"),
        ];
        if !self.user_groups_uid.is_empty() {
            let groups: Vec<String> = self.user_groups_uid.iter().map(i64::to_string).collect();
            parts.push(format!(
                "((pages.perms_groupid IN ({})) AND ((pages.perms_group & {perms}) = {perms}))",
                groups.join(", ")
            ));
        }
        format!(" (({}))", parts.join(" OR "))
    }

    /// `getWebmounts()`: the unique web mounts (may include 0).
    pub fn webmounts(&self) -> Vec<i64> {
        let list = self.group_data.get("webmounts").unwrap_or_default();
        if list.is_empty() {
            return Vec::new();
        }
        let mut mounts: Vec<i64> = Vec::new();
        for uid in list
            .split(',')
            .map(|uid| crate::php::bytes_to_int(uid.as_bytes()))
        {
            if !mounts.contains(&uid) {
                mounts.push(uid);
            }
        }
        mounts
    }

    /// `check($type, $value)`.
    pub fn check(&self, kind: &str, value: &str) -> bool {
        self.group_data
            .get(kind)
            .is_some_and(|list| self.is_admin() || list.split(',').any(|item| item == value))
    }

    /// `checkLanguageAccess()`.
    pub fn check_language_access(&self, language: i64) -> bool {
        if self
            .group_data
            .get("allowed_languages")
            .unwrap_or_default()
            .trim()
            .is_empty()
        {
            return true;
        }
        language == -1 || self.check("allowed_languages", &language.to_string())
    }

    /// `isSystemMaintainer()`.
    pub fn is_system_maintainer(&self, ctx: &Context<'_>) -> bool {
        if !self.is_admin() {
            return false;
        }
        if ctx.is_development() {
            return true;
        }
        if self
            .session_data("backuserid")
            .is_some_and(|id| id.to_bool())
        {
            return false;
        }
        match ctx.sys(&["systemMaintainers"]) {
            Some(Value::Array(maintainers)) if !maintainers.is_empty() => {
                let uid = self.user_id().unwrap_or(0);
                maintainers.values().any(|id| to_int(id) == uid)
            }
            None | Some(Value::Null) => true,
            Some(_) => false,
        }
    }

    /// `getOriginalUserIdWhenInSwitchUserMode()`.
    pub fn original_user_id_when_in_switch_user_mode(&self) -> Option<i64> {
        self.session_data("backuserid")
            .map(|id| to_int(&id))
            .filter(|id| *id != 0)
    }

    /// `jsConfirmation($bitmask)`.
    pub fn js_confirmation(&mut self, ctx: &Context<'_>, bitmask: i64) -> Result<bool, Error> {
        let ts_config = self.ts_config(ctx)?;
        let setting = path(&ts_config, &["options.", "alertPopups"])
            .map(to_string)
            .unwrap_or_default()
            .trim()
            .to_string();
        let setting = if crate::php::can_be_interpreted_as_integer(&setting) {
            crate::php::bytes_to_int(setting.as_bytes()).clamp(0, 255)
        } else {
            255
        };
        Ok(setting & bitmask == bitmask)
    }

    /// `calcPerms($row)`.
    pub fn calc_perms(&self, ctx: &Context<'_>, row: &Array) -> Result<i64, Error> {
        if self.is_admin() {
            return Ok(Permission::ALL);
        }
        if self
            .is_in_web_mount(ctx, PageReference::Row(row))?
            .is_none()
        {
            return Ok(Permission::NOTHING);
        }
        let mut out = Permission::NOTHING;
        let value = |name: &str| field(row, name).filter(|value| !value.is_null());
        if let (Some(user_id), Some(user), Some(group_id), Some(group), Some(everybody)) = (
            value("perms_userid"),
            value("perms_user"),
            value("perms_groupid"),
            value("perms_group"),
            value("perms_everybody"),
        ) && !self.user_groups_uid.is_empty()
        {
            if self.user_id().unwrap_or(0) == to_int(user_id) {
                out |= to_int(user);
            }
            if self.user_groups_uid.contains(&to_int(group_id)) && to_int(group_id) != 0 {
                out |= to_int(group);
            }
            out |= to_int(everybody);
        }
        Ok(out)
    }

    /// `doesUserHaveAccess($row, $perms)`.
    pub fn does_user_have_access(
        &self,
        ctx: &Context<'_>,
        row: &Array,
        perms: i64,
    ) -> Result<bool, Error> {
        Ok(self.calc_perms(ctx, row)? & perms == perms)
    }

    /// `isInWebMount($idOrRow)`: the web mount in the root line of the page, 1 for admins.
    pub fn is_in_web_mount(
        &self,
        ctx: &Context<'_>,
        page: PageReference<'_>,
    ) -> Result<Option<i64>, Error> {
        if self.is_admin() {
            return Ok(Some(1));
        }
        let (mut id, record) = match page {
            PageReference::Row(row) => {
                let id = field(row, "uid").map(to_int).ok_or_else(|| {
                    Error::exception(
                        "TYPO3\\CMS\\Core\\Authentication\\Exception\\InvalidPageRecordException",
                        1578950324,
                        "The given page record is invalid. Missing uid.",
                    )
                })?;
                if ["t3ver_oid", "sys_language_uid", "l10n_parent"]
                    .iter()
                    .all(|name| field(row, name).is_some_and(|value| !value.is_null()))
                {
                    (id, Some(row.clone()))
                } else {
                    (id, page_record(ctx, id)?)
                }
            }
            PageReference::Id(id) => (id, page_record(ctx, id)?),
        };
        let Some(record) = record else {
            return Ok(None);
        };
        let number = |name: &str| field(&record, name).map(to_int).unwrap_or(0);
        if number("t3ver_oid") > 0 {
            id = number("t3ver_oid");
        }
        if number("sys_language_uid") != 0 && number("l10n_parent") != 0 {
            id = number("l10n_parent");
        }
        if id > 0 {
            let mounts = self.webmounts();
            let perms = self.page_perms_clause(Permission::PAGE_SHOW);
            for uid in root_line_uids(ctx, id, &perms)? {
                if uid != 0 && mounts.contains(&uid) {
                    return Ok(Some(uid));
                }
            }
        }
        Ok(None)
    }

    /// `setWorkspace($this->user['workspace_id'])` without the workspaces extension: the live
    /// workspace, stored for users with another one.
    fn set_workspace(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        if ctx.tca.has("sys_workspace") {
            return Err(Error::unsupported("workspaces"));
        }
        self.workspace = 0;
        let stored = self.user_field("workspace_id").map(to_int).unwrap_or(0);
        if stored != 0 {
            let uid = self.user_id().unwrap_or(0);
            if let Some(user) = self.user.as_mut() {
                user.insert("workspace_id", 0);
            }
            let mut values = Row::new();
            values.insert("workspace_id".into(), DbValue::Int(0));
            ctx.database
                .update("be_users", &values, &[("uid", DbValue::Int(uid))])?;
            let data: Array = [("workspace", 0)].into_iter().collect();
            self.writelog_data(
                ctx,
                4,
                0,
                ERROR_MESSAGE,
                "User changed workspace to \"{workspace}\"",
                data,
            )?;
        }
        Ok(())
    }

    /// `getTSConfig()`: the user TSconfig of the packages, groups and user. Conditions and
    /// includes are not supported.
    pub fn ts_config(&mut self, ctx: &Context<'_>) -> Result<Array, Error> {
        if let Some(ts_config) = &self.ts_config {
            return Ok(ts_config.clone());
        }
        let event = ctx.events.dispatch(|| BeforeLoadedUserTsConfigEvent {
            ts_config: Vec::new(),
        })?;
        let mut sources = event.map_or_else(Vec::new, |event| event.ts_config);
        for package in &ctx.packages.active {
            for file in ["Configuration/user.tsconfig", "Configuration/User.tsconfig"] {
                let path = format!("{}{file}", package.path);
                if ctx.environment.is_file(&path) {
                    if let Ok(contents) = std::fs::read_to_string(ctx.environment.real_path(&path))
                    {
                        sources.push(contents);
                    }
                    break;
                }
            }
        }
        for uid in &self.user_groups_uid {
            if let Some(group) = self.user_groups.get(uid) {
                sources.push(field(group, "TSconfig").map(to_string).unwrap_or_default());
                if !field(group, "tsconfig_includes")
                    .map(to_string)
                    .unwrap_or_default()
                    .trim()
                    .is_empty()
                {
                    return Err(Error::unsupported("TSconfig includes of backend groups"));
                }
            }
        }
        sources.push(
            self.user_field("TSconfig")
                .map(to_string)
                .unwrap_or_default(),
        );
        let mut array = Array::new();
        let mut combined = String::new();
        for source in sources.iter().filter(|source| !source.trim().is_empty()) {
            if source.lines().any(|line| {
                let line = line.trim_start();
                line.starts_with('[')
                    || line.starts_with("@import")
                    || line.starts_with("<INCLUDE_TYPOSCRIPT")
            }) {
                return Err(Error::unsupported(
                    "conditions and imports in user TSconfig",
                ));
            }
            combined.push_str(source);
            combined.push('\n');
        }
        if !combined.is_empty() {
            let ast = typo3_typoscript::parse(&combined, &std::collections::HashMap::new())
                .map_err(|error| {
                    Error::exception(
                        "TYPO3\\CMS\\Core\\TypoScript\\Exception",
                        error.code as i64,
                        error.message,
                    )
                })?;
            array = typoscript_array(&ast.to_array());
        }
        self.ts_config = Some(array.clone());
        Ok(array)
    }

    /// `backendSetUC()`.
    fn backend_set_uc(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        let mut updated = false;
        if self.uc.is_empty() {
            let ts_config = self.ts_config(ctx)?;
            let mut uc = Array::new();
            uc.insert("moduleData", Array::new());
            uc.insert("emailMeAtLogin", 0);
            uc.insert("titleLen", 50);
            uc.insert("edit_docModuleUpload", "1");
            if let Some(Value::Array(default_uc)) = ctx.be(&["defaultUC"]) {
                uc = typo3_php::array::array_merge(&[&uc, default_uc]);
            }
            if let Some(Value::Array(defaults)) = path(&ts_config, &["setup.", "default."]) {
                uc = typo3_php::array::array_merge(&[&uc, &remove_dots(defaults)]);
            }
            self.uc = uc;
            self.override_uc(ctx)?;
            updated = true;
        } else {
            for (key, default) in user_settings_schema(ctx) {
                if self.uc.get(&Key::from(key.as_str())).is_none() && !default.is_null() {
                    self.uc.insert(key, default);
                    updated = true;
                }
            }
        }
        if updated {
            self.write_uc(ctx)?;
        }
        Ok(())
    }

    /// `resetUC()`: the defaults of the instance and user TSconfig.
    pub fn reset_uc(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        self.uc = Array::new();
        self.backend_set_uc(ctx)
    }

    /// `overrideUC()`.
    pub fn override_uc(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        let ts_config = self.ts_config(ctx)?;
        if let Some(Value::Array(overrides)) = path(&ts_config, &["setup.", "override."]) {
            self.uc = typo3_php::array::array_merge(&[&self.uc, overrides]);
        }
        Ok(())
    }

    /// `writeUC()`.
    pub fn write_uc(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        let Some(uid) = self.user_id().filter(|uid| *uid != 0) else {
            return Ok(());
        };
        // `CommandLineUserAuthentication::writeUC()`
        let settings = self
            .user
            .as_ref()
            .and_then(|user| field(user, "user_settings"));
        if self.is_on_command_line && settings.is_none_or(Value::is_null) {
            return Ok(());
        }
        let mut profile = Array::new();
        for (key, _) in user_settings_schema(ctx) {
            if let Some(value) = self.uc.get(&Key::from(key.as_str())) {
                profile.insert(key, value.clone());
            }
        }
        let json = typo3_php::format::json_encode(&Value::Array(profile), 0)
            .map(|json| String::from_utf8_lossy(&json).into_owned())
            .unwrap_or_default();
        let mut values = Row::new();
        values.insert(
            "uc".into(),
            DbValue::Blob(typo3_php::serialize::serialize(&Value::Array(
                self.uc.clone(),
            ))),
        );
        values.insert("user_settings".into(), DbValue::Text(json.clone()));
        ctx.database
            .update("be_users", &values, &[("uid", DbValue::Int(uid))])?;
        if let Some(user) = self.user.as_mut() {
            user.insert("user_settings", json);
        }
        Ok(())
    }

    /// `getSessionData()`.
    pub fn session_data(&self, key: &str) -> Option<Value> {
        self.session.get(key).cloned()
    }

    /// `setAndSaveSessionData()`.
    pub fn set_and_save_session_data(
        &mut self,
        ctx: &Context<'_>,
        key: &str,
        value: Value,
    ) -> Result<(), Error> {
        self.session.set(key, value);
        self.session = ctx.session_manager().update_session(self.session.clone())?;
        Ok(())
    }

    /// The hash of the session identifier `pushModuleData()` stores with module data.
    fn module_session_hash(&self, ctx: &Context<'_>) -> String {
        ctx.hash.hmac(
            self.session.identifier(),
            "core-session-hash",
            crate::security::HashAlgo::Sha1,
        )
    }

    /// `getModuleData($module, $type)`: `$type` "ses" only returns data of this session.
    pub fn module_data(&self, ctx: &Context<'_>, module: &str, kind: &str) -> Option<Value> {
        let data = path(&self.uc, &["moduleData", module])
            .filter(|value| !value.is_null())
            .cloned();
        if kind != "ses" {
            return data;
        }
        let stored = path(&self.uc, &["moduleSessionID", module]).map(to_string);
        if data.is_some() && stored.as_deref() == Some(self.module_session_hash(ctx).as_str()) {
            return data;
        }
        None
    }

    /// `pushModuleData()`.
    pub fn push_module_data(
        &mut self,
        ctx: &Context<'_>,
        module: &str,
        data: Value,
        dont_persist_immediately: bool,
    ) -> Result<(), Error> {
        let hash = self.module_session_hash(ctx);
        for (key, value) in [("moduleData", data), ("moduleSessionID", Value::from(hash))] {
            let mut entries = match self.uc.get(&Key::from(key)) {
                Some(Value::Array(entries)) => entries.clone(),
                _ => Array::new(),
            };
            entries.insert(module, value);
            self.uc.insert(key, Value::Array(entries));
        }
        if !dont_persist_immediately {
            self.write_uc(ctx)?;
        }
        Ok(())
    }

    /// `isMfaSetupRequired()`.
    pub fn is_mfa_setup_required(&mut self, ctx: &Context<'_>) -> Result<bool, Error> {
        let ts_config = self.ts_config(ctx)?;
        if let Some(required) = path(&ts_config, &["auth.", "mfa.", "required"]) {
            return Ok(required.to_bool());
        }
        let global = ctx.be_int(&["requireMfa"]);
        if global <= 1 {
            return Ok(global != 0);
        }
        Ok(match global {
            2 => !self.is_admin(),
            3 => self.is_admin(),
            4 => self.is_system_maintainer(ctx),
            _ => false,
        })
    }
}

/// `GeneralUtility::removeDotsFromTS()`.
fn remove_dots(array: &Array) -> Array {
    let mut out = Array::new();
    for (key, value) in array.iter() {
        match (key, value) {
            (Key::String(name), Value::Array(inner)) if name.ends_with(b".") => {
                out.insert(Key::from_bytes(&name[..name.len() - 1]), remove_dots(inner));
            }
            _ => {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    out
}

pub fn typoscript_array(array: &typo3_typoscript::TypoScriptArray) -> Array {
    array
        .iter()
        .map(|(key, value)| {
            let value = match value {
                typo3_typoscript::ArrayValue::Value(text) => Value::from(text.as_str()),
                typo3_typoscript::ArrayValue::Array(inner) => Value::Array(typoscript_array(inner)),
            };
            (Key::from_bytes(key.as_bytes()), value)
        })
        .collect()
}

/// `UserSettingsSchema::getJsonFieldSettingKeys()` with the defaults, from the TCA of
/// `be_users.user_settings`.
fn user_settings_schema(ctx: &Context<'_>) -> Vec<(String, Value)> {
    let user_columns = ctx
        .tca
        .table("be_users")
        .and_then(|table| table.get("columns"));
    let columns = user_columns
        .and_then(|columns| columns.get("user_settings"))
        .and_then(|column| column.get("columns"))
        .and_then(serde_json::Value::as_object);
    let mut keys = Vec::new();
    for (name, configuration) in columns.into_iter().flatten() {
        let config = configuration.get("config").unwrap_or(configuration);
        let table = configuration
            .get("table")
            .or_else(|| config.get("table"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let field_type = config
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("text");
        let is_user_column = user_columns.is_some_and(|columns| columns.get(name).is_some());
        if table == "be_users" || is_user_column || matches!(field_type, "button" | "mfa") {
            continue;
        }
        let default = config
            .get("default")
            .map(crate::security::json_to_php)
            .unwrap_or(Value::Null);
        keys.push((name.clone(), default));
    }
    keys
}

/// `Type::toChannel()`.
pub fn log_channel(log_type: i64) -> &'static str {
    match log_type {
        1 => "content",
        2 => "file",
        5 => "php",
        6 => "site",
        255 => "user",
        _ => "default",
    }
}

/// `Type::toLevel()`.
pub fn log_level(log_type: i64, error: i64) -> &'static str {
    const LEVELS: [&str; 8] = [
        "emergency",
        "alert",
        "critical",
        "error",
        "warning",
        "notice",
        "info",
        "debug",
    ];
    let level = if log_type == 5 { "error" } else { "info" };
    let error_level = match error {
        1 | 4 => Some("warning"),
        2 => Some("error"),
        3 => Some("notice"),
        _ => None,
    };
    let rank = |name: &str| LEVELS.iter().position(|l| *l == name).unwrap_or(6);
    match error_level {
        Some(error_level) if rank(error_level) < rank(level) => error_level,
        _ => level,
    }
}

/// `CookieScopeTrait::getCookieScope()` of the backend for a request to `request_host_only`
/// below `site_path`.
pub fn cookie_scope(ctx: &Context<'_>, request_host_only: &str, site_path: &str) -> CookieScope {
    login_type_cookie_scope(ctx, ctx.backend, request_host_only, site_path)
}

/// `getCookieScope()` for the login type whose section of `TYPO3_CONF_VARS` is given.
pub(crate) fn login_type_cookie_scope(
    ctx: &Context<'_>,
    configuration: &Array,
    request_host_only: &str,
    site_path: &str,
) -> CookieScope {
    let domain = |section: &Array| {
        path(section, &["cookieDomain"])
            .map(to_string)
            .filter(|domain| !domain.is_empty())
    };
    let mut domain = domain(configuration)
        .or_else(|| domain(ctx.system))
        .unwrap_or_default();
    if domain.is_empty() {
        return CookieScope {
            domain: request_host_only.to_string(),
            host_only: true,
            path: site_path.to_string(),
        };
    }
    if domain.starts_with('/') {
        match typo3_php::pcre::preg_match(domain.as_bytes(), request_host_only.as_bytes()) {
            Ok(Some(captures)) => {
                domain = String::from_utf8_lossy(captures.get(0).unwrap_or_default()).into_owned();
            }
            _ => {
                return CookieScope {
                    domain: request_host_only.to_string(),
                    host_only: true,
                    path: site_path.to_string(),
                };
            }
        }
    }
    CookieScope {
        domain: domain.trim_matches('.').to_string(),
        host_only: false,
        path: "/".into(),
    }
}

/// A page for [`BackendUser::is_in_web_mount()`]: its id or its record.
#[derive(Debug, Clone, Copy)]
pub enum PageReference<'r> {
    Id(i64),
    Row(&'r Array),
}

/// `GeneralUtility::intExplode(',', $list, true)`.
pub fn int_explode(list: &str) -> Vec<i64> {
    list.split(',')
        .filter(|item| !item.is_empty())
        .map(|item| crate::php::bytes_to_int(item.as_bytes()))
        .collect()
}

/// `StringUtility::uniqueList()`: trimmed, without empty and duplicate entries.
pub fn unique_list(list: &str) -> String {
    let mut items: Vec<&str> = Vec::new();
    for item in list
        .split(',')
        .map(php_trim_str)
        .filter(|item| !item.is_empty())
    {
        if !items.contains(&item) {
            items.push(item);
        }
    }
    items.join(",")
}

fn php_trim_str(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `$value > 0` for a string of a comma separated list (PHP 8 comparison semantics).
fn php_numeric_greater_than_zero(value: &str) -> bool {
    if crate::php::is_numeric(value) {
        return value.trim().parse::<f64>().is_ok_and(|number| number > 0.0);
    }
    value > "0"
}

/// `BackendUtility::getRecord('pages', $id, 't3ver_oid,l10n_parent,sys_language_uid')`.
fn page_record(ctx: &Context<'_>, id: i64) -> Result<Option<Array>, Error> {
    if id <= 0 {
        return Ok(None);
    }
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = ctx.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(id);
    let condition = query.expr().eq("uid", &parameter);
    query
        .select(&["t3ver_oid", "l10n_parent", "sys_language_uid"])
        .from("pages", None)
        .and_where(condition);
    Ok(query
        .fetch_one()
        .map_err(crate::database::database_error)?
        .map(|row| row_to_array(&row)))
}

/// The fields of `BackendUtility::BEgetRootLine()`.
pub const ROOT_LINE_FIELDS: [&str; 22] = [
    "uid",
    "pid",
    "title",
    "doktype",
    "slug",
    "tsconfig_includes",
    "TSconfig",
    "is_siteroot",
    "t3ver_oid",
    "t3ver_wsid",
    "t3ver_state",
    "t3ver_stage",
    "backend_layout",
    "backend_layout_next_level",
    "hidden",
    "starttime",
    "endtime",
    "fe_group",
    "nav_hide",
    "content_from_pid",
    "module",
    "extendToSubpages",
];

/// `BackendUtility::BEgetRootLine($uid, $clause, true, $additionalFields)` without workspaces:
/// the page first, the pseudo root page 0 last (when the root line reaches it). `clause` is
/// an SQL condition (without leading "AND").
pub fn be_root_line(
    ctx: &Context<'_>,
    uid: i64,
    clause: &str,
    additional_fields: &[&str],
) -> Result<Vec<Array>, Error> {
    let mut rows = Vec::new();
    let mut current = uid;
    let mut loop_check = 100;
    let mut select: Vec<&str> = vec![
        "pid",
        "uid",
        "title",
        "doktype",
        "slug",
        "tsconfig_includes",
        "TSconfig",
        "is_siteroot",
        "t3ver_oid",
        "t3ver_wsid",
        "t3ver_state",
        "t3ver_stage",
        "backend_layout",
        "backend_layout_next_level",
        "hidden",
        "starttime",
        "endtime",
        "fe_group",
        "nav_hide",
        "content_from_pid",
        "module",
        "extendToSubpages",
    ];
    select.extend_from_slice(additional_fields);
    while current != 0 && loop_check > 0 {
        loop_check -= 1;
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        let mut query = ctx.database.query_builder(restrictions);
        let parameter = query.create_named_parameter(current);
        let condition = query.expr().eq("uid", &parameter);
        query
            .select(&select)
            .from("pages", None)
            .and_where(condition);
        let clause = clause.trim();
        if !clause.is_empty() {
            query.and_where(clause.to_string());
        }
        let Some(row) = query.fetch_one().map_err(crate::database::database_error)? else {
            break;
        };
        let row = row_to_array(&row);
        current = field(&row, "pid").map(to_int).unwrap_or(0);
        rows.push(row);
    }
    let mut fields: Vec<&str> = ROOT_LINE_FIELDS.to_vec();
    fields.extend_from_slice(additional_fields);
    if current == 0 {
        let mut root = Array::new();
        for name in &fields {
            root.insert(*name, Value::Null);
        }
        root.insert("uid", 0);
        rows.push(root);
    }
    Ok(rows
        .into_iter()
        .map(|row| {
            row.iter()
                .filter(|(key, _)| fields.iter().any(|name| Key::from(*name) == **key))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .collect())
}

/// The uids of [`be_root_line()`].
fn root_line_uids(ctx: &Context<'_>, uid: i64, clause: &str) -> Result<Vec<i64>, Error> {
    Ok(be_root_line(ctx, uid, clause, &[])?
        .iter()
        .map(|row| field(row, "uid").map(to_int).unwrap_or(0))
        .collect())
}
