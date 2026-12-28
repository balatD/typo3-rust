//! `ArgvInput` and `ArrayInput`.

use std::collections::VecDeque;

use indexmap::IndexMap;
use typo3_php::{Array, Key, Value};

use crate::{Definition, Error, ErrorKind, Result, Verbosity};

/// The arguments and options of a command.
#[derive(Debug, Clone)]
pub struct Input {
    definition: Definition,
    /// What was typed, or the names and texts of the parameters.
    tokens: Vec<String>,
    is_typed: bool,
    arguments: IndexMap<String, Value>,
    options: IndexMap<String, Value>,
    pub is_interactive: bool,
}

fn runtime<T>(message: String) -> Result<T> {
    Err(Error::new(ErrorKind::Runtime, message))
}

fn text(value: &Value) -> String {
    let text = typo3_php::php::to_string(value, &mut typo3_php::Warnings(&mut Vec::new()));
    text.map(|text| String::from_utf8_lossy(&text).into_owned())
        .unwrap_or_default()
}

fn is_empty(value: &Option<String>) -> bool {
    value.as_deref().unwrap_or_default().is_empty()
}

impl Input {
    fn empty(definition: Definition, tokens: Vec<String>, is_typed: bool) -> Self {
        Self {
            definition,
            tokens,
            is_typed,
            arguments: IndexMap::new(),
            options: IndexMap::new(),
            is_interactive: true,
        }
    }

    /// `new ArgvInput($argv, $definition)`; `tokens` are without the name of the program.
    pub fn from_tokens(tokens: &[String], definition: Definition) -> Result<Self> {
        let mut input = Self::empty(definition, tokens.to_vec(), true);
        let mut rest: VecDeque<String> = tokens.iter().cloned().collect();
        let mut parses_options = true;
        while let Some(token) = rest.pop_front() {
            if !parses_options || token.is_empty() || token == "-" {
                input.typed_argument(token)?;
            } else if token == "--" {
                parses_options = false;
            } else if let Some(option) = token.strip_prefix("--") {
                match option.split_once('=') {
                    Some((name, value)) => {
                        if value.is_empty() {
                            rest.push_front(String::new());
                        }
                        input.typed_option(name, Some(value.to_string()), &mut rest)?;
                    }
                    None => input.typed_option(option, None, &mut rest)?,
                }
            } else if let Some(shortcuts) = token.strip_prefix('-') {
                input.typed_shortcuts(shortcuts, &mut rest)?;
            } else {
                input.typed_argument(token)?;
            }
        }
        input.validated()
    }

    /// `new ArrayInput($parameters, $definition)`: options have "--" or "-" in front of their name.
    pub fn from_parameters(parameters: &Array, definition: Definition) -> Result<Self> {
        let names = parameters.keys().map(|key| text(&key.to_value()));
        let mut input = Self::empty(definition, names.collect(), false);
        for (key, value) in parameters.iter() {
            let key = text(&key.to_value());
            if key == "--" {
                break;
            }
            if let Some(name) = key.strip_prefix("--") {
                input.option_of_parameter(name, value)?;
            } else if let Some(shortcut) = key.strip_prefix('-') {
                let name = input.definition.find_shortcut(shortcut);
                let name = name.map(|option| option.name.clone()).ok_or_else(|| {
                    let message = format!("The \"-{shortcut}\" option does not exist.");
                    Error::new(ErrorKind::InvalidOption, message)
                })?;
                input.option_of_parameter(&name, value)?;
            } else if input.definition.find_argument(&key).is_some() {
                input.arguments.insert(key, value.clone());
            } else {
                let message = format!("The \"{key}\" argument does not exist.");
                return Err(Error::new(ErrorKind::InvalidArgument, message));
            }
        }
        input.validated()
    }

    fn option_of_parameter(&mut self, name: &str, value: &Value) -> Result<()> {
        let invalid = |message: String| Err(Error::new(ErrorKind::InvalidOption, message));
        let Some(option) = self.definition.find_option(name) else {
            let Some(negated) = self.definition.find_negated(name) else {
                return invalid(format!("The \"--{name}\" option does not exist."));
            };
            self.options.insert(negated.name.clone(), false.into());
            return Ok(());
        };
        let mut value = value.clone();
        if value.is_null() {
            if option.is_value_required() {
                return invalid(format!("The \"--{name}\" option requires a value."));
            }
            if !option.is_value_optional() {
                value = true.into();
            }
        }
        self.options.insert(name.to_string(), value);
        Ok(())
    }

