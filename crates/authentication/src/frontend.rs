//! `FrontendUserAuthentication` with the parts of `AbstractUserAuthentication` a frontend
//! login runs through, and the session cookie of `SetCookieService` for frontend users.

use indexmap::IndexMap;
use typo3_database::{Restriction, Restrictions, Row, Value as DbValue};
use typo3_php::{Array, Key, Value};

use crate::event::{
    BeforeRequestTokenProcessedEvent, BeforeUserLogoutEvent, EventRequest, LoginAttemptFailedEvent,
    ModifyResolvedFrontendGroupsEvent, User,
};
use crate::mfa::{Properties, Provider};
use crate::php::{path, to_int, to_string};
use crate::security::ReceivedRequestToken;
use crate::service::{self, AuthResult};
use crate::session::{
    Cookie, CookieScope, SetCookieBehavior, UserSession, config_int, sanitize_same_site,
};
use crate::user::{field, int_explode, login_type_cookie_scope, php_trim, string_filter};
use crate::{Context, Error, LoginData, LoginRequest};

const TABLE: &str = "fe_users";
const GROUP_TABLE: &str = "fe_groups";

/// `FrontendUserGroup`.
const EVERYONE: i64 = 0;
const NOT_LOGGED_IN: i64 = -1;
const ANY_LOGIN: i64 = -2;

/// The `frontend.user` request attribute.
#[derive(Debug, Clone)]
pub struct FrontendUser {
    /// The cookie name.
    pub name: String,
    /// `$this->user`.
    pub user: Option<Array>,
    /// `$this->userGroups`: the groups by uid, subgroups first.
    pub user_groups: IndexMap<i64, Array>,
    pub uc: Array,
    pub session: UserSession,
    pub set_cookie: SetCookieBehavior,
    /// Whether `$GLOBALS['TYPO3_REQUEST']` is set and has the session cookie.
    pub cookie_in_global_request: bool,
    /// `$this->checkPid` with `$this->checkPid_value`; `None` for all storage pages.
    check_pid: bool,
    check_pid_value: Option<String>,
    user_data_change: bool,
    is_permanent: bool,
    dont_set_cookie: bool,
}

fn fe<'a>(ctx: &Context<'a>, name: &str) -> Option<&'a Value> {
    path(ctx.frontend, &[name])
}

fn php_empty(value: &str) -> bool {
    value.is_empty() || value == "0"
}

impl FrontendUser {
    /// `new FrontendUserAuthentication()` with an anonymous session.
    pub fn new(ctx: &Context<'_>) -> Self {
        Self {
            name: Self::cookie_name(ctx),
            user: None,
            user_groups: IndexMap::new(),
            uc: Array::new(),
            session: ctx.frontend_session_manager().create_anonymous_session(),
            set_cookie: SetCookieBehavior::None,
            cookie_in_global_request: false,
            check_pid: fe(ctx, "checkFeUserPid").is_none_or(Value::to_bool),
            check_pid_value: Some("0".into()),
            user_data_change: false,
            is_permanent: false,
            dont_set_cookie: true,
        }
    }

    /// `getCookieName()`.
    pub fn cookie_name(ctx: &Context<'_>) -> String {
        let name = fe(ctx, "cookieName").map(to_string).unwrap_or_default();
        match php_trim(&name) {
            name if name.is_empty() => "fe_typo_user".into(),
            name => name,
        }
    }

    /// `CookieScopeTrait::getCookieScope()`.
    pub fn cookie_scope(
        ctx: &Context<'_>,
        request_host_only: &str,
        site_path: &str,
    ) -> CookieScope {
        login_type_cookie_scope(ctx, ctx.frontend, request_host_only, site_path)
    }

    /// `(int)$this->user['uid']`, 0 without a user.
    pub fn user_id(&self) -> i64 {
        self.user_field("uid").map(to_int).unwrap_or(0)
    }

    /// `UserAspect::isLoggedIn()`.
    pub fn is_logged_in(&self) -> bool {
        self.user_id() > 0
    }

    pub fn user_field(&self, name: &str) -> Option<&Value> {
        self.user.as_ref().and_then(|user| field(user, name))
    }

    /// `UserAspect::getGroupNames()`.
    pub fn group_names(&self) -> Vec<String> {
        self.user_groups
            .values()
            .map(|group| field(group, "title").map(to_string).unwrap_or_default())
            .collect()
    }

