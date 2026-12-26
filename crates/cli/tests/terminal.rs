//! The interactive parts in a pseudo terminal: what somebody types and sees.

#[path = "../../server/tests/support/mod.rs"]
mod support;

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use support::{get, try_get};
use tempfile::TempDir;

const TOOL: &str = env!("CARGO_BIN_EXE_typo3-rust");
const DOWN: &str = "\x1b[B";
const RIGHT: &str = "\x1b[C";

fn cells(count: u16) -> std::num::NonZero<u16> {
    std::num::NonZero::new(count).unwrap()
}

struct Home {
    root: TempDir,
}

impl Home {
    fn new() -> Self {
        Self {
            root: TempDir::new().unwrap(),
        }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().canonicalize().unwrap().join(path)
    }

    fn run(&self, directory: &str, arguments: &[&str]) {
        let output = Command::new(TOOL)
            .args(arguments)
            .current_dir(self.path(directory))
            .env("TYPO3_RUST_HOME", self.path("home"))
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success(), "{arguments:?}: {output:?}");
    }

    fn terminal(&self, directory: &str, arguments: &[&str]) -> Terminal {
        self.terminal_with(directory, arguments, &[])
    }

    fn terminal_with(
        &self,
        directory: &str,
        arguments: &[&str],
        environment: &[(&str, &str)],
    ) -> Terminal {
        let size = PtySize {
            rows: 40,
            cols: 100,
            ..PtySize::default()
        };
        let pair = native_pty_system().openpty(size).unwrap();
        let mut command = CommandBuilder::new(TOOL);
        command.args(arguments);
        command.cwd(self.path(directory));
        command.env("TYPO3_RUST_HOME", self.path("home"));
        command.env("BROWSER", self.path("browser"));
        command.env("TERM", "xterm-256color");
        command.env_remove("NO_COLOR");
        for (name, value) in environment {
            command.env(name, value);
        }
        let child = pair.slave.spawn_command(command).unwrap();
        let screen = Arc::new(Mutex::new(vt100::Parser::new(cells(40), cells(100), 0)));
        let (mut reader, output) = (pair.master.try_clone_reader().unwrap(), screen.clone());
        std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(length @ 1..) = reader.read(&mut buffer) {
                output.lock().unwrap().process(&buffer[..length]);
            }
        });
        Terminal {
            writer: pair.master.take_writer().unwrap(),
            master: pair.master,
            child,
            screen,
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        self.run("", &["stop", "--all"]);
    }
}

/// macOS checks a new program at its first start, which takes long on a busy machine.
const PATIENCE: Duration = Duration::from_secs(60);

struct Terminal {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    screen: Arc<Mutex<vt100::Parser>>,
}

impl Terminal {
    fn text(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }

