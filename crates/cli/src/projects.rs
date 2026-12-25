//! The commands for the projects on the list: state, start, stop, open, log.

use std::io::{Read, Seek, SeekFrom, Write};
use std::process::Command;
use std::time::Duration;

use serde_json::{Value as Json, json};
use typo3_project::Error;
use typo3_project::control::{self, Files, Status};
use typo3_project::event::{Event, State};
use typo3_project::projects::{self, Entry};

use crate::ask;
use crate::command;
use crate::ui::{self, Color, Step, ui};

/// The state of a project in one word, with its symbol and color.
pub fn state(entry: &Entry, status: Option<&Status>) -> (&'static str, &'static str, Color) {
    match status.map(|status| status.state) {
        _ if !entry.exists() => ("missing", ui::FAILED, Color::Bad),
        None => ("stopped", ui::STOPPED, Color::Muted),
        Some(State::Starting) => ("starting", ui::RUNNING, Color::Warning),
        Some(State::Building) => ("building", ui::RUNNING, Color::Warning),
        Some(State::Running) => ("running", ui::RUNNING, Color::Good),
        Some(State::Failed) => ("failed", ui::FAILED, Color::Bad),
    }
}

fn describe(entry: &Entry, status: Option<&Status>) -> Json {
    json!({
        "name": entry.name,
        "directory": entry.directory,
        "state": state(entry, status).0,
        "port": entry.port,
        "url": entry.url(),
        "backend": entry.backend(),
        "started": status.map(|status| status.started),
        "isDev": status.map(|status| status.is_dev),
        "requests": status.map(|status| status.requests),
        "errors": status.map(|status| status.errors),
    })
}

