//! `TYPO3\CMS\Core\Session`: `UserSession`, `UserSessionManager` with the database session
//! backend, `IpLocker` and the session cookie (`SetCookieService`, Symfony's `Cookie`).

use typo3_database::{Restrictions, Row, Value as DbValue};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::database::{Database, database_error};
use crate::php::{gmdate, rawurlencode, to_int};
use crate::security::{HashAlgo, HashService, decode_jwt, derive_key, encode_jwt, rfc3339};

const SESSION_UPDATE_GRACE_PERIOD: i64 = 61;
const USER_SESSION_CONTEXT: &str = "TYPO3\\CMS\\Core\\Session\\UserSession";

/// `CookieScope`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieScope {
    pub domain: String,
    pub host_only: bool,
    pub path: String,
}

/// `UserSession`.
#[derive(Debug, Clone)]
pub struct UserSession {
    identifier: String,
    user_id: Option<i64>,
    last_updated: i64,
    data: Array,
    was_updated: bool,
    ip_lock: String,
    is_new: bool,
    is_permanent: bool,
}

impl UserSession {
    fn new(identifier: String, user_id: i64, last_updated: i64, data: Array) -> Self {
        Self {
            identifier,
            user_id: (user_id > 0).then_some(user_id),
            last_updated,
            data,
            was_updated: false,
            ip_lock: String::new(),
            is_new: true,
            is_permanent: false,
        }
    }

    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    pub fn user_id(&self) -> Option<i64> {
        self.user_id
    }

    pub fn last_updated(&self) -> i64 {
        self.last_updated
    }

    pub fn is_new(&self) -> bool {
        self.is_new
    }

    pub fn is_anonymous(&self) -> bool {
        self.user_id.is_none_or(|id| id == 0)
    }

    pub fn data(&self) -> &Array {
        &self.data
    }

    /// `get()`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.data
            .get(&Key::from(key))
            .filter(|value| !value.is_null())
    }

    /// `set()`: `null` removes the key.
    pub fn set(&mut self, key: &str, value: Value) {
        if value.is_null() {
            self.data.remove(&Key::from(key));
        } else {
            self.data.insert(key, value);
        }
        self.was_updated = true;
    }

    /// `overrideData()`.
    pub fn override_data(&mut self, data: Array) {
        if !arrays_equal(&self.data, &data) {
            self.was_updated = true;
        }
        self.data = data;
    }

    /// `isPermanent()`.
    pub fn is_permanent(&self) -> bool {
        self.is_permanent
    }

    /// `dataWasUpdated()`.
    pub fn data_was_updated(&self) -> bool {
        self.was_updated
    }

    /// `needsUpdate()`.
    pub fn needs_update(&self, exec_time: i64) -> bool {
        exec_time > self.last_updated + SESSION_UPDATE_GRACE_PERIOD
    }

    /// `getJwt($scope)`.
    pub fn jwt(&self, scope: &CookieScope, now: i64, encryption_key: &str) -> String {
        let scope: Array = [
            ("domain", Value::from(scope.domain.as_str())),
            ("hostOnly", Value::Bool(scope.host_only)),
            ("path", Value::from(scope.path.as_str())),
        ]
        .into_iter()
        .collect();
        let payload: Array = [
            ("identifier", Value::from(self.identifier.as_str())),
            ("time", Value::from(rfc3339(now))),
            ("scope", Value::Array(scope)),
        ]
        .into_iter()
        .collect();
        encode_jwt(
            &payload,
            &derive_key(encryption_key.as_bytes(), USER_SESSION_CONTEXT),
            None,
        )
    }

    /// `createFromRecord()`.
    fn from_record(identifier: &str, record: &Row, mark_as_new: bool) -> Self {
        let field = |name: &str| record.get(name).cloned().unwrap_or(DbValue::Null);
        let data = match field("ses_data") {
            DbValue::Null => Array::new(),
            value if value.as_string().is_empty() => Array::new(),
            value => match typo3_php::serialize::unserialize(value.as_string().as_bytes()) {
                Some(Value::Array(data)) => data,
                _ => Array::new(),
            },
        };
        let mut session = Self::new(
            identifier.to_string(),
            field("ses_userid").as_int(),
            field("ses_tstamp").as_int(),
            data,
        );
        session.ip_lock = field("ses_iplock").as_string();
        session.is_new = mark_as_new;
        if let Some(permanent) = record.get("ses_permanent") {
            session.is_permanent = permanent.as_int() != 0;
        }
        session
    }

    /// `createNonFixated()`.
    pub(crate) fn non_fixated(identifier: String, timestamp: i64) -> Self {
        Self::new(identifier, 0, timestamp, Array::new())
    }

    /// `toArray()`.
    fn to_record(&self) -> Row {
        let mut row = Row::new();
        row.insert("ses_id".into(), DbValue::Text(self.identifier.clone()));
        row.insert(
            "ses_data".into(),
            DbValue::Blob(typo3_php::serialize::serialize(&Value::Array(
                self.data.clone(),
            ))),
        );
        row.insert("ses_userid".into(), DbValue::Int(self.user_id.unwrap_or(0)));
        row.insert("ses_iplock".into(), DbValue::Text(self.ip_lock.clone()));
        row.insert("ses_tstamp".into(), DbValue::Int(self.last_updated));
        if self.is_permanent {
            row.insert("ses_permanent".into(), DbValue::Int(1));
        }
        row
    }
}

