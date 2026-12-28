//! `<server> command [<options of the instance>] [<name> <arguments>]`: the console commands of the
//! extensions, in a process of their own beside a running server.

use std::path::{Path, PathBuf};

use typo3_backend::RequestGlobals;
use typo3_console::{Error as ConsoleError, ErrorKind, Input, Options, Output, Verbosity, escape};
use typo3_console::{terminal_width, width};
use typo3_extbase::command::Command;

use crate::local::LocalInstance;
use crate::{Config, Error};

/// The first argument of a server that runs a command instead.
pub const COMMAND: &str = "command";

/// Tells a running server that a command has flushed the page cache, which is in its memory.
const FLUSHED: &str = "typo3temp/var/page-cache-flushed";

pub(crate) fn flushed_file(instance: &Path) -> PathBuf {
    instance.join(FLUSHED)
}

/// Lists the commands, or runs one. The exit code is that of TYPO3.
pub fn run(config: &Config, tokens: &[String]) -> u8 {
    let options = Options::of(tokens);
    let output = Output::console(options.verbosity, options.is_decorated);
    run_with(config, tokens, &output)
}

/// `run()` with another output.
pub fn run_with(config: &Config, tokens: &[String], output: &Output) -> u8 {
    let result = LocalInstance::boot(config).map_err(|Error(message)| Failure::new(message));
    let result = result.and_then(|site| {
        let code = execute(&site, tokens, output);
        // Pages of the running server may have what the command has changed
        if site.instance.page_cache.was_flushed() {
            let file = flushed_file(&config.instance);
            let written = file.parent().map_or(Ok(()), std::fs::create_dir_all);
            let written = written.and_then(|()| std::fs::write(&file, ""));
            written.map_err(|error| Failure::new(format!("{}: {error}", file.display())))?;
        }
        code
    });
    match result {
        Ok(code) => exit_code(code),
        Err(failure) => {
            let _ = failure.render(output.error());
            exit_code(failure.code.max(1))
        }
    }
}

/// A code above 255 is 255, as in `CommandApplication::run()`.
fn exit_code(code: i64) -> u8 {
    u8::try_from(code).unwrap_or(255)
}

/// An exception that ends a command.
struct Failure {
    message: String,
    class: String,
    code: i64,
    /// The command with its arguments and options, once it is known.
    synopsis: Option<String>,
}

impl Failure {
    fn new(message: String) -> Self {
        Self {
            message,
            class: String::new(),
            code: 0,
            synopsis: None,
        }
    }

    /// `Application::renderThrowable()`, without the PHP file and line.
    fn render(&self, output: &Output) -> Result<(), ConsoleError> {
        let write = |line: &str| output.writeln_at(line, Verbosity::Quiet);
        write("")?;
        let message = self.message.trim();
        let mut title = None;
        if !self.class.is_empty() && (message.is_empty() || output.is_verbose()) {
            title = Some(match self.code {
                0 => format!("  [{}]  ", self.class),
                code => format!("  [{} ({code})]  ", self.class),
            });
        }
        let columns = terminal_width().saturating_sub(5).max(1);
        let lines: Vec<String> = message
            .lines()
            .flat_map(|line| split_by_width(line, columns))
            .collect();
        let widths = lines.iter().map(|line| width(line) + 4);
        let columns = widths.chain(title.as_deref().map(width)).max();
        let columns = columns.unwrap_or(0);
        let fill = |used: usize| " ".repeat(columns - used);
        write(&format!("<error>{}</error>", fill(0)))?;
        if let Some(title) = title {
            write(&format!("<error>{title}{}</error>", fill(width(&title))))?;
        }
        for line in &lines {
            let missing = fill(width(line) + 4);
            write(&format!("<error>  {}  {missing}</error>", escape(line)))?;
        }
        write(&format!("<error>{}</error>", fill(0)))?;
        write("")?;
        if let Some(synopsis) = &self.synopsis {
            write(&format!("<info>{}</info>", escape(synopsis)))?;
            write("")?;
        }
        Ok(())
    }
}

/// `splitStringByWidth()`.
fn split_by_width(text: &str, columns: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for c in text.chars() {
        let line = lines.last_mut().expect("a line");
        if width(&format!("{line}{c}")) <= columns {
            line.push(c);
        } else {
            lines.push(c.to_string());
        }
    }
    if lines.len() > 1 {
        for line in &mut lines {
            line.push_str(&" ".repeat(columns.saturating_sub(width(line))));
        }
    }
    lines
}

impl From<ConsoleError> for Failure {
    fn from(error: ConsoleError) -> Self {
        Self {
            class: error.class().into(),
            ..Self::new(error.message)
        }
    }
}

