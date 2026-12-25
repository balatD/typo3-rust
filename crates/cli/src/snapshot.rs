//! `typo3-rust snapshot`: saves and restores the state of a site.

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueHint};
use clap_complete::engine::{ArgValueCandidates, CompletionCandidate};
use serde_json::json;
use typo3_project::event::local;
use typo3_project::projects::{self, Entry};
use typo3_project::snapshots::{self, Snapshot};
use typo3_project::{Error, Project, control};

use crate::ask;
use crate::command::Context;
use crate::ui::{self, Color, Step, ui};

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
pub struct Arguments {
    /// Any text as name (default: date and time)
    name: Option<String>,
    /// An instance without a project
    #[arg(long, global = true, value_hint = ValueHint::DirPath)]
    instance: Option<PathBuf>,
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// Show all snapshots of the project
    List,
    /// Bring back a snapshot, after one of the present state
    Restore {
        #[arg(add = ArgValueCandidates::new(names))]
        name: String,
    },
    /// Delete a snapshot
    Delete {
        #[arg(add = ArgValueCandidates::new(names))]
        name: String,
    },
}

/// The names for the completion.
fn names() -> Vec<CompletionCandidate> {
    let project = typo3_project::project::root(Path::new("."))
        .and_then(|root| Project::open(&root, PathBuf::new()).ok());
    let snapshots = project.and_then(|project| snapshots::list(&project).ok());
    let snapshots = snapshots.into_iter().flatten();
    snapshots
        .map(|snapshot| {
            let help = snapshot.title.map(Into::into);
            CompletionCandidate::new(snapshot.name).help(help)
        })
        .collect()
}

pub fn run(arguments: Arguments, context: &Context) -> Result<(), Error> {
    let project = context.project(arguments.instance.as_deref())?;
    match arguments.action {
        None => create(&project, arguments.name.as_deref()),
        Some(Action::List) => list(&project),
        Some(Action::Restore { name }) => {
            let entry = projects::at(&project.directory)?;
            restore(&project, entry.as_ref(), &name)
        }
        Some(Action::Delete { name }) => {
            snapshots::find(&project, &name)?;
            if !ask::confirm(&format!("Delete the snapshot \"{name}\"?"), false)? {
                return Err(Error::new(ask::CANCELLED));
            }
            snapshots::delete(&project, &name)?;
            ui::done(&format!("Deleted the snapshot `{name}`"));
            ui::result(json!({"deleted": name}), "");
            Ok(())
        }
    }
}

fn create(project: &Project, name: Option<&str>) -> Result<(), Error> {
    if !project.has_instance() {
        return Err(Error::new("There is no site to save yet.").next(
            "`typo3-rust update` creates it, or `typo3-rust new` a whole project. (`snapshot` once did what `update` does now.)",
        ));
    }
    let step = Step::start("Saving database, settings and files");
    let snapshot = snapshots::create(project, name, None)?;
    step.done(&format!(
        "Saved the snapshot `{}`, {}",
        snapshot.label(),
        size(snapshot.size)
    ));
    ui::next(&format!(
        "`typo3-rust snapshot restore {}` brings it back.",
        snapshot.name
    ));
    ui::result(json!(snapshot), "");
    Ok(())
}

fn list(project: &Project) -> Result<(), Error> {
    let snapshots = snapshots::list(project)?;
    if snapshots.is_empty() {
        ui::note("There are no snapshots yet.");
        ui::next("`typo3-rust snapshot` saves the present state.");
    }
    let out = ui().out;
    let names = snapshots.iter().map(|snapshot| snapshot.name.len()).max();
    let names = names.unwrap_or(0);
    let lines: Vec<String> = snapshots
        .iter()
        .map(|snapshot| {
            let Snapshot { name, .. } = snapshot;
            format!(
                "  {}  {}  {:>8}  {}",
                out.paint(Color::Highlight, &format!("{name:<names$}")),
                local(snapshot.created, "%Y-%m-%d %H:%M"),
                size(snapshot.size),
                out.paint(Color::Muted, about(snapshot)),
            )
            .trim_end()
            .to_string()
        })
        .collect();
    ui::result(json!({"snapshots": snapshots}), &lines.join("\n"));
    Ok(())
}

/// Restores a snapshot after a question.
fn restore(project: &Project, entry: Option<&Entry>, name: &str) -> Result<(), Error> {
    let snapshot = snapshots::find(project, name)?;
    let question = format!(
        "Replace the site by the snapshot \"{name}\" of {}?\nThe present state is saved before.",
        local(snapshot.created, "%Y-%m-%d %H:%M")
    );
    if !ask::confirm(&question, true)? {
        return Err(Error::new(ask::CANCELLED));
    }
    let step = Step::start("Restoring database, settings and files");
    let before = snapshots::restore(project, entry, name)?;
    step.done(&format!("Restored the snapshot `{name}`"));
    if let Some(entry) = entry
        && control::status(&entry.name)?.is_some()
    {
        let step = Step::start("Starting the server again");
        control::start(entry, &|_| {})?;
        step.done(&format!("`{}` runs again", entry.name));
    }
    ui::next(&format!(
        "The state before is the snapshot `{}`.",
        before.name
    ));
    ui::result(json!({"restored": name, "before": before}), "");
    Ok(())
}

/// "3.4 MB"
pub fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{} kB", bytes / 1_000),
        _ => format!("{:.1} MB", bytes as f64 / 1_000_000.0),
    }
}

/// The title of a snapshot, or why the tool took it.
pub fn about(snapshot: &Snapshot) -> &str {
    let text = snapshot.title.as_ref().or(snapshot.reason.as_ref());
    text.map(String::as_str).unwrap_or_default()
}
