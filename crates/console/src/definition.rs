//! `InputDefinition` with `InputArgument` and `InputOption`.

use typo3_php::{Array, Value};

#[derive(Debug, Clone)]
pub struct Argument {
    pub name: String,
    pub description: String,
    pub is_required: bool,
    pub is_array: bool,
    pub default: Value,
}

impl Argument {
    pub fn required(name: &str, description: &str) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            is_required: true,
            is_array: false,
            default: Value::Null,
        }
    }

    pub fn optional(name: &str, description: &str) -> Self {
        Self {
            is_required: false,
            ..Self::required(name, description)
        }
    }

    /// `InputArgument::IS_ARRAY`: the last argument takes all values that follow.
    pub fn array(mut self) -> Self {
        self.is_array = true;
        self.default = Array::new().into();
        self
    }

    pub fn default(mut self, default: impl Into<Value>) -> Self {
        self.default = default.into();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OptionValue {
    None,
    Required,
    Optional,
    Negatable,
}

#[derive(Debug, Clone)]
pub struct Opt {
    pub name: String,
    /// Several ones are separated by "|".
    pub shortcut: Option<String>,
    pub description: String,
    pub is_array: bool,
    pub default: Value,
    value: OptionValue,
}

impl Opt {
    fn new(name: &str, shortcut: Option<&str>, description: &str, value: OptionValue) -> Self {
        Self {
            name: name.into(),
            shortcut: shortcut.map(str::to_string),
            description: description.into(),
            is_array: false,
            default: match value {
                OptionValue::None => false.into(),
                _ => Value::Null,
            },
            value,
        }
    }

    /// `InputOption::VALUE_NONE`.
    pub fn flag(name: &str, shortcut: Option<&str>, description: &str) -> Self {
        Self::new(name, shortcut, description, OptionValue::None)
    }

    pub fn required(name: &str, shortcut: Option<&str>, description: &str) -> Self {
        Self::new(name, shortcut, description, OptionValue::Required)
    }

    pub fn optional(name: &str, shortcut: Option<&str>, description: &str) -> Self {
        Self::new(name, shortcut, description, OptionValue::Optional)
    }

    /// `InputOption::VALUE_NEGATABLE`: also `--no-<name>`.
    pub fn negatable(name: &str, shortcut: Option<&str>, description: &str) -> Self {
        Self::new(name, shortcut, description, OptionValue::Negatable)
    }

    /// `InputOption::VALUE_IS_ARRAY`: the option can be given several times.
    pub fn array(mut self) -> Self {
        self.is_array = true;
        self.default = Array::new().into();
        self
    }

    pub fn default(mut self, default: impl Into<Value>) -> Self {
        self.default = default.into();
        self
    }

    pub fn accepts_value(&self) -> bool {
        self.is_value_required() || self.is_value_optional()
    }

    pub fn is_value_required(&self) -> bool {
        self.value == OptionValue::Required
    }

    pub fn is_value_optional(&self) -> bool {
        self.value == OptionValue::Optional
    }

    pub fn is_negatable(&self) -> bool {
        self.value == OptionValue::Negatable
    }
}

#[derive(Debug, Clone, Default)]
pub struct Definition {
    pub arguments: Vec<Argument>,
    pub options: Vec<Opt>,
}

impl Definition {
    pub fn new() -> Self {
        Self::default()
    }

    /// `addArgument()`: optional ones after required ones, one with several values at the end.
    pub fn argument(mut self, argument: Argument) -> Self {
        self.arguments.push(argument);
        self
    }

    pub fn option(mut self, option: Opt) -> Self {
        self.options.push(option);
        self
    }

    /// `Command::mergeApplicationDefinition()`: with the name of the command as first argument and the
    /// options every command has.
    pub fn for_application(&self) -> Self {
        let mut merged =
            Self::new().argument(Argument::required("command", "The command to execute"));
        merged.arguments.extend(self.arguments.iter().cloned());
        merged.options.extend(self.options.iter().cloned());
        merged.options.extend([
            Opt::flag("help", Some("h"), "Display help for the given command. When no command is given display help for the <info>list</info> command"),
            Opt::flag("silent", None, "Do not output any message"),
            Opt::flag("quiet", Some("q"), "Only errors are displayed. All other output is suppressed"),
            Opt::flag("verbose", Some("v|vv|vvv"), "Increase the verbosity of messages: 1 for normal output, 2 for more verbose output and 3 for debug"),
            Opt::flag("version", Some("V"), "Display this application version"),
            Opt::negatable("ansi", None, "Force (or disable --no-ansi) ANSI output"),
            Opt::flag("no-interaction", Some("n"), "Do not ask any interactive question"),
        ]);
        merged
    }

    /// `getSynopsis()`.
    pub fn synopsis(&self) -> String {
        let options = self.options.iter().map(|option| {
            let value = match (option.is_value_required(), option.is_value_optional()) {
                (true, _) => format!(" {}", option.name.to_uppercase()),
                (_, true) => format!(" [{}]", option.name.to_uppercase()),
                _ => String::new(),
            };
            let shortcut = option.shortcut.as_deref();
            let shortcut = shortcut.map_or(String::new(), |shortcut| format!("-{shortcut}|"));
            let negation = match option.is_negatable() {
                true => format!("|--no-{}", option.name),
                false => String::new(),
            };
            format!("[{shortcut}--{}{value}{negation}]", option.name)
        });
        let mut elements: Vec<String> = options.collect();
        if !elements.is_empty() && !self.arguments.is_empty() {
            elements.push("[--]".into());
        }
        let mut tail = String::new();
        for argument in &self.arguments {
            let several = if argument.is_array { "..." } else { "" };
            let element = format!("<{}>{several}", argument.name);
            elements.push(match argument.is_required {
                true => element,
                false => {
                    tail.push(']');
                    format!("[{element}")
                }
            });
        }
        elements.join(" ") + &tail
    }

    pub fn find_argument(&self, name: &str) -> Option<&Argument> {
        self.arguments.iter().find(|argument| argument.name == name)
    }

    pub fn find_option(&self, name: &str) -> Option<&Opt> {
        self.options.iter().find(|option| option.name == name)
    }

    pub(crate) fn find_shortcut(&self, shortcut: &str) -> Option<&Opt> {
        self.options.iter().find(|option| {
            let shortcuts = option.shortcut.as_deref().unwrap_or_default();
            shortcuts
                .split('|')
                .any(|one| !one.is_empty() && one == shortcut)
        })
    }

    /// The option `--no-<name>` negates.
    pub(crate) fn find_negated(&self, name: &str) -> Option<&Opt> {
        let name = name.strip_prefix("no-")?;
        self.find_option(name)
            .filter(|option| option.is_negatable())
    }
}