    fn wait(&self, text: &str) -> String {
        let start = Instant::now();
        loop {
            let shown = self.text();
            if shown.contains(text) {
                return shown;
            }
            assert!(start.elapsed() < PATIENCE, "no {text:?}:\n{shown}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn press(&mut self, keys: &str) {
        self.writer.write_all(keys.as_bytes()).unwrap();
        self.writer.flush().unwrap();
    }

    /// Waits for the question and answers it.
    fn answer(&mut self, question: &str, keys: &str) {
        self.wait(question);
        self.press(keys);
    }

    fn resize(&mut self, rows: u16, cols: u16) {
        let size = PtySize {
            rows,
            cols,
            ..PtySize::default()
        };
        self.master.resize(size).unwrap();
        self.screen
            .lock()
            .unwrap()
            .screen_mut()
            .set_size(cells(rows), cells(cols));
    }

    /// The exit code. The terminal has to be as before.
    fn end(&mut self) -> u32 {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                std::thread::sleep(Duration::from_millis(100));
                let parser = self.screen.lock().unwrap();
                assert!(!parser.screen().alternate_screen());
                assert!(!parser.screen().hide_cursor());
                return status.exit_code();
            }
            assert!(start.elapsed() < PATIENCE, "still there:\n{}", self.text());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

#[test]
fn a_project_question_by_question() {
    let home = Home::new();
    let port = free_port();
    std::fs::create_dir(home.path("shop")).unwrap();
    // An empty directory offers it
    let mut terminal = home.terminal("shop", &[]);
    terminal.answer("Create a project here?", "\r");
    terminal.answer("In which directory?", "\r");
    terminal.answer("What is the site called?", "My \"shop\"\r");
    terminal.wait("The title is a text without");
    terminal.press(&"\x7f".repeat(12));
    terminal.press("My shop\r");
    terminal.answer("What should the site have", "\r");
    terminal.answer(
        "An extension for your own code?",
        &format!("{DOWN}{DOWN}{DOWN}\r"),
    );
    terminal.answer("The key of the extension?", "my_shop\r");
    terminal.answer("On which port?", "99999\r");
    terminal.wait("a number from 1 to 65535");
    terminal.press(&"\x7f".repeat(5));
    terminal.press(&format!("{port}\r"));
    terminal.answer("The password of the administrator", &format!("{DOWN}\r"));
    terminal.answer("empty to generate one", "typed-one\r");
    terminal.answer("Once more", "typed-two\r");
    terminal.wait("The two passwords differ");
    terminal.press("typed-one\rtyped-one\r");
    terminal.answer("Which database?", "\r");
    let text = terminal.wait("Your files are in");
    assert_eq!(terminal.end(), 0);
    assert!(!text.contains("typed-one"), "{text}");
    assert!(
        !text.contains("⠋") && !text.contains("Creating the site"),
        "{text}"
    );
    assert!(get(port, "/").2.contains("My shop"));
    assert!(home.path("shop/packages/my_shop/composer.json").is_file());
}

#[test]
fn options_answer_their_questions_and_escape_changes_nothing() {
    let home = Home::new();
    let port = free_port().to_string();
    let arguments = ["new", "shop", "--extension", "none", "--port", &port];
    let mut terminal = home.terminal("", &arguments);
    terminal.answer("What is the site called?", "\r");
    let text = terminal.wait("What should the site have");
    assert!(!text.contains("In which directory?"), "{text}");
    terminal.answer("What should the site have", "\r");
    let text = terminal.wait("The password of the administrator");
    assert!(
        !text.contains("On which port?") && !text.contains("An extension"),
        "{text}"
    );
    terminal.press("\x1b");
    terminal.wait("Cancelled, nothing was changed");
    assert_eq!(terminal.end(), 130);
    assert!(!home.path("shop").exists());
}

#[test]
fn the_screen_of_dev() {
    let home = Home::new();
    let port = free_port();
    home.run(
        "",
        &["new", "shop", "--port", &port.to_string(), "--no-start"],
    );
    let mut terminal = home.terminal("shop", &["dev"]);
    terminal.wait("● running");
    get(port, "/?token=topsecret");
    let text = terminal.wait("GET   /?token=…");
    assert!(!text.contains("topsecret"));
    terminal.press("?");
    terminal.wait("open the site in the browser");
    terminal.press("x");
    terminal.press("s");
    terminal.wait("Saved the snapshot");
    terminal.resize(12, 50);
    terminal.wait("TYPO3 Rust  shop");
    terminal.press("r");
    terminal.wait("Reloaded in");
    // A second one only looks
    terminal.resize(40, 100);
    let mut second = home.terminal("shop", &["dev"]);
    second.wait("GET   /?token=…");
    second.press("q");
    second.wait("keeps running");
    assert_eq!(second.end(), 0);
    assert_eq!(get(port, "/").0, 200);
    terminal.press("q");
    assert_eq!(terminal.end(), 0);
    assert!(try_get(port, "/").is_err());
}

#[test]
fn the_control_center() {
    let home = Home::new();
    let ports = [free_port(), free_port()];
    for (name, port) in ["blog", "shop"].iter().zip(ports) {
        home.run(
            "",
            &["new", name, "--port", &port.to_string(), "--no-start"],
        );
    }
    std::fs::write(
        home.path("browser"),
        "#!/bin/sh\necho \"$1\" >> \"$0.log\"\n",
    )
    .unwrap();
    let executable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(home.path("browser"), executable).unwrap();
    let mut terminal = home.terminal("", &[]);
    terminal.wait("2 projects · 0 running");
    terminal.press(DOWN);
    terminal.press("\r");
    terminal.wait("runs on");
    assert_eq!(get(ports[1], "/").0, 200);
    terminal.wait("GET   /");
    // Enter opens what runs, and does not stop it
    std::thread::sleep(Duration::from_millis(600));
    terminal.press("\r");
    terminal.wait("Opened");
    let opened = std::fs::read_to_string(home.path("browser.log")).unwrap();
    assert_eq!(opened, format!("http://127.0.0.1:{}/\n", ports[1]));
    terminal.press("s");
    terminal.wait("Saved the snapshot");
    terminal.press("3");
    // The row in the list has the date with dashes
    let saved = std::fs::read_dir(home.path("shop/snapshots")).unwrap();
    let mut names = saved.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let name = names.find(|name| name.starts_with("20")).unwrap();
    terminal.wait(&format!("{}-{}-{} ", &name[..4], &name[4..6], &name[6..8]));
    terminal.press(RIGHT);
    terminal.press("\r");
    terminal.wait("The present state is saved before");
    terminal.press("y");
    terminal.wait("The state before is");
    assert_eq!(get(ports[1], "/").0, 200);
    terminal.press("\x1b[D");
    std::thread::sleep(Duration::from_millis(600));
    terminal.press(" ");
    terminal.wait("Stopped");
    assert!(try_get(ports[1], "/").is_err());
    terminal.press("\x03");
    assert_eq!(terminal.end(), 0);
}

#[test]
fn a_terminal_without_colors_and_animations() {
    let home = Home::new();
    let mut terminal = home.terminal_with("", &["help"], &[("NO_COLOR", "1")]);
    terminal.wait("This tool");
    terminal.end();
    let screen = terminal.screen.lock().unwrap();
    let formatted = screen.screen().contents_formatted();
    assert!(
        !formatted.contains("38;5;") && !formatted.contains("38;2;"),
        "{formatted}"
    );
}

#[test]
fn pasted_and_early_keys_are_not_lost() {
    let title = "A long title that somebody pastes at once from another window äöü 日本";
    // As keys, and as terminals mark it since programs can ask for that
    for paste in [title.to_string(), format!("\x1b[200~{title}\n\x1b[201~")] {
        let home = Home::new();
        let port = free_port().to_string();
        let mut terminal = home.terminal("", &["new", "shop", "--port", &port, "--no-start"]);
        terminal.wait("What is the site called?");
        terminal.press(&paste);
        terminal.wait(title);
        terminal.press("\r");
        // Answers before their questions are there; the last one takes SQLite
        terminal.press(&format!("{DOWN}\r{DOWN}{DOWN}{DOWN}\rearly_bird\r\r\r"));
        let text = terminal.wait("Created the project");
        for answer in [title, "Demo", "Sitepackage", "early_bird", "Generate one"] {
            assert!(text.contains(answer), "no {answer}:\n{text}");
        }
        assert_eq!(terminal.end(), 0);
        assert!(home.path("shop/packages/early_bird").is_dir());
    }
}

#[test]
fn keys_typed_before_the_program_is_there() {
    let home = Home::new();
    let mut terminal = home.terminal("", &["new", "shop", "--no-start"]);
    // The terminal is not in raw mode yet
    terminal.press("Too early\r");
    terminal.wait("What should the site have");
    assert!(terminal.text().contains("Too early"), "{}", terminal.text());
}
