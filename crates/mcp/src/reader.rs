//! A copy of the instance to read from: nothing a tool does with it can change the project.

use std::path::PathBuf;

use serde_json::Value as Json;
use typo3_database::{Row, Value as DbValue};
use typo3_project::{Error, Project};
use typo3_server::environment::load_environment;
use typo3_server::local::LocalInstance;
use typo3_server::testing::TestInstance;

/// Links to the extensions, which otherwise lie in the project.
pub struct Links {
    directory: PathBuf,
    pub project: Project,
}

impl Links {
    pub fn new(project: &Project) -> Result<Self, Error> {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("typo3-rust-mcp-{}-{number}", std::process::id());
        let directory = std::env::temp_dir().join(name);
        let project = Project {
            build: directory.clone(),
            ..project.clone()
        };
        project.check_exists()?;
        project.link_extensions()?;
        Ok(Self { directory, project })
    }

    /// Everything that is computed of the configuration files.
    pub fn environment(&self) -> Result<Json, Error> {
        load_environment(&self.project.config()).map_err(|error| Error::new(error.0))
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

pub struct Reader {
    site: Site,
    _links: Links,
}

/// What is read: a copy of the file of SQLite, which a request may write into, or the
/// database of a server through a connection that cannot write.
enum Site {
    Copy(Box<TestInstance>),
    ReadOnly(Box<LocalInstance>),
}

/// The instance may outlive the reader in pieces that refer to each other; its connection,
/// with the transaction that keeps the database as it was, does not.
impl Drop for Reader {
    fn drop(&mut self) {
        self.site().instance.connection.close();
    }
}

impl Reader {
    pub fn new(project: &Project) -> Result<Self, Error> {
        let links = Links::new(project)?;
        let config = links.project.config();
        let error = |error: typo3_server::Error| Error::new(error.0);
        let is_file = typo3_server::database::parameters(&config)
            .map_err(error)?
            .driver
            == typo3_database::Driver::Sqlite;
        let site = match is_file {
            true => Site::Copy(Box::new(
                TestInstance::boot_copy(&config, |_| Ok(())).map_err(error)?,
            )),
            false => Site::ReadOnly(Box::new(
                LocalInstance::boot_read_only(&config).map_err(error)?,
            )),
        };
        Ok(Self {
            site,
            _links: links,
        })
    }

    pub fn site(&self) -> &LocalInstance {
        match &self.site {
            Site::Copy(copy) => copy.site(),
            Site::ReadOnly(site) => site,
        }
    }

    pub fn rows(&self, sql: &str, parameters: &[(&str, i64)]) -> Result<Vec<Row>, Error> {
        let parameters: Vec<(String, DbValue)> = parameters
            .iter()
            .map(|(name, value)| (format!(":{name}"), DbValue::Int(*value)))
            .collect();
        self.site()
            .instance
            .connection
            .fetch_all(sql, &parameters)
            .map_err(|error| Error::new(error.message))
    }
}