    fn status(request: &LoginRequest<'_>) -> Option<Value> {
        let key = Key::from("logintype");
        request
            .body
            .and_then(|body| body.get(&key))
            .filter(|status| !status.is_null())
            .or_else(|| request.query.get(&key))
            .cloned()
    }

    /// `isActiveLogin()`.
    pub fn is_active_login(request: &LoginRequest<'_>) -> Result<bool, Error> {
        match Self::status(request) {
            Some(Value::Array(_)) => Err(Error::engine(
                "LoginType::tryFrom(): Argument #1 ($value) must be of type string, array given",
            )),
            status => Ok(status.is_some_and(|status| to_string(&status) == "login")),
        }
    }

    /// `getLoginFormData()`.
    fn login_form_data(&mut self, ctx: &Context<'_>, request: &LoginRequest<'_>) -> LoginData {
        let body = |name: &str| {
            request
                .body
                .and_then(|body| body.get(&Key::from(name)))
                .filter(|value| !value.is_null())
        };
        let mut data = LoginData {
            status: string_filter(Self::status(request).as_ref()),
            uname: string_filter(body("user")).unwrap_or_default(),
            uident: string_filter(body("pass")).unwrap_or_default(),
            uident_text: String::new(),
        };
        if data.status.as_deref() == Some("login") {
            data.uname = php_trim(&data.uname);
            data.uident = php_trim(&data.uident);
            data.uident_text = data.uident.clone();
        } else {
            self.check_pid_value = None;
        }
        self.is_permanent = match config_int(fe(ctx, "permalogin")) {
            configured @ (0 | 1) => body("permalogin").map_or(configured == 1, Value::to_bool),
            configured => configured == 2,
        };
        data
    }

    /// `start()`.
    pub fn start(&mut self, ctx: &Context<'_>, request: &LoginRequest<'_>) -> Result<(), Error> {
        self.user = None;
        let cookie = request.cookies.get(&self.name).cloned().unwrap_or_default();
        self.session = ctx
            .frontend_session_manager()
            .create_from_cookie_or_anonymous(
                &cookie,
                &request.cookie_scope,
                &ctx.hash.encryption_key,
            )?;
        self.check_authentication(ctx, request)?;
        if !self.dont_set_cookie || self.is_refresh_time_based_cookie(ctx) {
            self.set_cookie = SetCookieBehavior::Send;
        }
        Ok(())
    }