fn arrays_equal(a: &Array, b: &Array) -> bool {
    typo3_php::serialize::serialize(&Value::Array(a.clone()))
        == typo3_php::serialize::serialize(&Value::Array(b.clone()))
}

/// `UserSession::resolveIdentifierFromJwt()`.
pub fn resolve_identifier_from_jwt(
    cookie_value: &str,
    scope: &CookieScope,
    encryption_key: &str,
) -> Option<String> {
    if cookie_value.is_empty() {
        return None;
    }
    let payload = decode_jwt(
        cookie_value,
        &derive_key(encryption_key.as_bytes(), USER_SESSION_CONTEXT),
    )?;
    let identifier = payload
        .get("identifier")
        .and_then(serde_json::Value::as_str)
        .filter(|identifier| !identifier.is_empty() && *identifier != "0")?
        .to_string();
    let payload_scope = payload.get("scope");
    let text = |name: &str| -> String {
        match payload_scope.and_then(|scope| scope.get(name)) {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Bool(true)) => "1".into(),
            Some(serde_json::Value::Number(n)) => n.to_string(),
            _ => String::new(),
        }
    };
    let (domain, path) = (text("domain"), text("path"));
    if domain.is_empty() || path.is_empty() {
        return Some(identifier);
    }
    if domain != scope.domain || path != scope.path {
        return None;
    }
    Some(identifier)
}

/// `IpLocker`.
#[derive(Debug, Clone, Copy)]
pub struct IpLocker {
    pub ipv4_parts: i64,
    pub ipv6_parts: i64,
}

const DISABLED_LOCK_VALUE: &str = "[DISABLED]";

impl IpLocker {
    /// `getSessionIpLock()`.
    pub fn session_ip_lock(&self, ip: &str) -> String {
        if self.ipv4_parts == 0 && self.ipv6_parts == 0 {
            return DISABLED_LOCK_VALUE.into();
        }
        self.lock_part(ip)
    }

    fn lock_part(&self, ip: &str) -> String {
        if ip.contains(':') {
            if self.ipv6_parts == 0 {
                return DISABLED_LOCK_VALUE.into();
            }
            let hex = match ip.parse::<std::net::IpAddr>() {
                Ok(std::net::IpAddr::V6(address)) => address
                    .octets()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>(),
                Ok(std::net::IpAddr::V4(address)) => address
                    .octets()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>(),
                Err(_) => String::new(),
            };
            let expanded: Vec<String> = hex
                .as_bytes()
                .chunks(4)
                .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
                .collect();
            return lock_ip_part(&expanded.join(":"), self.ipv6_parts, 8, ':');
        }
        if self.ipv4_parts == 0 {
            return DISABLED_LOCK_VALUE.into();
        }
        lock_ip_part(ip, self.ipv4_parts, 4, '.')
    }

    /// `validateRemoteAddressAgainstSessionIpLock()`.
    pub fn validate(&self, ip: &str, session_ip_lock: &str) -> bool {
        session_ip_lock == DISABLED_LOCK_VALUE || self.lock_part(ip) == session_ip_lock
    }
}

fn lock_ip_part(ip: &str, parts: i64, max_parts: i64, delimiter: char) -> String {
    if parts >= max_parts {
        return ip.to_string();
    }
    let parts = parts.clamp(1, max_parts);
    let mut ip_parts: Vec<String> = ip.split(delimiter).map(str::to_string).collect();
    let mut a = max_parts;
    while a > parts {
        let index = (a - 1) as usize;
        let replacement = if delimiter == '.' {
            "0".to_string()
        } else {
            "0".repeat(ip_parts.get(index).map_or(0, String::len))
        };
        if index < ip_parts.len() {
            ip_parts[index] = replacement;
        } else {
            ip_parts.resize(index, String::new());
            ip_parts.push(replacement);
        }
        a -= 1;
    }
    ip_parts.join(&delimiter.to_string())
}

