//! install.sh and `self update` in a home directory of their own, with a small repository, a script
//! that stands in for Cargo, and a server that stands in for the releases on GitHub.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value as Json;
use tempfile::TempDir;

const TOOL: &str = env!("CARGO_BIN_EXE_typo3-rust");
const SCRIPT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../install.sh");

/// "Builds" a program that says the version in the checkout, or fails with the version "broken".
const CARGO: &str = r#"#!/bin/sh
echo "$*" >> "$ROOT/cargo.log"
if [ "$(cat version)" = broken ]; then echo "error: broken on purpose" >&2; exit 101; fi
mkdir -p target/release
printf '#!/bin/sh\necho "typo3-rust %s"\n' "$(cat version)" > target/release/typo3-rust
chmod +x target/release/typo3-rust
"#;

struct Machine {
    root: TempDir,
}

impl Machine {
    fn new() -> Self {
        let machine = Self {
            root: TempDir::new().unwrap(),
        };
        for directory in ["user/.local/bin", "repository/typo3/sysext/core"] {
            std::fs::create_dir_all(machine.path(directory)).unwrap();
        }
        machine.write("cargo", CARGO);
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(machine.path("cargo"), executable).unwrap();
        machine.write("repository/.gitignore", "/target/\n");
        std::fs::copy(SCRIPT, machine.path("repository/install.sh")).unwrap();
        machine.git(&["init", "--quiet", "--initial-branch", "main"]);
        machine.publish("one");
        machine
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().canonicalize().unwrap().join(path)
    }

    fn write(&self, path: &str, content: &str) {
        std::fs::write(self.path(path), content).unwrap();
    }

    fn git(&self, arguments: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=a", "-c", "user.email=a@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(arguments)
            .current_dir(self.path("repository"))
            .status()
            .unwrap();
        assert!(status.success(), "{arguments:?}");
    }

    fn publish(&self, version: &str) {
        self.write("repository/version", version);
        self.git(&["add", "."]);
        self.git(&["commit", "--quiet", "-m", version]);
    }

    /// The program with only the environment of this machine.
    fn command(&self, program: &str, path: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env("HOME", self.path("user"))
            .env("TYPO3_RUST_HOME", self.path("user/tool"))
            .env(
                "TYPO3_RUST_REPOSITORY",
                format!("file://{}", self.path("repository").display()),
            )
            .env("CARGO", self.path("cargo"))
            .env("ROOT", self.path(""))
            .env("PATH", format!("{path}:/usr/bin:/bin"));
        command
    }

    fn install(&self, path: &str) -> Output {
        self.command("sh", path).arg(SCRIPT).output().unwrap()
    }

    fn update(&self) -> (bool, Json) {
        let mut command = self.command(TOOL, "/nowhere");
        let output = command.args(["self", "update", "--json"]).output().unwrap();
        let json = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
        (output.status.success(), json)
    }

    fn version(&self, program: &Path) -> String {
        let output = Command::new(program).output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }
}

#[test]
fn installation_and_update() {
    let machine = Machine::new();
    let bin = machine.path("user/.local/bin");
    let output = machine.install(&bin.to_string_lossy());
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{output:?}");
    assert!(text.contains("Installed typo3-rust one"), "{text}");
    assert!(!text.contains("is not in your PATH"), "{text}");
    let program = bin.join("typo3-rust");
    assert_eq!(machine.version(&program), "typo3-rust one");
    let mode = machine
        .path("user/tool")
        .metadata()
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    // Nothing else is in the home directory, above all no changed file of a shell
    let mut names: Vec<_> = std::fs::read_dir(machine.path("user"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, [".local", "tool"]);

    let (is_good, result) = machine.update();
    assert!(is_good && result["isNew"] == false, "{result}");
    machine.publish("two");
    let (is_good, result) = machine.update();
    assert!(is_good && result["isNew"] == true, "{result}");
    assert_eq!(machine.version(&program), "typo3-rust two");

    // A version that cannot be built changes nothing, and the next one is found
    machine.publish("broken");
    for _ in 0..2 {
        let (is_good, result) = machine.update();
        assert!(!is_good);
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("broken on purpose"),
            "{result}"
        );
        assert_eq!(machine.version(&program), "typo3-rust two");
        let version = std::fs::read_to_string(machine.path("user/tool/source/version"));
        assert_eq!(version.unwrap(), "two");
    }
    machine.publish("three");
    // The script updates, too
    assert!(machine.install(&bin.to_string_lossy()).status.success());
    assert_eq!(machine.version(&program), "typo3-rust three");
    assert_eq!(machine.update().1["isNew"], false);

    machine.write("user/tool/source/version", "mine");
    let (is_good, result) = machine.update();
    assert!(
        !is_good
            && result["error"]
                .as_str()
                .unwrap()
                .contains("There are changes"),
        "{result}"
    );
    assert!(!machine.install(&bin.to_string_lossy()).status.success());
}

