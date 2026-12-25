//! The overview of all commands, and what is said about a mistake.

use clap::CommandFactory;
use clap::builder::Styles;
use clap::builder::styling::{Ansi256Color, Color as Paint, Style};
use clap::error::{ContextKind, ContextValue, ErrorKind};
use typo3_project::Error;

use crate::command::Cli;
use crate::ui::{Color, Depth};

/// The commands of the overview in their order.
const GROUPS: [(&str, &[&str]); 5] = [
    ("Projects", &["demo"]),
    ("Development", &["dev", "make", "test", "convert"]),
    ("Site", &["update", "package", "serve"]),
    ("AI assistants", &["ai", "mcp"]),
    ("This tool", &["completions", "help"]),
];

const fn color(color: Color) -> Style {
    Style::new().fg_color(Some(Paint::Ansi256(Ansi256Color(color.indexed()))))
}

/// The colors of the help of a single command.
pub const STYLES: Styles = Styles::styled()
    .header(color(Color::Orange).bold())
    .usage(color(Color::Orange).bold())
    .literal(color(Color::Highlight))
    .placeholder(color(Color::Muted));

/// The overview.
pub fn overview(depth: Depth) -> String {
    let cli = Cli::command();
    let version = depth.paint(Color::Muted, env!("CARGO_PKG_VERSION"));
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
            context(ContextKind::SuggestedSubcommand),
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