/// `SessionManager::invalidateAllSessionsByUserId()` for the sessions of a table.
pub fn invalidate_all_sessions_by_user_id(
    database: &Database<'_>,
    table: &str,
    user_id: i64,
) -> Result<(), Error> {
    database.delete(table, &[("ses_userid", DbValue::Int(user_id))])
}

/// `UserSessionManager` with `DatabaseSessionBackend`.
pub struct UserSessionManager<'a> {
    /// The table of the session backend: `be_sessions` or `fe_sessions`.
    pub table: &'static str,
    /// `garbageCollectionForAnonymousSessions` where the backend has anonymous sessions.
    pub anonymous_lifetime: Option<i64>,
    pub database: Database<'a>,
    pub hash: &'a HashService,
    pub session_lifetime: i64,
    pub ip_locker: IpLocker,
    /// `$_SERVER['REMOTE_ADDR']` as `NormalizedParams::createFromServerParams($_SERVER)` reads it.
    pub remote_address: String,
    pub exec_time: i64,
    pub now: i64,
}

impl UserSessionManager<'_> {
    /// `DatabaseSessionBackend::hash()`.
    fn hash(&self, session_id: &str) -> String {
        self.hash
            .hmac(session_id, "core-session-backend", HashAlgo::Sha3_256)
    }

    fn backend_get(&self, session_id: &str) -> Result<Option<Row>, Error> {
        let rows = self.database.select_all(
            self.table,
            &[("ses_id", DbValue::Text(self.hash(session_id)))],
        )?;
        Ok(rows.into_iter().next())
    }

    fn backend_set(&self, session_id: &str, mut record: Row) -> Result<Row, Error> {
        record.insert("ses_id".into(), DbValue::Text(self.hash(session_id)));
        record.insert("ses_tstamp".into(), DbValue::Int(self.exec_time));
        self.database.insert(self.table, &record)?;
        Ok(record)
    }

    fn backend_update(&self, session_id: &str, mut record: Row) -> Result<Row, Error> {
        let hashed = self.hash(session_id);
        record.insert("ses_id".into(), DbValue::Text(hashed.clone()));
        record.insert("ses_tstamp".into(), DbValue::Int(self.exec_time));
        self.database
            .update(self.table, &record, &[("ses_id", DbValue::Text(hashed))])?;
        Ok(record)
    }

    /// `DatabaseSessionBackend::remove()` by the plain or the hashed identifier: whether there was
    /// such a session.
    pub fn remove_by_identifier(&self, session_id: &str) -> Result<bool, Error> {
        let mut query = self.database.query_builder(Restrictions::default());
        let hashed = query.create_named_parameter(self.hash(session_id));
        let plain = query.create_named_parameter(session_id);
        let expr = query.expr();
        let condition = expr.or(vec![expr.eq("ses_id", hashed), expr.eq("ses_id", plain)]);
        let removed = query
            .delete(self.table)
            .and_where(condition)
            .execute_statement()
            .map_err(database_error)?;
        Ok(removed > 0)
    }

    /// The identifier of a session as the database has it.
    pub fn persisted_identifier(&self, session: &UserSession) -> String {
        self.hash(&session.identifier)
    }

    /// `createFromRequestOrAnonymous()`.
    pub fn create_from_cookie_or_anonymous(
        &self,
        cookie_value: &str,
        scope: &CookieScope,
        encryption_key: &str,
    ) -> Result<UserSession, Error> {
        let session_id =
            resolve_identifier_from_jwt(cookie_value, scope, encryption_key).unwrap_or_default();
        match self.session_from_id(&session_id)? {
            Some(session) => Ok(session),
            None => Ok(self.create_anonymous_session()),
        }
    }

    /// `createAnonymousSession()`.
    pub fn create_anonymous_session(&self) -> UserSession {
        UserSession::non_fixated(crate::php::random_hex(32), self.now)
    }

    fn session_from_id(&self, id: &str) -> Result<Option<UserSession>, Error> {
        if id.is_empty() {
            return Ok(None);
        }
        let Some(record) = self.backend_get(id)? else {
            return Ok(None);
        };
        let ip_lock = record
            .get("ses_iplock")
            .map(DbValue::as_string)
            .unwrap_or_default();
        if self.ip_locker.validate(&self.remote_address, &ip_lock) {
            return Ok(Some(UserSession::from_record(id, &record, false)));
        }
        Ok(None)
    }

    /// `hasExpired()`.
    pub fn has_expired(&self, session: &UserSession) -> bool {
        self.session_lifetime == 0 || self.now > session.last_updated + self.session_lifetime
    }

    /// `willExpire()`.
    pub fn will_expire(&self, session: &UserSession, grace_period: i64) -> bool {
        self.now >= session.last_updated + self.session_lifetime - grace_period
    }

    /// `getRemainingLifetime()`.
    pub fn remaining_lifetime(&self, session: &UserSession) -> i64 {
        if self.session_lifetime == 0 {
            return 0;
        }
        (session.last_updated + self.session_lifetime - self.now).max(0)
    }

    /// `fixateAnonymousSession()`.
    pub fn fixate_anonymous_session(
        &self,
        session: UserSession,
        is_permanent: bool,
    ) -> Result<UserSession, Error> {
        let mut record = session.to_record();
        record.insert(
            "ses_iplock".into(),
            DbValue::Text(self.ip_locker.session_ip_lock(&self.remote_address)),
        );
        record.insert("ses_userid".into(), DbValue::Int(0));
        if is_permanent {
            record.insert("ses_permanent".into(), DbValue::Int(1));
        }
        let record = self.backend_set(&session.identifier, record)?;
        self.recreate(session, Some(record))
    }

    /// `isSessionPersisted()`.
    pub fn is_session_persisted(&self, session: &UserSession) -> Result<bool, Error> {
        Ok(self.session_from_id(&session.identifier)?.is_some())
    }

    /// `elevateToFixatedUserSession()`.
    pub fn elevate_to_fixated_user_session(
        &self,
        session: &UserSession,
        user_id: i64,
        is_permanent: bool,
    ) -> Result<UserSession, Error> {
        let session_id = session.identifier.clone();
        self.remove_by_identifier(&session_id)?;
        let mut record = Row::new();
        record.insert(
            "ses_iplock".into(),
            DbValue::Text(self.ip_locker.session_ip_lock(&self.remote_address)),
        );
        record.insert("ses_userid".into(), DbValue::Int(user_id));
        record.insert("ses_tstamp".into(), DbValue::Int(self.now));
        record.insert("ses_data".into(), DbValue::Blob(Vec::new()));
        if is_permanent {
            record.insert("ses_permanent".into(), DbValue::Int(1));
        }
        let record = self.backend_set(&session_id, record)?;
        Ok(UserSession::from_record(&session_id, &record, true))
    }

    /// `regenerateSession()`.
    pub fn regenerate_session(&self, session_id: &str) -> Result<UserSession, Error> {
        let existing = self.backend_get(session_id)?.ok_or_else(|| {
            Error::exception(
                "TYPO3\\CMS\\Core\\Session\\Backend\\Exception\\SessionNotFoundException",
                1481885483,
                format!("The session with identifier {session_id} was not found "),
            )
        })?;
        let new_id = crate::php::random_hex(32);
        let mut record = existing.clone();
        record.shift_remove("uid");
        self.backend_set(&new_id, record.clone())?;
        self.remove_by_identifier(session_id)?;
        Ok(UserSession::from_record(&new_id, &existing, true))
    }

    /// What `SwitchUserController` does with the session: it belongs to another user from now on
    /// and gets a new identifier.
    pub fn hand_over_session(
        &self,
        session: &UserSession,
        user_id: i64,
    ) -> Result<UserSession, Error> {
        let mut record = session.to_record();
        record.insert("ses_userid".into(), DbValue::Int(user_id));
        self.backend_update(&session.identifier, record)?;
        self.regenerate_session(&session.identifier)
    }

    /// Removes the sessions of the user of a session except for the session itself.
    pub fn remove_other_sessions(&self, session: &UserSession) -> Result<(), Error> {
        self.database.execute(
            &format!(
                "DELETE FROM {} WHERE ses_userid = :user AND ses_id != :session",
                self.table
            ),
            &[
                ("user", DbValue::Int(session.user_id().unwrap_or(0))),
                ("session", DbValue::Text(self.hash(session.identifier()))),
            ],
        )?;
        Ok(())
    }

    /// `updateSessionTimestamp()`.
    pub fn update_session_timestamp(&self, session: UserSession) -> Result<UserSession, Error> {
        if !session.needs_update(self.exec_time) {
            return Ok(session);
        }
        self.backend_update(&session.identifier, Row::new())?;
        self.recreate(session, None)
    }

    /// `removeSession()`.
    pub fn remove_session(&self, session: &UserSession) -> Result<(), Error> {
        self.remove_by_identifier(&session.identifier)?;
        Ok(())
    }

    /// `updateSession()`.
    pub fn update_session(&self, session: UserSession) -> Result<UserSession, Error> {
        let record = self.backend_update(&session.identifier, session.to_record())?;
        self.recreate(session, Some(record))
    }

    fn recreate(&self, session: UserSession, record: Option<Row>) -> Result<UserSession, Error> {
        let record = match record {
            Some(record) => record,
            None => self.backend_get(&session.identifier)?.unwrap_or_default(),
        };
        Ok(UserSession::from_record(
            &session.identifier,
            &record,
            session.is_new,
        ))
    }

    /// `collectGarbage()` with the probability decided by the caller.
    pub fn collect_garbage(&self) -> Result<(), Error> {
        let lifetime = if self.session_lifetime > 0 {
            self.session_lifetime
        } else {
            86400
        };
        let delete = |lifetime: i64, users: &str| {
            self.database.execute(
                &format!(
                    "DELETE FROM {} WHERE ses_tstamp < :limit{users}",
                    self.table
                ),
                &[("limit", DbValue::Int(self.exec_time - lifetime))],
            )
        };
        match self.anonymous_lifetime {
            None => delete(lifetime, ""),
            Some(anonymous) => {
                delete(lifetime, " AND ses_userid <> 0")?;
                if anonymous > 0 {
                    delete(anonymous, " AND ses_userid = 0")?;
                }
                Ok(())
            }
        }
    }
}