/// A path as people write it, with "~" for the home directory.
pub fn short_path(path: &std::path::Path) -> String {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
    match home.and_then(|home| Some(path.strip_prefix(home).ok()?.to_path_buf())) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

pub fn list() -> Result<(), Error> {
    let mut lines = Vec::new();
    let mut all = Vec::new();
    let entries = projects::list()?;
    let width = |text: &dyn Fn(&Entry) -> usize| entries.iter().map(text).max().unwrap_or(0);
    let names = width(&|entry| entry.name.chars().count());
    let urls = width(&|entry| entry.url().len());
    let out = ui().out;
    for entry in &entries {
        let status = control::status(&entry.name)?;
        let (word, symbol, color) = state(entry, status.as_ref());
        all.push(describe(entry, status.as_ref()));
        lines.push(format!(
            "  {} {}  {}  {}  {}",
            out.paint(color, symbol),
            out.bold(&format!("{:<names$}", entry.name)),
            out.paint(color, &format!("{word:<8}")),
            match status {
                Some(_) => out.paint(Color::Highlight, &format!("{:<urls$}", entry.url())),
                None => out.paint(Color::Muted, &format!("{:<urls$}", entry.url())),
            },
            out.paint(Color::Muted, &short_path(&entry.directory)),
        ));
    }
    if entries.is_empty() {
        ui::note("There are no projects yet.");
        ui::next(
            "`typo3-rust new` creates one, `typo3-rust add` puts an existing one on the list.",
        );
    }
    if out == ui::Depth::None || entries.is_empty() {
        ui::result(json!({"projects": all}), &lines.join("\n"));
    } else {
        ui::result(
            json!({"projects": all}),
            &format!("\n{}\n", lines.join("\n")),
        );
    }
    Ok(())
}

/// Says what happens while a project starts.
fn progress(step: &Step, event: &Event) {
    match event {
        Event::Compiling { name, done, total } => {
            step.update(&format!("{} `{name}`", ui::bar(*done, *total)));
        }
        Event::Failed { message } => ui::warning(message),
        Event::Note { text } => ui::note(text),
        _ => {}
    }
}

/// Starts a project in the background. Its instance is created before, if there is none.
pub fn start(entry: &Entry) -> Result<bool, Error> {
    let project = entry.open()?;
    let status = control::status(&entry.name)?;
    if status.is_none() && !project.has_instance() {
        typo3_project::port::require_free(entry.port, &format!("typo3-rust start {}", entry.name))?;
        let created = command::create_instance(&project)?;
        if let Some(admin) = &created {
            command::show_login(admin);
        }
    }
    let step = Step::start(&format!("Starting `{}`", entry.name));
    let is_new = control::start(entry, &|event| progress(&step, event))?;
    if is_new {
        step.done(&format!("`{}` runs", entry.name));
    } else {
        drop(step);
        ui::note(&format!("`{}` runs already", entry.name));
    }
    Ok(is_new)
}

/// The addresses of a project that runs.
pub fn addresses(entry: &Entry) {
    if ui().json {
        return;
    }
    let out = ui().out;
    let line = |name: &str, url: &str| {
        let name = out.paint(Color::Muted, &format!("{name:<8}"));
        println!("    {name} {}", out.paint(Color::Highlight, url));
    };
    line("Site", &entry.url());
    line("Backend", &entry.backend());
}

pub fn run_start(entry: &Entry, open: bool) -> Result<(), Error> {
    let is_new = start(entry)?;
    addresses(entry);
    if open {
        browse(&entry.url())?;
    }
    let status = control::status(&entry.name)?;
    let mut json = describe(entry, status.as_ref());
    json["wasRunning"] = (!is_new).into();
    ui::result(json, "");
    Ok(())
}

pub fn run_stop(entries: &[Entry]) -> Result<(), Error> {
    let mut stopped = Vec::new();
    for entry in entries {
        let step = Step::start(&format!("Stopping `{}`", entry.name));
        if control::stop(&entry.name)? {
            step.done(&format!("Stopped `{}`", entry.name));
            stopped.push(&entry.name);
        } else if let [_] = entries {
            drop(step);
            ui::note(&format!("`{}` does not run", entry.name));
        }
    }
    if entries.len() != 1 && stopped.is_empty() {
        ui::note("No project runs");
    }
    ui::result(json!({"stopped": stopped}), "");
    Ok(())
}

pub fn run_open(entry: &Entry, backend: bool) -> Result<(), Error> {
    if control::status(&entry.name)?.is_none() {
        start(entry)?;
    }
    let url = match backend {
        true => entry.backend(),
        false => entry.url(),
    };
    browse(&url)?;
    ui::done(&format!("Opened `{url}`"));
    ui::result(json!({"url": url}), "");
    Ok(())
}

/// Opens an address in the browser, with the program in `BROWSER` if there is one.
pub fn browse(url: &str) -> Result<(), Error> {
    let default = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let program = std::env::var("BROWSER")
        .ok()
        .filter(|name| !name.is_empty());
    let program = program.unwrap_or_else(|| default.into());
    let result = Command::new(&program)
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match result {
        Ok(status) if status.success() => Ok(()),
        _ => Err(Error::new(format!("`{program}` does not open a browser."))
            .next(format!("Open {url} yourself."))),
    }
}

pub fn run_logs(entry: &Entry, lines: usize, follow: bool) -> Result<(), Error> {
    let log = control::log(&entry.name, lines)?;
    if ui().json {
        ui::result(json!({"project": entry.name, "log": log}), "");
        return Ok(());
    }
    if log.is_empty() {
        ui::note(&format!("`{}` has no log yet", entry.name));
    }
    for line in log {
        println!("{line}");
    }
    if !follow {
        return Ok(());
    }
    let path = Files::of(&entry.name)?.log();
    let mut position = path.metadata().map_or(0, |data| data.len());
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let length = path.metadata().map_or(0, |data| data.len());
        // A log that became too large starts again
        if length < position {
            position = 0;
        }
        if length > position
            && let Ok(mut file) = std::fs::File::open(&path)
        {
            let mut content = Vec::new();
            let _ = file.seek(SeekFrom::Start(position));
            position += file.read_to_end(&mut content).unwrap_or_default() as u64;
            let mut stdout = std::io::stdout();
            if stdout
                .write_all(&content)
                .and_then(|()| stdout.flush())
                .is_err()
            {
                return Ok(());
            }
        }
    }
}

pub fn run_add(
    directory: &std::path::Path,
    name: Option<&str>,
    port: Option<u16>,
) -> Result<(), Error> {
    let root = typo3_project::project::root(directory).ok_or_else(|| {
        Error::new(format!("{} is no project.", directory.display())).next(
            "A project has a typo3-rust.json, an instance has typo3conf/system/extensions.yaml. `typo3-rust new` creates a project.",
        )
    })?;
    let entry = projects::add(&root, name, port)?;
    ui::done(&format!(
        "`{}` is on the list, port {}",
        entry.name, entry.port
    ));
    ui::next(&format!("`typo3-rust start {}` starts it.", entry.name));
    let status = control::status(&entry.name)?;
    ui::result(describe(&entry, status.as_ref()), "");
    Ok(())
}

pub fn run_remove(entry: &Entry) -> Result<(), Error> {
    let is_running = control::status(&entry.name)?.is_some();
    if is_running {
        let question = format!("`{}` runs. Stop it and take it off the list?", entry.name);
        if !ask::confirm(&question.replace('`', "\""), true)? {
            return Err(Error::new(ask::CANCELLED));
        }
        control::stop(&entry.name)?;
    }
    projects::remove(&entry.name)?;
    ui::done(&format!(
        "`{}` is off the list. Its files stay in {}",
        entry.name,
        entry.directory.display()
    ));
    ui::result(
        json!({"removed": entry.name, "directory": entry.directory}),
        "",
    );
    Ok(())
}
