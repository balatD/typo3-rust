//! `typo3-rust mcp` and `typo3-rust ai install` as a program for assistants uses them. The rules
//! for security are tested in `crates/mcp/tests/security.rs`.

#[path = "../../server/tests/support/mod.rs"]
mod support;

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};

use serde_json::{Value as Json, json};
use tempfile::TempDir;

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

    fn command(&self, directory: &str, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_typo3-rust"));
        command
            .args(arguments)
            .current_dir(self.path(directory))
            .env("HOME", self.path(""))
            .env("TYPO3_RUST_HOME", self.path("home"))
            .env("CARGO", "/nowhere/cargo")
            .stdin(Stdio::null());
        command
    }

    fn run(&self, directory: &str, arguments: &[&str]) -> Output {
        self.command(directory, arguments).output().unwrap()
    }

    fn succeed(&self, directory: &str, arguments: &[&str]) {
        let output = self.run(directory, arguments);
        assert!(output.status.success(), "{arguments:?}: {output:?}");
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.path(path)).unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = self.run("", &["stop", "--all"]);
    }
}

/// A running `typo3-rust mcp`. Every line it writes to standard output has to be a message.
struct Client {
    process: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    id: i64,
}

impl Client {
    fn start(home: &Home, directory: &str, arguments: &[&str]) -> Self {
        let mut process = home
            .command(directory, &[&["mcp"], arguments].concat())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: process.stdin.take().unwrap(),
            output: BufReader::new(process.stdout.take().unwrap()),
            process,
            id: 0,
        }
    }

    fn send(&mut self, message: &Json) {
        writeln!(self.input, "{message}").unwrap();
    }

    fn request(&mut self, method: &str, parameters: Json) -> Json {
        self.id += 1;
        let id = self.id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": parameters}));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let answer: Json = serde_json::from_str(&line).unwrap_or_else(|_| panic!("{line}"));
        assert_eq!(answer["id"], id, "{answer}");
        answer
    }

    /// The handshake of the versions until 2025-11-25.
    fn initialize(&mut self) -> Json {
        let client = json!({"name": "test", "version": "1"});
        let answer = self.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client}),
        );
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        answer["result"].clone()
    }

    fn call(&mut self, tool: &str, arguments: Json) -> Json {
        let answer = self.request("tools/call", json!({"name": tool, "arguments": arguments}));
        assert_ne!(answer["result"]["isError"], true, "{answer}");
        answer["result"]["structuredContent"].clone()
    }

    /// Ends when the input does, without another line.
    fn end(mut self) {
        drop(self.input);
        let mut rest = String::new();
        self.output.read_line(&mut rest).unwrap();
        assert_eq!(rest, "");
        assert!(self.process.wait().unwrap().success());
    }
}

fn names(answer: &Json) -> Vec<&str> {
    let tools = answer["result"]["tools"].as_array().unwrap();
    tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect()
}