    fn typed_shortcuts(&mut self, name: &str, rest: &mut VecDeque<String>) -> Result<()> {
        let missing = |name: &str| runtime(format!("The \"-{name}\" option does not exist."));
        let first = &name[..name.chars().next().map_or(0, char::len_utf8)];
        if first.len() == name.len() {
            let Some(option) = self.definition.find_shortcut(name) else {
                return missing(name);
            };
            let name = option.name.clone();
            return self.typed_option(&name, None, rest);
        }
        if let Some(option) = self.definition.find_shortcut(first)
            && option.accepts_value()
        {
            let option = option.name.clone();
            return self.typed_option(&option, Some(name[first.len()..].to_string()), rest);
        }
        for (position, letter) in name.char_indices() {
            let letter = &name[position..position + letter.len_utf8()];
            let Some(option) = self.definition.find_shortcut(letter) else {
                return missing(letter);
            };
            let (option, accepts_value) = (option.name.clone(), option.accepts_value());
            let after = &name[position + letter.len()..];
            if accepts_value {
                let value = (!after.is_empty()).then(|| after.to_string());
                return self.typed_option(&option, value, rest);
            }
            self.typed_option(&option, None, rest)?;
        }
        Ok(())
    }

    fn typed_option(
        &mut self,
        name: &str,
        value: Option<String>,
        rest: &mut VecDeque<String>,
    ) -> Result<()> {
        let refuses = || runtime(format!("The \"--{name}\" option does not accept a value."));
        let Some(option) = self.definition.find_option(name) else {
            let Some(negated) = self.definition.find_negated(name) else {
                return runtime(format!("The \"--{name}\" option does not exist."));
            };
            if value.is_some() {
                return refuses();
            }
            self.options.insert(negated.name.clone(), false.into());
            return Ok(());
        };
        let mut value = value;
        if value.is_some() && !option.accepts_value() {
            return refuses();
        }
        if is_empty(&value)
            && option.accepts_value()
            && rest.front().is_some_and(|next| !next.starts_with('-'))
        {
            value = rest.pop_front();
        }
        if value.is_none() && option.is_value_required() {
            return runtime(format!("The \"--{name}\" option requires a value."));
        }
        let is_flag = !option.is_array && !option.is_value_optional();
        let is_array = option.is_array;
        let value = match value {
            Some(value) => value.into(),
            None if is_flag => true.into(),
            None => Value::Null,
        };
        if !is_array {
            self.options.insert(name.to_string(), value);
            return Ok(());
        }
        let values = self.options.entry(name.to_string());
        if let Value::Array(values) = values.or_insert_with(|| Array::new().into()) {
            values.push(value);
        }
        Ok(())
    }

    fn typed_argument(&mut self, token: String) -> Result<()> {
        let count = self.arguments.len();
        let arguments = &self.definition.arguments;
        if let Some(argument) = arguments.get(count) {
            let value = match argument.is_array {
                true => [Value::from(token)].into_iter().collect::<Array>().into(),
                false => token.into(),
            };
            self.arguments.insert(argument.name.clone(), value);
            return Ok(());
        }
        if let Some(last) = arguments.last().filter(|last| last.is_array) {
            if let Some(Value::Array(values)) = self.arguments.get_mut(&last.name) {
                values.push(token);
            }
            return Ok(());
        }
        let has_command = arguments
            .first()
            .is_some_and(|first| first.name == "command");
        let command = self.arguments.get("command").filter(|_| has_command);
        let command = command.map(text).filter(|command| !command.is_empty());
        let expected = arguments.iter().skip(usize::from(has_command));
        let expected: Vec<&str> = expected.map(|argument| argument.name.as_str()).collect();
        let list = expected.join("\" \"");
        runtime(match (expected.is_empty(), command) {
            (false, Some(command)) => format!(
                "Too many arguments to \"{command}\" command, expected arguments \"{list}\"."
            ),
            (false, None) => format!("Too many arguments, expected arguments \"{list}\"."),
            (true, Some(command)) => {
                format!("No arguments expected for \"{command}\" command, got \"{token}\".")
            }
            (true, None) => format!("No arguments expected, got \"{token}\"."),
        })
    }

    /// `validate()`: whether the required arguments are there.
    fn validated(self) -> Result<Self> {
        let missing = self.definition.arguments.iter().filter(|argument| {
            argument.is_required && !self.arguments.contains_key(&argument.name)
        });
        let missing: Vec<&str> = missing.map(|argument| argument.name.as_str()).collect();
        if missing.is_empty() {
            return Ok(self);
        }
        runtime(format!(
            "Not enough arguments (missing: \"{}\").",
            missing.join(", ")
        ))
    }