#[test]
fn installation_says_what_is_missing() {
    let machine = Machine::new();
    let output = machine.install("/nowhere");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{output:?}");
    assert!(
        text.contains("is not in your PATH") && text.contains("fish_add_path"),
        "{text}"
    );

    let bin = machine.path("user/.local/bin");
    std::fs::remove_file(bin.join("typo3-rust")).unwrap();
    std::fs::write(bin.join("typo3-rust"), "another program").unwrap();
    let output = machine.install(&bin.to_string_lossy());
    assert!(!output.status.success());
    let kept = std::fs::read_to_string(bin.join("typo3-rust")).unwrap();
    assert_eq!(kept, "another program");

    let mut command = machine.command("sh", "/nowhere");
    let output = command
        .arg(SCRIPT)
        .env("CARGO", "/nowhere/cargo")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("https://rustup.rs"),
        "{output:?}"
    );
}

#[test]
fn another_checkout_is_not_updated() {
    let machine = Machine::new();
    let (is_good, result) = machine.update();
    assert!(!is_good);
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("not installed by install.sh"),
        "{result}"
    );
}

/// A machine that knows only the releases of its own server.
struct Releases {
    machine: Machine,
    address: String,
    target: String,
}

impl Releases {
    fn new() -> Self {
        let machine = Machine::new();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let root = machine.path("releases");
        std::fs::create_dir(&root).unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let request = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
                let path = request.split(' ').nth(1).unwrap().trim_start_matches('/');
                let (status, body) = match std::fs::read(root.join(path)) {
                    Ok(body) if body == b"broken" => ("500 Internal Server Error", Vec::new()),
                    Ok(body) => ("200 OK", body),
                    Err(_) => ("404 Not Found", Vec::new()),
                };
                let length = body.len();
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(&[head.as_bytes(), &body].concat());
            }
        });
        let output = Command::new("uname").arg("-m").output().unwrap();
        let processor = match String::from_utf8(output.stdout).unwrap().trim() {
            "arm64" | "aarch64" => "aarch64",
            _ => "x86_64",
        };
        let system = match cfg!(target_os = "macos") {
            true => "apple-darwin",
            false => "unknown-linux-musl",
        };
        Self {
            machine,
            address,
            target: format!("{processor}-{system}"),
        }
    }

    /// The directory of an archive with a program that says its version.
    fn files(&self, version: &str) -> PathBuf {
        let name = format!("typo3-rust-{version}-{}", self.target);
        let directory = self.machine.path("archives").join(name);
        std::fs::create_dir_all(directory.join("typo3/sysext/core")).unwrap();
        std::fs::copy(SCRIPT, directory.join("install.sh")).unwrap();
        let number = version.trim_start_matches('v');
        self.program(
            version,
            &format!("#!/bin/sh\necho 'typo3-rust {number} (TYPO3)'\n"),
        );
        directory
    }

    fn program(&self, version: &str, content: &str) {
        let name = format!("archives/typo3-rust-{version}-{}/typo3-rust", self.target);
        self.machine.write(&name, content);
        let executable = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.machine.path(&name), executable).unwrap();
    }

    /// Packs `files()` and makes them the newest release. `more` are further arguments of tar.
    fn publish(&self, version: &str, more: &[&str]) {
        let name = format!("typo3-rust-{version}-{}", self.target);
        let directory = self.machine.path(&format!("releases/download/{version}"));
        std::fs::create_dir_all(&directory).unwrap();
        let archive = directory.join(format!("{name}.tar.gz"));
        let status = Command::new("tar")
            .env("COPYFILE_DISABLE", "1")
            .arg("-czPf")
            .arg(&archive)
            .arg("-C")
            .arg(self.machine.path("archives"))
            .arg(&name)
            .args(more)
            .status()
            .unwrap();
        assert!(status.success());
        let sum = Command::new("sh")
            .args(["-c", "(sha256sum || shasum -a 256) < \"$0\" 2>/dev/null"])
            .arg(&archive)
            .output()
            .unwrap();
        let sum = String::from_utf8(sum.stdout).unwrap();
        self.sums(&format!("{}  {name}.tar.gz\n", &sum[..64]));
    }

    fn sums(&self, content: &str) {
        std::fs::create_dir_all(self.machine.path("releases/latest/download")).unwrap();
        self.machine
            .write("releases/latest/download/SHA256SUMS", content);
    }

    fn command(&self, program: &str) -> Command {
        let bin = self.machine.path("user/.local/bin");
        let mut command = self.machine.command(program, &bin.to_string_lossy());
        command
            .env_remove("TYPO3_RUST_REPOSITORY")
            .env("TYPO3_RUST_RELEASES", &self.address)
            // The repository of the project is the one of this machine
            .env("GIT_CONFIG_COUNT", "1")
            .env(
                "GIT_CONFIG_KEY_0",
                format!(
                    "url.file://{}.insteadOf",
                    self.machine.path("repository").display()
                ),
            )
            .env(
                "GIT_CONFIG_VALUE_0",
                "https://github.com/balatD/typo3-rust.git",
            );
        command
    }

    fn install(&self, options: &[&str]) -> Output {
        self.command("sh")
            .arg(SCRIPT)
            .args(options)
            .output()
            .unwrap()
    }

    fn update(&self, options: &[&str]) -> (bool, Json) {
        let tool = self.machine.path("user/.local/bin/typo3-rust");
        let mut command = self.command(&tool.to_string_lossy());
        let output = command
            .args(["self", "update", "--json"])
            .args(options)
            .output()
            .unwrap();
        let json = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| panic!("{output:?}"));
        (output.status.success(), json)
    }

    /// What is installed: the names in the directory of the versions, and what the program says.
    fn state(&self) -> (Vec<String>, String) {
        let mut names: Vec<String> = std::fs::read_dir(self.machine.path("user/tool/versions"))
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        let program = self.machine.path("user/.local/bin/typo3-rust");
        let output = Command::new(program).arg("--version").output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        (
            names,
            text.split(' ')
                .nth(1)
                .unwrap_or_default()
                .trim()
                .to_string(),
        )
    }

    /// An installation that has to fail for this reason, leaving everything as it is.
    fn refuse(&self, reason: &str) {
        let before = self.state();
        let output = self.install(&[]);
        let text = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(
            !output.status.success() && text.contains(reason),
            "{reason}: {output:?}"
        );
        assert_eq!(self.state(), before, "{reason}");
    }
}

