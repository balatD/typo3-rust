//! A booted instance that answers requests on this thread, without a port.

use indexmap::IndexMap;
use typo3_backend::Backend;
use typo3_backend::http::IncomingRequest;
use typo3_frontend::{Instance, Response};

use crate::session::BackendSession;
use crate::{Config, Error, boot, handle};

pub struct LocalInstance {
    pub instance: Instance,
    pub backend: Backend,
}

impl LocalInstance {
    pub fn boot(config: &Config) -> Result<Self, Error> {
        let (environment, database) = crate::environment::load_with_database(config)?;
        let connection = crate::database::connect(&database, std::time::Duration::ZERO)?;
        let (instance, backend) = boot(config, &environment, connection)?;
        Ok(Self { instance, backend })
    }

    /// Boots on a connection that cannot write and sees the database as it is now, for tools
    /// that only look: what requests would write, such as caches and sessions, is left out.
    pub fn boot_read_only(config: &Config) -> Result<Self, Error> {
        let (environment, database) = crate::environment::load_with_database(config)?;
        let place = crate::database::describe(&database);
        let connection =
            typo3_database::Connection::connect_read_only(&database).map_err(|error| {
                Error(format!(
                    "The database cannot be opened ({place}): {}",
                    error.message
                ))
            })?;
        // Caches and sessions of the requests are not written.
        connection.discard_writes();
        let (instance, backend) = boot(config, &environment, connection)?;
        Ok(Self { instance, backend })
    }

    pub fn request(&self, request: &IncomingRequest) -> Response {
        handle(&self.instance, &self.backend, request, Vec::new()).0
    }

    /// The GET request of a visitor; `host` is a name with an optional port.
    pub fn visit(scheme: &str, host: &str, path: &str) -> IncomingRequest {
        IncomingRequest {
            method: "GET".into(),
            url: format!("{scheme}://{host}{path}"),
            headers: vec![("Host".into(), host.into())],
            cookies: IndexMap::new(),
            body: None,
            remote_address: "127.0.0.1".into(),
            server: IndexMap::new(),
        }
    }

    pub fn get(&self, scheme: &str, host: &str, path: &str) -> Response {
        self.request(&Self::visit(scheme, host, path))
    }

    /// Requests with the rights of a backend user.
    pub fn log_in(&self, user: &str, host: &str) -> Result<BackendSession<'_>, Error> {
        BackendSession::open(&self.instance, &self.backend, user, host)
    }
}
