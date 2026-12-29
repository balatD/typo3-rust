//! A session of a backend user without a password, for tests and tools that have the database and
//! the encryption key anyway. The requests have the rights of the user, nothing more. Website users
//! log in with their password.

use std::cell::RefCell;

use indexmap::IndexMap;
use typo3_authentication::form_protection::HMAC_SECRET;
use typo3_authentication::php::random_hex;
use typo3_authentication::security::{
    HashAlgo, HashService, ReceivedRequestToken, RequestToken, SecurityAspect,
};
use typo3_authentication::session::UserSession;
use typo3_authentication::{
    BackendUser, Context, Database, FrontendUser, LoginRequest, cookie_scope,
};
use typo3_backend::Backend;
use typo3_backend::http::IncomingRequest;
use typo3_database::Value as DbValue;
use typo3_frontend::Instance;
use typo3_php::{Array, Value};

use crate::pages::Login;
use crate::{Error, now};

const ADDRESS: &str = "127.0.0.1";

/// Removed from the database when it is dropped.
pub struct BackendSession<'i> {
    instance: &'i Instance,
    backend: &'i Backend,
    hash: HashService,
    /// Name and port, e.g. "localhost:8080".
    host: String,
    session: UserSession,
    cookie: (String, String),
    token: String,
}

impl<'i> BackendSession<'i> {
    /// Fails for a user that does not exist or may not log in now.
    pub fn open(
        instance: &'i Instance,
        backend: &'i Backend,
        username: &str,
        host: &str,
    ) -> Result<Self, Error> {
        let hash = HashService {
            encryption_key: instance.routing.encryption_key.clone(),
        };
        let time = now();
        let sql = "SELECT uid FROM be_users WHERE username = :name AND deleted = 0 AND disable = 0 \
            AND starttime <= :now AND (endtime = 0 OR endtime > :now)";
        let parameters = [
            (":name".to_string(), DbValue::from(username)),
            (":now".to_string(), DbValue::Int(time)),
        ];
        let users = instance
            .connection
            .fetch_all(sql, &parameters)
            .map_err(|error| Error(error.message))?;
        let user = users
            .first()
            .ok_or_else(|| Error(format!("There is no active backend user \"{username}\".")))?;
        let (session, cookie, token) = with_context(instance, backend, &hash, |context| {
            let manager = context.session_manager();
            let mut session = manager.elevate_to_fixated_user_session(
                &manager.create_anonymous_session(),
                user["uid"].as_int(),
                false,
            )?;
            let token = random_hex(64);
            session.set("formProtectionSessionToken", Value::from(token.as_str()));
            let session = manager.update_session(session)?;
            let name = host.split(':').next().unwrap_or(host);
            let jwt = session.jwt(
                &cookie_scope(context, name, "/"),
                time,
                &hash.encryption_key,
            );
            Ok((session, (BackendUser::cookie_name(context), jwt), token))
        })?;
        Ok(Self {
            instance,
            backend,
            hash,
            host: host.to_string(),
            session,
            cookie,
            token,
        })
    }

    /// The address of a backend route with the token it needs; `query` starts with "&" or is empty.
    pub fn url(&self, route: &str, query: &str) -> Result<String, Error> {
        let path = &self
            .backend
            .router
            .route(route)
            .ok_or_else(|| Error(format!("There is no backend route \"{route}\".")))?
            .path;
        let token = self.hash.hmac(
            &format!("route{route}{}", self.token),
            HMAC_SECRET,
            HashAlgo::Sha3_256,
        );
        Ok(format!("/typo3{path}?token={token}{query}"))
    }

    /// The header with the session.
    pub fn cookie(&self) -> String {
        format!("{}={}", self.cookie.0, self.cookie.1)
    }

