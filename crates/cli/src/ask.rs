//! Questions in the terminal, in the colors of the console.

use std::io::ErrorKind;

use clap::ValueEnum;
use cliclack::{Theme, ThemeState};
use console::Style;
use typo3_project::Error;

use crate::ui::{Color, Depth, ui};

struct Look;

fn style(color: Color) -> Style {
    let (r, g, b) = color.rgb();
    match ui().err {
        Depth::True => Style::new().true_color(r, g, b),
        _ => Style::new().color256(color.indexed()),
    }
}

impl Theme for Look {
    fn bar_color(&self, state: &ThemeState) -> Style {
        style(match state {
            ThemeState::Active => Color::Orange,
            ThemeState::Cancel => Color::Bad,
            ThemeState::Submit => Color::Muted,
            ThemeState::Error(_) => Color::Warning,
        })
    }

    fn state_symbol_color(&self, state: &ThemeState) -> Style {
        match state {
            ThemeState::Submit => style(Color::Good),
            _ => self.bar_color(state),
        }
    }

    fn radio_symbol(&self, state: &ThemeState, selected: bool) -> String {
        match state {
            ThemeState::Active if selected => style(Color::Orange).apply_to("●").to_string(),
            ThemeState::Active => style(Color::Muted).apply_to("○").to_string(),
            _ => String::new(),
        }
    }

    /// All explanations are there to compare, not only the one of the chosen value.
    fn radio_item(&self, state: &ThemeState, selected: bool, label: &str, hint: &str) -> String {
        if !matches!(state, ThemeState::Active | ThemeState::Error(_)) {
            return if selected {
                self.input_style(state).apply_to(label).to_string()
            } else {
                String::new()
            };
        }
        let radio = self.radio_symbol(state, selected);
        let label = if selected {
            style(Color::Highlight).bold().apply_to(label)
        } else {
            Style::new().apply_to(label)
        };
        let hint = style(Color::Muted).apply_to(hint);
        format!("{radio} {label}  {hint}").trim_end().to_string()
    }

    fn placeholder_style(&self, state: &ThemeState) -> Style {
        match state {
            ThemeState::Cancel => Style::new().hidden(),
            _ => style(Color::Muted),
        }
    }
}

/// The error after Ctrl+C or Escape at a question.
pub const CANCELLED: &str = "Cancelled, nothing was changed.";

fn answer<T>(answer: std::io::Result<T>) -> Result<T, Error> {
    answer.map_err(|error| match error.kind() {
        ErrorKind::Interrupted => Error::new(CANCELLED),
        _ => Error::new(error.to_string()),
    })
}

/// The first line above some questions.
pub fn intro(title: &str) -> Result<(), Error> {
    cliclack::set_theme(Look);
    answer(cliclack::intro(ui().err.bold(title)))
}

pub fn outro(text: &str) -> Result<(), Error> {
    answer(cliclack::outro(ui().err.text(text)))
}

/// Asks for a text; `check` says what is wrong with it.
pub fn text(
    question: &str,
    default: &str,
    check: impl Fn(&str) -> Result<(), Error> + 'static,
) -> Result<String, Error> {
    cliclack::set_theme(Look);
    let validate = move |text: &String| check(text).map_err(|error| error.to_string());
    let input = cliclack::input(question).validate(validate);
    let mut input = match default {
        "" => input,
        _ => input.default_input(default),
    };
    answer(input.interact::<String>())
}

/// Asks for one of the values of an option.
pub fn choice<T: ValueEnum + Eq>(question: &str) -> Result<T, Error> {
    let options = T::value_variants().iter().filter_map(|value| {
        let help = value.to_possible_value()?.get_help()?.to_string();
        let (label, hint) = help.split_once(": ").unwrap_or((&help, ""));
        Some((value.clone(), label.to_string(), hint.to_string()))
    });
    select(question, options.collect())
}

/// Asks for one of several values, each with a name and an explanation.
pub fn select<T: Clone + Eq>(
    question: &str,
    options: Vec<(T, String, String)>,
) -> Result<T, Error> {
    cliclack::set_theme(Look);
    let mut select = cliclack::select(question);
    for (value, name, hint) in options {
        select = select.item(value, name, hint);
    }
    answer(select.interact())
}

pub fn yes_or_no(question: &str, default: bool) -> Result<bool, Error> {
    cliclack::set_theme(Look);
    answer(
        cliclack::confirm(question)
            .initial_value(default)
            .interact(),
    )
}

/// Asks twice for a password, which is not shown. It may be empty.
pub fn password(question: &str) -> Result<String, Error> {
    cliclack::set_theme(Look);
    loop {
        let first = cliclack::password(question)
            .mask('▪')
            .allow_empty()
            .interact();
        let first = answer(first)?;
        if first.is_empty() {
            return Ok(first);
        }
        let second = answer(cliclack::password("Once more").mask('▪').interact())?;
        if first == second {
            return Ok(first);
        }
        answer(cliclack::log::warning("The two passwords differ."))?;
    }
}

/// Asks for permission. `--yes` is the answer without a question, and without a terminal the error
/// says so.
pub fn confirm(question: &str, default: bool) -> Result<bool, Error> {
    if ui().yes {
        return Ok(true);
    }
    if !ui().interactive {
        return Err(Error::new(format!("{question} There is nobody to ask."))
            .next("`--yes` answers with yes."));
    }
    yes_or_no(question, default)
}

/// Waits for Enter.
pub fn pause(text: &str) {
    crate::ui::next(text);
    let _ = std::io::stdin().read_line(&mut String::new());
}
