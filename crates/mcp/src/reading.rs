//! The tools that only read.

use serde_json::{Map, Value as Json, json};
use typo3_authentication::php::to_string;
use typo3_authentication::row_to_array;
use typo3_database::Row;
use typo3_frontend::{NormalizedParams, ProxyConfiguration};
use typo3_page::{Context, DateTimeAspect, Globals};
use typo3_project::import::report;
use typo3_project::project::read;
use typo3_project::{Error, Project, event, snapshots as saved, update};

use typo3_server::environment::to_json;
use typo3_server::pages::{Options, Verdict, check_instance};

use crate::arguments::{Arguments, page};
use crate::reader::{Links, Reader};
use crate::redact::{self, cut};

type Answer = Result<Json, Error>;

fn int(row: &Row, column: &str) -> i64 {
    row.get(column).map_or(0, typo3_database::Value::as_int)
}

pub fn check(project: &Project, arguments: &Arguments) -> Answer {
    let links = Links::new(project)?;
    let mut problems = Vec::new();
    // The server leaves out a site with an invalid file
    problems.extend(
        sites(project, arguments)
            .err()
            .map(|error| error.to_string()),
    );
    match links.environment() {
        Err(error) => problems.push(error.to_string()),
        Ok(_) => {
            if let Err(error) = Reader::new(project) {
                problems.push(format!("the site does not boot: {error}"));
            }
            match update::check(&links.project) {
                Ok(message) => problems.extend(message),
                Err(error) => problems.push(error),
            }
        }
    }
    let problems: Vec<String> = problems.iter().map(|text| redact::line(text)).collect();
    Ok(json!({"valid": problems.is_empty(), "problems": problems}))
}

pub fn snapshots(project: &Project, _: &Arguments) -> Answer {
    let snapshots = saved::list(project)?;
    let describe = |snapshot: &saved::Snapshot| {
        let created = event::local(snapshot.created, "%Y-%m-%d %H:%M");
        json!({"name": snapshot.name, "created": created, "reason": snapshot.reason})
    };
    Ok(snapshots.iter().map(describe).collect())
}

pub fn uncalled(project: &Project, arguments: &Arguments) -> Answer {
    let environment = Links::new(project)?.environment()?;
    let entries = typo3_backend::snapshot::uncalled(&environment).unwrap_or_default();
    let entries: Vec<String> = entries.iter().map(ToString::to_string).collect();
    Ok(page(entries, arguments, 100))
}

pub fn check_pages(project: &Project, arguments: &Arguments) -> Answer {
    let limit = arguments.integer("requests").unwrap_or(500);
    let options = Options {
        limit: limit.clamp(1, 5000) as usize,
        site: arguments.text("site").map(str::to_string),
        compare: None,
        login: None,
    };
    let reader = Reader::new(project)?;
    let report = check_instance(reader.site(), &options, &|_| {})
        .map_err(|error| Error::new(error.to_string()))?;
    let causes = report.causes().into_iter().map(|cause| {
        let pages = cause.examples.iter().map(|index| {
            let page = &report.pages[*index];
            json!({"path": page.path, "page": page.page, "language": page.language, "status": page.status})
        });
        json!({
            "cause": redact::line(&cause.text),
            "pages": cause.pages,
            "elementsLeftOut": cause.elements,
            "examples": pages.collect::<Vec<_>>(),
        })
    });
    let mut answer = page(causes.collect::<Vec<_>>(), arguments, 50);
    answer["requested"] = report.pages.len().into();
    answer["complete"] = report.count(Verdict::Good).into();
    answer["incomplete"] = report.incomplete().into();
    answer["needLogin"] = report.count(Verdict::Login).into();
    answer["notRequested"] = report.skipped.into();
    if project.has_code() {
        answer["note"] = "This comes from a copy without the Rust code of the extensions: their plugins count as missing. `typo3-rust check` builds the project with it.".into();
    }
    Ok(answer)
}

pub fn import_report(project: &Project, arguments: &Arguments) -> Answer {
    let file = project.directory.join(report::JSON);
    if !file.is_file() {
        return Err(Error::new(
            "This project was not imported, or its report was deleted.",
        ));
    }
    let report: Json = serde_json::from_str(&read(&file)?)
        .map_err(|error| Error::new(format!("{}: {error}", file.display())))?;
    let findings = report["findings"].as_array().into_iter().flatten();
    let severity = arguments.text("severity");
    let findings = findings
        .filter(|finding| severity.is_none_or(|severity| finding["severity"] == severity))
        .cloned();
    Ok(page(findings.collect::<Vec<Json>>(), arguments, 50))
}

