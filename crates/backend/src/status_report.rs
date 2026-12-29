//! The status report of EXT:reports (`StatusReportController`, `system_reports_status`): the
//! checks of upstream that mean the same here, and own ones about the Rust server and what it
//! knows of the instance. `docs/Status.md` explains each.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use typo3_configuration::uncalled::{MAY_HOLD, Registration};
use typo3_core::path::DEFAULT_FILE_DENY_PATTERN;
use typo3_core::{Package, PackageManager};
use typo3_database::{Restrictions, Value as DatabaseValue};
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};
use typo3_resource::file::AnyFile;
use typo3_resource::folder::{FilterMode, Folder};
use typo3_resource::imaging::command::{exec, image_magick_command};
use typo3_resource::imaging::graphical_functions::GraphicalFunctions;
use typo3_resource::storage::{Consistency, ResourceStorage};
use typo3_resource::{Fal, file_name_validator, mime, storage_repository};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::fal::fal_error;
use crate::form_engine::sprintf;
use crate::php::{htmlspecialchars, path, to_int};
use crate::shell::{Shell, typo3_version};
use crate::template::ModuleTemplate;
use crate::view::{fluid_error, value_string};

const LABELS: &str = "LLL:EXT:reports/Resources/Private/Language/locallang_reports.xlf:";
const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
const REDIRECTS: &str = "LLL:EXT:redirects/Resources/Private/Language/locallang_reports.xlf:";
const MAX_FILES: usize = 100;
/// The password of the demo and of new projects.
const KNOWN_PASSWORD: &str = "password";
/// Checking a password takes long on purpose, and the server handles one request at a time.
const MAX_PASSWORD_CHECKS: usize = 10;

fn database_error(error: typo3_database::Error) -> Error {
    typo3_authentication::database::database_error(error)
}

/// `ContextualFeedbackSeverity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Severity {
    Notice = -2,
    Info = -1,
    Ok = 0,
    Warning = 1,
    Error = 2,
}

impl Severity {
    fn css_class(self) -> &'static str {
        match self {
            Self::Notice => "notice",
            Self::Info => "info",
            Self::Ok => "success",
            Self::Warning => "warning",
            Self::Error => "danger",
        }
    }
}

/// `TYPO3\CMS\Reports\Status`. The message is HTML.
struct Status {
    title: String,
    value: String,
    message: String,
    severity: Severity,
}

impl Status {
    fn new(
        title: impl Into<String>,
        value: impl Into<String>,
        message: impl Into<String>,
        severity: Severity,
    ) -> Self {
        Self {
            title: title.into(),
            value: value.into(),
            message: message.into(),
            severity,
        }
    }

    fn to_value(&self) -> Value {
        let severity: Array = [
            ("value", Value::Int(self.severity as i64)),
            ("cssClass", Value::from(self.severity.css_class())),
        ]
        .into_iter()
        .collect();
        let status: Array = [
            ("title", Value::from(self.title.as_str())),
            ("value", Value::from(self.value.as_str())),
            ("message", Value::from(self.message.as_str())),
            ("severity", Value::Array(severity)),
        ]
        .into_iter()
        .collect();
        Value::Array(status)
    }
}

/// `StatusReportController::handleRequest()`.
pub(crate) fn status_report_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    const ROUTE: &str = "system_reports_status";
    let shell = Shell::new(scope, request)?;
    let mut groups = Report { shell: &shell }.groups()?;
    let highest = groups
        .iter()
        .flat_map(|(_, statuses)| statuses)
        .map(|status| status.severity)
        .fold(Severity::Notice, Severity::max);
    typo3_authentication::form_protection::registry_set(
        &scope.auth(),
        "tx_reports",
        "status.highestSeverity",
        &Value::Int(highest as i64),
    )?;
    // sortStatuses(): the version of TYPO3 comes first
    for (_, statuses) in &mut groups {
        statuses.sort_by(|a, b| {
            let key = |status: &Status| (status.title != "TYPO3", -(status.severity as i64));
            (key(a), &a.title).cmp(&(key(b), &b.title))
        });
    }

    let mut view = ModuleTemplate::new(&shell, ROUTE)?;
    view.layout = "normal";
    let title = shell.sl("reports.modules.status:title")?;
    view.set_title(&shell.sl("reports.modules.overview:title")?, &title);
    view.add_module_menu(&Array::new())?;
    view.set_shortcut_context(ROUTE, &title, &Array::new())?;
    let collection: Array = groups
        .iter()
        .map(|(label, statuses)| {
            let statuses: Array = statuses.iter().map(Status::to_value).collect();
            (Key::from(label.as_str()), Value::Array(statuses))
        })
        .collect();
    let icons: Array = [
        (Severity::Notice, "actions-info"),
        (Severity::Info, "actions-info"),
        (Severity::Ok, "actions-check"),
        (Severity::Warning, "actions-exclamation"),
        (Severity::Error, "actions-exclamation"),
    ]
    .into_iter()
    .map(|(severity, icon)| (Key::Int(severity as i64), Value::from(icon)))
    .collect();
    let variables = [
        ("statusCollection", Value::Array(collection)),
        ("severityIconMapping", Value::Array(icons)),
    ];
    view.render_response(Some("StatusReport"), None, variables.into_iter().collect())
}

