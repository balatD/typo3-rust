//! The parameters of a connection, as `ConnectionPool::getConnectionParams()` reads them from
//! `$GLOBALS['TYPO3_CONF_VARS']['DB']['Connections']['Default']` and Doctrine's drivers use them.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value as Json;

use crate::Error;

/// The Doctrine driver of the settings. MariaDB and MySQL share theirs; which of the two
/// answers is known after connecting, see `Connection::platform()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// `mysqli` and `pdo_mysql`.
    Mysql,
    /// `pdo_pgsql`.
    Postgres,
    /// `pdo_sqlite`.
    Sqlite,
}

/// How far the server's certificate is checked, named after `sslmode` of PostgreSQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsMode {
    Disable,
    /// TLS when the server offers it, without checking the certificate.
    Prefer,
    /// TLS without checking the certificate.
    Require,
    /// The certificate has to be signed by a known authority.
    VerifyCa,
    /// The certificate has to be signed and to name the host.
    VerifyFull,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tls {
    pub mode: TlsMode,
    /// `ssl_ca`, `sslrootcert`: instead of the certificates of the operating system.
    pub ca: Option<PathBuf>,
    /// `ssl_cert` and `ssl_key`, `sslcert` and `sslkey`: the certificate of the client.
    pub cert: Option<PathBuf>,
    pub key: Option<PathBuf>,
}

#[derive(Clone, PartialEq)]
pub struct ConnectionParameters {
    pub driver: Driver,
    /// `pdo_mysql` instead of `mysqli`: the two bind booleans differently.
    pub pdo_mysql: bool,
    pub host: String,
    pub port: Option<u16>,
    pub unix_socket: Option<PathBuf>,
    pub user: String,
    pub password: String,
    pub dbname: String,
    /// SQLite: `path`, or `None` for `memory`.
    pub path: Option<PathBuf>,
    /// `utf8` unless set, as `ensureDefaultConnectionCharset()` has it.
    pub charset: String,
    /// `defaultTableOptions` of MariaDB and MySQL: `charset`, `collation`, `engine`.
    pub default_table_options: Vec<(String, String)>,
    /// `initCommands`, one statement per entry.
    pub init_commands: Vec<String>,
    pub tls: Tls,
    pub connect_timeout: Duration,
}

/// The password never shows.
impl std::fmt::Debug for ConnectionParameters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionParameters")
            .field("driver", &self.driver)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("unix_socket", &self.unix_socket)
            .field("user", &self.user)
            .field("password", &"***")
            .field("dbname", &self.dbname)
            .field("path", &self.path)
            .field("charset", &self.charset)
            .field("tls", &self.tls)
            .finish_non_exhaustive()
    }
}

/// A server has 10 seconds to accept the connection: requests are answered one after another.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Keys of `driverOptions`: `PDO::MYSQL_ATTR_SSL_KEY`, `_CERT`, `_CA`, `_VERIFY_SERVER_CERT`,
/// `PDO::ATTR_TIMEOUT`, `MYSQLI_OPT_CONNECT_TIMEOUT` and `MYSQLI_OPT_SSL_VERIFY_SERVER_CERT`.
const PDO_MYSQL_SSL_KEY: &str = "1007";
const PDO_MYSQL_SSL_CERT: &str = "1008";
const PDO_MYSQL_SSL_CA: &str = "1009";
const PDO_MYSQL_SSL_VERIFY: &str = "1014";
const PDO_TIMEOUT: &str = "2";
const MYSQLI_CONNECT_TIMEOUT: &str = "0";
const MYSQLI_SSL_VERIFY: &str = "21";

fn unsupported(what: impl std::fmt::Display) -> Error {
    Error::unsupported(format!("DB.Connections.Default.{what}"))
}

impl ConnectionParameters {
    pub fn sqlite(path: impl Into<PathBuf>) -> Self {
        Self {
            path: Some(path.into()),
            ..Self::empty(Driver::Sqlite)
        }
    }

    pub fn sqlite_in_memory() -> Self {
        Self::empty(Driver::Sqlite)
    }