    fn check_authentication(
        &mut self,
        ctx: &Context<'_>,
        request: &LoginRequest<'_>,
    ) -> Result<(), Error> {
        let login_data = self.login_form_data(ctx, request);
        let manager = ctx.frontend_session_manager();
        if login_data.status.as_deref() == Some("logout") {
            self.logoff(ctx)?;
        }
        let skip_session_update = request
            .query
            .get(&Key::from("skipSessionUpdate"))
            .is_some_and(Value::to_bool);
        let mut user_from_session = None;
        if !self.session.is_new() && !self.session.is_anonymous() {
            user_from_session = self.fetch_valid_user_from_session(ctx, skip_session_update)?;
        }
        let is_existing_session = !self.session.is_new();
        let anonymous_session = is_existing_session && self.session.is_anonymous();
        let mut active_login = false;
        if login_data.status.as_deref() == Some("login") {
            if !is_existing_session {
                active_login = true;
                if !php_empty(&login_data.uident) && !php_empty(&login_data.uname) {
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
            active_login |= anonymous_session;
        }
        if active_login {
            active_login = self.process_request_token(ctx, request)?;
            if !active_login {
                self.login_attempt_failed(ctx, request, &login_data)?;
            }
        }
        let candidate = if active_login {
            self.auth_service_get_user(ctx, &login_data)?
        } else {
            None
        };
        let authenticated = match candidate {
            Some(candidate) => {
                match service::auth_user(ctx, "FE", TABLE, &login_data, &candidate)? {
                    AuthResult::Authenticated => candidate,
                    _ => return self.login_attempt_failed(ctx, request, &login_data),
                }
            }
            None => {
                if active_login {
                    service::mimic_auth_user(ctx, "FE");
                }
                match &user_from_session {
                    Some(user) => user.clone(),
                    None if active_login => {
                        return self.login_attempt_failed(ctx, request, &login_data);
                    }
                    None => return Ok(()),
                }
            }
        };
        let uid = field(&authenticated, "uid").map(to_int).unwrap_or(0);
        if !is_existing_session || anonymous_session || Some(uid) != self.session.user_id() {
            let session_data = self.session.data().clone();
            self.session = self.create_user_session(ctx, uid)?;
            if is_existing_session {
                self.session.override_data(session_data);
            }
            let mut user = authenticated;
            user.insert("lastlogin", ctx.exec_time);
            self.user = Some(user);
        } else {
            self.user = user_from_session;
        }
        if active_login && !self.session.is_new() {
            self.session = manager.regenerate_session(self.session.identifier())?;
            self.dont_set_cookie = false;
        }
        self.unpack_uc();
        if !self.session.get("mfa").is_some_and(Value::to_bool) {
            // As upstream, which has no second step for website users: nobody catches it.
            let user = self.user.as_ref();
            if user.is_some_and(|user| !Provider::active(&Properties::of(user)).is_empty()) {
                return Err(crate::mfa::required());
            }
        }
        Ok(())
    }

    /// Whether the received request token allows the login; the listener of EXT:felogin takes
    /// the storage pages of the users from it. A token is used up by the attempt.
    fn process_request_token(
        &mut self,
        ctx: &Context<'_>,
        request: &LoginRequest<'_>,
    ) -> Result<bool, Error> {
        let mut received = ctx.security.borrow().received_request_token.clone();
        if let ReceivedRequestToken::Token(token) = &received
            && self.check_pid
            && ctx.packages.is_active("felogin")
        {
            let pid = token.params.get(&Key::from("pid")).map(to_string);
            self.check_pid_value = Some(pid.unwrap_or_default());
        }
        let event = ctx.events.dispatch(|| BeforeRequestTokenProcessedEvent {
            user: User::Frontend(Box::new(self.clone())),
            request: EventRequest::new(request, ctx.remote_address),
            request_token: received.clone(),
        })?;
        if let Some(event) = event {
            received = event.request_token;
        }
        let ReceivedRequestToken::Token(token) = received else {
            return Ok(false);
        };
        if token.scope != "core/user-auth/fe" {
            return Ok(false);
        }
        let mut security = ctx.security.borrow_mut();
        if let Some(identifier) = token
            .signing_secret_identifier
            .filter(|identifier| identifier.type_ == "nonce")
        {
            security.nonce_pool.revoke_signing_secret(&identifier.name);
        }
        Ok(true)
    }

    fn login_attempt_failed(
        &self,
        ctx: &Context<'_>,
        request: &LoginRequest<'_>,
        login_data: &LoginData,
    ) -> Result<(), Error> {
        ctx.events.dispatch(|| LoginAttemptFailedEvent {
            user: User::Frontend(Box::new(self.clone())),
            request: EventRequest::new(request, ctx.remote_address),
            login_data: login_data.without_password(),
        })?;
        Ok(())
    }

    /// `AuthenticationService::getUser()`.
    fn auth_service_get_user(
        &self,
        ctx: &Context<'_>,
        login: &LoginData,
    ) -> Result<Option<Array>, Error> {
        if login.uident_text.is_empty() {
            return Ok(None);
        }
        service::fetch_user_record(ctx, TABLE, self.user_constraints(ctx), &login.uname)
    }

    /// `userConstraints()`: enable fields and the storage pages.
    fn user_constraints(&self, ctx: &Context<'_>) -> Restrictions {
        let mut restrictions = Restrictions::default_container(ctx.access_time());
        if let Some(pages) = self
            .check_pid_value
            .as_deref()
            .filter(|pages| self.check_pid && !pages.is_empty())
        {
            restrictions.add(Restriction::PageIdList {
                table_names: vec![TABLE.into()],
                page_ids: int_explode(pages),
            });
        }
        restrictions
    }

    /// `fetchValidUserFromSessionOrDestroySession()`.
    fn fetch_valid_user_from_session(
        &mut self,
        ctx: &Context<'_>,
        skip_session_update: bool,
    ) -> Result<Option<Array>, Error> {
        let uid = self.session.user_id().unwrap_or(0);
        let Some(mut user) = service::raw_user_by_uid(ctx, TABLE, self.user_constraints(ctx), uid)?
        else {
            return Ok(None);
        };
        user.insert("is_online", self.session.last_updated());
        let manager = ctx.frontend_session_manager();
        if manager.has_expired(&self.session) {
            self.logoff(ctx)?;
            return Ok(None);
        }
        if !skip_session_update {
            self.session = manager.update_session_timestamp(self.session.clone())?;
        }
        Ok(Some(user))
    }

    /// `createUserSession()`.
    fn create_user_session(&mut self, ctx: &Context<'_>, uid: i64) -> Result<UserSession, Error> {
        self.dont_set_cookie = false;
        let session = ctx
            .frontend_session_manager()
            .elevate_to_fixated_user_session(&self.session, uid, self.is_permanent)?;
        self.update_user(ctx, uid, "lastlogin", DbValue::Int(ctx.exec_time))?;
        Ok(session)
    }

    fn update_user(
        &self,
        ctx: &Context<'_>,
        uid: i64,
        column: &str,
        value: DbValue,
    ) -> Result<(), Error> {
        let mut values = Row::new();
        values.insert(column.into(), value);
        ctx.database
            .update(TABLE, &values, &[("uid", DbValue::Int(uid))])
    }

    /// `unpack_uc()`.
    fn unpack_uc(&mut self) {
        let uc = self.user_field("uc").map(to_string).unwrap_or_default();
        if let Some(Value::Array(uc)) = typo3_php::serialize::unserialize(uc.as_bytes()) {
            self.uc = uc;
        }
    }

    /// `logoff()`.
    pub fn logoff(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        let event = ctx.events.dispatch(|| BeforeUserLogoutEvent {
            user: User::Frontend(Box::new(self.clone())),
            user_session: self.session.clone(),
            should_logout: true,
        })?;
        if event.is_some_and(|event| !event.should_logout) {
            return Ok(());
        }
        let manager = ctx.frontend_session_manager();
        manager.remove_session(&self.session)?;
        self.session = manager.create_anonymous_session();
        self.user = None;
        if self.is_cookie_set(ctx) {
            self.set_cookie = SetCookieBehavior::Remove;
        }
        Ok(())
    }

    fn lifetime(ctx: &Context<'_>) -> i64 {
        config_int(fe(ctx, "lifetime"))
    }

    /// `SetCookieService::isSetSessionCookie()`.
    fn is_set_session_cookie(&self, ctx: &Context<'_>) -> bool {
        self.session.is_new() && (Self::lifetime(ctx) == 0 || !self.session.is_permanent())
    }

    /// `SetCookieService::isRefreshTimeBasedCookie()`.
    fn is_refresh_time_based_cookie(&self, ctx: &Context<'_>) -> bool {
        Self::lifetime(ctx) > 0 && self.session.is_permanent()
    }

    /// `isCookieSet()`.
    fn is_cookie_set(&self, ctx: &Context<'_>) -> bool {
        self.is_refresh_time_based_cookie(ctx)
            || self.is_set_session_cookie(ctx)
            || self.cookie_in_global_request
    }

    /// `fetchGroupData()`.
    pub fn fetch_group_data(
        &mut self,
        ctx: &Context<'_>,
        request: &LoginRequest<'_>,
    ) -> Result<(), Error> {
        self.user_groups.clear();
        let mut groups = match &self.user {
            Some(user) => service::resolve_groups_for_user(ctx, GROUP_TABLE, user)?,
            None => Vec::new(),
        };
        let event = ctx.events.dispatch(|| ModifyResolvedFrontendGroupsEvent {
            user: self.clone(),
            groups: groups.clone(),
            request: EventRequest::new(request, ctx.remote_address),
        })?;
        if let Some(event) = event {
            groups = event.groups;
        }
        for group in groups {
            let uid = field(&group, "uid").map(to_int).unwrap_or(0);
            self.user_groups.insert(uid, group);
        }
        Ok(())
    }

    /// `createUserAspect()`: the group ids of the `frontend.user` aspect. Updates the online
    /// timestamp of the user.
    pub fn create_user_aspect(&mut self, ctx: &Context<'_>) -> Result<Vec<i64>, Error> {
        if self.user.is_none() || self.user_groups.is_empty() {
            return Ok(vec![EVERYONE, NOT_LOGGED_IN]);
        }
        let mut groups: Vec<i64> = self.user_groups.keys().copied().collect();
        groups.sort_unstable();
        groups.splice(0..0, [EVERYONE, ANY_LOGIN]);
        let is_online = self.user_field("is_online").map(to_int).unwrap_or(0);
        // `i64::MAX` is the user of a preview
        let is_stored = !matches!(self.user_id(), 0 | i64::MAX);
        if is_stored && is_online < ctx.exec_time - 60 {
            self.update_user(
                ctx,
                self.user_id(),
                "is_online",
                DbValue::Int(ctx.exec_time),
            )?;
            if let Some(user) = &mut self.user {
                user.insert("is_online", ctx.exec_time);
            }
        }
        Ok(groups)
    }

    /// `PreviewSimulator::simulateUserGroup()`: a visitor with these groups, too, who is nobody in the
    /// database.
    pub fn simulate_groups(&mut self, groups: &[i64], time: i64) {
        let user = self.user.get_or_insert_with(Array::new);
        let list: Vec<String> = groups.iter().map(i64::to_string).collect();
        user.insert("usergroup", list.join(","));
        user.insert("uid", i64::MAX);
        user.insert("is_online", time);
        for uid in groups {
            let mut group = Array::new();
            group.insert("uid", *uid);
            group.insert("title", "_PREVIEW_");
            self.user_groups.insert(*uid, group);
        }
    }

    /// `getKey()`: a value of the user profile ("user") or of the session ("ses").
    pub fn key(&self, kind: &str, key: &str) -> Option<&Value> {
        match kind {
            _ if php_empty(key) => None,
            "user" => self
                .uc
                .get(&Key::from(key))
                .filter(|value| !value.is_null()),
            "ses" => self.session.get(key),
            _ => None,
        }
    }

    /// `setKey()`: `null` removes the key; [`store_session_data`](Self::store_session_data)
    /// writes the changes.
    pub fn set_key(&mut self, kind: &str, key: &str, value: Value) {
        match kind {
            _ if php_empty(key) => {}
            "user" if self.user_id() != 0 => {
                if value.is_null() {
                    self.uc.remove(&Key::from(key));
                } else {
                    self.uc.insert(key, value);
                }
                self.user_data_change = true;
            }
            "ses" => self.session.set(key, value),
            _ => {}
        }
    }

    /// `storeSessionData()`.
    pub fn store_session_data(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        if self.user_data_change && self.user_id() != 0 {
            let uc = typo3_php::serialize::serialize(&Value::Array(self.uc.clone()));
            self.update_user(ctx, self.user_id(), "uc", DbValue::Blob(uc))?;
        }
        if !self.session.data_was_updated() {
            return Ok(());
        }
        let manager = ctx.frontend_session_manager();
        if self.session.data().is_empty() {
            self.remove_session_data(ctx)?;
            if self.user_id() == 0 && self.is_cookie_set(ctx) {
                self.set_cookie = SetCookieBehavior::Remove;
            }
        } else if !manager.is_session_persisted(&self.session)? {
            self.session =
                manager.fixate_anonymous_session(self.session.clone(), self.is_permanent)?;
            self.set_cookie = SetCookieBehavior::Send;
        } else {
            self.session = manager.update_session(self.session.clone())?;
        }
        Ok(())
    }

    /// `removeSessionData()`.
    pub fn remove_session_data(&mut self, ctx: &Context<'_>) -> Result<(), Error> {
        let manager = ctx.frontend_session_manager();
        self.session.override_data(Array::new());
        if manager.is_session_persisted(&self.session)? {
            if self.user.is_none() || self.session.is_anonymous() {
                manager.remove_session(&self.session)?;
            } else {
                self.session = manager.update_session(self.session.clone())?;
            }
        }
        Ok(())
    }

    /// `SetCookieService::applyCookieToResponse()`: the session cookie to send, if any.
    pub fn response_cookie(
        &self,
        ctx: &Context<'_>,
        scope: &CookieScope,
        is_https: bool,
    ) -> Option<Cookie> {
        let (value, expire) = match self.set_cookie {
            SetCookieBehavior::None => return None,
            SetCookieBehavior::Remove => (String::new(), -1),
            SetCookieBehavior::Send => {
                let refresh = self.is_refresh_time_based_cookie(ctx);
                if !refresh && !self.is_set_session_cookie(ctx) {
                    return None;
                }
                let expire = if refresh {
                    ctx.exec_time + Self::lifetime(ctx)
                } else {
                    0
                };
                let value = self.session.jwt(scope, ctx.now, &ctx.hash.encryption_key);
                (value, expire)
            }
        };
        let same_site = fe(ctx, "cookieSameSite").map_or("strict".into(), to_string);
        let same_site = sanitize_same_site(&same_site.to_ascii_lowercase());
        Some(Cookie::new(
            &self.name,
            &value,
            expire,
            &scope.path,
            (!scope.host_only).then_some(scope.domain.as_str()),
            same_site == "none" || is_https,
            &same_site,
        ))
    }
}
