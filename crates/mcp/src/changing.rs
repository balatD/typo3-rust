//! The tools that change a project. They exist only with `--allow-write`.

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Map, Value as Json, json};
use typo3_core::Tca;
use typo3_database::Row;
use typo3_make::{Answers, Kind, Skeleton, below};
use typo3_project::{Error, Project, snapshots, update};
use typo3_server::local::LocalInstance;

use crate::arguments::{Arguments, Parameter};
use crate::{redact, running};

/// The parameters of a skeleton are the questions of the console.
pub fn make_parameters(skeleton: Skeleton) -> Vec<Parameter> {
    let questions = typo3_make::questions(skeleton, Path::new(""), &Answers::new());
    questions
        .unwrap_or_default()
        .into_iter()
        .map(|question| {
            let description = format!("{}. {}", question.text, question.help);
            // The names of the extensions depend on the project
            let parameter = match &question.kind {
                Kind::Flag => Parameter::choice(question.name, &description, &["no", "yes"]),
                Kind::Choice(choices) if question.name != "extension" => {
                    let choices: Vec<&str> = choices.iter().map(String::as_str).collect();
                    Parameter::choice(question.name, &description, &choices)
                }
                _ => Parameter::text(question.name, &description),
            };
            match question.default.is_none() && question.name != "extension" {
                true if !["title", "record"].contains(&question.name) => parameter.required(),
                _ => parameter,
            }
        })
        .chain((skeleton == Skeleton::Sitepackage).then(|| {
            let help = "The site that uses the theme, or none. Only needed with several sites";
            Parameter::text("site", help)
        }))
        .collect()
}

pub fn make(skeleton: Skeleton, project: &Project, arguments: &Arguments) -> Result<Json, Error> {
    let answers: Answers = arguments
        .iter()
        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
        .filter(|(name, _)| name != "project")
        .collect();
    let root = &project.directory;
    if let Some(directory) = answers.get("directory") {
        below(root, directory)?;
    }
    if let Some(package) = answers
        .get("extension")
        .map(|key| project.packages.iter().find(|package| package.key == *key))
        .unwrap_or(
            project
                .packages
                .first()
                .filter(|_| project.packages.len() == 1),
        )
        && !matches!(skeleton, Skeleton::Extension | Skeleton::Sitepackage)
        && !package.directory.starts_with(root)
    {
        return Err(Error::new(format!(
            "The extension {} lies outside of the project, so it is not changed here.",
            package.key
        )));
    }
    let made = typo3_make::make(skeleton, root, &project.repository, &answers)?;
    let list = |files: &[std::path::PathBuf]| -> Vec<String> {
        let relative = files
            .iter()
            .map(|file| file.strip_prefix(root).unwrap_or(file));
        relative.map(|file| file.display().to_string()).collect()
    };
    let by_hand: Vec<Json> = made
        .by_hand
        .iter()
        .map(|addition| json!({"file": addition.file, "reason": addition.reason, "text": addition.text}))
        .collect();
    Ok(json!({
        "created": list(&made.created),
        "changed": list(&made.changed),
        "removed": list(&made.removed),
        "toDoByHand": by_hand,
        "next": made.next,
    }))
}

pub fn snapshot(project: &Project, arguments: &Arguments) -> Result<Json, Error> {
    let snapshot = snapshots::create(project, arguments.text("name"), None)?;
    Ok(json!({"name": snapshot.name}))
}

pub fn update(project: &Project, _: &Arguments) -> Result<Json, Error> {
    if !project.has_instance() {
        return Err(Error::new("There is no instance yet.").next(
            "Ask the user to run `typo3-rust update`, which shows the password of the administrator once.",
        ));
    }
    let notes = std::cell::RefCell::new(Vec::new());
    update::update(project, &|note| notes.borrow_mut().push(redact::line(note)))?;
    Ok(json!({"done": true, "changes": notes.into_inner()}))
}

/// Runs in a process of its own: Cargo writes to standard output, which belongs to the protocol.
pub fn run_tests(project: &Project, tool: &Path) -> Result<Json, Error> {
    let output = Command::new(tool)
        .args(["test", "--no-animation", "--project"])
        .arg(&project.directory)
        .arg("--repository")
        .arg(&project.repository)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| Error::new(format!("{}: {error}", tool.display())))?;
    let text = [output.stdout, output.stderr].concat();
    let text = String::from_utf8_lossy(&text);
    let is_noise = |line: &&str| line.trim_start().starts_with("Compiling ") || line.is_empty();
    let lines: Vec<String> = text
        .lines()
        .filter(|line| !is_noise(line))
        .map(redact::line)
        .collect();
    let start = lines.len().saturating_sub(200);
    Ok(json!({"passed": output.status.success(), "output": lines[start..].join("\n")}))
}

