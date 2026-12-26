//! `typo3-rust dev`: runs a project in the terminal. And the hidden command that runs one in the
//! background.

use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use typo3_project::control::{Events, Files, take_place};
use typo3_project::event::{Event, Record, State};
use typo3_project::projects::{self, Entry, private_file};
use typo3_project::{Error, Project, control, port};

use crate::engine::{self, Engine, Order, Remote};
use crate::screen::dev::{self as screen, Action};
use crate::{command, ui};

/// Runs the project until it is stopped. An instance without a project is not on the list and has
/// no socket; it is for work on the port itself and always built from the checkout.
pub fn run(project: Project, entry: Option<&Entry>, port: u16) -> Result<(), Error> {
    if let Some(entry) = entry
        && let Some(events) = control::events(&entry.name)?
    {
        return attach(project, entry, events);
    }
    port::require_free(port, "typo3-rust dev")?;
    if !project.has_instance() {
        command::update(&project)?;
    }
    let place = match entry {
        Some(entry) => Some(take_place(&entry.name)?.ok_or_else(|| {
            Error::new(format!("The project `{}` is just starting.", entry.name))
                .next("Try again in a moment.")
        })?),
        None => None,
    };
    let engine = Engine::new(project.clone(), port, entry.is_none(), true)?;
    if let Some(place) = &place {
        let listener = place.listener.try_clone();
        let listener = listener.map_err(|error| error.to_string())?;
        engine::listen(listener, engine.hub(), engine.remote());
    }
    let (events, remote) = (engine.hub().listen(), engine.remote());
    if !has_screen() {
        let printer = std::thread::spawn(move || {
            for record in events {
                show(&record, port);
            }
        });
        let result = engine.run();
        let _ = printer.join();
        return result;
    }
    let engine = std::thread::spawn(move || engine.run());
    let name = match entry {
        Some(entry) => entry.name.clone(),
        None => project
            .instance
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    };
    let act = |action| {
        remote.send(match action {
            Action::Reload => Order::Reload,
            Action::Rebuild => Order::Rebuild,
        });
    };
    let result = screen::run(screen::Dev {
        name,
        port,
        project,
        events,
        act: &act,
        is_attached: false,
    });
    remote.send(Order::Stop);
    let engine = engine.join();
    let has_ended = result?;
    engine.unwrap_or_else(|_| Err("The project ended unexpectedly.".into()))?;
    match has_ended {
        true => ui::note("Another command stopped the project"),
        false => ui::done("Stopped"),
    }
    Ok(())
}

/// Whether somebody looks at a terminal that can show a screen.
pub fn has_screen() -> bool {
    let ui = ui::ui();
    ui.interactive && ui.err != ui::Depth::None && ui.out != ui::Depth::None
}

/// Shows a project that runs in the background already.
fn attach(project: Project, entry: &Entry, events: Events) -> Result<(), Error> {
    if !has_screen() {
        ui::note(&format!(
            "`{}` runs already on {}. Ctrl+C ends only this view.",
            entry.name,
            entry.url()
        ));
        for record in events.flatten() {
            show(&record, entry.port);
        }
        return Ok(());
    }
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        for record in events.flatten() {
            if sender.send(record).is_err() {
                return;
            }
        }
    });
    let act = |action| {
        let _ = control::reload(&entry.name, action == Action::Rebuild);
    };
    let has_ended = screen::run(screen::Dev {
        name: entry.name.clone(),
        port: entry.port,
        project,
        events: receiver,
        act: &act,
        is_attached: true,
    })?;
    match has_ended {
        true => ui::note(&format!("`{}` has stopped", entry.name)),
        false => ui::next(&format!(
            "`{0}` keeps running. `typo3-rust stop {0}` stops it.",
            entry.name
        )),
    }
    Ok(())
}

/// An event as a line of the terminal.
fn show(record: &Record, port: u16) {
    if let Event::State {
        state: State::Running,
    } = record.event
    {
        eprintln!(
            "Development server on http://127.0.0.1:{port}/ - backend at http://127.0.0.1:{port}/typo3/"
        );
    }
    if let Some(text) = record.event.text() {
        eprintln!("{text}");
    }
}

/// Runs a project in the background for `typo3-rust start`.
pub fn background(name: &str) -> Result<(), Error> {
    let entry = projects::find(name)?;
    let project = entry.open()?;
    // Another start was faster
    let Some(place) = take_place(name)? else {
        return Ok(());
    };
    let engine = Engine::new(project, entry.port, false, false)?;
    let listener = place
        .listener
        .try_clone()
        .map_err(|error| error.to_string())?;
    engine::listen(listener, engine.hub(), engine.remote());
    let (events, log) = (engine.hub().listen(), Files::of(name)?.log());
    end_without_files(entry, engine.remote(), log.clone());
    let writer = std::thread::spawn(move || write_log(events, &log));
    let result = engine.run();
    let _ = writer.join();
    result
}

/// Stops a project whose directory, or the one of the tool, was deleted. Nobody could stop it later.
fn end_without_files(entry: Entry, remote: Remote, log: PathBuf) {
    std::thread::spawn(move || {
        let has_files = || entry.exists() && log.parent().is_some_and(|run| run.is_dir());
        // Twice, as a restoration replaces files
        while has_files() || {
            std::thread::sleep(Duration::from_secs(1));
            has_files()
        } {
            std::thread::sleep(Duration::from_secs(3));
        }
        remote.send(Order::Stop);
    });
}

/// How large the log becomes before it starts again; the old one stays next to it.
const LOG_SIZE: u64 = 4 * 1024 * 1024;

fn write_log(events: Receiver<Record>, path: &PathBuf) {
    for record in events {
        let text = match &record.event {
            Event::State { state } => Some(format!("{state:?}").to_lowercase()),
            event => event.text(),
        };
        let Some(text) = text else { continue };
        if path.metadata().is_ok_and(|data| data.len() > LOG_SIZE) {
            let _ = std::fs::rename(path, path.with_extension("old"));
        }
        if let Ok(mut log) = private_file(path) {
            let time = typo3_project::event::local(record.time, "%Y-%m-%d %H:%M:%S");
            // In one piece, as others read the file meanwhile
            let line = format!("{time} {}\n", text.replace('\n', "\n    "));
            let _ = log.write_all(line.as_bytes());
        }
    }
}
