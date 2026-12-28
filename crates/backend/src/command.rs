//! Runs the console commands of extensions (`CommandApplication`).

use std::cell::RefCell;

use indexmap::IndexMap;
use typo3_authentication::BackendUser;
use typo3_console::{Argument, Input, Output, Style};
use typo3_extbase::Extension;
use typo3_extbase::command::{Command, CommandContext};
use typo3_frontend::Instance;

use crate::Error;
use crate::application::{BackendRequest, RequestGlobals, Scope, normalized_params};
use crate::extbase::with_module_host;
use crate::http::{IncomingRequest, server_request};
use crate::instance::Backend;
use crate::shell::Shell;

/// A request to the backend at an address, which nobody has sent.
pub(crate) fn request_to(instance: &Instance, url: &str) -> Result<BackendRequest, Error> {
    let address = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = address
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or_default();
    // The folder of the site. TYPO3 takes that of the backend, too, when the address is the one the help
    // names, and sends links that lead nowhere.
    let path = address.split(['?', '#']).next().unwrap_or_default();
    let path = path.find('/').map_or("/", |start| &path[start..]);
    let site = path.trim_end_matches('/');
    let site = site.strip_suffix("/typo3").unwrap_or(site);
    let request = IncomingRequest {
        method: "GET".into(),
        url: url.into(),
        headers: vec![("Host".into(), host.into())],
        cookies: IndexMap::new(),
        body: None,
        remote_address: String::new(),
        server: IndexMap::from([("SCRIPT_NAME".into(), format!("{site}/index.php"))]),
    };
    let request = server_request(&request, &instance.environment.public_path)?;
    let normalized_params = normalized_params(instance, &request);
    Ok(BackendRequest {
        query: Default::default(),
        body: None,
        server: request,
        normalized_params,
        route: None,
        has_nonce: false,
        module: None,
        module_data: None,
        page_context: None,
    })
}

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
    let request = request_to(instance, "http://localhost/typo3/")?;
    let mut scope = Scope::new(instance, backend, globals, String::new(), String::new());
    scope.is_command = true;
    let mut user = BackendUser::on_command_line(&scope.auth())?;
    if command.needs_user {
        user.log_in_on_command_line(&scope.auth())?;
        scope.user.replace(Some(user));
    }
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

/// The commands of EXT:backend.
pub fn extension() -> Extension {
    let command = Command::new(
        "backend:resetpassword",
        "Triggers a password reset for a backend user.",
        reset_password,
    );
    let url = "The URL of the TYPO3 Backend, e.g. https://www.example.com/typo3/";
    let command = command
        .argument(Argument::required("backendurl", url))
        .argument(Argument::required(
            "email",
            "The email address of a valid backend user",
        ))
        .not_schedulable();
    Extension::new("backend").command(command)
}

fn reset_password(
    context: &CommandContext,
    input: &mut Input,
    output: &Output,
) -> typo3_extbase::Result<i64> {
    let style = Style::new(output);
    let email = input.argument_text("email");
    if !typo3_html::utility::valid_email(email.as_bytes()) {
        style.error(&format!(
            "The given email \"{email}\" is not a valid email address."
        ))?;
        return Ok(1);
    }
    let url = input.argument_text("backendurl");
    if !typo3_html::utility::is_valid_url(url.as_bytes()).unwrap_or(false) {
        style.error(&format!(
            "The given backend URL \"{url}\" is not a valid URL."
        ))?;
        return Ok(1);
    }
    context.host.initiate_password_reset(&email, Some(&url))?;
    style.success(&format!(
        "Password reset for email address \"{email}\" initiated."
    ))?;
    Ok(0)
}