/// Settings with which a page could change what others may do or see.
const PROTECTED: [(&str, &str); 5] = [
    ("pages", "TSconfig"),
    ("pages", "tsconfig_includes"),
    ("pages", "is_siteroot"),
    ("pages", "module"),
    ("pages", "fe_login_mode"),
];

/// Records of the website, not those that decide about users, files and the system.
fn check_table(tca: &Tca, table: &str) -> Result<(), Error> {
    let ctrl = tca.ctrl(table);
    let has = |name: &str| {
        let value = ctrl.and_then(|ctrl| ctrl.get(name));
        value.is_some_and(typo3_core::tca::php_bool)
    };
    let is_system = table.starts_with("be_")
        || table.starts_with("fe_")
        || [
            "sys_file",
            "sys_file_storage",
            "sys_filemounts",
            "sys_template",
            "backend_layout",
        ]
        .contains(&table);
    if ctrl.is_none()
        || is_system
        || has("adminOnly")
        || has("readOnly")
        || tca.root_level(table) == 1
    {
        return Err(Error::new(format!(
            "Records of \"{table}\" cannot be changed here, only pages, content and other records on pages."
        )));
    }
    Ok(())
}

fn check_field(tca: &Tca, table: &str, field: &str) -> Result<(), Error> {
    let column = tca.columns(table).and_then(|columns| columns.get(field));
    let is_password = column.is_some_and(|column| column["config"]["type"] == "password");
    if column.is_none()
        || is_password
        || PROTECTED.contains(&(table, field))
        || redact::is_secret(field)
    {
        return Err(Error::new(format!(
            "The field \"{field}\" of \"{table}\" does not exist or cannot be changed here."
        ))
        .next("table_definition lists the fields."));
    }
    Ok(())
}

fn text(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        Json::Bool(value) => i32::from(*value).to_string(),
        other => other.to_string(),
    }
}

fn int(record: &Row, column: &str) -> i64 {
    record.get(column).map_or(0, typo3_database::Value::as_int)
}

/// Sends commands to the DataHandler as the backend does it for the user.
struct Editor<'p> {
    site: LocalInstance,
    /// That of the running server, whose page cache has to notice the change.
    port: Option<u16>,
    user: &'p str,
}

impl<'p> Editor<'p> {
    fn new(project: &Project, user: &'p str) -> Result<Self, Error> {
        project.check()?;
        let site = LocalInstance::boot(&project.config()).map_err(|error| Error::new(error.0))?;
        let port = running::port(project)?;
        Ok(Self { site, port, user })
    }