    /// `getArgument()`, `null` for an unknown one.
    pub fn argument(&self, name: &str) -> Value {
        let given = self.arguments.get(name).filter(|value| !value.is_null());
        let default = || self.definition.find_argument(name).map(|one| &one.default);
        given.or_else(default).cloned().unwrap_or(Value::Null)
    }

    /// `getOption()`, `null` for an unknown one.
    pub fn option(&self, name: &str) -> Value {
        let default = || self.definition.find_option(name).map(|one| &one.default);
        let given = self.options.get(name).or_else(default);
        given.cloned().unwrap_or(Value::Null)
    }

    /// The text of an argument, empty for `null`.
    pub fn argument_text(&self, name: &str) -> String {
        text(&self.argument(name))
    }

    /// The text of an option, `None` for `null`.
    pub fn option_text(&self, name: &str) -> Option<String> {
        let value = self.option(name);
        (!value.is_null()).then(|| text(&value))
    }

    pub fn has_flag(&self, name: &str) -> bool {
        self.option(name).to_bool()
    }

    /// The values of an option or argument with several ones; `null` stays an empty text.
    pub fn option_list(&self, name: &str) -> Vec<String> {
        list(&self.option(name))
    }

    pub fn argument_list(&self, name: &str) -> Vec<String> {
        list(&self.argument(name))
    }

    /// `hasParameterOption()` before "--".
    pub fn has_parameter_option(&self, names: &[&str]) -> bool {
        has_parameter_option(&self.tokens, self.is_typed, names)
    }

    pub fn definition(&self) -> &Definition {
        &self.definition
    }
}

fn list(value: &Value) -> Vec<String> {
    match value {
        Value::Array(values) => values.values().map(text).collect(),
        Value::Null => Vec::new(),
        value => vec![text(value)],
    }
}

fn has_parameter_option(tokens: &[String], is_typed: bool, names: &[&str]) -> bool {
    let tokens = tokens.iter().take_while(|token| *token != "--");
    tokens.into_iter().any(|token| {
        names.iter().any(|name| {
            let leading = match name.starts_with("--") {
                true => format!("{name}="),
                false => name.to_string(),
            };
            token == name || is_typed && token.starts_with(&leading)
        })
    })
}

/// What `Application::configureIO()` reads of the typed tokens.
pub struct Options {
    pub verbosity: Verbosity,
    /// `--ansi` and `--no-ansi`
    pub is_decorated: Option<bool>,
    pub is_interactive: bool,
}

impl Options {
    pub fn of(tokens: &[String]) -> Self {
        let has = |names: &[&str]| has_parameter_option(tokens, true, names);
        let is_decorated = match (has(&["--ansi"]), has(&["--no-ansi"])) {
            (true, _) => Some(true),
            (false, true) => Some(false),
            _ => None,
        };
        let verbosity = if has(&["--silent"]) {
            Verbosity::Silent
        } else if has(&["--quiet", "-q"]) {
            Verbosity::Quiet
        } else if has(&["-vvv", "--verbose=3"]) {
            Verbosity::Debug
        } else if has(&["-vv", "--verbose=2"]) {
            Verbosity::VeryVerbose
        } else if has(&["-v", "--verbose=1", "--verbose"]) {
            Verbosity::Verbose
        } else {
            Verbosity::Normal
        };
        Self {
            is_interactive: verbosity > Verbosity::Quiet && !has(&["--no-interaction", "-n"]),
            verbosity,
            is_decorated,
        }
    }
}

/// `escapeToken()`.
fn escape_token(token: &str) -> String {
    let is_safe = |c: u8| c.is_ascii_alphanumeric() || b"_-".contains(&c);
    match !token.is_empty() && token.bytes().all(is_safe) {
        true => token.to_string(),
        false => format!("'{}'", token.replace('\'', "'\\''")),
    }
}

/// `ArrayInput::__toString()`.
pub fn parameters_to_string(parameters: &Array) -> String {
    let mut parts = Vec::new();
    for (key, value) in parameters.iter() {
        let name = match key {
            Key::Int(_) => String::new(),
            key => text(&key.to_value()),
        };
        if name.starts_with('-') {
            let glue = if name.starts_with("--") { "=" } else { " " };
            let mut add = |value: &Value| {
                let value = text(value);
                parts.push(match value.is_empty() {
                    true => name.clone(),
                    false => format!("{name}{glue}{}", escape_token(&value)),
                });
            };
            match value {
                Value::Array(values) => values.values().for_each(add),
                value => add(value),
            }
            continue;
        }
        parts.push(match value {
            Value::Array(values) => {
                let values = values.values().map(|value| escape_token(&text(value)));
                values.collect::<Vec<_>>().join(" ")
            }
            value => escape_token(&text(value)),
        });
    }
    parts.join(" ")
}