    fn empty(driver: Driver) -> Self {
        Self {
            driver,
            pdo_mysql: false,
            host: String::new(),
            port: None,
            unix_socket: None,
            user: String::new(),
            password: String::new(),
            dbname: String::new(),
            path: None,
            charset: "utf8".into(),
            default_table_options: Vec::new(),
            init_commands: Vec::new(),
            tls: Tls {
                mode: TlsMode::Disable,
                ca: None,
                cert: None,
                key: None,
            },
            connect_timeout: CONNECT_TIMEOUT,
        }
    }

    /// From `DB.Connections.Default` of the settings. Options this port does not have are an
    /// error that names them.
    pub fn from_settings(settings: &Json) -> Result<Self, Error> {
        let Some(settings) = settings.as_object().filter(|settings| !settings.is_empty()) else {
            return Err(Error::new(
                1459422492,
                "The requested database connection named \"Default\" has not been configured.",
            ));
        };
        let mut settings = settings.clone();
        if let Some(url) = settings.remove("url").filter(|url| !php_empty(url)) {
            let parsed = parse_url(url.as_str().unwrap_or_default(), false)?;
            settings.extend(parsed);
        }
        Self::from_map(&settings)
    }

    /// From a URL as Doctrine's `DsnParser` reads it, for tests:
    /// `mysql://user:password@127.0.0.1:13310/name?charset=utf8mb4`. Besides the names of the
    /// drivers, the schemes `mysql`, `mariadb`, `postgres`, `postgresql`, `pgsql` and `sqlite` work.
    pub fn from_url(url: &str) -> Result<Self, Error> {
        Self::from_map(&parse_url(url, true)?)
    }