    fn process(&self, form: &[(String, String)]) -> Result<Vec<String>, Error> {
        let encode = |text: &str| typo3_authentication::php::rawurlencode(text);
        let form: Vec<String> = form
            .iter()
            .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
            .collect();
        let failed = |error: typo3_server::Error| Error::new(error.0);
        let host = match self.port {
            Some(port) => format!("127.0.0.1:{port}"),
            None => "localhost".into(),
        };
        let last_log = self.history("SELECT MAX(uid) AS uid FROM sys_log", &[]);
        let session = self.site.log_in(self.user, &host).map_err(failed)?;
        let url = session.url("ajax_record_process", "").map_err(failed)?;
        let request = session.request(&url, Some(form.join("&")));
        let (status, body) = match self.port {
            Some(port) => {
                let answer = running::send(port, &request)?;
                (answer.status, answer.body)
            }
            None => {
                let response = self.site.request(&request);
                (response.status, response.body)
            }
        };
        let answer: Json = serde_json::from_str(&body).map_err(|_| {
            let title = redact::cut(&redact::line(&body), 500);
            Error::new(format!(
                "The backend answered with status {status}: {title}"
            ))
        })?;
        let messages: Vec<String> = answer["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|message| {
                redact::line(&format!(
                    "{}: {}",
                    text(&message["title"]),
                    text(&message["message"])
                ))
            })
            .collect();
        match answer["hasErrors"] == true {
            true if self.are_old_errors(last_log) => Ok(Vec::new()),
            true => Err(Error::new(messages.join(" "))),
            false => Ok(messages),
        }
    }

    /// The backend shows all errors the user got in the same second, also those of the command
    /// before. They are old if the log has no new one.
    fn are_old_errors(&self, last_log: i64) -> bool {
        let count = |comparison: &str| {
            let sql = format!(
                "SELECT COUNT(*) AS uid FROM sys_log WHERE error > 0 AND uid {comparison} :last AND tstamp > :since"
            );
            let since = typo3_server::now() - 5;
            let parameters = [("last", last_log), ("since", since)];
            let parameters = parameters
                .map(|(name, value)| (format!(":{name}"), typo3_database::Value::Int(value)));
            self.history(&sql, &parameters)
        };
        count(">") == 0 && count("<=") > 0
    }

    /// A record as it is in the database, `None` if there is none.
    fn record(&self, table: &str, uid: i64) -> Result<Option<Row>, Error> {
        let connection = &self.site.instance.connection;
        let table = connection.quote_identifier(table);
        let sql = format!("SELECT * FROM {table} WHERE uid = {uid}");
        let rows = connection
            .fetch_all(&sql, &[])
            .map_err(|error| Error::new(error.message))?;
        Ok(rows.into_iter().next())
    }

    /// Whether a record is on the page `target`, or behind the record `-target` on its page.
    fn is_at(&self, table: &str, uid: i64, target: i64) -> Result<bool, Error> {
        let Some(record) = self.record(table, uid)? else {
            return Ok(false);
        };
        if target >= 0 {
            return Ok(int(&record, "pid") == target);
        }
        let Some(before) = self.record(table, -target)? else {
            return Ok(false);
        };
        let ctrl = self.site.instance.tca.ctrl(table);
        let sorting = ctrl.and_then(|ctrl| ctrl.get("sortby")?.as_str());
        let is_behind = sorting.is_none_or(|name| int(&record, name) > int(&before, name));
        Ok(int(&record, "pid") == int(&before, "pid") && is_behind)
    }

    /// The fields of a record that do not have the given values.
    fn stored_otherwise(
        &self,
        table: &str,
        uid: i64,
        fields: &Map<String, Json>,
    ) -> Result<Map<String, Json>, Error> {
        let row = self.record(table, uid)?.ok_or("The record is gone.")?;
        Ok(fields
            .iter()
            .filter_map(|(field, value)| {
                let stored = row.get(field)?.as_string();
                let is_same = stored == text(value);
                (!is_same).then(|| (field.clone(), redact::cut(&stored, 300).into()))
            })
            .collect())
    }

    fn last_history(&self) -> i64 {
        self.history("SELECT MAX(uid) AS uid FROM sys_history", &[])
    }

    fn history(&self, sql: &str, parameters: &[(String, typo3_database::Value)]) -> i64 {
        let rows = self.site.instance.connection.fetch_all(sql, parameters);
        let rows = rows.unwrap_or_default();
        rows.first()
            .and_then(|row| row.get("uid"))
            .map_or(0, |uid| uid.as_int())
    }

    /// The first record of the table created since an entry of the history.
    fn created_since(&self, entry: i64, table: &str) -> Option<i64> {
        let sql = "SELECT recuid AS uid FROM sys_history WHERE uid > :entry AND tablename = :table AND actiontype = 1 ORDER BY uid LIMIT 1";
        let parameters = [
            (":entry".to_string(), typo3_database::Value::Int(entry)),
            (":table".to_string(), typo3_database::Value::from(table)),
        ];
        Some(self.history(sql, &parameters)).filter(|uid| *uid > 0)
    }
}

/// A page, or the record it comes after: "page" and "after" of the arguments.
fn target(arguments: &Arguments) -> Result<Option<i64>, Error> {
    match (arguments.integer("page"), arguments.integer("after")) {
        (Some(_), Some(_)) => Err(Error::new("Either \"page\" or \"after\", not both.")),
        (page, None) => Ok(page),
        (None, Some(record)) => Ok(Some(-record)),
    }
}

