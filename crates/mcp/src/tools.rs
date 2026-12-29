//! The list of tools: what an assistant reads about them, and what runs.

use serde_json::Value as Json;
use typo3_make::Skeleton;
use typo3_project::{Error, Project};

use crate::arguments::{Arguments, Parameter, paging};
use crate::{changing, reading, rendering, running};

/// What a tool may do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Effect {
    /// Nothing in the project changes, and no code of it runs.
    Reads,
    /// Adds something.
    Adds,
    /// Changes or removes what is there.
    Changes,
}

pub enum Run {
    Project(fn(&Project, &Arguments) -> Result<Json, Error>),
    /// With the backend user of the options.
    Editor(fn(&Project, &str, &Arguments) -> Result<Json, Error>),
    Make(Skeleton),
    Tests,
    Projects,
    Search,
    Documentation,
}

pub struct Tool {
    pub name: String,
    pub title: String,
    pub description: String,
    pub parameters: Vec<Parameter>,
    pub effect: Effect,
    /// Whether the answer has texts that others wrote.
    pub has_content: bool,
    pub run: Run,
}

fn tool(name: &str, title: &str, description: &str, run: Run) -> Tool {
    Tool {
        name: name.into(),
        title: title.into(),
        description: description.into(),
        parameters: Vec::new(),
        effect: Effect::Reads,
        has_content: false,
        run,
    }
}

impl Tool {
    fn with(mut self, parameters: impl IntoIterator<Item = Parameter>) -> Self {
        self.parameters.extend(parameters);
        self
    }

    fn content(mut self) -> Self {
        self.has_content = true;
        self
    }

    fn effect(mut self, effect: Effect) -> Self {
        self.effect = effect;
        self
    }
}

const PAGE: &str = "The uid of a page, see page_tree";

