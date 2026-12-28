//! `QuestionHelper` for confirmations and choices.

use std::io::BufRead;

use indexmap::IndexMap;

use crate::formatter::escape_trailing_backslash;
use crate::{Error, ErrorKind, Input, Output, Result};

/// The next line of the standard input, `None` at its end.
fn read_line() -> Option<String> {
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    (read.unwrap_or(0) > 0).then(|| line.trim().to_string())
}

fn aborted() -> Error {
    Error::new(ErrorKind::Runtime, "Aborted.")
}

/// A `ConfirmationQuestion` with the default "no"; also the answer without interaction.
pub fn confirm(input: &mut Input, output: &Output, question: &str) -> Result<bool> {
    if !input.is_interactive {
        return Ok(false);
    }
    output.error().write(question)?;
    let Some(answer) = read_line() else {
        input.is_interactive = false;
        return Ok(false);
    };
    Ok(answer.starts_with(['y', 'Y']))
}

/// A `ChoiceQuestion` for several of the choices, separated by commas: their keys. `None` without
/// interaction.
pub fn choose(
    input: &mut Input,
    output: &Output,
    question: &str,
    choices: &IndexMap<String, String>,
) -> Result<Option<Vec<String>>> {
    if !input.is_interactive {
        return Ok(None);
    }
    let output = output.error();
    let mut error: Option<String> = None;
    loop {
        if let Some(message) = &error {
            let message = escape_trailing_backslash(message);
            output.writeln(&format!("<error>{message}</error>"))?;
        }
        output.writeln(question)?;
        let columns = choices.keys().map(|key| crate::width(key)).max();
        for (key, choice) in choices {
            let missing = columns.unwrap_or(0) - crate::width(key);
            let padding = " ".repeat(missing);
            output.writeln(&format!("  [<info>{key}{padding}</info>] {choice}"))?;
        }
        output.write(" > ")?;
        let Some(answer) = read_line() else {
            input.is_interactive = false;
            let missing = |message| Error::new(ErrorKind::InvalidArgument, message);
            return Err(error.map_or_else(aborted, missing));
        };
        match chosen(&answer, choices) {
            Ok(keys) => return Ok(Some(keys)),
            Err(message) => error = Some(message),
        }
    }
}

/// `ChoiceQuestion::getDefaultValidator()` for choices with keys.
fn chosen(
    answer: &str,
    choices: &IndexMap<String, String>,
) -> std::result::Result<Vec<String>, String> {
    let invalid = |value: &str| format!("Value \"{value}\" is invalid");
    if answer.split(',').any(str::is_empty) {
        return Err(invalid(answer));
    }
    let mut keys = Vec::new();
    for value in answer.split(',').map(str::trim) {
        let named = choices.iter().filter(|(_, choice)| *choice == value);
        let named: Vec<&str> = named.map(|(key, _)| key.as_str()).collect();
        if named.len() > 1 {
            return Err(format!(
                "The provided answer is ambiguous. Value should be one of \"{}\".",
                named.join("\" or \"")
            ));
        }
        match named.first() {
            Some(key) => keys.push(key.to_string()),
            None if choices.contains_key(value) => keys.push(value.to_string()),
            None => return Err(invalid(value)),
        }
    }
    Ok(keys)
}