/// The version of this tool.
const FIRST: &str = concat!("v", env!("CARGO_PKG_VERSION"));

#[test]
fn releases_are_installed_updated_and_taken_back() {
    let releases = Releases::new();
    // The first version is this tool itself
    let files = releases.files(FIRST);
    std::fs::copy(TOOL, files.join("typo3-rust")).unwrap();
    releases.publish(FIRST, &[]);
    let output = releases.install(&[]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        text.contains("same place as the archive") && text.contains("gh attestation verify"),
        "{text}"
    );
    assert_eq!(releases.state(), (vec![FIRST.into()], FIRST[1..].into()));
    assert!(!releases.machine.path("cargo.log").exists());

    let (is_good, result) = releases.update(&[]);
    assert!(is_good && result["isNew"] == false, "{result}");
    let (is_good, result) = releases.update(&["--previous"]);
    assert!(
        !is_good && result["error"] == "There is no previous version.",
        "{result}"
    );
    // The files are those of the release, not of this checkout
    let output = releases
        .command(
            &releases
                .machine
                .path("user/.local/bin/typo3-rust")
                .to_string_lossy(),
        )
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    let checks: Json = serde_json::from_slice(&output.stdout).unwrap();
    let checks = checks["checks"].as_array().unwrap();
    let files = checks
        .iter()
        .find(|check| check["name"] == "Installation")
        .unwrap();
    let version = releases.machine.path(&format!("user/tool/versions/{FIRST}"));
    assert_eq!(files["text"], version.to_string_lossy().as_ref());

    releases.files("v99.1.0");
    releases.publish("v99.1.0", &[]);
    let (is_good, result) = releases.update(&[]);
    assert!(is_good, "{result}");
    assert_eq!(result["version"], "v99.1.0");
    assert_eq!(result["before"], FIRST);
    let both = vec![FIRST.to_string(), "v99.1.0".to_string()];
    assert_eq!(releases.state(), (both.clone(), "99.1.0".into()));

    // Back and forth
    assert!(releases.install(&["--previous"]).status.success());
    assert_eq!(releases.state(), (both.clone(), FIRST[1..].into()));
    let (is_good, result) = releases.update(&["--previous"]);
    assert!(is_good && result["version"] == "v99.1.0", "{result}");
    assert_eq!(releases.state(), (both, "99.1.0".into()));

    // The third version removes the first, unless a server still runs from it
    releases.files("v99.2.0");
    releases.publish("v99.2.0", &[]);
    let old = releases.machine.path(&format!("user/tool/versions/{FIRST}/"));
    let mut server = Command::new("sh")
        .args(["-c", "read line", "server"])
        .arg(&old)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    assert!(releases.install(&[]).status.success());
    assert_eq!(releases.state().0, [FIRST, "v99.1.0", "v99.2.0"]);
    drop(server.stdin.take());
    server.wait().unwrap();
    assert!(releases.install(&[]).status.success());
    assert_eq!(
        releases.state(),
        (vec!["v99.1.0".into(), "v99.2.0".into()], "99.2.0".into())
    );
}