#[test]
fn both_kinds_of_the_protocol() {
    let home = Home::new();
    std::fs::create_dir(home.path("shop")).unwrap();
    home.succeed("shop", &["make", "sitepackage", "--title", "Shop"]);
    home.succeed("shop", &["update"]);

    let mut client = Client::start(&home, "shop", &[]);
    let server = client.initialize();
    assert_eq!(server["protocolVersion"], "2025-06-18");
    assert_eq!(server["serverInfo"]["name"], "typo3-rust");
    let tools = client.request("tools/list", json!({}));
    let tools = names(&tools);
    assert!(
        tools.contains(&"page_tree") && !tools.contains(&"make_content"),
        "{tools:?}"
    );
    let pages = client.call("page_tree", json!({}));
    assert_eq!(pages["content"]["items"][0]["title"], "Home");
    let unknown = client.request(
        "tools/call",
        json!({"name": "save_record", "arguments": {}}),
    );
    assert_eq!(unknown["error"]["code"], -32602, "{unknown}");
    client.end();

    // Without a handshake, each request says its version
    let meta = |version: &str| {
        json!({
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
            "io.modelcontextprotocol/clientCapabilities": {},
        })
    };
    let mut client = Client::start(&home, "shop", &["--allow-write"]);
    let server = client.request("server/discover", json!({"_meta": meta("2026-07-28")}));
    let versions = server["result"]["supportedVersions"].as_array().unwrap();
    assert!(versions.contains(&"2026-07-28".into()), "{server}");
    let tools = client.request("tools/list", json!({"_meta": meta("2026-07-28")}));
    assert_eq!(tools["result"]["resultType"], "complete");
    assert!(names(&tools).contains(&"make_content"));
    let made = client.request(
        "tools/call",
        json!({"_meta": meta("2026-07-28"), "name": "make_content", "arguments": {"name": "Teaser"}}),
    );
    assert_eq!(made["result"]["isError"], false, "{made}");
    assert!(
        home.path("shop/packages/shop/Configuration/page.tsconfig")
            .is_file()
    );
    // The output of the tests does not get between the messages
    let tests = client.request(
        "tools/call",
        json!({"_meta": meta("2026-07-28"), "name": "run_tests", "arguments": {}}),
    );
    let tests = &tests["result"]["structuredContent"];
    assert_eq!(tests["passed"], true, "{tests}");
    assert!(
        tests["output"]
            .as_str()
            .unwrap()
            .contains("Teaser is rendered ... ok"),
        "{tests}"
    );
    let read = json!({"_meta": meta("2026-07-28"), "uri": "typo3-rust://docs/AI.md"});
    let page = client.request("resources/read", read);
    let text = page["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("# AI assistants"));
    let read = json!({"_meta": meta("2026-07-28"), "uri": "typo3-rust://docs/../Cargo.toml"});
    assert!(client.request("resources/read", read)["error"].is_object());
    client.end();
}

#[test]
fn a_running_project_shows_changes_at_once() {
    let home = Home::new();
    let port = support::free_port().to_string();
    home.succeed("", &["new", "shop", "--port", &port]);

    let mut client = Client::start(&home, "", &["shop", "--allow-write", "--user", "admin"]);
    client.initialize();
    let projects = client.call("projects", json!({}));
    assert_eq!(
        projects["items"][0]["server"]["state"], "running",
        "{projects}"
    );
    let page = |client: &mut Client| {
        let page = client.call("render_page", json!({"path": "/"}));
        page["content"]["body"].as_str().unwrap().to_string()
    };
    // The page is in the cache of the server now
    let body = page(&mut client);
    assert!(body.contains("Hello from TYPO3 Rust"), "{body}");
    let fields = json!({"header": "Changed by an assistant"});
    client.call(
        "save_record",
        json!({"table": "tt_content", "uid": 1, "fields": fields}),
    );
    let body = page(&mut client);
    assert!(body.contains("Changed by an assistant"), "{body}");
    let snapshots = client.call("snapshots", json!({}));
    assert_eq!(
        snapshots["items"].as_array().unwrap().len(),
        1,
        "{snapshots}"
    );

    client.call("render_page", json!({"path": "/nowhere?token=topsecret"}));
    // The report of a request comes shortly after its response
    let mut requests = Json::Null;
    for _ in 0..100 {
        requests = client.call("requests", json!({"only": "problems"}));
        if requests["content"]["total"] != 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let request = &requests["content"]["items"][0];
    assert_eq!(
        (&request["path"], &request["status"]),
        (&json!("/nowhere?token=(not shown)"), &json!(404))
    );
    let everything = format!(
        "{}{}",
        client.call("requests", json!({})),
        client.call("log", json!({}))
    );
    assert!(
        everything.contains("/typo3/ajax/record/process"),
        "{everything}"
    );
    assert!(!everything.contains("topsecret"), "{everything}");
    client.end();
}

/// The page has the status 200 then and says only that something went wrong.
#[test]
fn an_error_inside_of_a_page_can_be_found() {
    let home = Home::new();
    let port = support::free_port().to_string();
    home.succeed("", &["new", "shop", "--port", &port, "--no-start"]);
    let typoscript = "shop/instance/typo3conf/sites/main/setup.typoscript";
    let broken = "config.contentObjectExceptionHandler = 1
page.20 = FLUIDTEMPLATE
page.20.templateName.data = GP:utm_source
page.20.templateRootPaths.10 = EXT:core/Resources/Private/Templates/
page.30 = TEXT
page.30.value = still here
";
    std::fs::write(home.path(typoscript), home.read(typoscript) + broken).unwrap();
    home.succeed("shop", &["start"]);

    let mut client = Client::start(&home, "", &["shop"]);
    client.initialize();
    let page = client.call("render_page", json!({"path": "/?utm_source=Topsecret"}));
    let body = page["content"]["body"].as_str().unwrap();
    assert_eq!(page["content"]["status"], 200, "{page}");
    assert!(body.contains("still here"), "{body}");
    let shown = body.split("Oops, an error occurred! Request: ").nth(1);
    let id = &shown.unwrap_or_else(|| panic!("{body}"))[..13];

    let mut requests = Json::Null;
    for _ in 0..100 {
        requests = client.call("requests", json!({"only": "problems"}));
        if requests["content"]["total"] != 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let request = &requests["content"]["items"][0];
    assert_eq!(request["status"], 200, "{requests}");
    let problem = request["problem"].as_str().unwrap();
    let log = client.call("log", json!({"search": id})).to_string();
    for text in [problem, &log] {
        for part in [
            id,
            "Exception 1772572794: ",
            "Failed to resolve a template file",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(!text.contains("opsecret"), "{text}");
    }
    client.end();
}

#[test]
fn install_asks_and_overwrites_nothing() {
    let home = Home::new();
    std::fs::create_dir(home.path("shop")).unwrap();
    home.succeed("shop", &["make", "extension", "packages/shop"]);
    let refused = home.run("shop", &["ai", "install"]);
    assert!(!refused.status.success());
    assert!(!home.path("shop/.mcp.json").exists() && !home.path("shop/AGENTS.md").exists());

    std::fs::write(home.path("shop/AGENTS.md"), "# Mine\n").unwrap();
    home.succeed(
        "shop",
        &[
            "ai", "install", "--yes", "--for", "claude", "--for", "codex",
        ],
    );
    let servers: Json = serde_json::from_str(&home.read("shop/.mcp.json")).unwrap();
    assert_eq!(servers["mcpServers"]["typo3-rust"]["args"], json!(["mcp"]));
    assert!(
        home.read("shop/.codex/config.toml")
            .contains("args = [\"mcp\"]")
    );
    assert!(
        home.read("shop/AGENTS.md")
            .starts_with("# Mine\n\n## TYPO3 Rust\n")
    );
    let skill = "skills/typo3-rust-plugin/SKILL.md";
    assert_eq!(
        home.read(&format!("shop/.claude/{skill}")),
        home.read(&format!("shop/.agents/{skill}"))
    );
    // A project does not touch the user, and the other way round
    assert!(!home.path(".claude").exists() && !home.path(".agents").exists());

    assert!(
        !home
            .run("shop", &["ai", "install", "--global"])
            .status
            .success()
    );
    assert!(!home.path(".claude").exists());
    home.succeed("shop", &["ai", "install", "--global", "--yes"]);
    assert!(home.path(".claude").join(skill).is_file());
    assert!(!home.path(".mcp.json").exists() && !home.path(".claude.json").exists());

    // The right to change records needs a name
    let refused = home.run("shop", &["mcp", "--user", "admin"]);
    assert!(!refused.status.success(), "{refused:?}");
}
