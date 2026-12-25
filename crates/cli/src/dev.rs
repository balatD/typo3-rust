//! `typo3-rust dev`: watches files, updates the instance when the configuration of an extension
//! changes, has the server boot the site again, and rebuilds and restarts the server when Rust code
//! changes. The server itself is `typo3-dev-server`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};

use notify::{EventKind, RecursiveMode, Watcher};
use typo3_server::environment::package_directories;

use typo3_project::project::{Binary, Project};
use typo3_project::{Error, update};

use crate::{command, ui};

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
fn roots(project: &Project) -> Vec<(Root, PathBuf)> {
    let mut roots = vec![
        (Root::Instance, project.instance.clone()),
        (Root::Crates, project.repository.join("crates")),
    ];
    let packages = project.packages.iter();
    let mut directories: Vec<PathBuf> = packages.map(|package| package.directory.clone()).collect();
    for directory in package_directories(&project.config()).unwrap_or_default() {
        let directory = directory.canonicalize().unwrap_or(directory);
        if !directories.contains(&directory) {
            directories.push(directory);
        }
    }
    roots.extend(directories.into_iter().map(|path| (Root::Package, path)));
    roots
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
    /// What the pages show: a failed build, an instance that cannot be updated.
    failed: Option<String>,
    outdated_instance: Option<String>,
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
        let messages: Vec<&str> = [&self.failed, &self.outdated_instance]
            .into_iter()
            .filter_map(|message| message.as_deref())
            .collect();
        let line = format!("message {}", messages.join(" "));
        if let Some(server) = &mut self.server {
            server.send(&line);
        }
    }

    /// Creates or updates the instance. The error is shown until it succeeds.
    fn update(&mut self) -> bool {
        self.outdated_instance = update::update(self.project, &ui::note).err().map(|error| {
            ui::error(&error);
            format!("{error} This page shows the old state.")
        });
        self.outdated_instance.is_none()
    }

    /// Has the server boot the site again. One that ended because the site did not boot is
    /// started again.
    fn reload(&mut self) {
        let Some(server) = &mut self.server else {
            return;
        };
        if matches!(server.process.try_wait(), Ok(None)) {
            server.send("reload");
            return;
        }
        let binary = server.binary.clone();
        self.server = None;
        match Server::start(self.project, binary, self.port) {
            Ok(server) => self.server = Some(server),
            Err(error) => eprintln!("{error}"),
        }
    }

    fn changed(&mut self, files: &[(Change, PathBuf)]) {
        let find = |change| files.iter().find(|(kind, _)| *kind == change);
        for change in [Change::Configuration, Change::Site] {
            if let Some((_, file)) = find(change) {
                eprintln!("{} changed", file.display());
            }
        }
        let is_ready = find(Change::Configuration).is_none() || self.update();
        if let Some((_, file)) = find(Change::Rust) {
            eprintln!("{} changed, building ...", file.display());
            self.build();
        }
        if is_ready && (find(Change::Configuration).is_some() || find(Change::Site).is_some()) {
            self.reload();
        }
        self.show_messages();
    }
}

pub fn run(project: &Project, port: u16) -> Result<(), Error> {
    typo3_project::port::require_free(port, "typo3-rust dev")?;
    if !project.has_instance() {
        command::update(project)?;
    }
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
    let mut dev = Dev {
        project,
        port,
        sender,
        server: None,
        building: false,
        outdated: false,
        failed: None,
        outdated_instance: None,
    };
    dev.update();
    let roots = roots(project);
    for (_, directory) in &roots {
        watcher
            .watch(directory, RecursiveMode::Recursive)
            .map_err(|error| format!("{}: {error}", directory.display()))?;
    }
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
