//! The console commands of extensions.

use std::rc::Rc;

pub use typo3_console::{
    Argument, Cell, Definition, Input, Opt, Output, Row, Style, Table, choose, confirm,
};

use crate::mvc::ModuleHost;
use crate::{Extbase, Result};

/// `execute()`: the exit code, 0 for success.
pub type CommandHandler = Rc<dyn Fn(&CommandContext, &mut Input, &Output) -> Result<i64>>;

/// A command with what `configure()` and its attributes say.
#[derive(Clone)]
pub struct Command {
    pub name: String,
    /// The descriptions of the command, its arguments and its options may be labels ("LLL:…").
    pub description: String,
    pub help: String,
    pub definition: Definition,
    /// Whether the scheduler may offer it, `false` for `#[AsNonSchedulableCommand]`.
    pub is_schedulable: bool,
    /// `Bootstrap::initializeBackendAuthentication()` at the start.
    pub needs_user: bool,
    pub run: CommandHandler,
}

impl Command {
    pub fn new(
        name: &str,
        description: &str,
        run: impl Fn(&CommandContext, &mut Input, &Output) -> Result<i64> + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            help: String::new(),
            definition: Definition::new(),
            is_schedulable: true,
            needs_user: false,
            run: Rc::new(run),
        }
    }

    /// `setHelp()`.
    pub fn help(mut self, help: &str) -> Self {
        self.help = help.into();
        self
    }

    /// `addArgument()`.
    pub fn argument(mut self, argument: Argument) -> Self {
        self.definition = self.definition.argument(argument);
        self
    }

    /// `addOption()`.
    pub fn option(mut self, option: Opt) -> Self {
        self.definition = self.definition.option(option);
        self
    }

    pub fn not_schedulable(mut self) -> Self {
        self.is_schedulable = false;
        self
    }

    /// Runs with the rights of the user `_cli_`, an administrator that is created if it is missing.
    /// Without this there is no backend user, as in PHP.
    pub fn with_user(mut self) -> Self {
        self.needs_user = true;
        self
    }
}

/// What a command gets besides its arguments.
pub struct CommandContext<'c> {
    pub extbase: &'c Rc<Extbase>,
    pub host: &'c dyn ModuleHost,
}