/// The tools of a server with these options.
pub fn tools(allow_write: bool, has_user: bool, has_several_projects: bool) -> Vec<Tool> {
    let text = Parameter::text;
    let integer = Parameter::integer;
    let mut tools = vec![
        tool("projects", "Projects", "The projects this server works on: name, directory, extensions, and whether the server runs, with its address.", Run::Projects),
        tool("log", "Log", "The end of the log of the server: starts, errors of the compiler and of the configuration, requests.", Run::Project(running::log))
            .with([text("search", "Only lines that contain this text"), integer("lines", "At most so many lines, up to 500 (default: 100)", 1)])
            .content(),
        tool("requests", "Last requests", "The last requests of the running server with status and duration, the newest first. For status 501 the missing feature, for 500 the error, for 200 what the page shows only as \"Oops, an error occurred!\".", Run::Project(running::requests))
            .with([Parameter::choice("only", "problems: only requests with a status from 400 or an error inside of the page", &["problems"])])
            .with(paging())
            .content(),
        tool("snapshots", "Snapshots", "The saved states of the project, the newest first. The user restores one with `typo3-rust snapshot restore <name>`.", Run::Project(reading::snapshots)),
        tool("check", "Check the configuration", "Reads all configuration files (YAML, TCA, sites) as the server does at its start and names the first error with file and entry. Also says if the database is out of date. Use it after changing files.", Run::Project(reading::check)),
        tool("sites", "Sites", "The sites with their address, languages, site sets and settings.", Run::Project(reading::sites)).content(),
        tool("page_tree", "Page tree", "The pages with uid, title, slug, type (1 page, 3 link, 4 shortcut, 254 folder) and level, hidden ones included.", Run::Project(reading::page_tree))
            .with([integer("page", "Start at this page (default: all)", 0), integer("depth", "Levels below it (default: 4)", 0)])
            .with(paging())
            .content(),
        tool("page_content", "Content of a page", "A page and its content elements in their order, hidden ones included. Empty fields are left out, long texts are cut; records with a uid shows one element completely.", Run::Project(reading::page_content))
            .with([integer("page", PAGE, 1).required(), integer("language", "Only this language id, 0 is the default language", 0)])
            .with(paging())
            .content(),
        tool("records", "Records", "Records of any table with TCA, such as those of extensions. Users have only name and state; website users, passwords and secrets are never available.", Run::Project(reading::records))
            .with([text("table", "For example tt_content, see table_definition").required(), integer("uid", "Only this record, with complete texts", 1), integer("page", "Only records on this page", 0), integer("language", "Only this language id", 0)])
            .with(paging())
            .content(),
        tool("render_page", "Rendered page", "Requests a page of the website as a visitor who is not logged in: status, title and text, or the HTML. An error (500) or missing feature (501) is in the body with its reason.", Run::Project(rendering::render))
            .with([
                text("path", "The path, such as /about, see the slugs in page_tree and the base of the language in sites").required(),
                text("site", "The name of the site, if it has an own domain"),
                Parameter::choice("format", "text (default) or html", &["text", "html"]),
                integer("offset", "Skip so many characters, see nextOffset", 0),
            ])
            .content(),
        tool("table_definition", "Table definition (TCA)", "Without arguments the list of tables; with a table its settings, the types of its fields and its record types; with a field or type its complete definition.", Run::Project(reading::table_definition))
            .with([text("table", "For example tt_content"), text("field", "A field of the table"), text("type", "A record type, for tt_content a CType")])
            .with(paging()),
        tool("typoscript", "TypoScript and TSconfig of a page", "The active TypoScript setup or page TSconfig of a page, conditions included, as lines like \"page.10 = PAGEVIEW\".", Run::Project(reading::typoscript))
            .with([
                integer("page", PAGE, 1).required(),
                Parameter::choice("kind", "setup (default) or tsconfig", &["setup", "tsconfig"]),
                text("path", "Only this part, such as page.10 or mod.web_layout"),
            ])
            .with(paging())
            .content(),
        tool("routes", "Backend routes", "The routes of backend and modules with path, target and access.", Run::Project(reading::routes))
            .with([text("search", "Only routes that contain this text")])
            .with(paging()),
        tool("configuration", "Active configuration", "TYPO3_CONF_VARS as lines like \"FE.debug = false\". Texts set by this instance that may be secrets are \"(not shown)\"; the settings of database and scheduler are missing.", Run::Project(reading::configuration))
            .with([
                text("path", "Only this part, such as SYS or RTE.Presets"),
                Parameter::choice("only", "changed: only what differs from the default of TYPO3", &["changed"]),
            ])
            .with(paging()),
        tool("uncalled_registrations", "Registrations without effect", "What extensions register and no Rust code calls, such as hooks and middlewares. Entries \"this check does not take place\" are a security problem.", Run::Project(reading::uncalled)).with(paging()),
        tool("check_pages", "Check all pages", "Requests every page as a visitor who is not logged in, with the links and sitemaps on them, and groups what does not work by its cause. It can take a minute. A page with content that is left out has status 200 and is only named here.", Run::Project(reading::check_pages))
            .with([text("site", "Only this site, see sites"), integer("requests", "The most requests (default: 500)", 1)])
            .with(paging())
            .content(),
        tool("import_report", "Report of the import", "What `typo3-rust import` took over from TYPO3 (PHP): findings with area, severity (summary, taken, decision, unsupported, note), what to do, and the place in the original.", Run::Project(reading::import_report))
            .with([Parameter::choice("severity", "Only these findings", &["summary", "taken", "decision", "unsupported", "note"])])
            .with(paging())
            .content(),
        tool("docs_search", "Search the documentation", "Finds pages of the documentation of TYPO3 Rust and of TYPO3 with all given words. Search in English.", Run::Search)
            .with([text("query", "One or a few words, such as addRecordType").required(), Parameter::choice("in", "rust: only the documentation of TYPO3 Rust", &["rust"])])
            .with(paging()),
        tool("docs_read", "Read the documentation", "A page found by docs_search, in parts of 300 lines.", Run::Documentation)
            .with([text("path", "The path in the result of docs_search").required()])
            .with(paging()),
    ];
    if allow_write {
        for skeleton in Skeleton::ALL {
            let description = format!(
                "Creates {} Files that exist are only extended; what cannot be added safely comes back as text in toDoByHand.",
                skeleton.description().to_lowercase() + "."
            );
            let name = format!("make_{}", skeleton.name());
            tools.push(
                tool(
                    &name,
                    &format!("Create: {}", skeleton.name()),
                    &description,
                    Run::Make(skeleton),
                )
                .with(changing::make_parameters(skeleton))
                .effect(Effect::Adds),
            );
        }
        tools.push(
            tool("snapshot", "Take a snapshot", "Saves database, files and settings of the project. The first change of a session does this by itself.", Run::Project(changing::snapshot))
                .with([text("name", "Lower case letters, digits and hyphens (default: the time)")])
                .effect(Effect::Adds),
        );
        tools.push(
            tool("update", "Update the instance", "Brings the list of extensions and the database up to date after changes of extensions or TCA. Adds tables and fields, removes nothing.", Run::Project(changing::update)).effect(Effect::Adds),
        );
        tools.push(
            tool("run_tests", "Run the tests", "Builds the extensions of the project and runs their tests on copies of the instance. The first build takes minutes.", Run::Tests).effect(Effect::Adds),
        );
    }
    if allow_write && has_user {
        let place = [
            integer(
                "page",
                "The page the record goes to, as its first record",
                0,
            ),
            integer(
                "after",
                "Instead of a page: the uid of the record it comes after",
                1,
            ),
        ];
        tools.push(
            tool("save_record", "Save a record", "Creates a record (with page or after) or changes one (with uid), with the rights of a backend user. Set hidden to 1 for a draft. table_definition shows the fields.", Run::Editor(changing::save_record))
                .with([text("table", "For example pages or tt_content").required(), Parameter::fields("fields", "The fields with their values, such as {\"CType\": \"text\", \"header\": \"Hello\"}").required(), integer("uid", "The record to change", 1)])
                .with(place)
                .effect(Effect::Changes),
        );
        let place = [
            integer("page", "move, copy: the target page", 0),
            integer(
                "after",
                "move, copy: the uid of the record it comes after",
                1,
            ),
        ];
        tools.push(
            tool("record_command", "Hide, move, copy, translate or delete a record", "Runs a command on a record, with the rights of a backend user. Deleting a page or element is only undone by restoring the snapshot.", Run::Editor(changing::record_command))
                .with([text("table", "For example tt_content").required(), integer("uid", "The record", 1).required(), Parameter::choice("command", "What to do", &["hide", "show", "move", "copy", "translate", "delete"]).required()])
                .with(place)
                .with([integer("language", "translate: the language id, see sites", 1)])
                .effect(Effect::Changes),
        );
    }
    if has_several_projects {
        for tool in &mut tools {
            if !matches!(tool.run, Run::Projects | Run::Search | Run::Documentation) {
                let help = "The name of the project, see projects";
                tool.parameters.push(text("project", help).required());
            }
        }
    }
    tools
}
