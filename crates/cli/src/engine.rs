//! A running project, in the terminal or in the background: watches files, updates the instance when
//! the configuration of an extension changes, has the server boot the site again, and rebuilds and
//! restarts the server when Rust code changes. The server itself is `typo3-dev-server`.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use typo3_project::control::{Question, Status};
use typo3_project::event::{Event, Record, State};
use typo3_project::project::{Binary, PROJECT_FILE};
use typo3_project::{Error, Project, update};
use typo3_server::environment::package_directories;

/// How long the files have to be quiet before something happens.
const QUIET: Duration = Duration::from_millis(150);

/// What a changed file needs.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    /// Booting the site again.
    Site,
    /// Updating the instance, then booting the site again.
    Configuration,
    /// Building the server.
    Rust,
    /// Reading the list of extensions again.
    Project,
}

/// The kind of a directory that is watched.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Root {
    Instance,
    Package,
    /// `crates/` of the checkout.
    Crates,
    /// The directory with the project file, without those below it.
    Project,
}

/// What to do for a changed file, by its path below the watched directory.
fn classify(root: Root, path: &Path) -> Option<Change> {
    let parts: Vec<&str> = path.iter().filter_map(|part| part.to_str()).collect();
    let name = *parts.last()?;
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    let ignored = ["target", "node_modules"];
    if parts
        .iter()
        .any(|part| ignored.contains(part) || part.starts_with('.'))
    {
        return None;
    }
    let is_site_file = matches!(
        extension,
        "html"
            | "typoscript"
            | "tsconfig"
            | "yaml"
            | "yml"
            | "xlf"
            | "xml"
            | "json"
            | "txt"
            | "css"
            | "scss"
            | "js"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "ico"
            | "woff"
            | "woff2"
    );
    match root {
        Root::Project => (path == Path::new(PROJECT_FILE)).then_some(Change::Project),
        Root::Instance if path.starts_with("typo3conf/system") => {
            is_site_file.then_some(Change::Configuration)
        }
        Root::Instance => {
            let watched = parts[0] == "typo3conf" || path == Path::new("instance.json");
            (watched && is_site_file).then_some(Change::Site)
        }
        Root::Crates => {
            (parts.get(1) == Some(&"src") || name == "Cargo.toml").then_some(Change::Rust)
        }
        Root::Package => match (parts[0], extension) {
            ("Classes" | "Tests" | "Documentation" | "tests", _) => None,
            ("src" | "Cargo.toml" | "build.rs", _) => Some(Change::Rust),
            ("composer.json" | "ext_tables.sql" | "ext_conf_template.txt", _)
            | ("ext_localconf.yaml", _) => Some(Change::Configuration),
            // Services are registered in Rust
            ("Configuration", _) if name.starts_with("Services.") => None,
            ("Configuration", _)
                if name == "SchedulableCommands.yaml" || parts.get(1) == Some(&"TCA") =>
            {
                Some(Change::Configuration)
            }
            // Without a YAML file it is an error
            ("Configuration" | "ext_localconf.php", "php") => Some(Change::Configuration),
            _ => is_site_file.then_some(Change::Site),
        },
    }
}

/// What the engine waits for.
enum Input {
    File(PathBuf),
    /// The result of a build.
    Built(Result<PathBuf, String>),
    Compiling(Event),
    /// A line of the standard output or of the errors of a server.
    Output(u32, String),
    Problem(u32, String),
    /// A server ended.
    Ended(u32),
    Command(Order),
}

/// What somebody wants from a running project.
pub enum Order {
    Reload,
    Rebuild,
    Stop,
    Pause(Sender<()>),
    Resume,
}

/// The changed files until it was quiet for a moment.
#[derive(Default)]
struct Quiet {
    files: Vec<PathBuf>,
    last: Option<Instant>,
}

impl Quiet {
    fn add(&mut self, file: PathBuf) {
        if !self.files.contains(&file) {
            self.files.push(file);
        }
        self.last = Some(Instant::now());
    }

    /// How long to wait for more files.
    fn remaining(&self, quiet: Duration) -> Duration {
        match self.last {
            Some(last) => quiet.saturating_sub(last.elapsed()),
            None => Duration::from_secs(3600),
        }
    }