#[test]
fn bad_downloads_change_nothing() {
    let releases = Releases::new();
    releases.files("v0.1.0");
    releases.publish("v0.1.0", &[]);
    assert!(releases.install(&[]).status.success());

    let sums = "releases/latest/download/SHA256SUMS";
    let files = releases.files("v0.2.0");
    let archive = format!(
        "releases/download/v0.2.0/typo3-rust-v0.2.0-{}.tar.gz",
        releases.target
    );
    releases.publish("v0.2.0", &[]);
    let content = std::fs::read(releases.machine.path(&archive)).unwrap();
    std::fs::write(
        releases.machine.path(&archive),
        [&content[..], b"more"].concat(),
    )
    .unwrap();
    releases.refuse("checksum of the download is wrong");
    releases.machine.write(&archive, "broken");
    releases.refuse("The download failed");
    std::fs::remove_file(releases.machine.path(&archive)).unwrap();
    releases.refuse("The download failed");
    releases.machine.write(sums, "broken");
    releases.refuse("The download failed");

    // Archives with the right checksum that want to write elsewhere
    releases.machine.write("evil", "evil");
    let outside = releases.machine.path("evil");
    releases.publish("v0.2.0", &[&outside.to_string_lossy()]);
    releases.refuse("not as expected");
    let climbing = format!("typo3-rust-v0.2.0-{}/../../evil", releases.target);
    releases.publish("v0.2.0", &[&climbing]);
    releases.refuse("not as expected");
    std::os::unix::fs::symlink("/etc", files.join("link")).unwrap();
    releases.publish("v0.2.0", &[]);
    releases.refuse("not as expected");
    std::fs::remove_file(files.join("link")).unwrap();

    releases.program("v0.2.0", "#!/bin/sh\necho 'typo3-rust 0.1.0 (TYPO3)'\n");
    releases.publish("v0.2.0", &[]);
    releases.refuse("does not work here");
    releases.program("v0.2.0", "#!/bin/sh\nexit 1\n");
    releases.publish("v0.2.0", &[]);
    releases.refuse("does not work here");

    // Names that are no version are no release for this system
    for name in [
        "../../v0.2.0",
        "v0.2.0;id",
        "v0.2.0/../x",
        "0.2.0",
        "v0.2.0-beta",
    ] {
        let line = format!(
            "{}  typo3-rust-{name}-{}.tar.gz\n",
            "0".repeat(64),
            releases.target
        );
        releases.sums(&line);
        let before = releases.state();
        assert_eq!(
            releases.install(&["--no-build"]).status.code(),
            Some(3),
            "{name}"
        );
        assert_eq!(releases.state(), before);
    }
}

