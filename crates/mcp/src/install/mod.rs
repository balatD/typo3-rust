//! `typo3-rust ai install`: what an assistant finds in a project. Existing files are only extended.

use std::path::Path;

use serde_json::{Value as Json, json};
use typo3_make::Made;
use typo3_make::plan::Plan;
use typo3_project::Error;

macro_rules! skill {
    ($name:literal) => {
        ($name, include_str!(concat!("skills/", $name, "/SKILL.md")))
    };
}

/// The skills in the format of Agent Skills, by name.
pub const SKILLS: [(&str, &str); 7] = [
    skill!("typo3-rust-content-element"),
    skill!("typo3-rust-plugin"),
    skill!("typo3-rust-backend-module"),
    skill!("typo3-rust-sitepackage"),
    skill!("typo3-rust-convert-extension"),
    skill!("typo3-rust-errors"),
    skill!("typo3-rust-update"),
];

const AGENTS: &str = include_str!("AGENTS.md");
const SERVER: &str = "typo3-rust";

/// The programs whose files are known.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Client {
    Claude,
    Cursor,
    Vscode,
    Codex,
}

impl Client {
    pub const ALL: [Self; 4] = [Self::Claude, Self::Cursor, Self::Vscode, Self::Codex];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Cursor => "cursor",
            Self::Vscode => "vscode",
            Self::Codex => "codex",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Cursor => "Cursor",
            Self::Vscode => "VS Code with Copilot",
            Self::Codex => "Codex",
        }
    }

    /// Where the client looks for the servers of a project.
    fn servers(self) -> &'static str {
        match self {
            Self::Claude | Self::Vscode => ".mcp.json",
            Self::Cursor => ".cursor/mcp.json",
            Self::Codex => ".codex/config.toml",
        }
    }

    fn skills(self) -> &'static str {
        match self {
            Self::Claude => ".claude/skills",
            Self::Vscode => ".github/skills",
            Self::Cursor | Self::Codex => ".agents/skills",
        }
    }
}

/// What the server of the project may do.
#[derive(Debug, Clone, Default)]
pub struct Access {
    pub allow_write: bool,
    pub user: Option<String>,
}

impl Access {
    fn arguments(&self) -> Vec<String> {
        let mut arguments = vec!["mcp".to_string()];
        if self.allow_write {
            arguments.push("--allow-write".into());
        }
        if let Some(user) = &self.user {
            arguments.extend(["--user".into(), user.clone()]);
        }
        arguments
    }
}

/// Adds the server to `mcpServers`, if the rest of the file stays as it is.
fn json_server(content: &str, addition: &str) -> Result<String, String> {
    let addition: Json = serde_json::from_str(addition).map_err(|error| error.to_string())?;
    let pretty = |value: &Json| format!("{value:#}\n");
    if content.trim().is_empty() {
        return Ok(pretty(&json!({"mcpServers": {SERVER: addition}})));
    }
    let mut file: Json =
        serde_json::from_str(content).map_err(|error| format!("the file is no JSON: {error}"))?;
    if file["mcpServers"].get(SERVER).is_some() {
        return Ok(content.into());
    }
    if pretty(&file).trim_end() != content.trim_end() || !file.is_object() {
        return Err("its formatting would be lost".into());
    }
    if !file["mcpServers"].is_object() {
        file["mcpServers"] = json!({});
    }
    file["mcpServers"][SERVER] = addition;
    Ok(pretty(&file))
}

/// Adds a table at the end of a TOML file.
fn toml_server(content: &str, addition: &str) -> Result<String, String> {
    if content.contains(&format!("[mcp_servers.{SERVER}]")) {
        return Ok(content.into());
    }
    if content
        .lines()
        .any(|line| line.trim_start().starts_with("mcp_servers"))
        || content.contains("\"\"\"")
        || content.contains("'''")
    {
        return Err("the list of servers is written in another form".into());
    }
    Ok(appended(content, addition))
}

fn appended(content: &str, addition: &str) -> String {
    match content.trim_end() {
        "" => addition.into(),
        content => format!("{content}\n\n{addition}"),
    }
}

fn guide(content: &str, addition: &str) -> Result<String, String> {
    let title = addition.lines().next().unwrap_or_default();
    match content.lines().any(|line| line == title) {
        true => Ok(content.into()),
        false => Ok(appended(content, addition)),
    }
}

/// The skills that are not there yet.
fn add_skills(plan: &mut Plan, root: &Path, directory: &str) -> Result<(), String> {
    for (name, content) in SKILLS {
        let keep = |old: &str, new: &str| match old.is_empty() {
            true => Ok(new.to_string()),
            false if old == new => Ok(old.to_string()),
            false => Err(
                "there is another version of this skill, delete the file to get the new one"
                    .to_string(),
            ),
        };
        plan.extend(
            root,
            &format!("{directory}/{name}/SKILL.md"),
            "",
            content,
            keep,
        )?;
    }
    Ok(())
}

