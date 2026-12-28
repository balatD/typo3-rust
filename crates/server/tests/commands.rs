//! Console commands of extensions beside a running server.

#[path = "../../extbase/tests/oracle_extension/mod.rs"]
mod oracle_extension;
mod support;

use std::path::PathBuf;

use support::{get, repository, snapshot, start};
use typo3_console::{Output, Verbosity};
use typo3_database::{Row, Value as DbValue};
use typo3_extbase::command::{Argument, Command, Opt};
use typo3_extbase::{Error, Extension};
use typo3_server::{Config, Registration, command};

const EXCEPTION: &str = "Vendor\\Broken";

fn register(registration: &mut Registration) {
    let extensions = oracle_extension::extensions();
    registration.extensions.extend(extensions);
    let code = Command::new("demo:code", "Ends with a code", |_, input, output| {
        let code = input.argument_text("code").parse().unwrap_or(0);
        output.writeln(&format!("<info>code {code}</info>"))?;
        output.writeln_at("more", Verbosity::Verbose)?;
        output.error().writeln("a warning")?;
        Ok(code)
    });
    let throw = Command::new("demo:throw", "Fails", |_, input, _| {
        let code = input.option_text("code").unwrap_or_default();
        let code = code.parse().unwrap_or(0);
        Err(Error::new(EXCEPTION, code, "It is\nbroken"))
    });
    let name = |context: &typo3_extbase::command::CommandContext| {
        let user = context.host.utility().user.borrow().clone();
        let user = user.filter(|user| user.is_admin());
        let name = user.and_then(|user| user.user_field("username").cloned());
        name.map_or("nobody".to_string(), |name| {
            name.as_str().unwrap().to_string()
        })
    };
    let user = Command::new(
        "demo:user",
        "Says who runs it",
        move |context, _, output| {
            output.writeln(&name(context))?;
            Ok(0)
        },
    );
    let nobody = Command::new("demo:nobody", "", move |context, _, output| {
        output.writeln(&name(context))?;
        Ok(0)
    });
    let title = Command::new("demo:title", "Changes a page", |context, input, _| {
        let mut row = Row::new();
        row.insert("title".into(), DbValue::Text(input.argument_text("title")));
        let services = context.extbase.services();
        let connection = services.connection();
        let page = Row::from([("uid".to_string(), DbValue::Int(1))]);
        connection.update("pages", &row, &page)?;
        if input.has_flag("flush") {
            services.flush_page_cache(None)?;
        }
        Ok(0)
    });
    registration.extensions.push(
        Extension::new("demo")
            .command(code.argument(Argument::required("code", "The code")))
            .command(throw.option(Opt::required("code", None, "The code")))
            .command(user.with_user())
            .command(nobody)
            .command(
                title
                    .argument(Argument::required("title", "The title"))
                    .option(Opt::flag("flush", Some("f"), "Also flushes the caches")),
            ),
    );
}

fn run(config: &Config, tokens: &[&str]) -> (u8, String, String) {
    let verbosity = match tokens.contains(&"-v") {
        true => Verbosity::Verbose,
        false => Verbosity::Normal,
    };
    let output = Output::buffers(verbosity, false);
    let tokens: Vec<String> = tokens.iter().map(ToString::to_string).collect();
    let code = command::run_with(config, &tokens, &output);
    (code, output.fetch(), output.error().fetch())
}

fn instance(directory: &tempfile::TempDir) -> Config {
    snapshot(directory.path());
    Config {
        instance: directory.path().to_path_buf(),
        repository: repository(),
        extensions: PathBuf::new(),
        register,
    }
}

#[test]
fn commands_run_with_their_exit_code() {
    let directory = tempfile::TempDir::new().unwrap();
    let config = instance(&directory);
    let (code, output, _) = run(&config, &[]);
    assert_eq!(code, 0);
    assert!(
        output.contains("demo:code              Ends with a code\n"),
        "{output}"
    );

    let warning = "a warning\n".to_string();
    let result = run(&config, &["demo:code", "3"]);
    assert_eq!(result, (3, "code 3\n".into(), warning.clone()));
    // An abbreviation, a code above 255, and more output
    let result = run(&config, &["d:c", "256", "-v"]);
    assert_eq!(result, (255, "code 256\nmore\n".into(), warning));

    let (code, _, error) = run(&config, &["demo:code"]);
    assert_eq!(code, 1);
    assert!(
        error.contains("Not enough arguments (missing: \"code\")."),
        "{error}"
    );
    assert!(error.contains("\ndemo:code <code>\n"), "{error}");
    for (tokens, message) in [
        (&["nothing"][..], "Command \"nothing\" is not defined."),
        (&["demo:t"], "Command \"demo:t\" is ambiguous."),
        (
            &["demo:user", "--wrong"],
            "The \"--wrong\" option does not exist.",
        ),
    ] {
        let (code, output, error) = run(&config, tokens);
        assert_eq!((code, output.as_str()), (1, ""), "{error}");
        assert!(error.contains(message), "{error}");
    }
    for (code, exit_code) in [("0", 1), ("-5", 1), ("7", 7), ("1476107195", 255)] {
        let option = format!("--code={code}");
        let (actual, _, error) = run(&config, &["demo:throw", &option]);
        assert_eq!(actual, exit_code, "{error}");
        let message = "\n          \n  It is   \n  broken  \n          \n\n";
        assert!(error.contains(message), "{error}");
    }
}

#[test]
fn the_user_of_the_command_line_is_created_once() {
    let directory = tempfile::TempDir::new().unwrap();
    let config = instance(&directory);
    let database = directory.path().join("database.sqlite");
    let users = || {
        let database = typo3_database::Connection::open(&database.to_string_lossy()).unwrap();
        let sql = "SELECT uid, admin, password FROM be_users WHERE username = '_cli_'";
        database.fetch_all(sql, &[]).unwrap()
    };
    assert_eq!(run(&config, &["demo:nobody"]).1, "nobody\n");
    assert!(
        users().is_empty(),
        "only commands that need the user create it"
    );
    for _ in 0..2 {
        assert_eq!(
            run(&config, &["demo:user"]),
            (0, "_cli_\n".into(), String::new())
        );
    }
    let users = users();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0]["admin"].as_int(), 1);
    assert!(users[0]["password"].as_string().starts_with("$argon2i"));

    let connection = typo3_database::Connection::open(&database.to_string_lossy()).unwrap();
    connection
        .execute_batch("UPDATE be_users SET disable = 1 WHERE username = '_cli_'")
        .unwrap();
    drop(connection);
    let (code, _, error) = run(&config, &["demo:user"]);
    assert_eq!(code, 255);
    assert!(
        error.contains("No backend user named \"_cli_\" could be authenticated"),
        "{error}"
    );
}

#[test]
fn a_running_server_notices_flushed_caches() {
    let directory = tempfile::TempDir::new().unwrap();
    let config = instance(&directory);
    let (_runtime, port) = start(config.clone());
    let has = |title: &str| {
        let (status, _, body) = get(port, "/");
        assert_eq!(status, 200, "{body}");
        body.contains(&format!("<title>{title}"))
    };
    assert!(!has("First"));
    assert_eq!(run(&config, &["demo:title", "First"]).0, 0);
    assert!(
        !has("First"),
        "the page is cached, otherwise this proves nothing"
    );
    assert_eq!(run(&config, &["demo:title", "Second", "-f"]).0, 0);
    assert!(has("Second"));
}