pub fn save_record(project: &Project, user: &str, arguments: &Arguments) -> Result<Json, Error> {
    let table = arguments.required("table");
    let fields: Map<String, Json> = arguments.fields("fields");
    if fields.is_empty() {
        return Err(Error::new("\"fields\" is empty."));
    }
    let editor = Editor::new(project, user)?;
    let tca = &editor.site.instance.tca;
    check_table(tca, table)?;
    for field in fields.keys() {
        check_field(tca, table, field)?;
    }
    let uid = arguments.integer("uid");
    let target = target(arguments)?;
    let identifier = match (uid, target) {
        (Some(uid), None) => uid.to_string(),
        (None, Some(_)) => "NEW1".into(),
        _ => {
            return Err(Error::new(
                "\"uid\" changes a record, \"page\" or \"after\" creates one.",
            ));
        }
    };
    let name = |field: &str| format!("data[{table}][{identifier}][{field}]");
    let mut form: Vec<(String, String)> = fields
        .iter()
        .map(|(field, value)| (name(field), text(value)))
        .collect();
    if let Some(target) = target {
        form.push((name("pid"), target.to_string()));
    }
    let entry = editor.last_history();
    let messages = editor.process(&form)?;
    let uid = match uid {
        Some(uid) => uid,
        None => editor.created_since(entry, table).ok_or_else(|| {
            Error::new("The backend did not create the record.")
                .next("Check the rights of the user on this page.")
        })?,
    };
    let mut answer = json!({"table": table, "uid": uid, "messages": messages});
    let other = editor.stored_otherwise(table, uid, &fields)?;
    if !other.is_empty() {
        let note = "These fields have another value than the given one: the user has no right for the field, or the backend adapted the value.";
        answer["storedOtherwise"] = other.into();
        answer["note"] = note.into();
    }
    Ok(answer)
}

pub fn record_command(project: &Project, user: &str, arguments: &Arguments) -> Result<Json, Error> {
    let table = arguments.required("table");
    let uid = arguments.integer("uid").unwrap_or(0);
    let command = arguments.required("command");
    let editor = Editor::new(project, user)?;
    let tca = &editor.site.instance.tca;
    check_table(tca, table)?;
    let target = target(arguments)?;
    if editor.record(table, uid)?.is_none() {
        return Err(Error::new(format!(
            "There is no record {uid} in \"{table}\"."
        )));
    }
    let needs = |what: &str| Error::new(format!("\"{command}\" needs {what}."));
    let form = match command {
        "hide" | "show" => {
            let field = tca
                .disabled_field(table)
                .ok_or_else(|| Error::new(format!("Records of \"{table}\" cannot be hidden.")))?;
            let value = if command == "hide" { "1" } else { "0" };
            (format!("data[{table}][{uid}][{field}]"), value.to_string())
        }
        "delete" => (format!("cmd[{table}][{uid}][delete]"), "1".into()),
        "translate" => {
            let language = arguments.integer("language");
            let language = language.ok_or_else(|| needs("\"language\""))?;
            (
                format!("cmd[{table}][{uid}][localize]"),
                language.to_string(),
            )
        }
        _ => {
            let target = target.ok_or_else(|| needs("\"page\" or \"after\""))?;
            (
                format!("cmd[{table}][{uid}][{command}]"),
                target.to_string(),
            )
        }
    };
    let entry = editor.last_history();
    let messages = editor.process(&[form])?;
    // Not every refusal is an error for the DataHandler, some it only ignores
    let created = editor.created_since(entry, table);
    let is_done = match command {
        "hide" | "show" => {
            let field = tca.disabled_field(table).unwrap_or_default();
            let record = editor.record(table, uid)?;
            record.is_some_and(|record| int(&record, &field) == i64::from(command == "hide"))
        }
        "delete" => {
            let field = tca.soft_delete_field(table).unwrap_or_default();
            let record = editor.record(table, uid)?;
            record.is_none_or(|record| int(&record, &field) == 1)
        }
        "move" => editor.is_at(table, uid, target.unwrap_or(0))?,
        "copy" => match created {
            Some(created) => editor.is_at(table, created, target.unwrap_or(0))?,
            None => false,
        },
        _ => match created {
            Some(created) => {
                let field = tca.language_field(table).unwrap_or_default();
                let record = editor.record(table, created)?;
                record.is_some_and(|record| {
                    Some(int(&record, &field)) == arguments.integer("language")
                })
            }
            None => false,
        },
    };
    if !is_done {
        let message = format!("\"{command}\" had no effect on record {uid} of \"{table}\".");
        return Err(Error::new(message)
            .next("The user probably has no right for it, or the record cannot be there."));
    }
    let mut answer = json!({"table": table, "uid": uid, "command": command, "messages": messages});
    if ["copy", "translate"].contains(&command) {
        answer["createdUid"] = created.into();
    }
    Ok(answer)
}