    /// A request of the user: GET, or POST with the fields of a form.
    pub fn request(&self, path: &str, form: Option<String>) -> IncomingRequest {
        let method = if form.is_some() { "POST" } else { "GET" };
        IncomingRequest {
            method: method.into(),
            url: format!("http://{}{path}", self.host),
            headers: vec![
                ("Host".into(), self.host.clone()),
                ("Referer".into(), format!("http://{}/typo3/main", self.host)),
            ],
            cookies: IndexMap::from([self.cookie.clone()]),
            body: form,
            remote_address: ADDRESS.into(),
            server: IndexMap::new(),
        }
    }
}

impl Drop for BackendSession<'_> {
    fn drop(&mut self) {
        let _ = with_context(self.instance, self.backend, &self.hash, |context| {
            context.session_manager().remove_session(&self.session)
        });
    }
}

/// The session of a website user, removed from the database when it is dropped.
pub(crate) struct FrontendSession<'i> {
    instance: &'i Instance,
    backend: &'i Backend,
    hash: HashService,
    session: UserSession,
}

impl<'i> FrontendSession<'i> {
    /// Logs in with the rules of a login form.
    pub fn open(
        instance: &'i Instance,
        backend: &'i Backend,
        login: &Login,
    ) -> Result<Self, Error> {
        let hash = HashService {
            encryption_key: instance.routing.encryption_key.clone(),
        };
        // The storage page of the user would come from the login form
        let mut frontend = instance.frontend.clone();
        frontend.insert("checkFeUserPid", false);
        let user = with_context(instance, backend, &hash, |context| {
            let context = &Context {
                frontend: &frontend,
                ..context.clone()
            };
            let token = RequestToken::create("core/user-auth/fe", context.now);
            context.security.borrow_mut().received_request_token =
                ReceivedRequestToken::Token(token);
            let body = [
                ("logintype", "login"),
                ("user", &login.user),
                ("pass", &login.password),
            ];
            let body = body.map(|(name, value)| (name, Value::from(value)));
            let mut user = FrontendUser::new(context);
            let request = LoginRequest {
                cookies: &IndexMap::new(),
                query: &Array::new(),
                body: Some(&body.into_iter().collect()),
                cookie_scope: FrontendUser::cookie_scope(context, "localhost", "/"),
            };
            user.start(context, &request)?;
            Ok(user)
        })?;
        if !user.is_logged_in() {
            return Err(Error(
                "The website user could not log in: name or password are wrong, or the user is disabled.".into(),
            ));
        }
        Ok(Self {
            instance,
            backend,
            hash,
            session: user.session,
        })
    }

    /// The cookie for a host, which can have a port.
    pub fn cookie(&self, host: &str) -> Result<(String, String), Error> {
        with_context(self.instance, self.backend, &self.hash, |context| {
            let name = host.split(':').next().unwrap_or(host);
            let scope = FrontendUser::cookie_scope(context, name, "/");
            let key = &self.hash.encryption_key;
            let jwt = self.session.jwt(&scope, context.now, key);
            Ok((FrontendUser::cookie_name(context), jwt))
        })
    }
}

impl Drop for FrontendSession<'_> {
    fn drop(&mut self) {
        let _ = with_context(self.instance, self.backend, &self.hash, |context| {
            let manager = context.frontend_session_manager();
            manager.remove_session(&self.session)
        });
    }
}

fn with_context<T>(
    instance: &Instance,
    backend: &Backend,
    hash: &HashService,
    run: impl FnOnce(&Context<'_>) -> Result<T, typo3_authentication::Error>,
) -> Result<T, Error> {
    let time = now();
    run(&Context {
        database: Database {
            connection: &instance.connection,
            tca: &instance.tca,
        },
        backend: &backend.configuration.backend,
        system: &instance.system,
        frontend: &instance.frontend,
        hash,
        environment: &instance.environment,
        packages: &instance.packages,
        tca: &instance.tca,
        application_context: &instance.application_context,
        env: &instance.env,
        exec_time: time,
        now: time,
        remote_address: ADDRESS,
        log_ip: ADDRESS.into(),
        security: &RefCell::new(SecurityAspect::default()),
        form_protection_token: &RefCell::new(None),
        events: &instance.events,
    })
    .map_err(|error| Error(error.to_string()))
}