    fn from_map(settings: &serde_json::Map<String, Json>) -> Result<Self, Error> {
        let text = |name: &str| match settings.get(name) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::String(text)) => Ok(Some(text.clone())),
            Some(Json::Number(number)) => Ok(Some(number.to_string())),
            Some(_) => Err(Error::new(
                0,
                format!("DB.Connections.Default.{name} is not a text"),
            )),
        };
        let path =
            |name: &str| Ok::<_, Error>(text(name)?.filter(|p| !p.is_empty()).map(PathBuf::from));
        let driver = text("driver")?.unwrap_or_default();
        let mut parameters = Self::empty(match driver.as_str() {
            "mysqli" | "pdo_mysql" => Driver::Mysql,
            "pdo_pgsql" => Driver::Postgres,
            "pdo_sqlite" => Driver::Sqlite,
            other => return Err(unsupported(format!("driver \"{other}\""))),
        });
        for (name, value) in settings {
            match name.as_str() {
                "driver"
                | "host"
                | "port"
                | "unix_socket"
                | "user"
                | "password"
                | "dbname"
                | "path"
                | "memory"
                | "charset"
                | "tableoptions"
                | "defaultTableOptions"
                | "driverOptions"
                | "initCommands"
                | "ssl_key"
                | "ssl_cert"
                | "ssl_ca"
                | "sslmode"
                | "sslrootcert"
                | "sslcert"
                | "sslkey" => {}
                "wrapperClass" if value == "TYPO3\\CMS\\Core\\Database\\Connection" => {}
                _ if php_empty(value) => {}
                other => return Err(unsupported(other)),
            }
        }
        parameters.pdo_mysql = driver == "pdo_mysql";
        parameters.host = text("host")?.unwrap_or_default();
        parameters.port = match text("port")? {
            None => None,
            Some(port) => match port.parse::<u16>() {
                Ok(0) => None,
                Ok(port) => Some(port),
                Err(_) => {
                    return Err(Error::new(0, "DB.Connections.Default.port is not a port"));
                }
            },
        };
        parameters.unix_socket = path("unix_socket")?;
        parameters.user = text("user")?.unwrap_or_default();
        parameters.password = text("password")?.unwrap_or_default();
        parameters.dbname = text("dbname")?.unwrap_or_default();
        if let Some(charset) = text("charset")?.filter(|charset| !charset.is_empty()) {
            parameters.charset = charset;
        }
        parameters.init_commands = init_commands(&text("initCommands")?.unwrap_or_default());

        let options = settings.get("driverOptions").and_then(Json::as_object);
        let option = |name: &str| options.and_then(|options| options.get(name));
        let unknown_option = |known: &[&str]| {
            options
                .and_then(|options| options.keys().find(|name| !known.contains(&name.as_str())))
                .map(|name| unsupported(format!("driverOptions.{name}")))
        };
        let seconds = |name: &str| {
            option(name)
                .and_then(Json::as_u64)
                .filter(|seconds| *seconds > 0)
                .map(Duration::from_secs)
        };
        match parameters.driver {
            Driver::Sqlite => {
                parameters.path = path("path")?;
                if parameters.path.is_none() && settings.get("memory").is_none_or(php_empty) {
                    return Err(Error::new(0, "DB.Connections.Default.path is missing"));
                }
                if let Some(error) = unknown_option(&[]) {
                    return Err(error);
                }
            }
            Driver::Mysql => {
                // `tableoptions` wins over `defaultTableOptions`, `collate` over `collation`.
                for key in ["defaultTableOptions", "tableoptions"] {
                    let options = settings.get(key).and_then(Json::as_object);
                    for (name, value) in options.into_iter().flatten() {
                        let name = match name.as_str() {
                            "collate" => "collation",
                            name => name,
                        };
                        let Some(value) = value.as_str() else {
                            continue;
                        };
                        if !["charset", "collation", "engine"].contains(&name) {
                            continue;
                        }
                        let all = &mut parameters.default_table_options;
                        all.retain(|(known, _)| known != name);
                        all.push((name.to_string(), value.to_string()));
                    }
                }
                let pdo = driver == "pdo_mysql";
                let (timeout, verify, known): (_, _, &[&str]) = if pdo {
                    let files = &[
                        PDO_TIMEOUT,
                        PDO_MYSQL_SSL_VERIFY,
                        PDO_MYSQL_SSL_KEY,
                        PDO_MYSQL_SSL_CERT,
                        PDO_MYSQL_SSL_CA,
                    ];
                    (PDO_TIMEOUT, PDO_MYSQL_SSL_VERIFY, files)
                } else {
                    let known = &[MYSQLI_CONNECT_TIMEOUT, MYSQLI_SSL_VERIFY];
                    (MYSQLI_CONNECT_TIMEOUT, MYSQLI_SSL_VERIFY, known)
                };
                if let Some(error) = unknown_option(known) {
                    return Err(error);
                }
                let file = |name: &str, option_name: &str| {
                    let of_option = || {
                        let file = option(option_name).and_then(Json::as_str);
                        file.filter(|p| pdo && !p.is_empty()).map(PathBuf::from)
                    };
                    Ok::<_, Error>(path(name)?.or_else(of_option))
                };
                let tls = &mut parameters.tls;
                tls.ca = file("ssl_ca", PDO_MYSQL_SSL_CA)?;
                tls.cert = file("ssl_cert", PDO_MYSQL_SSL_CERT)?;
                tls.key = file("ssl_key", PDO_MYSQL_SSL_KEY)?;
                let wanted = tls.ca.is_some() || tls.cert.is_some() || tls.key.is_some();
                // PHP checks the certificate of the server unless the option says no.
                let verified = option(verify).is_none_or(|verify| !php_empty(verify));
                tls.mode = match (wanted, verified) {
                    (false, _) => TlsMode::Disable,
                    (true, true) => TlsMode::VerifyFull,
                    (true, false) => TlsMode::Require,
                };
                if let Some(seconds) = seconds(timeout) {
                    parameters.connect_timeout = seconds;
                }
            }
            Driver::Postgres => {
                if let Some(error) = unknown_option(&[PDO_TIMEOUT]) {
                    return Err(error);
                }
                parameters.tls.ca = path("sslrootcert")?;
                parameters.tls.cert = path("sslcert")?;
                parameters.tls.key = path("sslkey")?;
                // libpq prefers TLS when nothing is said, and checks the authority for
                // `require` when it has a root certificate.
                parameters.tls.mode = match text("sslmode")?.as_deref() {
                    Some("disable") => TlsMode::Disable,
                    None | Some("prefer") => TlsMode::Prefer,
                    Some("require") if parameters.tls.ca.is_none() => TlsMode::Require,
                    Some("require" | "verify-ca") => TlsMode::VerifyCa,
                    Some("verify-full") => TlsMode::VerifyFull,
                    Some(other) => return Err(unsupported(format!("sslmode \"{other}\""))),
                };
                if let Some(seconds) = seconds(PDO_TIMEOUT) {
                    parameters.connect_timeout = seconds;
                }
            }
        }
        Ok(parameters)
    }
}