    fn take(&mut self, quiet: Duration) -> Vec<PathBuf> {
        match self.last {
            Some(last) if last.elapsed() >= quiet => {
                self.last = None;
                std::mem::take(&mut self.files)
            }
            _ => Vec::new(),
        }
    }
}

/// How many events are kept for those who begin to listen.
const HISTORY: usize = 500;

/// What a running project tells others.
#[derive(Clone)]
pub struct Hub(Arc<Mutex<Shared>>);

struct Shared {
    history: VecDeque<Record>,
    listeners: Vec<Sender<Record>>,
    status: Status,
}

impl Hub {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit(&self, event: Event) {
        let record = Record::now(event);
        let mut shared = self.lock();
        match &record.event {
            Event::State { state } => shared.status.state = *state,
            Event::Request { status, .. } => {
                shared.status.requests += 1;
                shared.status.errors += u64::from(*status >= 500);
            }
            _ => {}
        }
        let is_kept = !matches!(record.event, Event::State { .. } | Event::Compiling { .. });
        if is_kept {
            if shared.history.len() == HISTORY {
                shared.history.pop_front();
            }
            shared.history.push_back(record.clone());
        }
        shared
            .listeners
            .retain(|listener| listener.send(record.clone()).is_ok());
    }

    pub fn status(&self) -> Status {
        self.lock().status.clone()
    }

    /// The events so far, the present state and then all that follow.
    pub fn listen(&self) -> Receiver<Record> {
        let (sender, receiver) = mpsc::channel();
        let mut shared = self.lock();
        let state = shared.status.state;
        for record in shared.history.iter().cloned() {
            let _ = sender.send(record);
        }
        let _ = sender.send(Record::now(Event::State { state }));
        shared.listeners.push(sender);
        receiver
    }

    fn close(&self) {
        self.lock().listeners.clear();
    }
}

/// The directories to watch.
fn roots(project: &Project, has_crates: bool) -> Vec<(Root, PathBuf)> {
    let mut roots = vec![(Root::Instance, project.instance.clone())];
    if has_crates {
        roots.push((Root::Crates, project.repository.join("crates")));
    }
    let packages = project.packages.iter();
    let mut directories: Vec<PathBuf> = packages.map(|package| package.directory.clone()).collect();
    for directory in package_directories(&project.config()).unwrap_or_default() {
        let directory = directory.canonicalize().unwrap_or(directory);
        if !directories.contains(&directory) {
            directories.push(directory);
        }
    }
    roots.extend(directories.into_iter().map(|path| (Root::Package, path)));
    if project.directory.join(PROJECT_FILE).is_file() {
        roots.push((Root::Project, project.directory.clone()));
    }
    roots
}

/// The hidden command that runs the development server of the tool itself, for projects without
/// Rust code.
pub const SERVER: &str = "__server";

/// A program that serves the project.
#[derive(Debug, Clone, PartialEq)]
struct Program {
    path: PathBuf,
    is_tool: bool,
    built: Option<SystemTime>,
}

impl Program {
    fn new(path: PathBuf, is_tool: bool) -> Self {
        let built = path.metadata().and_then(|data| data.modified()).ok();
        Self {
            path,
            is_tool,
            built,
        }
    }
}

/// The running server. It ends when its standard input closes, also if this process is killed.
struct Server {
    process: Child,
    program: Program,
    /// Lines of its errors until it answers, which say why it does not.
    problems: Option<Vec<String>>,
}

