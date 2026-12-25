//! Running projects: each one listens on a socket in `run/<project>/` in the directory of the tool.
//! It is asked and stopped there, never by the number of its process, which may belong to another
//! program by now. The lock next to it is free as soon as the process ends, however that happens.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::event::{Event, Record, State};
use crate::files::failed;
use crate::project::hash;
use crate::projects::{Entry, private_directory, private_file};
use crate::{Error, home, port};

/// How long a running project may take for an answer.
const PATIENCE: Duration = Duration::from_secs(3);

/// The longest path a socket can have on macOS and Linux, with some distance.
const SOCKET_PATH: usize = 100;

/// What a running project is asked.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Question {
    Status,
    /// Boots the site again.
    Reload,
    /// Builds the Rust code and starts the server again.
    Rebuild,
    Stop,
    /// Ends the server until the connection is closed.
    Pause,
    /// The last events, then all that follow.
    Events,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub state: State,
    /// Runs in the terminal of `typo3-rust dev`, not in the background.
    pub is_dev: bool,
    /// Seconds since 1970.
    pub started: i64,
    pub port: u16,
    pub requests: u64,
    /// Requests that failed with a status from 500.
    pub errors: u64,
    pub process: u32,
}

/// The files of a project in `run/`.
pub struct Files {
    directory: PathBuf,
}

impl Files {
    pub fn of(name: &str) -> Result<Self, Error> {
        let home = home()?;
        private_directory(&home)?;
        let directory = home.join("run").join(name);
        private_directory(&directory)?;
        Ok(Self { directory })
    }

    pub fn log(&self) -> PathBuf {
        self.directory.join("log")
    }

    fn lock(&self) -> PathBuf {
        self.directory.join("lock")
    }

    /// The socket, in a short directory if the path would be too long for one.
    fn socket(&self) -> Result<PathBuf, Error> {
        let path = self.directory.join("socket");
        if path.as_os_str().len() <= SOCKET_PATH {
            return Ok(path);
        }
        let owner = self.directory.metadata().map_err(failed(&path))?.uid();
        let short = Path::new("/tmp").join(format!("typo3-rust-{owner}"));
        match std::fs::create_dir(&short) {
            Ok(()) => std::fs::set_permissions(&short, std::fs::Permissions::from_mode(0o700))
                .map_err(failed(&short))?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(failed(&short)(error).into()),
        }
        // Everybody can write to /tmp
        let data = short.symlink_metadata().map_err(failed(&short))?;
        if !data.is_dir() || data.uid() != owner || data.permissions().mode() & 0o077 != 0 {
            return Err(
                Error::new(format!("{} does not belong to you alone.", short.display()))
                    .next("Set TYPO3_RUST_HOME to a directory with a shorter path."),
            );
        }
        Ok(short.join(&hash(&path)[..16]))
    }

    fn connect(&self) -> Result<Option<UnixStream>, Error> {
        Ok(UnixStream::connect(self.socket()?).ok())
    }

    /// Whether a process has the lock. It is free after a crash and a restart of the machine.
    fn is_locked(&self) -> Result<bool, Error> {
        let path = self.lock();
        let lock = private_file(&path)?;
        Ok(lock.try_lock_shared().is_err())
    }
}

