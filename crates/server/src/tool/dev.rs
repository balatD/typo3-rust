//! `typo3-rust dev`: watches files, has the server boot the site again, and rebuilds and restarts
//! the server when Rust code changes. The server itself is `typo3-dev-server`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};

use notify::{EventKind, RecursiveMode, Watcher};
use serde_json::Value as Json;

use super::project::{Binary, Project, read};

/// How long the files have to be quiet before something happens.
const QUIET: Duration = Duration::from_millis(150);

/// What a changed file needs.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    /// Booting the site again.
    Site,
    /// PHP, which writes the snapshot.
    Snapshot,
    /// Building the server.
    Rust,
}

/// The kind of a directory that is watched.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Root {
    Instance,
    Package,
    /// `crates/` of the checkout.
    Crates,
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
            ("composer.json", _) | (_, "php" | "sql") => Some(Change::Snapshot),
            ("Configuration", _) if name.starts_with("Services.") => Some(Change::Snapshot),
            _ => is_site_file.then_some(Change::Site),
        },
    }
}

/// The files of an extension only PHP can evaluate.
pub fn files_for_php(directory: &Path) -> Vec<PathBuf> {
    fn collect(root: &Path, directory: &Path, files: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap_or(&path);
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if directory != root || entry.file_name() == "Configuration" {
                    collect(root, &path, files);
                }
            } else if classify(Root::Package, relative) == Some(Change::Snapshot) {
                files.push(path);
            }
        }
    }
    let mut files = Vec::new();
    collect(directory, directory, &mut files);
    files
}

pub fn stale_message(file: &Path) -> String {
    format!(
        "{} is newer than the snapshot. Only PHP can evaluate it: run `typo3-rust snapshot`. Until then the site shows the old state.",
        file.display()
    )
}

enum Event {
    File(PathBuf),
    /// The result of a build.
    Built(Result<PathBuf, String>),
}

/// The first event and all that follow until it is quiet; `None` when there are no more.
fn next_events(events: &Receiver<Event>, quiet: Duration) -> Option<Vec<Event>> {
    let mut batch = vec![events.recv().ok()?];
    loop {
        match events.recv_timeout(quiet) {
            Ok(event) => batch.push(event),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return Some(batch),
        }
    }
}

/// The directories to watch.
fn roots(project: &Project) -> Result<Vec<(Root, PathBuf)>, String> {
    let environment: Json = serde_json::from_str(&read(&project.instance.join("instance.json"))?)
        .map_err(|error| error.to_string())?;
    let mut roots = vec![
        (Root::Instance, project.instance.clone()),
        (Root::Crates, project.repository.join("crates")),
    ];
    for package in &project.packages {
        roots.push((Root::Package, package.directory.clone()));
    }
    for package in environment["packages"].as_array().into_iter().flatten() {
        let path = package["realPath"].as_str().unwrap_or_default();
        if let Some(path) = path.strip_prefix("/repository/") {
            roots.push((Root::Package, project.repository.join(path)));
        }
    }
    Ok(roots)
}

/// The running server. It ends when its standard input closes, also if this process is killed.
struct Server {
    process: Child,
    binary: PathBuf,
    built: Option<SystemTime>,
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|data| data.modified()).ok()
}

