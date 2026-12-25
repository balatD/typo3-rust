//! The instance of a project for the tests of its extensions, which `typo3-rust test` runs.

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use typo3_backend::Backend;
use typo3_backend::http::IncomingRequest;
use typo3_database::Connection;
use typo3_frontend::{Instance, Response};

use crate::environment::load_environment;
use crate::{Config, Error, Registration, boot, handle};

/// A copy of the instance, removed when it is dropped.
pub struct TestInstance {
    directory: Copy,
    instance: Instance,
    backend: Backend,
}

struct Copy(PathBuf);

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl TestInstance {
    /// Copies the configuration and the database of the project's instance, lets `prepare` add
    /// records, and boots it with the given extensions.
    ///
    /// # Panics
    /// Outside of `typo3-rust test`, which says where the instance is.
    pub fn boot(
        register: fn(&mut Registration),
        prepare: impl FnOnce(&Connection) -> Result<(), typo3_database::Error>,
    ) -> Result<Self, Error> {
        let path = |name: &str| {
            PathBuf::from(std::env::var_os(name).expect("run the tests with `typo3-rust test`"))
        };
        let source = path("TYPO3_RUST_INSTANCE");
        let directory = Copy(std::env::temp_dir().join(format!(
            "typo3-rust-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let config = Config {
            instance: directory.0.clone(),
            repository: path("TYPO3_RUST_REPOSITORY"),
            extensions: path("TYPO3_RUST_EXTENSIONS"),
            register,
        };
        let io = |error: std::io::Error| Error(error.to_string());
        std::fs::create_dir_all(directory.0.join("typo3temp")).map_err(io)?;
        // The recording of PHP, for an instance that has no files of its own yet
        if source.join("instance.json").is_file() {
            std::fs::copy(
                source.join("instance.json"),
                directory.0.join("instance.json"),
            )
            .map_err(io)?;
        }
        for name in ["typo3conf/sites", "typo3conf/system"] {
            if source.join(name).is_dir() {
                copy_directory(&source.join(name), &directory.0.join(name)).map_err(io)?;
            }
        }
        let extensions = "typo3conf/ext";
        if let Ok(entries) = std::fs::read_dir(source.join(extensions)) {
            std::fs::create_dir_all(directory.0.join(extensions)).map_err(io)?;
            for entry in entries {
                let entry = entry.map_err(io)?;
                let extension = entry.path().canonicalize().map_err(io)?;
                let link = directory.0.join(extensions).join(entry.file_name());
                std::os::unix::fs::symlink(extension, link).map_err(io)?;
            }
        }
        let database = |error: typo3_database::Error| Error(format!("{error:?}"));
        let copy = directory.0.join("database.sqlite");
        let connection = Connection::open(&source.join("database.sqlite").to_string_lossy())
            .map_err(database)?;
        connection
            .execute_batch(&format!(
                "VACUUM INTO {}",
                connection.quote(&copy.to_string_lossy())
            ))
            .map_err(database)?;
        prepare(&Connection::open(&copy.to_string_lossy()).map_err(database)?).map_err(database)?;
        let (instance, backend) = boot(&config, &load_environment(&config)?)?;
        Ok(Self {
            directory,
            instance,
            backend,
        })
    }

    /// The directory of the copy.
    pub fn directory(&self) -> &Path {
        &self.directory.0
    }

    /// The response to a GET request, e.g. for "/my-page?a=b".
    pub fn get(&self, path: &str) -> Response {
        self.request(path, &IndexMap::new(), None)
    }

    /// Logs in to the backend with the form, as a browser does it.
    pub fn login(&self, username: &str, password: &str) -> Result<BackendSession<'_>, Error> {
        let form = self.get("/typo3/login");
        let mut cookies = IndexMap::new();
        store_cookies(&form, &mut cookies);
        let token = form.body.split("name=\"__RequestToken\" value=\"").nth(1);
        let token = token.and_then(|rest| rest.split('"').next());
        let token = token.ok_or_else(|| Error(format!("no login form: {}", form.body)))?;
        let encode = |value: &str| {
            let encoded = typo3_php::string::rawurlencode(value.as_bytes());
            String::from_utf8_lossy(&encoded).into_owned()
        };
        let body = format!(
            "login_status=login&username={}&userident={}&__RequestToken={}",
            encode(username),
            encode(password),
            encode(token)
        );
        let answer = self.request("/typo3/login", &cookies, Some(body));
        store_cookies(&answer, &mut cookies);
        if !cookies.contains_key("be_typo_user") {
            return Err(Error(format!("{username} cannot log in")));
        }
        Ok(BackendSession {
            instance: self,
            cookies,
            main: answer.headers.line("Location"),
        })
    }

    fn request(
        &self,
        path: &str,
        cookies: &IndexMap<String, String>,
        body: Option<String>,
    ) -> Response {
        let request = IncomingRequest {
            method: if body.is_some() { "POST" } else { "GET" }.into(),
            url: format!("http://localhost{path}"),
            headers: vec![
                ("Host".into(), "localhost".into()),
                ("Referer".into(), "http://localhost/typo3/main".into()),
            ],
            cookies: cookies.clone(),
            body,
            remote_address: "127.0.0.1".into(),
            server: IndexMap::new(),
        };
        handle(&self.instance, &self.backend, &request, Vec::new())
    }
}

/// A user who is logged in to the backend.
pub struct BackendSession<'t> {
    instance: &'t TestInstance,
    cookies: IndexMap<String, String>,
    /// The path the login leads to, with its token.
    main: String,
}

impl BackendSession<'_> {
    /// The response to a GET request. A path without `token`, such as that of a module, gets the one
    /// of its link in the menu, if the user has it. Links on a page have their tokens.
    pub fn get(&self, path: &str) -> Response {
        let request = |path: &str| self.instance.request(path, &self.cookies, None);
        if path.contains("token=") {
            return request(path);
        }
        let menu = request(&self.main).body;
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        let link = format!("{route}?token=");
        let token = menu.split_once(&link).map(|(_, rest)| {
            let end = rest.find(|character: char| !character.is_ascii_hexdigit());
            &rest[..end.unwrap_or(rest.len())]
        });
        match token {
            Some(token) if query.is_empty() => request(&format!("{link}{token}")),
            Some(token) => request(&format!("{link}{token}&{query}")),
            None => request(path),
        }
    }
}

fn store_cookies(response: &Response, cookies: &mut IndexMap<String, String>) {
    for cookie in response.headers.get("set-cookie") {
        if let Some((name, value)) = cookie
            .split(';')
            .next()
            .and_then(|pair| pair.split_once('='))
        {
            cookies.insert(name.to_owned(), value.to_owned());
        }
    }
}

fn copy_directory(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        if entry.path().is_dir() {
            copy_directory(&entry.path(), &to.join(entry.file_name()))?;
        } else {
            std::fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}