/// Writes the files of the clients into a project.
pub fn project(root: &Path, clients: &[Client], access: &Access) -> Result<Made, Error> {
    let mut plan = Plan::default();
    let arguments = access.arguments();
    let mut done: Vec<&str> = Vec::new();
    for client in clients {
        let file = client.servers();
        if !done.contains(&file) {
            done.push(file);
            if *client == Client::Codex {
                let list = Json::from(arguments.clone());
                let table = format!(
                    "[mcp_servers.{SERVER}]\ncommand = \"{SERVER}\"\nargs = {list}\ntool_timeout_sec = 600\n"
                );
                plan.extend(root, file, "", &table, toml_server)?;
            } else {
                let server = json!({"type": "stdio", "command": SERVER, "args": arguments});
                plan.extend(root, file, "", &format!("{server:#}"), json_server)?;
            }
        }
        let skills = client.skills();
        if !done.contains(&skills) {
            done.push(skills);
            add_skills(&mut plan, root, skills)?;
        }
    }
    plan.extend(root, "AGENTS.md", "", AGENTS, guide)?;
    let claude = root.join("CLAUDE.md");
    let imports = std::fs::read_to_string(&claude).is_ok_and(|text| text.contains("AGENTS.md"));
    if clients.contains(&Client::Claude) && claude.is_file() && !imports {
        let reason = "Claude Code reads it instead of AGENTS.md";
        plan.by_hand(claude, reason, "@AGENTS.md\n");
    }
    let mut made = plan.write()?;
    made.next.push("`typo3-rust` has to be in the PATH of these programs. Start them again in this directory and allow the server when they ask.".into());
    if !access.allow_write {
        made.next.push(
            "The server only reads. `typo3-rust help ai install` says how to allow changes.".into(),
        );
    }
    Ok(made)
}

/// Writes the skills into the directories of the user. Servers belong to a project.
pub fn user(home: &Path, clients: &[Client]) -> Result<Made, Error> {
    let mut plan = Plan::default();
    let mut done: Vec<&str> = Vec::new();
    for client in clients {
        let directory = match client {
            Client::Claude => ".claude/skills",
            Client::Vscode => ".copilot/skills",
            Client::Cursor | Client::Codex => ".agents/skills",
        };
        if !done.contains(&directory) {
            done.push(directory);
            add_skills(&mut plan, home, directory)?;
        }
    }
    Ok(plan.write()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skills_follow_the_specification() {
        for (name, content) in SKILLS {
            let mut parts = content.splitn(3, "---\n");
            assert_eq!(parts.next(), Some(""), "{name}");
            let head = parts.next().unwrap();
            let head = typo3_site::yaml::parse(head, false).unwrap();
            let head = head.as_array().unwrap();
            assert_eq!(head.get("name").unwrap().to_php_string(), name);
            let description = head.get("description").unwrap().to_php_string();
            assert!(
                description.contains("Use when") || description.contains("Use before"),
                "{name}"
            );
            assert!(
                description.len() <= 1024 && name.len() <= 64 && head.len() == 2,
                "{name}"
            );
            assert!(parts.next().unwrap().lines().count() < 500);
        }
    }

    #[test]
    fn files_of_others_are_extended_or_left_alone() {
        let directory = tempfile::TempDir::new().unwrap();
        let root = directory.path();
        let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
        let mine =
            "{\n  \"mcpServers\": {\n    \"mine\": {\n      \"command\": \"x\"\n    }\n  }\n}\n";
        std::fs::write(root.join(".mcp.json"), mine).unwrap();
        std::fs::create_dir_all(root.join(".codex")).unwrap();
        std::fs::write(root.join(".codex/config.toml"), "model = \"a\" # mine\n").unwrap();
        std::fs::create_dir_all(root.join(".cursor")).unwrap();
        std::fs::write(root.join(".cursor/mcp.json"), "{\"mcpServers\": {}}").unwrap();
        std::fs::write(root.join("AGENTS.md"), "# Mine\n").unwrap();
        std::fs::write(root.join("CLAUDE.md"), "Mine\n").unwrap();
        let own = root.join(".claude/skills/typo3-rust-plugin");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("SKILL.md"), "mine").unwrap();

        let made = project(root, &Client::ALL, &Access::default()).unwrap();
        let servers: Json = serde_json::from_str(&read(".mcp.json")).unwrap();
        assert_eq!(servers["mcpServers"]["mine"]["command"], "x");
        assert_eq!(servers["mcpServers"]["typo3-rust"]["args"], json!(["mcp"]));
        let toml = read(".codex/config.toml");
        assert!(
            toml.starts_with("model = \"a\" # mine\n\n[mcp_servers.typo3-rust]\n"),
            "{toml}"
        );
        assert_eq!(read(".cursor/mcp.json"), "{\"mcpServers\": {}}");
        assert!(read("AGENTS.md").starts_with("# Mine\n\n## TYPO3 Rust\n"));
        assert_eq!(read("CLAUDE.md"), "Mine\n");
        assert_eq!(read(".claude/skills/typo3-rust-plugin/SKILL.md"), "mine");
        assert_eq!(
            read(".agents/skills/typo3-rust-plugin/SKILL.md"),
            SKILLS[1].1
        );
        let by_hand: Vec<String> = made
            .by_hand
            .iter()
            .map(|entry| {
                entry
                    .file
                    .strip_prefix(root.canonicalize().unwrap())
                    .unwrap_or(&entry.file)
                    .display()
                    .to_string()
            })
            .collect();
        assert_eq!(by_hand.len(), 3, "{by_hand:?}");

        // Again: nothing to do
        let before = (read(".mcp.json"), toml, read("AGENTS.md"));
        let again = project(root, &Client::ALL, &Access::default()).unwrap();
        assert!(
            again.created.is_empty() && again.changed.is_empty(),
            "{again:?}"
        );
        assert_eq!(
            before,
            (
                read(".mcp.json"),
                read(".codex/config.toml"),
                read("AGENTS.md")
            )
        );
    }

    #[test]
    fn changes_have_to_be_allowed() {
        let access = Access {
            allow_write: true,
            user: Some("editor".into()),
        };
        assert_eq!(
            access.arguments(),
            ["mcp", "--allow-write", "--user", "editor"]
        );
        assert_eq!(Access::default().arguments(), ["mcp"]);
    }
}
