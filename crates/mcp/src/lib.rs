//! `typo3-rust mcp`: a server for AI assistants on standard input and output (Model Context
//! Protocol). It reads the projects named at its start; the tools that change something exist only
//! when that was allowed. `docs/AI.md` describes the rules, each one has a test in `tests/`.

mod arguments;
mod changing;
mod documentation;
pub mod install;
mod reader;
mod reading;
mod redact;
mod rendering;
mod server;
mod tools;

use std::sync::Arc;

use rmcp::ServiceExt;
use typo3_project::{Error, Project};

pub use server::{Options, Server};

fn snapshot(_project: &Project) -> Result<(), Error> {
    Err(Error::new("snapshots are missing"))
}

/// Answers until the input ends.
pub fn serve(options: Options) -> Result<(), Error> {
    let failed = |error: &dyn std::fmt::Display| Error::new(error.to_string());
    let runtime = tokio::runtime::Runtime::new().map_err(|error| failed(&error))?;
    let handler = server::Handler(Arc::new(Server::new(options)));
    let result = runtime.block_on(async {
        let service = handler
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|error| failed(&error))?;
        service.waiting().await.map_err(|error| failed(&error))
    });
    // A tool that still runs does not keep the process
    runtime.shutdown_background();
    result.map(|_| ())
}