impl From<typo3_backend::Error> for Failure {
    fn from(error: typo3_backend::Error) -> Self {
        match error {
            typo3_backend::Error::Exception {
                class,
                code,
                message,
            } => Self {
                class,
                code,
                ..Self::new(message)
            },
            typo3_backend::Error::Unsupported(what) => {
                Self::new(format!("Not supported by the Rust port yet: {what}"))
            }
            error => Self::new(error.to_string()),
        }
    }
}

fn execute(site: &LocalInstance, tokens: &[String], output: &Output) -> Result<i64, Failure> {
    let registry = site.instance.extbase().registry.clone();
    let commands = registry.commands();
    let label = |text: &str| match text.starts_with("LLL:") {
        true => site.backend.english_label(text).unwrap_or_default(),
        false => text.to_string(),
    };
    let Some(name) = tokens.first().filter(|name| !name.starts_with('-')) else {
        if commands.is_empty() {
            output
                .error()
                .writeln("No active extension has a command in Rust.")?;
        }
        let columns = commands.keys().map(|name| width(name)).max().unwrap_or(0);
        for command in commands.values() {
            let space = " ".repeat(columns + 2 - width(&command.name));
            let about = escape(&label(&command.description));
            output.writeln(&format!("<info>{}</info>{space}{about}", command.name))?;
        }
        return Ok(0);
    };
    let command = find(commands.values(), name)?;
    if has_help(tokens) {
        help(command, output, &label)?;
        return Ok(0);
    }
    let run = || {
        let mut input = Input::from_tokens(tokens, command.definition.for_application())?;
        input.is_interactive = Options::of(tokens).is_interactive;
        let globals = RequestGlobals::now();
        let (instance, backend) = (&site.instance, &site.backend);
        let code =
            typo3_backend::run_command(instance, backend, globals, command, &mut input, output);
        Ok(code?)
    };
    run().map_err(|failure: Failure| Failure {
        synopsis: Some(format!(
            "{} {}",
            command.name,
            command.definition.synopsis()
        )),
        ..failure
    })
}

fn has_help(tokens: &[String]) -> bool {
    let mut tokens = tokens.iter().take_while(|token| *token != "--");
    tokens.any(|token| token == "--help" || token == "-h")
}

/// `Application::find()`: a command by its name or an unambiguous abbreviation such as "sch:run".
fn find<'c>(
    commands: impl Iterator<Item = &'c Command>,
    name: &str,
) -> Result<&'c Command, ConsoleError> {
    let is_abbreviation = |command: &&Command| {
        let full: Vec<&str> = command.name.split(':').collect();
        let short: Vec<&str> = name.split(':').collect();
        let starts = |(full, short): (&&str, &&str)| full.starts_with(*short);
        full.len() == short.len() && full.iter().zip(&short).all(starts)
    };
    let found: Vec<&Command> = commands.filter(is_abbreviation).collect();
    if let Some(command) = found.iter().find(|command| command.name == name) {
        return Ok(command);
    }
    let message = match found[..] {
        [command] => return Ok(command),
        [] => format!("Command \"{name}\" is not defined."),
        _ => {
            let names: Vec<&str> = found.iter().map(|command| command.name.as_str()).collect();
            format!(
                "Command \"{name}\" is ambiguous.\nDid you mean one of these?\n    {}",
                names.join("\n    ")
            )
        }
    };
    Err(ConsoleError::new(ErrorKind::CommandNotFound, message))
}

fn help(
    command: &Command,
    output: &Output,
    label: &dyn Fn(&str) -> String,
) -> Result<(), ConsoleError> {
    let title = |text: &str| output.writeln(&format!("<comment>{text}:</comment>"));
    title("Description")?;
    output.writeln(&format!("  {}\n", escape(&label(&command.description))))?;
    title("Usage")?;
    let synopsis = command.definition.synopsis();
    output.writeln(&format!("  {} {}", command.name, escape(&synopsis)))?;
    let arguments = command.definition.arguments.iter();
    let arguments = arguments.map(|one| (one.name.clone(), &one.description));
    let options = command.definition.options.iter().map(|one| {
        let shortcut = one.shortcut.as_deref();
        let shortcut = shortcut.map_or("    ".into(), |shortcut| format!("-{shortcut}, "));
        (format!("{shortcut}--{}", one.name), &one.description)
    });
    let parts: [(&str, Vec<_>); 2] = [
        ("Arguments", arguments.collect()),
        ("Options", options.collect()),
    ];
    for (name, entries) in parts {
        if entries.is_empty() {
            continue;
        }
        output.writeln("")?;
        title(name)?;
        let columns = entries.iter().map(|(name, _)| width(name)).max();
        for (name, about) in entries {
            let space = " ".repeat(columns.unwrap_or(0) + 2 - width(&name));
            let about = escape(&label(about));
            output.writeln(&format!("  <info>{name}</info>{space}{about}"))?;
        }
    }
    if !command.help.is_empty() {
        output.writeln("")?;
        title("Help")?;
        for line in command.help.lines() {
            output.writeln(&format!("  {line}"))?;
        }
    }
    Ok(())
}