impl Server {
    fn start(project: &Project, binary: PathBuf, port: u16) -> Result<Self, String> {
        let process = Command::new(&binary)
            .arg("--instance")
            .arg(&project.instance)
            .arg("--repository")
            .arg(&project.repository)
            .arg("--extensions")
            .arg(project.extensions())
            .args(["--listen", &format!("127.0.0.1:{port}")])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|error| format!("{}: {error}", binary.display()))?;
        Ok(Self {
            process,
            built: modified(&binary),
            binary,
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

struct Dev<'p> {
    project: &'p Project,
    port: u16,
    sender: Sender<Event>,
    server: Option<Server>,
    building: bool,
    /// Rust code changed during the build.
    outdated: bool,
    /// What the pages show: a failed build, a stale snapshot.
    failed: Option<String>,
    stale: Option<String>,
}

impl Dev<'_> {
    fn build(&mut self) {
        if self.building {
            self.outdated = true;
            return;
        }
        self.building = true;
        self.outdated = false;
        let sender = self.sender.clone();
        let project = self.project.clone();
        std::thread::spawn(move || {
            let result = project.build(Binary::Dev, false);
            if let Ok(binary) = &result {
                // macOS checks a new binary at its first start; the old server answers meanwhile
                let _ = Command::new(binary).arg("--help").output();
            }
            let _ = sender.send(Event::Built(result));
        });
    }

    fn built(&mut self, result: Result<PathBuf, String>) {
        self.building = false;
        if self.outdated {
            return self.build();
        }
        self.failed = None;
        match result {
            Ok(binary) => {
                let current = self.server.as_mut().is_some_and(|server| {
                    server.built == modified(&binary)
                        && server.binary == binary
                        && matches!(server.process.try_wait(), Ok(None))
                });
                if !current {
                    // The old one has to release the port first
                    self.server = None;
                    match Server::start(self.project, binary, self.port) {
                        Ok(server) => self.server = Some(server),
                        Err(error) => eprintln!("{error}"),
                    }
                }
            }
            Err(error) => {
                eprintln!("{error}");
                self.failed = Some(
                    "The Rust code does not compile, see the terminal. This page comes from the last version that did.".into(),
                );
            }
        }
        self.show_messages();
    }

    fn show_messages(&mut self) {
        let messages: Vec<&str> = [&self.failed, &self.stale]
            .into_iter()
            .filter_map(|message| message.as_deref())
            .collect();
        let line = format!("message {}", messages.join(" "));
        if let Some(server) = &mut self.server {
            server.send(&line);
        }
    }

    fn changed(&mut self, files: &[(Change, PathBuf)]) {
        let find = |change| files.iter().find(|(kind, _)| *kind == change);
        if let Some((_, file)) = find(Change::Snapshot) {
            let message = stale_message(file);
            eprintln!("{message}");
            self.stale = Some(message);
        }
        if files
            .iter()
            .any(|(_, file)| file.ends_with("instance.json"))
        {
            self.stale = None;
        }
        self.show_messages();
        if let Some((_, file)) = find(Change::Rust) {
            eprintln!("{} changed, building ...", file.display());
            self.build();
        }
        if let (Some((_, file)), Some(server)) = (find(Change::Site), &mut self.server) {
            eprintln!("{} changed", file.display());
            server.send("reload");
        }
    }
}

/// `stale` is the message about a snapshot that is outdated from the start.
pub fn run(project: &Project, port: u16, stale: Option<String>) -> Result<(), String> {
    let (sender, events) = mpsc::channel();
    let files = sender.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        if !matches!(event.kind, EventKind::Access(_)) {
            for path in event.paths {
                let _ = files.send(Event::File(path));
            }
        }
    })
    .map_err(|error| error.to_string())?;
    let roots = roots(project)?;
    for (_, directory) in &roots {
        watcher
            .watch(directory, RecursiveMode::Recursive)
            .map_err(|error| format!("{}: {error}", directory.display()))?;
    }
    let mut dev = Dev {
        project,
        port,
        sender,
        server: None,
        building: false,
        outdated: false,
        failed: None,
        stale,
    };
    dev.build();
    while let Some(batch) = next_events(&events, QUIET) {
        let mut changed = Vec::new();
        for event in batch {
            match event {
                Event::Built(result) => dev.built(result),
                Event::File(file) => {
                    let change = roots.iter().find_map(|(root, directory)| {
                        classify(*root, file.strip_prefix(directory).ok()?)
                    });
                    if let Some(change) = change.map(|change| (change, file))
                        && !changed.contains(&change)
                    {
                        changed.push(change);
                    }
                }
            }
        }
        if !changed.is_empty() {
            dev.changed(&changed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_by_what_they_need() {
        use Change::{Rust, Site, Snapshot};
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
            (Root::Package, "Configuration/TCA/tx_a.php", Some(Snapshot)),
            (Root::Package, "Configuration/Services.yaml", Some(Snapshot)),
            (Root::Package, "ext_localconf.php", Some(Snapshot)),
            (Root::Package, "ext_tables.sql", Some(Snapshot)),
            (Root::Package, "composer.json", Some(Snapshot)),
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
            (Root::Instance, "typo3temp/assets/a.css", None),
            (Root::Instance, "fileadmin/_processed_/a.png", None),
            (Root::Instance, "fileadmin/a.png", None),
            (Root::Instance, "database.sqlite", None),
            (Root::Instance, "database.sqlite-journal", None),
            (Root::Crates, "frontend/src/lib.rs", Some(Rust)),
            (Root::Crates, "frontend/src/debugger.css", Some(Rust)),
            (Root::Crates, "frontend/tests/fixtures/a.json", None),
        ];
        for (root, path, expected) in cases {
            assert_eq!(classify(root, Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn changes_shortly_after_each_other_are_one() {
        let (sender, events) = mpsc::channel();
        std::thread::spawn(move || {
            for (name, pause) in [("a", 20), ("b", 20), ("c", 600), ("d", 0)] {
                sender.send(Event::File(name.into())).unwrap();
                std::thread::sleep(Duration::from_millis(pause));
            }
        });
        let sizes: Vec<usize> =
            std::iter::from_fn(|| next_events(&events, Duration::from_millis(200)))
                .map(|batch| batch.len())
                .collect();
        assert_eq!(sizes, [3, 1]);
    }
}