pub fn sites(project: &Project, _: &Arguments) -> Answer {
    let directory = project.instance.join("typo3conf/sites");
    let mut sites = Map::new();
    let mut entries: Vec<_> = std::fs::read_dir(&directory)
        .map_err(|error| Error::new(format!("{}: {error}", directory.display())))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    entries.sort();
    for site in entries {
        let mut files = Map::new();
        for name in ["config", "settings"] {
            let file = site.join(format!("{name}.yaml"));
            if !file.is_file() {
                continue;
            }
            // Placeholders such as %env(NAME)% stay as they are
            let value = typo3_site::yaml::parse(&read(&file)?, false)
                .map_err(|error| Error::new(format!("{}: {}", file.display(), error.message)))?;
            files.insert(name.into(), redact::file(to_json(&value)));
        }
        if !files.is_empty() {
            let name = site.file_name().unwrap_or_default().to_string_lossy();
            sites.insert(name.into_owned(), files.into());
        }
    }
    Ok(sites.into())
}

pub fn page_tree(project: &Project, arguments: &Arguments) -> Answer {
    let reader = Reader::new(project)?;
    let sql =
        "SELECT * FROM pages WHERE deleted = 0 AND sys_language_uid = 0 ORDER BY sorting, uid";
    let rows = reader.rows(sql, &[])?;
    let start = arguments.integer("page").unwrap_or(0);
    let depth = arguments.integer("depth").unwrap_or(4);
    let mut pages = Vec::new();
    // Depth first; each page only once, whatever the records say
    let mut open: Vec<(i64, i64)> = vec![(start, 0)];
    let mut seen = std::collections::HashSet::from([start]);
    while let Some((uid, level)) = open.pop() {
        if let Some(row) = rows.iter().find(|row| int(row, "uid") == uid) {
            let text = |column: &str| row.get(column).map(|value| value.as_string());
            let mut entry = json!({
                "uid": uid,
                "pid": int(row, "pid"),
                "level": level,
                "title": text("title"),
                "slug": text("slug"),
                "type": int(row, "doktype"),
            });
            for (name, column) in [("hidden", "hidden"), ("siteRoot", "is_siteroot")] {
                if int(row, column) != 0 {
                    entry[name] = true.into();
                }
            }
            let layout = text("backend_layout").filter(|layout| !layout.is_empty());
            if let Some(layout) = layout {
                entry["backendLayout"] = layout.into();
            }
            pages.push(entry);
        }
        if level < depth {
            let children: Vec<i64> = rows
                .iter()
                .filter(|row| int(row, "pid") == uid)
                .map(|row| int(row, "uid"))
                .filter(|child| seen.insert(*child))
                .collect();
            open.extend(children.into_iter().rev().map(|child| (child, level + 1)));
        }
    }
    Ok(page(pages, arguments, 100))
}

/// Records of a table as they may be shown, hidden ones included.
pub fn records(project: &Project, arguments: &Arguments) -> Answer {
    let reader = Reader::new(project)?;
    records_of(&reader, arguments.required("table"), arguments)
}

fn records_of(reader: &Reader, table: &str, arguments: &Arguments) -> Answer {
    let instance = &reader.site().instance;
    let tca = &instance.tca;
    if !redact::is_readable(tca, table) {
        return Err(
            Error::new(format!("Records of \"{table}\" are not available here."))
                .next("table_definition lists the tables."),
        );
    }
    let quote = |name: &str| instance.connection.quote_identifier(name);
    let mut conditions = vec!["1 = 1".to_string()];
    if let Some(deleted) = tca.soft_delete_field(table) {
        conditions.push(format!("{} = 0", quote(&deleted)));
    }
    let mut parameters = Vec::new();
    for (name, column) in [
        ("uid", Some("uid".to_string())),
        ("page", Some("pid".to_string())),
        ("language", tca.language_field(table)),
    ] {
        if let (Some(value), Some(column)) = (arguments.integer(name), column) {
            conditions.push(format!("{} = :{name}", quote(&column)));
            parameters.push((name, value));
        }
    }
    let order = match tca
        .ctrl(table)
        .and_then(|ctrl| ctrl.get("sortby")?.as_str())
    {
        Some(sorting) => format!("{}, uid", quote(sorting)),
        None => "uid".into(),
    };
    let sql = format!(
        "SELECT * FROM {} WHERE {} ORDER BY {order}",
        quote(table),
        conditions.join(" AND ")
    );
    let rows = reader.rows(&sql, &parameters)?;
    // One record alone is shown completely
    let length = if arguments.integer("uid").is_some() {
        50_000
    } else {
        1000
    };
    let records = rows
        .iter()
        .map(|row| redact::record(tca, table, row, length));
    Ok(page(records.collect(), arguments, 50))
}

