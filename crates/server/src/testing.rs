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
        let request = IncomingRequest {
            method: "GET".into(),
            url: format!("http://localhost{path}"),
            headers: vec![("Host".into(), "localhost".into())],
            cookies: IndexMap::new(),
            body: None,
            remote_address: "127.0.0.1".into(),
            server: IndexMap::new(),
        };
        handle(&self.instance, &self.backend, &request, Vec::new())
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