/// Gets a file as wget does. With the file `insecure` it says what the wget of some BusyBox says.
const WGET: &str = r#"#!/bin/sh
file=$ROOT/releases/${3#"$TYPO3_RUST_RELEASES"/}
if [ -e "$ROOT/insecure" ]; then echo "wget: note: TLS certificate validation not implemented" >&2; fi
if [ ! -e "$file" ]; then echo "wget: server returned error: HTTP/1.1 404 Not Found" >&2; exit 1; fi
cp "$file" "$2"
"#;

#[test]
fn a_wget_that_checks_no_certificates_is_refused() {
    let releases = Releases::new();
    // All tools of the system but curl
    let tools = releases.machine.path("tools");
    std::fs::create_dir(&tools).unwrap();
    for directory in ["/bin", "/usr/bin"] {
        for tool in std::fs::read_dir(directory).unwrap() {
            let name = tool.unwrap().file_name();
            if name != "curl" && name != "wget" {
                let _ =
                    std::os::unix::fs::symlink(Path::new(directory).join(&name), tools.join(&name));
            }
        }
    }
    releases.machine.write("tools/wget", WGET);
    let executable = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(tools.join("wget"), executable).unwrap();
    let install = || {
        let mut command = releases.command("/bin/sh");
        command.arg(SCRIPT).arg("--no-build").env("PATH", &tools);
        command.output().unwrap()
    };

    assert_eq!(install().status.code(), Some(3));
    releases.files("v0.1.0");
    releases.publish("v0.1.0", &[]);
    releases.machine.write("insecure", "");
    let output = install();
    let text = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        !output.status.success() && text.contains("does not check certificates"),
        "{output:?}"
    );
    assert!(!releases.machine.path("user/tool/current").exists());
    let versions = releases.machine.path("user/tool/versions");
    assert_eq!(std::fs::read_dir(versions).unwrap().count(), 0);

    std::fs::remove_file(releases.machine.path("insecure")).unwrap();
    let output = install();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(releases.state(), (vec!["v0.1.0".into()], "0.1.0".into()));
}

#[test]
fn without_a_release_the_source_is_built_and_later_replaced() {
    let releases = Releases::new();
    let output = releases.install(&[]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(releases.state(), (vec![], "one".into()));
    assert_eq!(releases.install(&["--no-build"]).status.code(), Some(3));

    // The projects and the checkout stay when the first release comes
    releases
        .machine
        .write("user/tool/projects.json", "{\"projects\": []}");
    releases.files("v0.1.0");
    releases.publish("v0.1.0", &[]);
    let mut command = releases.command(TOOL);
    let output = command.args(["self", "update", "--json"]).output().unwrap();
    let result: Json = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["version"], "v0.1.0", "{output:?}");
    assert_eq!(releases.state(), (vec!["v0.1.0".into()], "0.1.0".into()));
    let projects = std::fs::read_to_string(releases.machine.path("user/tool/projects.json"));
    assert_eq!(projects.unwrap(), "{\"projects\": []}");
    assert!(releases.machine.path("user/tool/source/.git").is_dir());

    // Back to the build, and nobody is moved who has chosen it
    assert!(releases.install(&["--previous"]).status.success());
    assert_eq!(releases.state().1, "one");
    assert!(releases.install(&[]).status.success());
    assert!(releases.install(&["--from-source"]).status.success());
    releases.machine.publish("two");
    let mut command = releases.command(TOOL);
    let output = command.args(["self", "update", "--json"]).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(releases.state().1, "two");
}