impl Server {
    fn start(
        project: &Project,
        program: Program,
        port: u16,
        number: u32,
        inputs: &Sender<Input>,
    ) -> Result<Self, String> {
        let failed = |error: std::io::Error| format!("{}: {error}", program.path.display());
        let mut command = Command::new(&program.path);
        if program.is_tool {
            command.arg(SERVER);
        }
        let mut process = command
            .arg("--instance")
            .arg(&project.instance)
            .arg("--repository")
            .arg(&project.repository)
            .arg("--extensions")
            .arg(project.extensions())
            .args(["--listen", &format!("127.0.0.1:{port}")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        let (output, errors) = (process.stdout.take(), process.stderr.take());
        let sender = inputs.clone();
        let errors = std::thread::spawn(move || {
            for line in lines(errors) {
                let _ = sender.send(Input::Problem(number, line));
            }
        });
        let sender = inputs.clone();
        std::thread::spawn(move || {
            for line in lines(output) {
                let _ = sender.send(Input::Output(number, line));
            }
            let _ = errors.join();
            let _ = sender.send(Input::Ended(number));
        });
        Ok(Self {
            process,
            program,
            problems: Some(Vec::new()),
        })
    }

    fn send(&mut self, line: &str) {
        if let Some(stdin) = &mut self.process.stdin {
            let _ = writeln!(stdin, "{line}");
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// The lines of an output, also if they are no UTF-8.
fn lines(output: Option<impl std::io::Read>) -> impl Iterator<Item = String> {
    let output = output.map(BufReader::new);
    output
        .into_iter()
        .flat_map(|output| output.split(b'\n').map_while(Result::ok))
        .map(|line| String::from_utf8_lossy(&line).trim_end().to_string())
}

pub struct Engine {
    project: Project,
    port: u16,
    /// Builds and follows the crates of the checkout, also without Rust code in the project.
    with_crates: bool,
    hub: Hub,
    sender: Sender<Input>,
    inputs: Receiver<Input>,
    watcher: RecommendedWatcher,
    roots: Vec<(Root, PathBuf)>,
    server: Option<Server>,
    /// The number of the last server.
    number: u32,
    program: Option<Program>,
    building: Option<Instant>,
    /// Rust code changed during the build.
    outdated: bool,
    paused: bool,
    /// What the pages show: a failed build, an instance that cannot be updated.
    failed: Option<String>,
    outdated_instance: Option<String>,
}

/// Sends commands to a running engine.
#[derive(Clone)]
pub struct Remote(Sender<Input>);

impl Remote {
    pub fn send(&self, command: Order) {
        let _ = self.0.send(Input::Command(command));
    }
}

impl Engine {
    pub fn new(
        project: Project,
        port: u16,
        with_crates: bool,
        is_dev: bool,
    ) -> Result<Self, Error> {
        let (sender, inputs) = mpsc::channel();
        let files = sender.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            if !matches!(event.kind, EventKind::Access(_)) {
                for path in event.paths {
                    let _ = files.send(Input::File(path));
                }
            }
        })
        .map_err(|error| error.to_string())?;
        let status = Status {
            state: State::Starting,
            is_dev,
            started: Record::now(Event::State {
                state: State::Starting,
            })
            .time,
            port,
            requests: 0,
            errors: 0,
            process: std::process::id(),
        };
        Ok(Self {
            project,
            port,
            with_crates,
            hub: Hub(Arc::new(Mutex::new(Shared {
                history: VecDeque::new(),
                listeners: Vec::new(),
                status,
            }))),
            sender,
            inputs,
            watcher,
            roots: Vec::new(),
            server: None,
            number: 0,
            program: None,
            building: None,
            outdated: false,
            paused: false,
            failed: None,
            outdated_instance: None,
        })
    }

    pub fn hub(&self) -> Hub {
        self.hub.clone()
    }

    pub fn remote(&self) -> Remote {
        Remote(self.sender.clone())
    }

    /// Runs until somebody stops the project.
    pub fn run(mut self) -> Result<(), Error> {
        self.update();
        self.watch()?;
        self.build();
        let mut quiet = Quiet::default();
        loop {
            match self.inputs.recv_timeout(quiet.remaining(QUIET)) {
                Ok(Input::File(file)) => quiet.add(file),
                Ok(Input::Command(Order::Stop)) => break,
                Ok(input) => self.handle(input),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let files = quiet.take(QUIET);
            if !files.is_empty() && !self.paused {
                self.changed(&files)?;
            }
        }
        self.server = None;
        self.hub.close();
        Ok(())
    }

    fn handle(&mut self, input: Input) {
        match input {
            Input::Built(result) => self.built(result),
            Input::Compiling(event) => self.hub.emit(event),
            Input::Output(number, line) if number == self.number => self.output(&line),
            Input::Problem(number, line) if number == self.number => {
                let problems = self
                    .server
                    .as_mut()
                    .and_then(|server| server.problems.as_mut());
                match problems {
                    Some(problems) => problems.push(line),
                    None => self.hub.emit(Event::Note { text: line }),
                }
            }
            Input::Ended(number) if number == self.number => self.ended(),
            Input::Command(Order::Reload) if !self.paused => {
                self.update();
                self.reload();
            }
            Input::Command(Order::Rebuild) if !self.paused => self.build(),
            Input::Command(Order::Pause(done)) => {
                self.paused = true;
                self.server = None;
                self.state(State::Starting);
                let _ = done.send(());
            }
            Input::Command(Order::Resume) => {
                self.paused = false;
                self.update();
                match self.program.clone() {
                    Some(program) => self.serve(program),
                    None => self.build(),
                }
            }
            _ => {}
        }
    }

    fn state(&self, state: State) {
        if self.hub.status().state != state {
            self.hub.emit(Event::State { state });
        }
    }

    fn output(&mut self, line: &str) {
        let Some((_, event)) = line.split_once('\u{1e}') else {
            // What an extension prints
            return self.hub.emit(Event::Note { text: line.into() });
        };
        let Ok(event) = serde_json::from_str(event) else {
            return;
        };
        if matches!(event, Event::State { .. }) {
            let problems = self
                .server
                .as_mut()
                .and_then(|server| server.problems.take());
            for text in problems.into_iter().flatten() {
                self.hub.emit(Event::Note { text });
            }
        }
        self.hub.emit(event);
    }

    /// The server ended by itself. The next change starts it again.
    fn ended(&mut self) {
        let Some(server) = self.server.take() else {
            return;
        };
        let problems = server.problems.clone().unwrap_or_default().join("\n");
        let message = match problems.is_empty() {
            true => "The server ended without a message.".into(),
            false => problems,
        };
        self.hub.emit(Event::Failed { message });
        self.state(State::Failed);
    }

    /// Whether the server has to be built. The one of the tool is enough without Rust code.
    fn has_code(&self) -> bool {
        self.with_crates || self.project.has_code()
    }

    fn build(&mut self) {
        if !self.has_code() {
            return match std::env::current_exe() {
                Ok(tool) => self.serve(Program::new(tool, true)),
                Err(error) => self.hub.emit(Event::Failed {
                    message: error.to_string(),
                }),
            };
        }
        if self.building.is_some() {
            self.outdated = true;
            return;
        }
        self.building = Some(Instant::now());
        self.outdated = false;
        if self.server.is_none() {
            self.state(State::Building);
        }
        let sender = self.sender.clone();
        let project = self.project.clone();
        std::thread::spawn(move || {
            let result = project.build(Binary::Dev, false, &|event| {
                let _ = sender.send(Input::Compiling(event));
            });
            if let Ok(binary) = &result {
                // macOS checks a new binary at its first start; the old server answers meanwhile
                let _ = Command::new(binary).arg("--help").output();
            }
            let _ = sender.send(Input::Built(result));
        });
    }

    fn built(&mut self, result: Result<PathBuf, String>) {
        let millis = self
            .building
            .take()
            .map(|start| start.elapsed().as_millis() as u64);
        if self.outdated {
            return self.build();
        }
        self.failed = None;
        match result {
            Ok(binary) => {
                let millis = millis.unwrap_or_default();
                self.hub.emit(Event::Built { millis });
                let program = Program::new(binary, false);
                let current = self.server.as_ref().map(|server| &server.program);
                if current != Some(&program) {
                    self.serve(program);
                }
            }
            Err(output) => {
                self.hub.emit(Event::BuildFailed { output });
                self.failed = Some(
                    "The Rust code does not compile, see the terminal. This page comes from the last version that did.".into(),
                );
                if self.server.is_none() {
                    self.state(State::Failed);
                }
            }
        }
        self.show_messages();
    }

    /// Replaces the server.
    fn serve(&mut self, program: Program) {
        self.program = Some(program.clone());
        if self.paused {
            return;
        }
        // The old one has to release the port first
        self.server = None;
        self.number += 1;
        self.state(State::Starting);
        match Server::start(&self.project, program, self.port, self.number, &self.sender) {
            Ok(server) => self.server = Some(server),
            Err(message) => {
                self.hub.emit(Event::Failed { message });
                self.state(State::Failed);
            }
        }
        self.show_messages();
    }

    fn show_messages(&mut self) {
        let messages: Vec<&str> = [&self.failed, &self.outdated_instance]
            .into_iter()
            .filter_map(|message| message.as_deref())
            .collect();
        // One line for the server
        let line = format!("message {}", messages.join(" ").replace('\n', " "));
        if let Some(server) = &mut self.server {
            server.send(&line);
        }
    }

    /// Updates the instance. The error is shown until it succeeds.
    fn update(&mut self) -> bool {
        let notes = |text: &str| self.hub.emit(Event::Note { text: text.into() });
        // A new one needs a password somebody can read
        let result = self
            .project
            .check_exists()
            .and_then(|()| update::update(&self.project, &notes));
        self.outdated_instance = result.err().map(|error| {
            self.hub.emit(Event::Failed {
                message: error.to_string(),
            });
            format!("{error} This page shows the old state.")
        });
        self.outdated_instance.is_none()
    }

    /// Has the server boot the site again. One that ended because the site did not boot is
    /// started again.
    fn reload(&mut self) {
        match (&mut self.server, self.program.clone()) {
            (Some(server), _) if server.problems.is_none() => server.send("reload"),
            (_, Some(program)) => self.serve(program),
            (_, None) => {}
        }
    }

    /// Watches the directories of the project as it is now.
    fn watch(&mut self) -> Result<(), Error> {
        let roots = roots(&self.project, self.has_code());
        for (root, directory) in &roots {
            if self.roots.contains(&(*root, directory.clone())) {
                continue;
            }
            let mode = match root {
                Root::Project => RecursiveMode::NonRecursive,
                _ => RecursiveMode::Recursive,
            };
            self.watcher
                .watch(directory, mode)
                .map_err(|error| format!("{}: {error}", directory.display()))?;
        }
        self.roots = roots;
        Ok(())
    }

    fn changed(&mut self, files: &[PathBuf]) -> Result<(), Error> {
        let mut changes: Vec<(Change, &PathBuf)> = Vec::new();
        for file in files {
            let change = self
                .roots
                .iter()
                .find_map(|(root, directory)| classify(*root, file.strip_prefix(directory).ok()?));
            changes.extend(change.map(|change| (change, file)));
        }
        let find = |change| changes.iter().find(|(kind, _)| *kind == change);
        for change in [Change::Project, Change::Configuration, Change::Site] {
            if let Some((_, file)) = find(change) {
                self.show_change(file, false);
            }
        }
        let is_other_project = find(Change::Project).is_some();
        if is_other_project {
            match Project::open(&self.project.directory, self.project.repository.clone()) {
                Ok(project) => self.project = project,
                Err(message) => {
                    self.hub.emit(Event::Failed { message });
                    return Ok(());
                }
            }
        }
        let needs_update = is_other_project || find(Change::Configuration).is_some();
        let is_ready = !needs_update || self.update();
        if is_other_project {
            self.watch()?;
        }
        if let Some((_, file)) = find(Change::Rust) {
            self.show_change(file, true);
        }
        let is_replaced = find(Change::Rust).is_some() || is_other_project;
        if is_replaced {
            self.build();
        }
        // Without Rust code the server is a new one already
        let is_new = is_replaced && !self.has_code();
        if is_ready && !is_new && (needs_update || find(Change::Site).is_some()) {
            self.reload();
        }
        self.show_messages();
        Ok(())
    }

    fn show_change(&self, file: &Path, build: bool) {
        self.hub.emit(Event::Changed {
            file: file.display().to_string(),
            build,
        });
    }
}

/// Answers those who ask on the socket of the project.
pub fn listen(listener: UnixListener, hub: Hub, remote: Remote) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (hub, remote) = (hub.clone(), remote.clone());
            std::thread::spawn(move || {
                let _ = answer(stream, &hub, &remote);
            });
        }
    });
}

