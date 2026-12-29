//! The overview of all commands, and what is said about a mistake.

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Arg, Command, CommandFactory};
use typo3_project::Error;

use crate::command::{Cli, VERSION};
use crate::ui::{Color, Depth};

/// The commands of the overview in their order.
const GROUPS: [(&str, &[&str]); 5] = [
    (
        "Projects",
        &[
            "new", "import", "list", "start", "stop", "restart", "open", "logs", "add", "remove",
            "demo",
        ],
    ),
    ("Development", &["dev", "make", "test", "convert"]),
    (
        "Site",
        &[
            "check", "snapshot", "user", "command", "routes", "config", "update", "package", "serve",
        ],
    ),
    ("AI assistants", &["ai", "mcp"]),
    ("This tool", &["doctor", "self", "completions", "help"]),
];

/// The overview.
pub fn overview(depth: Depth) -> String {
    let cli = Cli::command();
    let version = depth.paint(Color::Muted, VERSION);
    let title = |text: &str| depth.bold(&depth.paint(Color::Orange, text));
    let mut text = format!(
        "\n{}  {version}\n\n  {} typo3-rust {}\n",
        depth.logotype(),
        title("Usage"),
        depth.paint(Color::Muted, "<command> [options]")
    );
    let entry = |name: &str, about: &str| {
        let name = depth.paint(Color::Highlight, &format!("{name:<18}"));
        format!("    {name}{about}\n")
    };
    for (group, names) in GROUPS {
        text += &format!("\n  {}\n", title(group));
        for name in names {
            let command = cli.find_subcommand(name);
            let about = command.and_then(|command| command.get_about());
            text += &entry(name, &about.map(ToString::to_string).unwrap_or_default());
        }
    }
    text += &format!("\n  {}\n", title("Options for every command"));
    for option in cli.get_arguments().filter(|option| !option.is_hide_set()) {
        let name = option.get_long().unwrap_or_default();
        let about = option.get_help().map(ToString::to_string);
        text += &entry(&format!("--{name}"), &about.unwrap_or_default());
    }
    text += &format!(
        "\n  {}\n",
        depth.text("`typo3-rust help <command>` explains a command.")
    );
    text
}

/// The help for the arguments with `--help`.
pub fn requested(depth: Depth, arguments: &[String]) -> String {
    let mut names = Vec::new();
    let mut found = Cli::command();
    for argument in arguments {
        if let Some(next) = found.find_subcommand(argument).cloned() {
            names.push(argument.clone());
            found = next;
        }
    }
    match names.is_empty() {
        true => overview(depth),
        false => command(depth, &names).unwrap_or_default(),
    }
}

/// The help of one command, such as ["make", "extension"].
pub fn command(depth: Depth, names: &[String]) -> Result<String, Error> {
    let mut found = Cli::command();
    for name in names {
        found = found.find_subcommand(name).cloned().ok_or_else(|| {
            Error::new(format!("There is no command `{name}`."))
                .next("`typo3-rust help` lists all commands.")
        })?;
    }
    let title = |text: &str| depth.bold(&depth.paint(Color::Orange, text));
    let about = found.get_about().map(ToString::to_string);
    let mut usage = format!("typo3-rust {}", names.join(" "));
    let (values, options): (Vec<&Arg>, Vec<&Arg>) = found
        .get_arguments()
        .filter(|argument| !argument.is_hide_set())
        .partition(|argument| argument.is_positional());
    for value in &values {
        let name = value_name(value);
        usage += &match value.is_required_set() {
            true => format!(" <{name}>"),
            false => format!(" [<{name}>]"),
        };
    }
    let commands: Vec<&Command> = found
        .get_subcommands()
        .filter(|command| !command.is_hide_set())
        .collect();
    if !commands.is_empty() {
        usage += " <command>";
    }
    if !options.is_empty() {
        usage += " [options]";
    }
    let mut text = format!(
        "\n  {}\n\n  {} {usage}\n",
        depth.text(&about.unwrap_or_default()),
        title("Usage")
    );
    let mut section = |name: &str, entries: Vec<(String, String)>| {
        if entries.is_empty() {
            return;
        }
        text += &format!("\n  {}\n", title(name));
        let width = entries.iter().map(|(name, _)| name.chars().count()).max();
        let width = width.unwrap_or(0).max(16) + 2;
        for (name, about) in entries {
            let name = depth.paint(Color::Highlight, &format!("{name:<width$}"));
            text += &format!("    {name}{about}\n");
        }
    };
    let about = |command: &&Command| {
        let about = command.get_about().map(ToString::to_string);
        (command.get_name().to_string(), about.unwrap_or_default())
    };
    section("Commands", commands.iter().map(about).collect());
    let described = values.iter().filter(|value| value.get_help().is_some());
    section(
        "Arguments",
        described
            .map(|value| (value_name(value), explained(value)))
            .collect(),
    );
    let names = options
        .iter()
        .map(|option| (option_name(option), explained(option)));
    section("Options", names.collect());
    if let Some(more) = found.get_after_help() {
        text.push('\n');
        for line in more.to_string().lines() {
            text += &format!("  {line}\n");
        }
    }
    Ok(text)
}

fn value_name(argument: &Arg) -> String {
    let name = argument.get_value_names().and_then(|names| names.first());
    let name = name.map_or(argument.get_id().as_str(), |name| name.as_str());
    name.to_lowercase().replace('_', "-")
}

/// "-n, --lines <lines>"
fn option_name(option: &Arg) -> String {
    let short = option.get_short().map(|short| format!("-{short}, "));
    let mut name = short.unwrap_or_default();
    name += &format!("--{}", option.get_long().unwrap_or_default());
    if option.get_action().takes_values() {
        name += &format!(" <{}>", value_name(option));
    }
    name
}