/// `SetCookieBehavior`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SetCookieBehavior {
    #[default]
    None,
    Send,
    Remove,
}

/// Symfony's `Cookie` as `__toString()` renders it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub expire: i64,
    pub path: String,
    pub domain: Option<String>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<String>,
}

impl Cookie {
    /// `new Cookie(...)`: non-positive expiry means a session cookie.
    pub fn new(
        name: &str,
        value: &str,
        expire: i64,
        path: &str,
        domain: Option<&str>,
        secure: bool,
        same_site: &str,
    ) -> Self {
        Self {
            name: name.to_string(),
            value: value.to_string(),
            expire: expire.max(0),
            path: if path.is_empty() {
                "/".into()
            } else {
                path.to_string()
            },
            domain: domain
                .filter(|domain| !domain.is_empty())
                .map(str::to_string),
            secure,
            http_only: true,
            same_site: Some(same_site.to_ascii_lowercase()),
        }
    }

    /// `__toString()` at the time `now`.
    pub fn to_header(&self, now: i64) -> String {
        let mut name = self.name.clone();
        for (from, to) in [
            ("=", "%3D"),
            (",", "%2C"),
            (";", "%3B"),
            (" ", "%20"),
            ("\t", "%09"),
            ("\r", "%0D"),
            ("\n", "%0A"),
            ("\x0B", "%0B"),
            ("\x0C", "%0C"),
        ] {
            name = name.replace(from, to);
        }
        let mut out = format!("{name}=");
        if self.value.is_empty() {
            out.push_str(&format!(
                "deleted; expires={}; Max-Age=0",
                gmdate("D, d M Y H:i:s T", now - 31536001)
            ));
        } else {
            out.push_str(&rawurlencode(&self.value));
            if self.expire != 0 {
                out.push_str(&format!(
                    "; expires={}; Max-Age={}",
                    gmdate("D, d M Y H:i:s T", self.expire),
                    (self.expire - now).max(0)
                ));
            }
        }
        if !self.path.is_empty() {
            out.push_str(&format!("; path={}", self.path));
        }
        if let Some(domain) = &self.domain {
            out.push_str(&format!("; domain={domain}"));
        }
        if self.secure {
            out.push_str("; secure");
        }
        if self.http_only {
            out.push_str("; httponly");
        }
        if let Some(same_site) = &self.same_site {
            out.push_str(&format!("; samesite={same_site}"));
        }
        out
    }
}

/// `CookieHeaderTrait::sanitizeSameSiteCookieValue()`.
pub fn sanitize_same_site(value: &str) -> String {
    match value {
        "strict" | "lax" | "none" => value.to_string(),
        _ => "strict".into(),
    }
}

/// `(int)` of a configuration value.
pub fn config_int(value: Option<&Value>) -> i64 {
    value.map(to_int).unwrap_or(0)
}