fn answer(mut stream: UnixStream, hub: &Hub, remote: &Remote) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let Ok(question) = serde_json::from_str(&line) else {
        return Ok(());
    };
    let command = match question {
        Question::Events => {
            for record in hub.listen() {
                let record = serde_json::to_string(&record)?;
                writeln!(stream, "{record}")?;
            }
            return Ok(());
        }
        Question::Pause => {
            let (done, wait) = mpsc::channel();
            remote.send(Order::Pause(done));
            let _ = wait.recv();
            None
        }
        Question::Status => None,
        Question::Reload => Some(Order::Reload),
        Question::Rebuild => Some(Order::Rebuild),
        Question::Stop => Some(Order::Stop),
    };
    writeln!(stream, "{}", serde_json::to_string(&hub.status())?)?;
    if let Some(command) = command {
        remote.send(command);
    }
    if question == Question::Pause {
        // Until the other side closes the connection, or is gone
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
        remote.send(Order::Resume);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_by_what_they_need() {
        use Change::{Configuration, Rust, Site};
        let cases = [
            (
                Root::Package,
                "Resources/Private/Templates/Item/List.html",
                Some(Site),
            ),
            (
                Root::Package,
                "Resources/Private/Language/locallang.xlf",
                Some(Site),
            ),
            (Root::Package, "Resources/Public/Css/site.css", Some(Site)),
            (Root::Package, "Resources/Public/Scss/_a.scss", Some(Site)),
            (
                Root::Package,
                "Resources/Public/JavaScript/site.js",
                Some(Site),
            ),
            (
                Root::Package,
                "Configuration/Sets/Site/setup.typoscript",
                Some(Site),
            ),
            (
                Root::Package,
                "Configuration/Sets/Site/config.yaml",
                Some(Site),
            ),
            (Root::Package, "Configuration/page.tsconfig", Some(Site)),
            (
                Root::Package,
                "Configuration/FlexForms/List.xml",
                Some(Site),
            ),
            (
                Root::Package,
                "Configuration/TCA/tx_a.yaml",
                Some(Configuration),
            ),
            (
                Root::Package,
                "Configuration/TCA/Overrides/pages.yaml",
                Some(Configuration),
            ),
            (
                Root::Package,
                "Configuration/TCA/tx_a.php",
                Some(Configuration),
            ),
            (
                Root::Package,
                "Configuration/Icons.php",
                Some(Configuration),
            ),
            (Root::Package, "Configuration/Icons.yaml", Some(Site)),
            (Root::Package, "Configuration/Services.yaml", None),
            (Root::Package, "Configuration/Services.php", None),
            (Root::Package, "ext_localconf.yaml", Some(Configuration)),
            (Root::Package, "ext_localconf.php", Some(Configuration)),
            (Root::Package, "ext_conf_template.txt", Some(Configuration)),
            (Root::Package, "ext_tables.sql", Some(Configuration)),
            (Root::Package, "composer.json", Some(Configuration)),
            (Root::Package, "src/lib.rs", Some(Rust)),
            (Root::Package, "Cargo.toml", Some(Rust)),
            (Root::Package, "tests/plugin.rs", None),
            (Root::Package, "Classes/Controller/ItemController.php", None),
            (Root::Package, "target/debug/site.css", None),
            (Root::Package, "Resources/Private/.List.html.swp", None),
            (Root::Package, "Resources/Private/List.html~", None),
            (Root::Package, "node_modules/a/a.css", None),
            (Root::Instance, "instance.json", Some(Site)),
            (
                Root::Instance,
                "typo3conf/sites/main/config.yaml",
                Some(Site),
            ),
            (
                Root::Instance,
                "typo3conf/sites/main/setup.typoscript",
                Some(Site),
            ),
            (
                Root::Instance,
                "typo3conf/system/settings.yaml",
                Some(Configuration),
            ),
            (Root::Instance, "typo3conf/system/extensions.yaml.new", None),
            (Root::Instance, "database.sqlite.20260101-000000", None),
            (Root::Instance, "typo3temp/assets/a.css", None),
            (Root::Instance, "fileadmin/_processed_/a.png", None),
            (Root::Instance, "fileadmin/a.png", None),
            (Root::Instance, "database.sqlite", None),
            (Root::Instance, "database.sqlite-journal", None),
            (Root::Crates, "frontend/src/lib.rs", Some(Rust)),
            (Root::Crates, "frontend/src/debugger.css", Some(Rust)),
            (Root::Crates, "frontend/tests/fixtures/a.json", None),
            (Root::Project, "typo3-rust.json", Some(Change::Project)),
            (Root::Project, "package.json", None),
        ];
        for (root, path, expected) in cases {
            assert_eq!(classify(root, Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn changes_shortly_after_each_other_are_one() {
        let wait = Duration::from_millis(200);
        let mut quiet = Quiet::default();
        for name in ["a", "b", "a", "c"] {
            quiet.add(name.into());
            std::thread::sleep(Duration::from_millis(20));
            assert!(quiet.take(wait).is_empty());
        }
        assert!(quiet.remaining(wait) < wait);
        std::thread::sleep(wait);
        assert_eq!(quiet.take(wait), ["a", "b", "c"].map(PathBuf::from));
        assert!(quiet.take(wait).is_empty());
    }
}