/// The place of a running project, given back when it is dropped.
pub struct Place {
    socket: PathBuf,
    pub listener: UnixListener,
    _lock: File,
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// Takes the place of the running project, `None` if there is one.
pub fn take_place(name: &str) -> Result<Option<Place>, Error> {
    let files = Files::of(name)?;
    let path = files.lock();
    let lock = private_file(&path)?;
    // `is_locked()` of another command has it for a moment
    let deadline = Instant::now() + Duration::from_millis(500);
    while lock.try_lock().is_err() {
        if files.connect()?.is_some() || Instant::now() > deadline {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let socket = files.socket()?;
    // What a crash left
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).map_err(failed(&socket))?;
    Ok(Some(Place {
        socket,
        listener,
        _lock: lock,
    }))
}

/// Asks a running project; `None` if there is none.
fn ask(name: &str, question: Question) -> Result<Option<BufReader<UnixStream>>, Error> {
    let files = Files::of(name)?;
    let Some(mut stream) = files.connect()? else {
        return Ok(None);
    };
    let question = serde_json::to_string(&question).unwrap_or_default();
    let asked = stream
        .set_read_timeout(Some(PATIENCE))
        .and_then(|()| writeln!(stream, "{question}"));
    Ok(asked.is_ok().then(|| BufReader::new(stream)))
}

/// Asks for something with an answer of one line.
fn answer(name: &str, question: Question) -> Result<Option<Status>, Error> {
    let Some(mut reader) = ask(name, question)? else {
        return match Files::of(name)?.is_locked()? {
            // It has just taken its place or is about to leave it
            true => Ok(Some(starting())),
            false => Ok(None),
        };
    };
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return Err(Error::new(format!("The project `{name}` does not answer."))
            .next("Look for a hanging process `typo3-rust` and end it."));
    }
    Ok(serde_json::from_str(&line).ok())
}

fn starting() -> Status {
    Status {
        state: State::Starting,
        is_dev: false,
        started: 0,
        port: 0,
        requests: 0,
        errors: 0,
        process: 0,
    }
}

/// The state of a project, `None` if it does not run.
pub fn status(name: &str) -> Result<Option<Status>, Error> {
    answer(name, Question::Status)
}

/// Has a running project boot the site again, or build its Rust code. False if it does not run.
pub fn reload(name: &str, build: bool) -> Result<bool, Error> {
    let question = match build {
        true => Question::Rebuild,
        false => Question::Reload,
    };
    Ok(answer(name, question)?.is_some())
}

/// A running project without its server, which comes back when this is dropped.
pub struct Paused {
    _connection: BufReader<UnixStream>,
}

/// Ends the server of a running project, so that its files can be replaced; `None` if it does not
/// run.
pub fn pause(name: &str) -> Result<Option<Paused>, Error> {
    let Some(mut reader) = ask(name, Question::Pause)? else {
        return Ok(None);
    };
    let _ = reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(15)));
    let mut line = String::new();
    if !matches!(reader.read_line(&mut line), Ok(length) if length > 0) {
        return Err(
            Error::new(format!("The project `{name}` does not answer.")).next(format!(
                "Stop it with `typo3-rust stop {name}` and try again."
            )),
        );
    }
    Ok(Some(Paused {
        _connection: reader,
    }))
}

/// Stops a project and waits until it is gone. False if it did not run.
pub fn stop(name: &str) -> Result<bool, Error> {
    let files = Files::of(name)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut has_run = false;
    while files.is_locked()? {
        if !has_run || files.connect()?.is_some() {
            answer(name, Question::Stop)?;
        }
        has_run = true;
        if Instant::now() > deadline {
            return Err(Error::new(format!("The project `{name}` does not end."))
                .next("Look for a hanging process `typo3-rust` and end it."));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(has_run)
}

/// The events of a running project: the last ones, then those that follow, until it ends. `None`
/// in between says that nothing happened for a moment.
pub struct Events {
    reader: BufReader<UnixStream>,
    line: Vec<u8>,
}

impl Iterator for Events {
    type Item = Option<Record>;

    fn next(&mut self) -> Option<Self::Item> {
        use std::io::ErrorKind::{TimedOut, WouldBlock};
        loop {
            match self.reader.read_until(b'\n', &mut self.line) {
                Ok(0) => return None,
                Ok(_) => {
                    let record = serde_json::from_slice(&self.line).ok();
                    self.line.clear();
                    if record.is_some() {
                        return Some(record);
                    }
                }
                // What was read so far stays in the line
                Err(error) if matches!(error.kind(), TimedOut | WouldBlock) => return Some(None),
                Err(_) => return None,
            }
        }
    }
}

/// Follows a running project; `None` if it does not run.
pub fn events(name: &str) -> Result<Option<Events>, Error> {
    let Some(reader) = ask(name, Question::Events)? else {
        return Ok(None);
    };
    let _ = reader
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(100)));
    Ok(Some(Events {
        reader,
        line: Vec::new(),
    }))
}