/// `<ul>` with escaped items.
fn list(items: impl IntoIterator<Item = String>) -> String {
    let items = items
        .into_iter()
        .map(|item| format!("<li>{}</li>", htmlspecialchars(&item)));
    format!("<ul>{}</ul>", items.collect::<String>())
}

struct Report<'r, 's, 'a> {
    shell: &'r Shell<'s, 'a>,
}

impl Report<'_, '_, '_> {
    fn label(&self, name: &str) -> Result<String, Error> {
        self.shell.sl(&format!("{LABELS}{name}"))
    }

    /// `$GLOBALS['TYPO3_CONF_VARS']['SYS'][...]`.
    fn sys(&self, name: &str) -> String {
        self.shell.scope.sys_string(&[name])
    }

    fn registry(&self, namespace: &str, key: &str) -> Result<Option<Value>, Error> {
        typo3_authentication::form_protection::registry_get(
            &self.shell.scope.auth(),
            namespace,
            key,
        )
    }

    /// `sortStatusProviders()`: four groups at the top, the others by their label.
    fn groups(&self) -> Result<Vec<(String, Vec<Status>)>, Error> {
        let fal = crate::fal::fal(self.shell)?;
        let fal = &fal.fal;
        let mut groups = vec![
            (
                self.label("status_typo3")?,
                vec![
                    self.version(),
                    self.writable_folders(fal),
                    self.uncalled(false),
                ],
            ),
            (
                self.label("status_system")?,
                vec![
                    self.server()?,
                    self.image_library(fal),
                    self.database_schema(),
                ],
            ),
            (self.label("status_security")?, self.security(fal)?),
            (
                self.label("status_configuration")?,
                vec![
                    self.reference_index()?,
                    self.create_mask("fileCreateMask", "status_CreatedFilePermissions")?,
                    self.create_mask("folderCreateMask", "status_CreatedDirectoryPermissions")?,
                ],
            ),
        ];
        let mut others = vec![
            (
                self.label("status_fal")?,
                vec![self.missing_files(fal)?, self.consistency(fal)?],
            ),
            (
                self.label("status_imageprocessing")?,
                vec![
                    self.image_format(fal, "webp")?,
                    self.image_format(fal, "avif")?,
                ],
            ),
        ];
        if self.shell.scope.instance.packages.is_active("redirects") {
            let label = self.shell.sl(&format!("{REDIRECTS}statusProvider"))?;
            others.push((label, self.redirects()?));
        }
        others.sort_by(|a, b| a.0.cmp(&b.0));
        groups.extend(others);
        Ok(groups)
    }

    fn version(&self) -> Status {
        let version = typo3_version(self.shell.scope);
        let message = format!(
            "Rust port {} of TYPO3 {}. Security releases of TYPO3 have to be ported, nobody looks for them here.",
            env!("CARGO_PKG_VERSION"),
            htmlspecialchars(&version)
        );
        Status::new("TYPO3", version, message, Severity::Ok)
    }

    /// `InstallStatusReport::getFileSystemStatus()` for the folders the Rust server writes.
    fn writable_folders(&self, fal: &Fal<'_>) -> Status {
        let scope = self.shell.scope;
        let environment = &scope.instance.environment;
        let public = &environment.public_path;
        let fileadmin = scope.backend.be_string(&["fileadminDir"]);
        let folders = [
            (format!("{public}/typo3temp/"), true),
            (format!("{public}/typo3temp/assets/"), true),
            (format!("{public}/typo3temp/var/"), true),
            (format!("{public}/{fileadmin}"), false),
            (
                format!("{}/typo3conf/sites/", environment.project_path),
                false,
            ),
        ];
        let mut severity = Severity::Ok;
        let mut messages = Vec::new();
        for (folder, is_required) in folders {
            // the server creates missing folders when it needs them
            if fal.fs().is_writable(&folder)
                || std::fs::create_dir_all(environment.real_path(&folder)).is_ok()
                    && fal.fs().is_writable(&folder)
            {
                continue;
            }
            let name = folder.trim_start_matches(&format!("{}/", environment.project_path));
            messages.push(format!(
                "{name} {} be writable.",
                if is_required { "has to" } else { "should" }
            ));
            severity = severity.max(if is_required {
                Severity::Error
            } else {
                Severity::Warning
            });
        }
        if let Some(file) = self.database_file() {
            // SQLite creates its journal next to the file
            let folder = file.parent().unwrap_or(&file).to_path_buf();
            let is_writable = |path: &Path| fal.fs().is_writable(&path.to_string_lossy());
            if !is_writable(&file) || !is_writable(&folder) {
                messages.push("The database file and its folder have to be writable.".into());
                severity = Severity::Error;
            }
        }
        let value = if messages.is_empty() {
            "Writable"
        } else {
            "Not writable"
        };
        let message = if messages.is_empty() {
            String::new()
        } else {
            list(messages)
        };
        Status::new("File System", value, message, severity)
    }

    /// `None` for a database in memory.
    fn database_file(&self) -> Option<PathBuf> {
        self.shell.scope.instance.connection.database_file()
    }

    /// What extensions register and no Rust code calls: checks that do not take place, or the
    /// rest.
    fn uncalled(&self, checks: bool) -> Status {
        let title = if checks {
            "Checks of extensions"
        } else {
            "Registrations of extensions"
        };
        let Some(registrations) = &self.shell.scope.backend.configuration.uncalled else {
            return Status::new(
                title,
                "Unknown",
                "This instance uses the recording of PHP. <code>typo3-rust update</code> gives it files of its own, which can be checked.",
                Severity::Notice,
            );
        };
        let found: Vec<&Registration> = registrations
            .iter()
            .filter(|registration| registration.is_check == checks)
            .collect();
        if found.is_empty() {
            let value = if checks {
                "All take place"
            } else {
                "All are called"
            };
            return Status::new(title, value, "", Severity::Ok);
        }
        let (value, message, severity) = if checks {
            (
                format!("{} do not take place", found.len()),
                "Extensions register checks that take part in permissions, but no Rust code calls them. What they forbid is allowed:",
                Severity::Error,
            )
        } else {
            (
                format!("{} without effect", found.len()),
                "Extensions register this, but no Rust code calls it:",
                Severity::Warning,
            )
        };
        let entries = found.iter().map(|registration| {
            let Registration {
                extension,
                kind,
                class,
                ..
            } = registration;
            match registration.may_hold() {
                true => format!("{extension}: {kind}: {class}. Protects data: {MAY_HOLD}"),
                false => format!("{extension}: {kind}: {class}"),
            }
        });
        Status::new(
            title,
            value,
            format!("{message}{}", list(entries)),
            severity,
        )
    }

    fn server(&self) -> Result<Status, Error> {
        let scope = self.shell.scope;
        let rows = scope
            .instance
            .connection
            .fetch_all("SELECT sqlite_version() AS version", &[])
            .map_err(database_error)?;
        let sqlite = rows
            .first()
            .and_then(|row| row.get("version"))
            .map(DatabaseValue::as_string)
            .unwrap_or_default();
        let information = &scope.backend.configuration.system_information;
        let message = format!(
            "Operating system: {}<br />Database: SQLite {}<br />Application context: {}<br />PHP is not used.",
            htmlspecialchars(&information.operating_system),
            htmlspecialchars(&sqlite),
            htmlspecialchars(&scope.instance.application_context)
        );
        let value = format!("typo3-rust {}", env!("CARGO_PKG_VERSION"));
        Ok(Status::new("Server", value, message, Severity::Ok))
    }

    fn image_library(&self, fal: &Fal<'_>) -> Status {
        const TITLE: &str = "Image library";
        let graphics = &fal.configuration.graphics;
        if let Some(binary) = &self.shell.scope.backend.configuration.missing_processor {
            let message = format!(
                "The server did not find <code>{}</code> when it started, neither in GFX/processor_path nor in PATH. Images are shown in their original size.",
                htmlspecialchars(binary)
            );
            return Status::new(TITLE, "Not found", message, Severity::Warning);
        }
        if !graphics.processor_enabled {
            let message = "GFX/processor_enabled is off. Images are shown in their original size.";
            return Status::new(TITLE, "Disabled", message, Severity::Info);
        }
        // "convert" would get further options, which GraphicsMagick rejects without an image
        let command = image_magick_command(graphics, "identify", "-version", "");
        let result = exec(fal, &command);
        let first = result.output.first().map(|line| line.trim());
        match first.filter(|line| result.status == 0 && !line.is_empty()) {
            // "Version: ImageMagick 7.1.1 …", "GraphicsMagick 1.3.45 …"
            Some(line) => {
                let line = line.strip_prefix("Version: ").unwrap_or(line);
                let version: Vec<&str> = line.split(' ').take(2).collect();
                Status::new(TITLE, version.join(" "), "", Severity::Ok)
            }
            None => {
                let message = format!(
                    "{} does not run. Images cannot be scaled or cropped.",
                    htmlspecialchars(&graphics.processor)
                );
                Status::new(TITLE, "Not usable", message, Severity::Error)
            }
        }
    }

    /// The differences between the database and what `ext_tables.sql` and the TCA expect.
    fn database_schema(&self) -> Status {
        const TITLE: &str = "Database schema";
        let plan = match self.schema_plan() {
            Ok(plan) => plan,
            Err(error) => {
                let message = htmlspecialchars(&error);
                return Status::new(TITLE, "Could not be checked", message, Severity::Warning);
            }
        };
        let mut message = String::new();
        if !plan.changes.is_empty() {
            let changes = plan.changes.iter().map(|(change, _)| change.to_string());
            message += "The database lacks this, <code>typo3-rust update</code> adds it:";
            message += &list(changes);
        }
        if !plan.pending.is_empty() {
            message += "This differs, and only you can decide about it:";
            message += &list(plan.pending.iter().map(ToString::to_string));
        }
        let (value, severity) = match (plan.changes.is_empty(), plan.pending.is_empty()) {
            (false, _) => ("Out of date", Severity::Error),
            (true, false) => ("Complete, with differences", Severity::Notice),
            (true, true) => ("Up to date", Severity::Ok),
        };
        Status::new(TITLE, value, message, severity)
    }

    fn schema_plan(&self) -> Result<typo3_schema::Plan, String> {
        let instance = self.shell.scope.instance;
        let packages = PackageManager {
            active: instance
                .packages
                .active
                .iter()
                .map(|package| Package {
                    path: instance
                        .environment
                        .real_path(&package.path)
                        .display()
                        .to_string(),
                    ..package.clone()
                })
                .collect(),
        };
        let configuration: Array = [
            ("SYS", instance.system.clone()),
            (
                "EXTENSIONS",
                self.shell.scope.backend.configuration.extensions.clone(),
            ),
        ]
        .into_iter()
        .collect();
        let configuration = crate::shell::json(&Value::Array(configuration), 0);
        let configuration = serde_json::from_str(&configuration).map_err(|e| e.to_string())?;
        let sql = typo3_schema::reader::tables_definition(&packages, &configuration);
        let statements =
            typo3_schema::reader::create_table_statements(&sql.map_err(|error| error.message)?);
        typo3_schema::expected_tables(&statements, &instance.tca)
            .and_then(|tables| typo3_schema::plan(&instance.connection, &tables))
            .map_err(|error| error.message)
    }

    /// `SecurityStatus`, and what only the port has.
    fn security(&self, fal: &Fal<'_>) -> Result<Vec<Status>, Error> {
        let ok = || self.label("status_ok");
        let insecure = || self.label("status_insecure");
        let mut statuses = Vec::new();

        let title = self.label("status_trustedHostsPattern")?;
        statuses.push(if self.sys("trustedHostsPattern") == ".*" {
            let message = self
                .shell
                .sl(&format!("{CORE}warning.install_trustedhosts"))?;
            Status::new(title, insecure()?, message, Severity::Error)
        } else {
            Status::new(title, ok()?, "", Severity::Ok)
        });

        let title = self.label("status_fileDenyPattern")?;
        statuses.push(if file_name_validator(fal).missing_important_patterns() {
            let message = sprintf(
                &self
                    .shell
                    .sl(&format!("{CORE}warning.file_deny_pattern_partsNotPresent"))?,
                &[Value::from(format!(
                    "<br /><pre>{}</pre><br />",
                    htmlspecialchars(DEFAULT_FILE_DENY_PATTERN)
                ))],
            );
            Status::new(title, insecure()?, message, Severity::Error)
        } else {
            Status::new(title, ok()?, "", Severity::Ok)
        });

        statuses.push(self.exported_files(fal)?);

        let is_https = self.shell.request.normalized_params.is_https;
        let title = self.label("status_encryptedConnectionStatus")?;
        statuses.push(if is_https {
            Status::new(title, ok()?, "", Severity::Ok)
        } else {
            let message = self.label("status_encryptedConnectionStatus_insecure")?;
            Status::new(title, insecure()?, message, Severity::Warning)
        });
        if is_https {
            let title = self.label("status_lockSslStatus")?;
            let lock_ssl = self.shell.scope.backend.be(&["lockSSL"]);
            statuses.push(if lock_ssl.is_some_and(Value::to_bool) {
                Status::new(title, ok()?, "", Severity::Ok)
            } else {
                let message = self.label("status_lockSslStatus_insecure")?;
                Status::new(title, insecure()?, message, Severity::Warning)
            });
        }
        statuses.push(self.uncalled(true));
        statuses.push(self.known_password()?);
        Ok(statuses)
    }

    /// The label of a file with the name of its storage.
    fn storage_file(&self, name: Option<&str>, id: i64, identifier: &str) -> Result<String, Error> {
        let mut arguments: Array = [
            ("id", Value::Int(id)),
            ("identifier", Value::from(identifier)),
        ]
        .into_iter()
        .collect();
        let label = match name {
            Some(name) => {
                arguments.insert("name", name);
                "reports.reports:status_storageFile"
            }
            None => "reports.reports:status_storageFileUnknownName",
        };
        self.shell
            .language()
            .label(label, &arguments, None)
            .map(Option::unwrap_or_default)
            .map_err(crate::controller::localization_error)
    }

    fn exported_files(&self, fal: &Fal<'_>) -> Result<Status, Error> {
        let title = self.label("status_exportedFiles")?;
        let instance = &self.shell.scope.instance;
        let restrictions = typo3_database::Restrictions::default();
        let mut query =
            typo3_database::QueryBuilder::new(&instance.connection, &instance.tca, restrictions);
        let directory = query.create_named_parameter("%/_temp_/importexport/%");
        let xml = query.create_named_parameter("%.xml");
        let t3d = query.create_named_parameter("%.t3d");
        let expr = query.expr();
        let files = expr.or(vec![
            expr.like("identifier", xml),
            expr.like("identifier", t3d),
        ]);
        query
            .select(&["storage", "identifier"])
            .from("sys_file", None)
            .and_where(expr.like("identifier", directory))
            .and_where(files);
        let rows = query.fetch_all().map_err(database_error)?;
        if rows.is_empty() {
            return Ok(Status::new(
                title,
                self.label("status_ok")?,
                "",
                Severity::Ok,
            ));
        }
        let mut files = Vec::new();
        for row in &rows {
            let id = row["storage"].as_int();
            let storage = storage_repository::find_by_uid(fal, id).map_err(fal_error)?;
            let name = storage.map(|storage| storage.name());
            let file = self.storage_file(name.as_deref(), id, &row["identifier"].as_string())?;
            files.push(format!("<li>{}</li>", htmlspecialchars(&file)));
        }
        let message = format!(
            "{}<ul>{}</ul>{}",
            self.label("status_exportedFiles_warningMessage")?,
            files.join("\n"),
            self.label("status_exportedFiles_warningRecommendation")?
        );
        Ok(Status::new(
            title,
            self.label("status_insecure")?,
            message,
            Severity::Warning,
        ))
    }

    /// Backend users with the password of the demo. Each hash is checked once.
    fn known_password(&self) -> Result<Status, Error> {
        const TITLE: &str = "Well-known password";
        let scope = self.shell.scope;
        let mut query = scope
            .database
            .query_builder(Restrictions::default_container(scope.globals.access_time()));
        query
            .select(&["username", "password"])
            .from("be_users", None)
            .order_by("admin", typo3_database::Order::Desc)
            .order_by("uid", typo3_database::Order::Asc);
        let auth = scope.auth();
        let factory = auth.password_hash_factory();
        let mut checked = scope.backend.known_passwords.borrow_mut();
        let (mut names, mut open, mut checks) = (Vec::new(), 0, 0);
        for row in query.fetch_all().map_err(database_error)? {
            let hash = row["password"].as_string();
            let is_known = match checked.get(&hash) {
                Some(is_known) => *is_known,
                None if checks == MAX_PASSWORD_CHECKS => {
                    open += 1;
                    continue;
                }
                None => {
                    checks += 1;
                    let is_known = factory
                        .get(&hash, "BE")
                        .and_then(|method| method.check_password(KNOWN_PASSWORD.as_bytes(), &hash))
                        // nobody can log in with a hash no method knows
                        .unwrap_or(false);
                    checked.insert(hash, is_known);
                    is_known
                }
            };
            if is_known {
                names.push(row["username"].as_string());
            }
        }
        let mut message = String::new();
        if !names.is_empty() {
            message += &format!(
                "Everybody can log in as these users with the password \"{KNOWN_PASSWORD}\". Change it:"
            );
            message += &list(names.iter().cloned());
        }
        if open > 0 {
            message += &format!(
                "{open} users are not checked yet, because this takes a while. Open the report again."
            );
        }
        Ok(match (names.len(), open) {
            (0, 0) => Status::new(TITLE, "Nobody uses it", message, Severity::Ok),
            (0, _) => Status::new(TITLE, "Not complete", message, Severity::Notice),
            (users, _) => Status::new(TITLE, format!("{users} users"), message, Severity::Error),
        })
    }

    fn reference_index(&self) -> Result<Status, Error> {
        let title = self.label("status_referenceIndex")?;
        let connection = &self.shell.scope.instance.connection;
        let is_empty = connection
            .fetch_all("SELECT hash FROM sys_refindex LIMIT 1", &[])
            .map_err(database_error)?
            .is_empty();
        let last_update = self
            .registry("core", "sys_refindex_lastUpdate")?
            .filter(Value::to_bool);
        let Some(last_update) = last_update.filter(|_| is_empty) else {
            return Ok(Status::new(
                title,
                self.label("status_ok")?,
                "",
                Severity::Ok,
            ));
        };
        // the module is part of EXT:install, which may be missing here
        let has_module = self
            .shell
            .scope
            .backend
            .router
            .route("system_maintenance")
            .is_some();
        let (start, end) = if has_module {
            let uri = self.shell.uri("system_maintenance", &Array::new())?;
            (format!("<a href=\"{}\">", htmlspecialchars(&uri)), "</a>")
        } else {
            (String::new(), "")
        };
        let date =
            typo3_backend_utility::date::datetime(&self.shell.utility(), to_int(&last_update));
        let message = sprintf(
            &self
                .shell
                .sl(&format!("{CORE}warning.backend_reference_index"))?,
            &[Value::from(start), Value::from(end), Value::from(date)],
        );
        Ok(Status::new(
            title,
            self.label("status_empty")?,
            message,
            Severity::Warning,
        ))
    }

    /// A mask that lets everybody write.
    fn create_mask(&self, setting: &str, label: &str) -> Result<Status, Error> {
        let title = self.label(label)?;
        let mask = self.sys(setting);
        Ok(if (to_int(&Value::from(mask.as_str())) % 10) & 2 != 0 {
            let message = self.label(&format!("{label}.writable"))?;
            Status::new(title, mask, message, Severity::Warning)
        } else {
            Status::new(title, self.label("status_ok")?, "", Severity::Ok)
        })
    }

    fn browsable_storages(&self, fal: &Fal<'_>) -> Result<Vec<Rc<ResourceStorage>>, Error> {
        let mut storages = storage_repository::find_all(fal).map_err(fal_error)?;
        storages.retain(|storage| storage.is_browsable(fal));
        Ok(storages)
    }

    /// `FalStatus::getMissingFilesStatus()`.
    fn missing_files(&self, fal: &Fal<'_>) -> Result<Status, Error> {
        let title = self.label("status_missingFiles")?;
        let storages = self.browsable_storages(fal)?;
        let ids: Vec<String> = storages
            .iter()
            .map(|storage| storage.uid().to_string())
            .collect();
        let sql = format!(
            "SELECT identifier, storage FROM sys_file WHERE missing = 1 AND storage IN ({})",
            ids.join(", ")
        );
        let connection = &self.shell.scope.instance.connection;
        let files = match ids.is_empty() {
            true => Vec::new(),
            false => connection.fetch_all(&sql, &[]).map_err(database_error)?,
        };
        if files.is_empty() {
            return Ok(Status::new(
                title,
                self.label("status_none")?,
                "",
                Severity::Ok,
            ));
        }
        let mut message = format!("<p>{}</p>", self.label("status_missingFilesMessage")?);
        for file in files.iter().take(MAX_FILES) {
            let id = file["storage"].as_int();
            let storage = storages.iter().find(|storage| storage.uid() == id);
            let name = storage.map(|storage| storage.name());
            let file = self.storage_file(name.as_deref(), id, &file["identifier"].as_string())?;
            message += &format!("{}<br />", htmlspecialchars(&file));
        }
        if files.len() > MAX_FILES {
            message += "...<br />";
        }
        let count = [Value::Int(files.len() as i64)];
        let value = sprintf(&self.label("status_missingFilesCount")?, &count);
        Ok(Status::new(title, value, message, Severity::Warning))
    }

    /// `FalStatus::getConsistencyCheckStatus()`.
    fn consistency(&self, fal: &Fal<'_>) -> Result<Status, Error> {
        let storages = self.browsable_storages(fal)?;
        let mut message = String::new();
        for storage in &storages {
            let mut found = Vec::new();
            self.check_folder(fal, &storage.root_level_folder(true), &mut found)?;
            if found.is_empty() {
                continue;
            }
            let items: String = found
                .into_iter()
                .map(|(name, messages)| {
                    format!("<li>{}{}</li>", htmlspecialchars(&name), list(messages))
                })
                .collect();
            message += &format!(
                "<h5>{}</h5><ul>{items}</ul>",
                htmlspecialchars(&format!(
                    "Storage \"{}\" (id:{})",
                    storage.name(),
                    storage.uid()
                ))
            );
        }
        if message.is_empty() {
            let names = storages
                .iter()
                .map(|storage| format!("{} (id: {})", storage.name(), storage.uid()));
            return Ok(Status::new(
                "Consistency check",
                "No inconsistencies found in these storages",
                list(names),
                Severity::Ok,
            ));
        }
        Ok(Status::new(
            "Consistency Status",
            "Inconsistent files have been found",
            message,
            Severity::Error,
        ))
    }

    /// `checkFolderConsistency()`: messages by the identifier of the file or folder.
    fn check_folder(
        &self,
        fal: &Fal<'_>,
        folder: &Folder,
        found: &mut Vec<(String, Vec<String>)>,
    ) -> Result<(), Error> {
        let mode = FilterMode::UseOwnAndStorageFilters;
        let mut unreadable = Vec::new();
        match folder.files(fal, 0, 0, mode, false, "", false) {
            Ok(files) => {
                for file in files.values() {
                    let any = AnyFile::File(file.clone());
                    let result = mime::validate(fal, &file.storage(), Consistency::File(&any), "");
                    let messages = match result {
                        Ok(()) => continue,
                        Err(typo3_resource::Error::Result { messages, .. }) => messages,
                        Err(error) => return Err(fal_error(error)),
                    };
                    let messages = messages
                        .into_iter()
                        .map(|message| {
                            let arguments =
                                message.arguments.iter().map(|a| Value::from(a.as_str()));
                            self.shell
                                .language()
                                .label(&message.label, &arguments.collect(), None)
                                .map(|label| label.unwrap_or(message.message))
                                .map_err(crate::controller::localization_error)
                        })
                        .collect::<Result<_, Error>>()?;
                    found.push((file.identifier(), messages));
                }
            }
            Err(error) => unreadable.push(format!("Files could not be read: {}", message(error))),
        }
        let folders = folder.subfolders(fal, 0, 0, mode, false);
        let folders = folders.unwrap_or_else(|error| {
            unreadable.push(format!("Subfolders could not be read: {}", message(error)));
            Default::default()
        });
        if !unreadable.is_empty() {
            found.push((folder.identifier().to_string(), unreadable));
        }
        for folder in folders.values() {
            self.check_folder(fal, folder, found)?;
        }
        Ok(())
    }

    /// `ImageProcessingStatus::getMissingFilesStatus()`.
    fn image_format(&self, fal: &Fal<'_>, format: &str) -> Result<Status, Error> {
        let label = |name: &str| self.label(&format!("status_imageprocessing_{format}{name}"));
        let title = label("")?;
        let mut functions = GraphicalFunctions::new(fal);
        if !functions.is_processing_enabled() {
            return Ok(Status::new(
                title,
                self.label("status_disabled")?,
                self.label("status_imageprocessing_disabled")?,
                Severity::Info,
            ));
        }
        let is_supported =
            functions.is_convert_support_available_for_format(&format.to_ascii_uppercase());
        let is_configured = functions.image_file_ext().iter().any(|ext| ext == format);
        let (value, message, severity) = match (is_configured, is_supported) {
            (false, false) => ("status_disabled", "_not_configured", Severity::Info),
            (false, true) => ("status_disabled", "_available", Severity::Info),
            (true, false) => ("status_enabled", "_not_available", Severity::Warning),
            (true, true) => ("status_enabled", "_available_and_configured", Severity::Ok),
        };
        Ok(Status::new(
            title,
            self.label(value)?,
            label(message)?,
            severity,
        ))
    }

    /// `RedirectStatus` of EXT:redirects.
    fn redirects(&self) -> Result<Vec<Status>, Error> {
        let scope = self.shell.scope;
        let label = |name: &str| self.shell.sl(&format!("{REDIRECTS}status.{name}"));
        let mut query = scope
            .database
            .query_builder(Restrictions::default_container(scope.globals.access_time()));
        query.select(&["uid"]).from("sys_redirect", None);
        let has_redirects = !query.fetch_all().map_err(database_error)?.is_empty();
        let conflicts = match self.registry("tx_redirects", "conflicting_redirects")? {
            Some(Value::Array(conflicts)) if has_redirects => conflicts,
            _ => Array::new(),
        };
        let count = conflicts.iter().count() as i64;
        let view = crate::view::create_backend_view(
            self.shell,
            self.shell.renderer.clone(),
            &["typo3/cms-redirects".to_string()],
        )?;
        let variables = [
            ("count", Value::Int(count)),
            ("reportedConflicts", Value::Array(conflicts)),
        ];
        view.assign_multiple(&variables.into_iter().collect())
            .map_err(fluid_error)?;
        let message = view
            .render(Some("Report/RedirectStatus"))
            .map_err(fluid_error)?;
        let (value, severity) = if count > 0 {
            let value = label("conflictingRedirects.count")?;
            (sprintf(&value, &[Value::Int(count)]), Severity::Warning)
        } else {
            (label("conflictingRedirects.none")?, Severity::Ok)
        };
        let title = label("conflictingRedirects")?;
        let mut statuses = vec![Status::new(title, value, value_string(&message), severity)];

        let extensions = &scope.backend.configuration.extensions;
        let setting = |name: &str| path(extensions, &["redirects", name]);
        let is_shown = setting("showCheckIntegrityInfoInReports").is_some_and(Value::to_bool);
        if has_redirects && is_shown {
            let seconds = setting("showCheckIntegrityInfoInReportsSeconds").map_or(0, to_int);
            let last = self
                .registry("tx_redirects", "redirects_check_integrity_last_check")?
                .map_or(0, |time| to_int(&time));
            if last <= 0 || last < scope.globals.now - seconds {
                statuses.push(Status::new(
                    label("checkIntegrityResultState")?,
                    label("checkIntegrityResultState.title")?,
                    label("checkIntegrityResultState.message")?,
                    Severity::Info,
                ));
            }
        }
        Ok(statuses)
    }
}

/// `getMessage()`.
fn message(error: typo3_resource::Error) -> String {
    match error {
        typo3_resource::Error::Exception { message, .. } => message,
        error => error.to_string(),
    }
}
