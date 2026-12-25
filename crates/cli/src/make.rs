//! `typo3-rust make`: adds files to a project. The arguments are the questions of `typo3-make`.

use std::path::{Path, PathBuf};

use clap::{Arg, ArgMatches, Command, FromArgMatches, Subcommand};
use serde_json::json;
use typo3_make::{Answers, Kind, Made, Question, Skeleton, questions};
use typo3_project::Error;

use crate::ask;
use crate::command::Context;
use crate::ui::{self, Color, ui};

pub struct Make {
    skeleton: Skeleton,
    answers: Answers,
}

impl Make {
    /// `new-extension`, the old name of an extension with a plugin.
    pub fn sample(directory: &Path) -> Self {
        let directory = directory.to_string_lossy().into_owned();
        Self {
            skeleton: Skeleton::Extension,
            answers: Answers::from([
                ("directory".into(), directory),
                ("sample".into(), "yes".into()),
            ]),
        }
    }
}

/// The questions without a project, so without the names of its extensions and sites.
fn arguments(skeleton: Skeleton) -> Vec<Question> {
    questions(skeleton, Path::new(""), &Answers::new()).unwrap_or_default()
}

/// The first question is asked by position, unless it has an answer already.
fn argument(index: usize, question: Question) -> Arg {
    let argument = Arg::new(question.name).help(question.help);
    if index == 0 && question.default.is_none() {
        return argument;
    }
    let argument = argument.long(question.name);
    match question.kind {
        Kind::Flag => argument
            .num_args(0..=1)
            .require_equals(true)
            .default_missing_value("yes"),
        Kind::Choice(choices) if !choices.is_empty() => {
            argument.help(format!("{} [{}]", question.help, choices.join(", ")))
        }
        _ => argument,
    }
}

impl Subcommand for Make {
    fn augment_subcommands(command: Command) -> Command {
        Skeleton::ALL.iter().fold(command, |command, skeleton| {
            let arguments = arguments(*skeleton).into_iter().enumerate();
            command.subcommand(
                Command::new(skeleton.name())
                    .about(skeleton.description())
                    .args(arguments.map(|(index, question)| argument(index, question))),
            )
        })
    }

    fn augment_subcommands_for_update(command: Command) -> Command {
        Self::augment_subcommands(command)
    }

    fn has_subcommand(name: &str) -> bool {
        Skeleton::parse(name).is_some()
    }
}

impl FromArgMatches for Make {
    fn from_arg_matches(matches: &ArgMatches) -> Result<Self, clap::Error> {
        let missing = || clap::Error::new(clap::error::ErrorKind::MissingSubcommand);
        let (name, matches) = matches.subcommand().ok_or_else(missing)?;
        let skeleton = Skeleton::parse(name).ok_or_else(missing)?;
        let answers = arguments(skeleton)
            .iter()
            .filter_map(|question| {
                let answer = matches.get_one::<String>(question.name)?;
                Some((question.name.to_string(), answer.clone()))
            })
            .collect();
        Ok(Self { skeleton, answers })
    }

    fn update_from_arg_matches(&mut self, matches: &ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

/// Asks for the answers that are missing. The first answer is enough to ask nothing.
fn ask_for(make: Option<Make>, project: &Path) -> Result<Make, Error> {
    let is_asked = ui().interactive && !ui().yes;
    let mut make = match make {
        Some(make) if !make.answers.is_empty() || !is_asked => return Ok(make),
        Some(make) => make,
        None if !is_asked => {
            let names = Skeleton::ALL.map(Skeleton::name).join(", ");
            return Err(Error::new(format!("Say what to make: {names}."))
                .next("`typo3-rust help make` explains them."));
        }
        None => {
            let skeletons = Skeleton::ALL.iter().map(|skeleton| {
                let name = skeleton.name();
                let label = name[..1].to_uppercase() + &name[1..];
                (*skeleton, label, skeleton.description().to_string())
            });
            Make {
                skeleton: ask::select("What do you want to make?", skeletons.collect())?,
                answers: Answers::new(),
            }
        }
    };
    let _session = ask::Session::start()?;
    loop {
        // An answer can change the questions after it
        let questions = questions(make.skeleton, project, &make.answers)?;
        let next = questions
            .into_iter()
            .find(|question| !make.answers.contains_key(question.name));
        let Some(question) = next else {
            return Ok(make);
        };
        let default = question.default.clone().unwrap_or_default();
        let answer = match &question.kind {
            Kind::Flag => match ask::yes_or_no(question.text, default == "yes")? {
                true => "yes".into(),
                false => "no".into(),
            },
            Kind::Choice(choices) if !choices.is_empty() => {
                let choices = choices
                    .iter()
                    .map(|choice| (choice.clone(), choice.clone(), String::new()));
                ask::select(question.text, choices.collect())?
            }
            _ => {
                let check = question.clone();
                let text = format!(
                    "{}\n{}",
                    question.text,
                    ui().err.paint(Color::Muted, question.help)
                );
                ask::text(&text, &default, move |answer| Ok(check.check(answer)?))?
            }
        };
        make.answers.insert(question.name.into(), answer);
    }
}

pub fn run(make: Option<Make>, context: &Context) -> Result<(), Error> {
    let project = context.root().unwrap_or_else(|| Path::new(".").into());
    let make = ask_for(make, &project)?;
    let made = typo3_make::make(
        make.skeleton,
        &project,
        &context.repository()?,
        &make.answers,
    )?;
    let root = project.canonicalize().unwrap_or(project);
    // The files of a new extension lie together
    let directory = match make.skeleton {
        Skeleton::Extension | Skeleton::Sitepackage => made.created[0].parent(),
        _ => None,
    };
    report(&made, &root, directory.unwrap_or(Path::new("")));
    Ok(())
}

/// Says what was written below `root`; the files of a new `directory` are only counted.
pub fn report(made: &Made, root: &Path, directory: &Path) {
    let relative = |file: &Path| {
        file.strip_prefix(root)
            .unwrap_or(file)
            .display()
            .to_string()
    };
    let list =
        |files: &[PathBuf]| -> Vec<String> { files.iter().map(|file| relative(file)).collect() };
    let created = list(&made.created);
    let changed = list(&made.changed);
    let removed = list(&made.removed);
    if !directory.as_os_str().is_empty() {
        let (name, count) = (relative(directory), created.len());
        ui::done(&format!("Created `{name}` with {count} files"));
    } else if !created.is_empty() {
        ui::done(&format!("Created `{}`", created.join("`\n`")));
    }
    for (what, files) in [("Changed", &changed), ("Removed", &removed)] {
        if !files.is_empty() {
            ui::done(&format!("{what} `{}`", files.join("`\n`")));
        }
    }
    for addition in &made.by_hand {
        ui::warning(&format!(
            "`{}` stays as it is, because {}. Add this yourself:\n{}",
            relative(&addition.file),
            addition.reason,
            addition.text.trim_end()
        ));
    }
    for step in &made.next {
        ui::next(step);
    }
    let by_hand: Vec<_> = made
        .by_hand
        .iter()
        .map(|addition| json!({"file": relative(&addition.file), "reason": addition.reason, "text": addition.text}))
        .collect();
    ui::result(
        json!({"created": created, "changed": changed, "removed": removed, "byHand": by_hand, "next": made.next}),
        "",
    );
}