/// The hidden command of the tool that runs a project in the background.
pub const RUN: &str = "__run";

/// Starts a project in the background with the tool this process is, and waits until its server
/// answers. `progress` gets what happens meanwhile. The instance has to be up to date. False if it
/// ran already.
pub fn start(entry: &Entry, progress: &dyn Fn(&Event)) -> Result<bool, Error> {
    entry.require()?;
    // One after another: looking whether the port is free takes it for a moment
    let path = Files::of(&entry.name)?.directory.join("start.lock");
    let lock = private_file(&path)?;
    lock.lock().map_err(failed(&path))?;
    let is_running = status(&entry.name)?.is_some();
    if !is_running {
        port::require_free(entry.port, &format!("typo3-rust start {}", entry.name))?;
        spawn(entry)?;
    }
    let events = first_events(&entry.name);
    drop(lock);
    let result = events.and_then(|events| wait_until_running(&entry.name, events, progress));
    if result.is_err() && !is_running {
        stop(&entry.name)?;
    }
    result.map(|()| !is_running)
}

fn spawn(entry: &Entry) -> Result<(), Error> {
    let files = Files::of(&entry.name)?;
    let log = private_file(&files.log())?;
    let errors = log.try_clone().map_err(failed(&files.log()))?;
    let tool = std::env::current_exe().map_err(|error| Error::new(error.to_string()))?;
    Command::new(&tool)
        .args([RUN, &entry.name])
        .current_dir(&entry.directory)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(errors)
        // Ctrl+C in this terminal is not for it
        .process_group(0)
        .spawn()
        .map_err(failed(&tool))?;
    Ok(())
}

fn see_log(name: &str) -> String {
    format!("`typo3-rust logs {name}` shows more.")
}

/// Waits until a project that was just started answers.
fn first_events(name: &str) -> Result<Events, Error> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(events) = events(name)? {
            return Ok(events);
        }
        if Instant::now() > deadline {
            let message = format!("The project `{name}` does not start.");
            return Err(Error::new(message).next(see_log(name)));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_until_running(name: &str, events: Events, progress: &dyn Fn(&Event)) -> Result<(), Error> {
    let mut reason = None;
    for record in events.flatten() {
        match &record.event {
            Event::State {
                state: State::Running,
            } => return Ok(()),
            Event::State {
                state: State::Failed,
            } => break,
            Event::Failed { message } => reason = Some(message.clone()),
            Event::BuildFailed { output } => {
                reason = Some(format!("The Rust code does not compile.\n{output}"));
            }
            event => progress(event),
        }
    }
    let reason = reason.unwrap_or_else(|| format!("The project `{name}` ended while it started."));
    Err(Error::new(reason).next(see_log(name)))
}

/// The last lines of the log.
pub fn log(name: &str, lines: usize) -> Result<Vec<String>, Error> {
    let path = Files::of(name)?.log();
    let content = match std::fs::read(&path) {
        Ok(content) => String::from_utf8_lossy(&content).into_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(failed(&path)(error).into()),
    };
    let all: Vec<&str> = content.lines().collect();
    let start = all.len().saturating_sub(lines);
    Ok(all[start..].iter().map(ToString::to_string).collect())
}

/// Locks an instance while it is created, updated, saved or restored, so that two commands at once
/// wait for each other. The lock ends with the returned file.
pub fn lock_instance(instance: &Path) -> Result<File, Error> {
    let home = home()?;
    private_directory(&home)?;
    let directory = home.join("run");
    private_directory(&directory)?;
    let instance = std::path::absolute(instance).map_err(failed(instance))?;
    let path = directory.join(format!("{}.lock", hash(&instance)));
    let lock = private_file(&path)?;
    lock.lock().map_err(failed(&path))?;
    Ok(lock)
}