/// The description with the possible values and the default one.
fn explained(argument: &Arg) -> String {
    let mut text = argument
        .get_help()
        .map(ToString::to_string)
        .unwrap_or_default();
    if argument.get_action().takes_values() {
        let values = argument.get_possible_values();
        let names: Vec<&str> = values.iter().map(|value| value.get_name()).collect();
        if !names.is_empty() {
            text += &format!(" ({})", names.join(", "));
        }
        let defaults = argument.get_default_values().first();
        if let Some(default) = defaults.and_then(|default| default.to_str()) {
            text += &format!(" (default: {default})");
        }
    }
    text.trim().to_string()
}

/// The suggestion with the fewest differences.
fn nearest(suggestions: Vec<String>, typed: &str) -> Vec<String> {
    let distance = |name: &String| strsim::damerau_levenshtein(name, typed);
    suggestions
        .into_iter()
        .min_by_key(distance)
        .into_iter()
        .collect()
}

/// Says what is wrong with the arguments, without the whole help.
pub fn mistake(error: &clap::Error, arguments: &[String]) -> Error {
    let context = |kind| match error.get(kind) {
        Some(ContextValue::String(text)) => vec![text.clone()],
        Some(ContextValue::Strings(texts)) => texts.clone(),
        _ => Vec::new(),
    };
    let quoted = |texts: Vec<String>| {
        let texts: Vec<String> = texts.iter().map(|text| format!("`{text}`")).collect();
        texts.join(" or ")
    };
    let cli = Cli::command();
    let command = arguments
        .iter()
        .find(|argument| cli.find_subcommand(argument).is_some());
    let explain = match command {
        Some(command) => format!("`typo3-rust help {command}` explains the command."),
        None => "`typo3-rust help` lists all commands.".to_string(),
    };
    let argument = context(ContextKind::InvalidArg);
    let (message, suggestions) = match error.kind() {
        ErrorKind::InvalidSubcommand => (
            format!(
                "There is no command {}.",
                quoted(context(ContextKind::InvalidSubcommand))
            ),
            nearest(
                context(ContextKind::SuggestedSubcommand),
                &context(ContextKind::InvalidSubcommand).join(""),
            ),
        ),
        ErrorKind::UnknownArgument => (
            format!("Unknown argument {}.", quoted(argument)),
            context(ContextKind::SuggestedArg),
        ),
        ErrorKind::MissingRequiredArgument => {
            let names: Vec<String> = argument.iter().map(|name| format!("`{name}`")).collect();
            (format!("Missing: {}.", names.join(", ")), Vec::new())
        }
        ErrorKind::MissingSubcommand | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => (
            "A command is missing.".into(),
            context(ContextKind::ValidSubcommand),
        ),
        ErrorKind::InvalidValue | ErrorKind::ValueValidation => {
            let value = context(ContextKind::InvalidValue).join("");
            let what = quoted(argument);
            let reason = std::error::Error::source(error)
                .map(|source| format!(": {source}"))
                .unwrap_or_default();
            let message = match value.is_empty() {
                true => format!("{what} needs a value."),
                false => format!("`{value}` is no value for {what}{reason}."),
            };
            let suggested = context(ContextKind::SuggestedValue);
            let valid = context(ContextKind::ValidValue);
            (
                message,
                if suggested.is_empty() {
                    valid
                } else {
                    suggested
                },
            )
        }
        _ => {
            let text = error.to_string();
            let line = text.lines().next().unwrap_or_default();
            (line.trim_start_matches("error: ").to_string(), Vec::new())
        }
    };
    let next = match suggestions.is_empty() {
        true => explain,
        false => format!("Did you mean {}? {explain}", quoted(suggestions)),
    };
    Error::new(message).next(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_overview_has_every_command() {
        let cli = Cli::command();
        let mut names: Vec<&str> = cli
            .get_subcommands()
            .filter(|command| !command.is_hide_set())
            .map(clap::Command::get_name)
            .collect();
        let mut listed: Vec<&str> = GROUPS
            .iter()
            .flat_map(|(_, names)| *names)
            .copied()
            .collect();
        names.sort();
        listed.sort();
        assert_eq!(names, listed);
        for name in names {
            let command = cli.find_subcommand(name).unwrap();
            assert!(command.get_about().is_some(), "{name}");
        }
    }

    #[test]
    fn a_mistake_names_the_next_step() {
        for (arguments, message, next) in [
            (
                &["upate"][..],
                "There is no command `upate`.",
                "Did you mean `update`? `typo3-rust help` lists all commands.",
            ),
            (
                &["zzzzzz"],
                "There is no command `zzzzzz`.",
                "`typo3-rust help` lists all commands.",
            ),
            (
                &["dev", "--prot", "1"],
                "Unknown argument `--prot`.",
                "Did you mean `--port`? `typo3-rust help dev` explains the command.",
            ),
            (
                &["dev", "--port", "x"],
                "`x` is no value for `--port <PORT>`: invalid digit found in string.",
                "`typo3-rust help dev` explains the command.",
            ),
            (
                &["convert"],
                "Missing: `<DIRECTORY>`.",
                "`typo3-rust help convert` explains the command.",
            ),
        ] {
            let all = std::iter::once("typo3-rust").chain(arguments.iter().copied());
            let error = Cli::command().try_get_matches_from(all).unwrap_err();
            let arguments: Vec<String> = arguments.iter().map(ToString::to_string).collect();
            let error = mistake(&error, &arguments);
            assert_eq!(error.message, message);
            assert_eq!(error.next.as_deref(), Some(next));
        }
    }
}