/// `Connection::prepareConnection()`.
fn init_commands(commands: &str) -> Vec<String> {
    commands
        .replace("' . LF . '", "\n")
        .split('\n')
        .map(str::trim)
        .filter(|command| !command.is_empty())
        .map(str::to_string)
        .collect()
}

/// PHP `empty()` of a value of the settings.
fn php_empty(value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::Bool(value) => !value,
        Json::Number(number) => number.as_f64() == Some(0.0),
        Json::String(text) => text.is_empty() || text == "0",
        Json::Array(list) => list.is_empty(),
        Json::Object(map) => map.is_empty(),
    }
}

/// `DsnParser::parse()` for URLs with a scheme: the parts of the URL and its query as
/// parameters. `aliases` adds the short schemes of `ConnectionParameters::from_url()`.
fn parse_url(url: &str, aliases: bool) -> Result<serde_json::Map<String, Json>, Error> {
    let malformed = || Error::new(1750964898, "Malformed connection parameter \"url\".");
    let decode = |text: &str| decode(text).ok_or_else(malformed);
    let (scheme, rest) = url.split_once("://").ok_or_else(malformed)?;
    let driver = scheme.replace('-', "_");
    let driver = match driver.as_str() {
        "mysql" | "mariadb" if aliases => "mysqli",
        "postgres" | "postgresql" | "pgsql" if aliases => "pdo_pgsql",
        "sqlite" if aliases => "pdo_sqlite",
        other => other,
    };
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], Some(&rest[index..])),
        None => (rest, None),
    };
    let mut params = serde_json::Map::new();
    params.insert("driver".into(), driver.into());
    let (credentials, host) = match authority.rsplit_once('@') {
        Some((credentials, host)) => (Some(credentials), host),
        None => (None, authority),
    };
    let (host, port) = match host.rsplit_once(':') {
        Some((host, port)) if !port.contains(']') => (host, Some(port)),
        _ => (host, None),
    };
    if !host.is_empty() {
        params.insert("host".into(), decode(host)?.into());
    }
    if let Some(port) = port {
        let port = port.parse::<u16>().map_err(|_| malformed())?;
        params.insert("port".into(), port.into());
    }
    if let Some(credentials) = credentials {
        let (user, password) = match credentials.split_once(':') {
            Some((user, password)) => (user, Some(password)),
            None => (credentials, None),
        };
        params.insert("user".into(), decode(user)?.into());
        if let Some(password) = password {
            params.insert("password".into(), decode(password)?.into());
        }
    }
    if let Some(path) = path {
        let path = decode(path)?;
        if driver.contains("sqlite") {
            // `sqlite:///relative` and `sqlite:////absolute`
            let path = if host.is_empty() { &path[1..] } else { &path };
            if path == ":memory:" {
                params.insert("memory".into(), true.into());
            } else {
                params.insert("path".into(), path.into());
            }
        } else {
            params.insert("dbname".into(), path[1..].into());
        }
    }
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        params.insert(decode(name)?, decode(&value.replace('+', " "))?.into());
    }
    Ok(params)
}

