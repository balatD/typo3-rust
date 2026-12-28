//! Runs the console commands of extensions (`CommandApplication`).

use std::cell::RefCell;

use indexmap::IndexMap;
use typo3_authentication::BackendUser;
use typo3_console::{Input, Output};
use typo3_extbase::command::{Command, CommandContext};
use typo3_frontend::Instance;

use crate::Error;
use crate::application::{BackendRequest, RequestGlobals, Scope, normalized_params};
use crate::extbase::with_module_host;
use crate::http::{IncomingRequest, server_request};
use crate::instance::Backend;
use crate::shell::Shell;

/// `execute()` of a command: its exit code. Commands have no request; what asks for one gets that of an
/// address nobody has.
pub fn run_command(
    instance: &Instance,
    backend: &Backend,
    globals: RequestGlobals,
    command: &Command,
    input: &mut Input,
    output: &Output,
) -> Result<i64, Error> {
    let request = IncomingRequest {
        method: "GET".into(),
        url: "http://localhost/typo3/".into(),
        headers: vec![("Host".into(), "localhost".into())],
        cookies: IndexMap::new(),
        body: None,
        remote_address: String::new(),
        server: IndexMap::new(),
    };
    let request = server_request(&request, &instance.environment.public_path)?;
    let normalized_params = normalized_params(instance, &request);
    let scope = Scope::new(instance, backend, globals, String::new(), String::new());
    let mut user = BackendUser::on_command_line(&scope.auth())?;
    if command.needs_user {
        user.log_in_on_command_line(&scope.auth())?;
        scope.user.replace(Some(user));
    }
    let request = BackendRequest {
        query: Default::default(),
        body: None,
        server: request,
        normalized_params,
        route: None,
        has_nonce: false,
        module: None,
        module_data: None,
        page_context: None,
    };
    let shell = Shell::new(&scope, &request)?;
    let input = RefCell::new(input);
    let result = with_module_host(&shell, |extbase, host| {
        let context = CommandContext { extbase, host };
        (command.run)(&context, &mut input.borrow_mut(), output)
    });
    match instance.events.take_failure() {
        Some(error) => Err(error.into()),
        None => result,
    }
}