pub fn page_content(project: &Project, arguments: &Arguments) -> Answer {
    let reader = Reader::new(project)?;
    let uid = arguments.integer("page").unwrap_or(0);
    let sql = "SELECT * FROM pages WHERE uid = :uid AND deleted = 0";
    let rows = reader.rows(sql, &[("uid", uid)])?;
    let row = rows.first().ok_or_else(|| {
        Error::new(format!("There is no page {uid}.")).next("page_tree lists the pages.")
    })?;
    let mut answer = records_of(&reader, "tt_content", arguments)?;
    let tca = &reader.site().instance.tca;
    answer["page"] = redact::record(tca, "pages", row, 1000);
    Ok(answer)
}

pub fn table_definition(project: &Project, arguments: &Arguments) -> Answer {
    let environment = Links::new(project)?.environment()?;
    let tables = &environment["tca"];
    let Some(table) = arguments.text("table") else {
        let all = tables.as_object().into_iter().flatten();
        let list = all.map(|(name, table)| json!({"table": name, "title": table["ctrl"]["title"]}));
        return Ok(page(list.collect(), arguments, 100));
    };
    let definition = tables.get(table).ok_or_else(|| {
        Error::new(format!("There is no table \"{table}\"."))
            .next("table_definition without a table lists them.")
    })?;
    if let Some(field) = arguments.text("field") {
        return definition["columns"]
            .get(field)
            .cloned()
            .ok_or_else(|| Error::new(format!("\"{table}\" has no field \"{field}\".")));
    }
    if let Some(record_type) = arguments.text("type") {
        return definition["types"]
            .get(record_type)
            .cloned()
            .ok_or_else(|| Error::new(format!("\"{table}\" has no type \"{record_type}\".")));
    }
    let columns: Map<String, Json> = definition["columns"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, column)| (name.clone(), column["config"]["type"].clone()))
        .collect();
    let types = definition["types"].as_object().into_iter().flatten();
    let types: Vec<&String> = types.map(|(name, _)| name).collect();
    Ok(json!({"ctrl": definition["ctrl"], "columns": columns, "types": types}))
}

/// Lines such as `page.10 = TEXT` of an array of TypoScript.
fn typoscript_lines(array: &typo3_php::Array, prefix: &str, lines: &mut Vec<String>) {
    for (key, value) in array.iter() {
        let key = match key {
            typo3_php::Key::Int(key) => key.to_string(),
            typo3_php::Key::String(key) => String::from_utf8_lossy(key).into_owned(),
        };
        match value {
            typo3_php::Value::Array(nested) => {
                typoscript_lines(nested, &format!("{prefix}{key}"), lines)
            }
            value => {
                let value = match redact::is_secret(&key) {
                    true => redact::HIDDEN.into(),
                    false => cut(&redact::line(&to_string(value)), 500),
                };
                lines.push(format!("{prefix}{key} = {value}"));
            }
        }
    }
}

/// The lines at a path or below it.
fn at_path(lines: Vec<String>, path: Option<&str>) -> Vec<String> {
    let Some(path) = path.map(|path| path.trim_end_matches('.')) else {
        return lines;
    };
    let is_below = |line: &String| {
        line.strip_prefix(path)
            .is_some_and(|rest| rest.starts_with(['.', ' ']))
    };
    lines.into_iter().filter(is_below).collect()
}

/// The page and those above it, the uppermost first.
fn root_line(reader: &Reader, page: i64) -> Result<Vec<Row>, Error> {
    let mut root_line: Vec<Row> = Vec::new();
    let mut uid = page;
    while uid > 0 && root_line.iter().all(|row| int(row, "uid") != uid) {
        let sql = "SELECT * FROM pages WHERE uid = :uid AND deleted = 0";
        let rows = reader.rows(sql, &[("uid", uid)])?;
        let row = rows.into_iter().next().ok_or_else(|| {
            Error::new(format!("There is no page {uid}.")).next("page_tree lists the pages.")
        })?;
        uid = int(&row, "pid");
        root_line.push(row);
    }
    root_line.reverse();
    Ok(root_line)
}