/// `rawurldecode()`; `None` when the result is not UTF-8.
fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes
            .get(index + 1..index + 3)
            .filter(|_| bytes[index] == b'%')
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match hex {
            Some(byte) => {
                decoded.push(byte);
                index += 3;
            }
            None => {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_the_settings_of_typo3() {
        let parameters = ConnectionParameters::from_settings(&json!({
            "driver": "mysqli", "host": "db", "port": "3306", "user": "u", "password": "secret",
            "dbname": "t3", "charset": "utf8mb4",
            "defaultTableOptions": {"charset": "utf8mb4", "collation": "utf8mb4_unicode_ci", "foo": "x"},
            "tableoptions": {"collate": "utf8mb4_general_ci"},
            "initCommands": "SET a = 1;' . LF . 'SET b = 2;\n",
        }))
        .unwrap();
        assert_eq!(parameters.driver, Driver::Mysql);
        assert_eq!(
            (parameters.host.as_str(), parameters.port),
            ("db", Some(3306))
        );
        assert_eq!(parameters.charset, "utf8mb4");
        assert_eq!(
            parameters.default_table_options,
            [
                ("charset".to_string(), "utf8mb4".to_string()),
                ("collation".into(), "utf8mb4_general_ci".into())
            ]
        );
        assert_eq!(parameters.init_commands, ["SET a = 1;", "SET b = 2;"]);
        assert_eq!(parameters.tls.mode, TlsMode::Disable);
        assert!(!format!("{parameters:?}").contains("secret"));
    }

    #[test]
    fn reads_tls_options() {
        let from = |settings| ConnectionParameters::from_settings(&settings).unwrap();
        let mysqli =
            json!({"driver": "mysqli", "ssl_ca": "/ca.pem", "driverOptions": {"21": false}});
        assert_eq!(from(mysqli).tls.mode, TlsMode::Require);
        let parameters =
            from(json!({"driver": "pdo_mysql", "driverOptions": {"1009": "/ca.pem", "2": 3}}));
        assert_eq!(parameters.tls.mode, TlsMode::VerifyFull);
        assert_eq!(parameters.tls.ca, Some(PathBuf::from("/ca.pem")));
        assert_eq!(parameters.connect_timeout, Duration::from_secs(3));
        let postgres =
            json!({"driver": "pdo_pgsql", "sslmode": "verify-full", "sslrootcert": "/ca.pem"});
        assert_eq!(from(postgres).tls.mode, TlsMode::VerifyFull);
        assert_eq!(
            from(json!({"driver": "pdo_pgsql"})).tls.mode,
            TlsMode::Prefer
        );
    }

    #[test]
    fn names_what_is_not_supported() {
        for (settings, name) in [
            (json!({"driver": "oci8"}), "driver \"oci8\""),
            (json!({"driver": "mysqli", "ssl_cipher": "x"}), "ssl_cipher"),
            (
                json!({"driver": "mysqli", "persistent": true}),
                "persistent",
            ),
            (
                json!({"driver": "pdo_mysql", "driverOptions": {"1012": "x"}}),
                "driverOptions.1012",
            ),
            (
                json!({"driver": "pdo_pgsql", "sslmode": "allow"}),
                "sslmode \"allow\"",
            ),
        ] {
            let error = ConnectionParameters::from_settings(&settings).unwrap_err();
            assert_eq!(error.kind, crate::ErrorKind::Unsupported, "{name}");
            assert!(error.message.ends_with(name), "{}", error.message);
        }
        let error = ConnectionParameters::from_settings(&json!({})).unwrap_err();
        assert_eq!(error.code, 1459422492);
    }

    #[test]
    fn reads_urls() {
        let url = "mysql://ro%40ot:p%3A%2F%40ss@127.0.0.1:13310/my_db?charset=utf8mb4";
        let parameters = ConnectionParameters::from_url(url).unwrap();
        assert_eq!(parameters.driver, Driver::Mysql);
        assert_eq!(
            (parameters.user.as_str(), parameters.password.as_str()),
            ("ro@ot", "p:/@ss")
        );
        assert_eq!(
            (parameters.host.as_str(), parameters.port),
            ("127.0.0.1", Some(13310))
        );
        assert_eq!(
            (parameters.dbname.as_str(), parameters.charset.as_str()),
            ("my_db", "utf8mb4")
        );
        let url = "postgres://u@localhost/db?sslmode=disable";
        let parameters = ConnectionParameters::from_url(url).unwrap();
        assert_eq!(
            (parameters.driver, parameters.tls.mode),
            (Driver::Postgres, TlsMode::Disable)
        );
        let parameters = ConnectionParameters::from_url("sqlite:////tmp/a.sqlite").unwrap();
        assert_eq!(parameters.path, Some(PathBuf::from("/tmp/a.sqlite")));
        let parameters = ConnectionParameters::from_url("sqlite:///:memory:").unwrap();
        assert_eq!(parameters.path, None);

        let settings = json!({"url": "pdo-mysql://u:p@db/name", "charset": "utf8mb4"});
        let parameters = ConnectionParameters::from_settings(&settings).unwrap();
        assert_eq!(
            (parameters.driver, parameters.dbname.as_str()),
            (Driver::Mysql, "name")
        );
        let settings = json!({"url": "mysql://u:p@db/name"});
        let error = ConnectionParameters::from_settings(&settings).unwrap_err();
        assert!(error.message.ends_with("driver \"mysql\""));
        let error = ConnectionParameters::from_settings(&json!({"url": "nothing"})).unwrap_err();
        assert_eq!(error.code, 1750964898);
    }
}