fn context() -> (Context, Globals) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64);
    let context = Context {
        date: DateTimeAspect { timestamp: now },
        ..Context::default()
    };
    let globals = Globals {
        sim_exec_time: now,
        sim_access_time: now - now % 60,
        enable_mount_pids: false,
        hide_pages_if_not_translated_by_default: false,
    };
    (context, globals)
}

pub fn typoscript(project: &Project, arguments: &Arguments) -> Answer {
    let reader = Reader::new(project)?;
    let instance = &reader.site().instance;
    let uid = arguments.integer("page").unwrap_or(0);
    let root_line = root_line(&reader, uid)?;
    let (context, globals) = context();
    let failed = |error: typo3_frontend::Error| Error::new(error.to_string());
    let array = if arguments.text("kind") == Some("tsconfig") {
        let rows: Vec<typo3_php::Array> = root_line.iter().map(row_to_array).collect();
        let page = rows.last().cloned().unwrap_or_default();
        typo3_frontend::backend_page_ts_config(instance, &context, None, uid, &rows, &page, "")
            .map_err(failed)?
    } else {
        let request = typo3_backend::http::IncomingRequest {
            method: "GET".into(),
            url: "http://localhost/".into(),
            ..Default::default()
        };
        let public_path = &instance.environment.public_path;
        let request = typo3_backend::http::server_request(&request, public_path)
            .map_err(|error| Error::new(error.to_string()))?;
        let params = NormalizedParams::from_server_params(
            &request.server_params,
            &ProxyConfiguration::default(),
            &format!("{public_path}/index.php"),
            public_path,
        );
        let setup = typo3_frontend::backend_typoscript_setup(
            instance, &request, &params, &context, globals, None, uid,
        );
        (*setup.map_err(failed)?).clone()
    };
    let mut lines = Vec::new();
    typoscript_lines(&array, "", &mut lines);
    Ok(page(at_path(lines, arguments.text("path")), arguments, 200))
}

pub fn routes(project: &Project, arguments: &Arguments) -> Answer {
    let environment = Links::new(project)?.environment()?;
    let search = arguments.text("search").unwrap_or_default().to_lowercase();
    let mut routes = Vec::new();
    for (name, route) in environment["routes"].as_object().into_iter().flatten() {
        let entry = json!({
            "route": name,
            "path": route["path"],
            "target": route["target"],
            "access": route["access"],
            "methods": route["methods"],
        });
        let entry: Map<String, Json> = match entry {
            Json::Object(entry) => entry.into_iter().filter(|(_, v)| !v.is_null()).collect(),
            _ => Map::new(),
        };
        let entry = Json::from(entry);
        if entry.to_string().to_lowercase().contains(&search) {
            routes.push(entry);
        }
    }
    Ok(page(routes, arguments, 100))
}

fn flat(value: &Json, path: &str, into: &mut Vec<(String, Json)>) {
    let join = |key: &str| match path.is_empty() {
        true => key.to_string(),
        false => format!("{path}.{key}"),
    };
    match value {
        Json::Object(map) if !map.is_empty() => {
            for (key, value) in map {
                flat(value, &join(key), into);
            }
        }
        Json::Array(list) if !list.is_empty() => {
            for (index, value) in list.iter().enumerate() {
                flat(value, &join(&index.to_string()), into);
            }
        }
        value => into.push((path.to_string(), value.clone())),
    }
}

/// `TYPO3_CONF_VARS`: the default of TYPO3, and what this instance and its extensions made of it.
pub fn configuration(project: &Project, arguments: &Arguments) -> Answer {
    let links = Links::new(project)?;
    let environment = links.environment()?;
    let core = typo3_core::Package {
        key: "core".into(),
        composer_name: None,
        path: format!("{}/typo3/sysext/core/", project.repository.display()),
    };
    let default = typo3_configuration::load(&core, "Configuration/DefaultConfiguration")
        .map_err(|error| Error::new(error.message))?;
    let default = default.map(|value| to_json(&value)).unwrap_or_default();
    let (mut defaults, mut settings) = (Vec::new(), Vec::new());
    flat(&default, "", &mut defaults);
    flat(&environment["confVars"], "", &mut settings);
    let defaults: std::collections::HashMap<String, Json> = defaults.into_iter().collect();
    let is_changed = arguments.text("only") == Some("changed");
    let lines: Vec<String> = settings
        .iter()
        .filter(|(path, value)| !is_changed || defaults.get(path) != Some(value))
        .map(|(path, value)| {
            let value = redact::setting(path, value, defaults.get(path));
            format!("{path} = {}", cut(&value, 300))
        })
        .collect();
    Ok(page(at_path(lines, arguments.text("path")), arguments, 200))
}
