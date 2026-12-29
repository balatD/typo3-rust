//! `typo3-rust import` with a recorded project in classic mode, whose database is a dump:
//! `Build/Scripts/rustImportProjects.sh record classic` writes both. The servers
//! `TYPO3_RUST_TEST_DATABASES` names are targets and then sources.

#[path = "../../database/tests/services/mod.rs"]
mod services;

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use typo3_database::{Connection, Value};
use typo3_project::database::{Password, Server, System};
use typo3_project::import::run::{Imported, MARK, Options, run};
use typo3_project::import::settings::Source;
use typo3_project::import::{Findings, Severity};
use typo3_project::{Error, Project};
use typo3_server::local::LocalInstance;

const HOST: &str = "127.0.0.1:13423";

fn repository() -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    path.canonicalize().unwrap()
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/import")
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        match entry.path().is_dir() {
            true => copy(&entry.path(), &target),
            false => {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
}

/// A project with its own copy of the recorded files, and a place for the new one.
struct Case {
    root: TempDir,
}

/// The lock of an instance lies in the directory of the tool, which is not that of the user here.
static HOME: std::sync::LazyLock<TempDir> = std::sync::LazyLock::new(|| {
    let home = TempDir::new().unwrap();
    // SAFETY: once, before the first test does anything
    unsafe { std::env::set_var("TYPO3_RUST_HOME", home.path()) };
    home
});

impl Case {
    fn new() -> Self {
        std::sync::LazyLock::force(&HOME);
        let root = TempDir::new().unwrap();
        copy(&fixtures().join("classic"), &root.path().join("old"));
        Self { root }
    }

    fn old(&self) -> PathBuf {
        self.root.path().join("old")
    }

    fn new_directory(&self) -> PathBuf {
        self.root.path().join("new")
    }

    fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        let path = self.old().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn import(&self, change: impl FnOnce(&mut Options)) -> Result<Imported, Error> {
        self.import_until(change, &mut |_| Ok(()))
    }

    fn import_until(
        &self,
        change: impl FnOnce(&mut Options),
        step: &mut dyn FnMut(&str) -> Result<(), String>,
    ) -> Result<Imported, Error> {
        let mut options = Options {
            source: self.old(),
            directory: Some(self.new_directory()),
            server: None,
            with_tables: false,
            dump: Some(fixtures().join("classic.sql.gz")),
            database: Source::default(),
            outside: Vec::new(),
            keep_passwords: false,
            ignored: "",
        };
        change(&mut options);
        run(&options, &repository(), &|_| {}, step)
    }

    fn database(&self) -> Connection {
        let file = self.new_directory().join("instance/database.sqlite");
        Connection::open(&file.to_string_lossy()).unwrap()
    }

    fn site(&self) -> LocalInstance {
        let project = Project::load(&self.new_directory(), None, repository()).unwrap();
        project.link_extensions().unwrap();
        LocalInstance::boot(&project.config()).unwrap()
    }
}

/// All files of a directory with content, mode and time.
fn state(directory: &Path) -> BTreeMap<PathBuf, (Vec<u8>, u32, std::time::SystemTime)> {
    let mut state = BTreeMap::new();
    let mut open = vec![directory.to_path_buf()];
    while let Some(path) = open.pop() {
        let data = path.symlink_metadata().unwrap();
        let content = match data.is_file() {
            true => std::fs::read(&path).unwrap(),
            false => Vec::new(),
        };
        if data.is_dir() {
            open.extend(
                std::fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        }
        state.insert(
            path,
            (content, data.permissions().mode(), data.modified().unwrap()),
        );
    }
    state
}

fn rows(connection: &Connection, table: &str, columns: &str) -> Vec<Vec<String>> {
    let table = connection.quote_identifier(table);
    let sql = format!("SELECT {columns} FROM {table} ORDER BY uid");
    connection
        .fetch_all(&sql, &[])
        .unwrap()
        .iter()
        .map(|row| row.values().map(Value::as_string).collect())
        .collect()
}

fn find<'a>(findings: &'a Findings, subject: &str) -> &'a typo3_project::import::Finding {
    let mut all = findings.0.iter();
    all.find(|finding| finding.subject == subject)
        .unwrap_or_else(|| panic!("nothing about {subject}: {findings:#?}"))
}

fn message(result: Result<Imported, Error>) -> String {
    match result {
        Ok(_) => panic!("the import should fail"),
        Err(error) => error.to_string(),
    }
}

/// The secrets of the recorded project.
const SECRETS: [&str; 3] = ["typo3rust-import", "mail-password-of-the-test", "$argon2i"];

#[test]
fn a_project_with_its_content() {
    let start = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let start = start.unwrap().as_secs();
    let case = Case::new();
    let before = state(&case.old());
    let imported = case
        .import(|_| ())
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(state(&case.old()), before);
    assert!(!case.new_directory().join(MARK).exists());

    let instance = case.new_directory().join("instance");
    let settings = instance.join("typo3conf/system/settings.yaml");
    assert_eq!(
        settings.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    let settings = std::fs::read_to_string(settings).unwrap();
    let original =
        std::fs::read_to_string(case.old().join("typo3conf/system/settings.php")).unwrap();
    let key = original.split("'encryptionKey' => '").nth(1).unwrap();
    assert!(settings.contains(key.split('\'').next().unwrap()));
    assert!(
        !settings.contains("typo3rust-import"),
        "the password of the old database"
    );
    for path in [
        "fileadmin/notes.txt",
        "fileadmin/Bild_mit_Umlaut_äöü.jpg",
        "fileadmin/form_definitions/contact.form.yaml",
        "media/picture.png",
        "private-files/secret.txt",
        "typo3conf/sites/main/config.yaml",
        "typo3conf/sites/main/routes.yaml",
        "typo3conf/sites/main/settings.yaml",
        "typo3conf/sites/main/setup.typoscript",
    ] {
        let read =
            |root: &Path| std::fs::read(root.join(path)).unwrap_or_else(|_| panic!("{path}"));
        assert_eq!(read(&instance), read(&case.old()), "{path}");
        let time = |root: &Path| root.join(path).metadata().unwrap().modified().unwrap();
        if !path.starts_with("typo3conf") {
            assert_eq!(time(&instance), time(&case.old()), "{path}");
        }
    }

    let findings = &imported.findings;
    let text = serde_json::to_string(findings).unwrap();
    for secret in SECRETS {
        assert!(!text.contains(secret), "{secret}: {text}");
    }
    assert!(
        !findings
            .0
            .iter()
            .any(|finding| finding.subject.starts_with("DB"))
    );
    let place = |subject: &str| {
        let mut places = findings
            .0
            .iter()
            .filter(|finding| finding.subject == subject);
        places.find_map(|finding| finding.place.as_deref())
    };
    assert_eq!(
        place("SYS.phpTimeZone"),
        Some("typo3conf/system/additional.php:3")
    );
    assert_eq!(
        place("MAIL.transport_smtp_password"),
        Some("typo3conf/system/additional.php:6")
    );
    assert!(find(findings, "MAIL.transport").detail.contains("`smtp`"));
    let gone = find(findings, "Storage \"Gone\" (uid 4)");
    assert_eq!(gone.severity, Severity::Decision);
    assert_eq!(find(findings, "tx_legacy_items").severity, Severity::Note);
    // SQLite has 64 bits with a sign
    let big = find(findings, "tx_legacy_items.big");
    assert!(
        big.detail.starts_with("1 values beyond the range"),
        "{}",
        big.detail
    );

    let database = case.database();
    let legacy = rows(
        &database,
        "tx_legacy_items",
        "uid, title, day, clock, info, old, flag",
    );
    assert_eq!(
        legacy[0],
        [
            "7",
            "O'Neill; -- \"quoted\"\nline",
            "0000-00-00",
            "26:30:00",
            "{\"b\": 1, \"a\": [true, null]}",
            "Größe",
            "1"
        ]
    );
    assert_eq!(legacy[1][..2], ["4000", "ä 🎉"]);
    let data = database
        .fetch_all("SELECT data FROM tx_legacy_items WHERE uid = 7", &[])
        .unwrap();
    assert_eq!(data[0]["data"], Value::Blob(vec![0xff, 0, 0xfe, 0x80]));
    let endtime = rows(&database, "tt_content", "endtime");
    assert!(endtime.contains(&vec!["4102444800".to_string()]));
    // Ids of rows that are gone stay used
    let next = database.next_identities().unwrap();
    assert!(next.contains(&("tx_legacy_items".into(), 4001)), "{next:?}");
    for table in ["cache_pages", "be_sessions", "sys_lockedrecords"] {
        let columns = database.table_column_names(table).unwrap();
        if !columns.is_empty() {
            assert!(
                database
                    .fetch_all(&format!("SELECT * FROM {table}"), &[])
                    .unwrap()
                    .is_empty()
            );
        }
    }
    // Only the check of the pages has made some
    for row in rows(&database, "sys_file_processedfile", "crdate") {
        assert!(row[0].parse::<u64>().unwrap() >= start, "{row:?}");
    }
    let update = typo3_project::update::differences(
        &Project::load(&case.new_directory(), None, repository()).unwrap(),
    );
    assert_eq!(update.unwrap().0, Vec::<String>::new());
}

/// What differs between two servers and says nothing about the page.
fn comparable(html: &str) -> String {
    let mut text = html.to_string();
    for (pattern, replacement) in [
        // Times of files and hashes that depend on the path
        (r"\.(css|js|png|jpg|gif|xsl)\?\d+", ".$1"),
        (r"/typo3temp/assets/[^\x22]+", "/typo3temp/assets/…"),
        (r"/_processed_/[^\x22 ]+", "/_processed_/…"),
        (r"/_assets/[0-9a-f]{32}/", "/_assets/…/"),
        (r"Request: [0-9a-f]{13}", "Request: …"),
        // The field that catches robots has a random name
        (
            r#"(data-id=")[^"]+(" aria-hidden="true" id="contact-2-)[^"]+("[^>]+\[contact-2\]\[)[^\]]+"#,
            "$1…$2…$3…",
        ),
        (r#"nonce="[^"]+""#, "nonce=\"…\""),
        // Random and signed values of forms
        (
            r#"(name="[^"]*(?:__trustedProperties|__state|__session|__RequestToken)[^"]*"[^>]*value=")[^"]*"#,
            "$1…",
        ),
        (r#"value="[^"]{40,}""#, "value=\"…\""),
        (r"\s+", " "),
    ] {
        text = regex::Regex::new(pattern)
            .unwrap()
            .replace_all(&text, replacement)
            .into_owned();
    }
    text
}

#[test]
fn pages_are_those_of_the_original() {
    let case = Case::new();
    let imported = case
        .import(|_| ())
        .unwrap_or_else(|error| panic!("{error}"));
    let is_named = (imported.findings.0.iter()).any(|finding| finding.subject == "Images");
    let path = std::env::var_os("PATH").unwrap_or_default();
    let has_images = std::env::split_paths(&path).any(|path| path.join("gm").is_file());
    assert_eq!(is_named, !has_images);
    // What the list asks for: additional.php sets the time zone
    let additional = "- set: {path: [SYS, phpTimeZone], value: Europe/Berlin}\n";
    let path = case
        .new_directory()
        .join("instance/typo3conf/system/additional.yaml");
    std::fs::write(path, additional).unwrap();
    let site = case.site();
    let pages =
        std::fs::read_to_string(repository().join("Build/Scripts/import/pages.txt")).unwrap();
    let mut different = Vec::new();
    for (name, path) in pages.lines().filter_map(|line| line.split_once(' ')) {
        let recorded = fixtures().join("pages");
        let head = std::fs::read_to_string(recorded.join(format!("{name}.head"))).unwrap();
        let body = std::fs::read_to_string(recorded.join(format!("{name}.html"))).unwrap();
        let response = site.get("http", HOST, path);
        // Without a program for images the site shows the original ones
        if !has_images && body.contains("_processed_") {
            assert!(response.body.contains("Bild_mit_Umlaut_"), "{path}");
            continue;
        }
        let status: u16 = head.split(' ').nth(1).unwrap().parse().unwrap();
        let location = head.lines().find_map(|line| {
            line.split_once(": ")
                .filter(|(name, _)| name.eq_ignore_ascii_case("location"))
        });
        let found = response.headers.line("location");
        let is_same = response.status == status
            && location.map_or("", |(_, url)| url) == found
            && comparable(&body) == comparable(&response.body);
        if !is_same {
            let (old, new) = (comparable(&body), comparable(&response.body));
            let start = old
                .bytes()
                .zip(new.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let part = |text: &str| {
                let bytes = &text.as_bytes()[start.saturating_sub(80).min(text.len())..];
                String::from_utf8_lossy(&bytes[..bytes.len().min(500)]).into_owned()
            };
            different.push(format!(
                "{path}: {status} {location:?}, now {} {found:?} {:?}\n{}\n---\n{}",
                response.status,
                response.problems,
                part(&old),
                part(&new)
            ));
        }
    }
    assert!(different.is_empty(), "{}", different.join("\n\n"));
}

/// Everything the import tells, in the order it does it.
fn steps(change: impl Fn(&mut Options)) -> Vec<String> {
    let case = Case::new();
    let mut steps = Vec::new();
    let result = case.import_until(&change, &mut |step| {
        steps.push(step.to_string());
        Ok(())
    });
    result.unwrap_or_else(|error| panic!("{error}"));
    steps
}

/// All steps but tables, and the first, one in the middle and the last table.
fn chosen(steps: &[String]) -> Vec<&String> {
    let tables: Vec<&String> = steps
        .iter()
        .filter(|step| step.starts_with("table "))
        .collect();
    let some = [
        tables[0],
        tables[tables.len() / 2],
        tables[tables.len() - 1],
    ];
    let steps = steps.iter();
    steps
        .filter(|step| !step.starts_with("table ") || some.contains(step))
        .collect()
}

#[test]
fn a_failure_at_any_step_leaves_nothing() {
    let steps = steps(|_| ());
    assert!(steps.len() > 40, "{steps:?}");
    let case = Case::new();
    let before = state(&case.old());
    for wanted in chosen(&steps) {
        let result = case.import_until(|_| (), &mut |step| match step == wanted {
            true => Err("Stopped here.".into()),
            false => Ok(()),
        });
        let message = message(result);
        assert!(
            message.contains("Stopped here. Nothing was imported"),
            "{message}"
        );
        assert!(!case.new_directory().exists(), "{wanted}");
        assert_eq!(state(&case.old()), before, "{wanted}");
    }
    case.import(|_| ())
        .unwrap_or_else(|error| panic!("{error}"));
}

/// The process is gone in the middle: nothing is undone until the next import.
#[test]
fn an_interruption_at_any_step_can_be_repeated() {
    let steps = steps(|_| ());
    for wanted in chosen(&steps) {
        let case = Case::new();
        interrupt(&case, wanted, |_| ());
        // What somebody put there meanwhile is not from the import
        std::fs::write(case.new_directory().join("notes.txt"), "mine").unwrap();
        case.import(|_| ())
            .unwrap_or_else(|error| panic!("{wanted}: {error}"));
        assert!(case.new_directory().join("notes.txt").exists(), "{wanted}");
        assert!(!case.new_directory().join(MARK).exists(), "{wanted}");
        assert_eq!(
            rows(&case.database(), "tx_legacy_items", "uid"),
            [["7"], ["4000"]]
        );
        // It is complete: another one is refused
        assert!(message(case.import(|_| ())).contains("is not empty"));
    }
}

/// Stops like a process that is killed: a panic runs no line of the import any more.
fn interrupt(case: &Case, wanted: &str, change: impl Fn(&mut Options)) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = case.import_until(&change, &mut |step| match step == wanted {
            true => std::panic::resume_unwind(Box::new(())),
            false => Ok(()),
        });
    }));
    assert!(result.is_err(), "{wanted}");
    assert!(case.new_directory().join(MARK).exists(), "{wanted}");
}

#[test]
fn a_check_writes_nothing() {
    let case = Case::new();
    let before = state(case.root.path());
    let imported = case.import(|options| options.directory = None).unwrap();
    assert_eq!(state(case.root.path()), before);
    assert!(imported.findings.has(Severity::Taken));
    find(&imported.findings, "tx_legacy_items.big");
}

#[test]
fn other_versions_are_only_checked() {
    let case = Case::new();
    let file = "typo3/sysext/core/Classes/Information/Typo3Version.php";
    let source = std::fs::read_to_string(case.old().join(file)).unwrap();
    for (version, text) in [
        ("13.4.22", "raise all `typo3/cms-*` to `^14.3`"),
        ("12.4.40", "one major version after the other"),
        ("15.0.0", "newer than this"),
    ] {
        case.write(file, source.replace("14.3.13", version));
        let error = message(case.import(|_| ()));
        assert!(error.contains(text), "{error}");
        assert!(!case.new_directory().exists());
        let checked = case.import(|options| options.directory = None).unwrap();
        let finding = find(&checked.findings, &format!("TYPO3 {version}"));
        assert_eq!(finding.severity, Severity::Unsupported);
    }
}

/// A dump of a small TYPO3 with other statements.
fn dump(case: &Case, statements: &str) -> PathBuf {
    let file = case.root.path().join("dump.sql");
    let pages = "CREATE TABLE `pages` (\n  `uid` int(10) unsigned NOT NULL AUTO_INCREMENT,\n  `title` varchar(255) NOT NULL DEFAULT '',\n  PRIMARY KEY (`uid`)\n) ENGINE=InnoDB;\n";
    std::fs::write(&file, format!("{pages}{statements}\n-- Dump completed\n")).unwrap();
    file
}

#[test]
fn a_dump_is_only_read() {
    let case = Case::new();
    for statement in [
        "GRANT ALL ON *.* TO 'a'@'%' IDENTIFIED BY 'password-in-dump';",
        "CREATE USER 'a' IDENTIFIED BY 'password-in-dump';",
        "LOAD DATA INFILE '/etc/passwd' INTO TABLE `pages`;",
        "SELECT * FROM pages INTO OUTFILE '/tmp/a';",
        "DROP DATABASE `a`;",
        "DROP TABLE `pages`;",
        "DELETE FROM `pages`;",
        "UPDATE `pages` SET title = '';",
        "TRUNCATE `pages`;",
        "INSTALL PLUGIN a SONAME 'a.so';",
        "PREPARE a FROM 'DROP TABLE pages';",
        "/*!50001 GRANT ALL ON *.* TO 'a' */;",
        "ALTER TABLE `pages` ADD `a` int(11);",
        "INSERT INTO `pages` SELECT * FROM `other`;",
        "INSERT INTO `pages` VALUES (1, LOAD_FILE('/etc/passwd'));",
        "INSERT INTO `pages` VALUES (1, (SELECT 1));",
        "INSERT INTO `pages` VALUES (1, 'a') ON DUPLICATE KEY UPDATE uid = 2;",
        "INSERT INTO `pages` VALUES (1, 'a', 3);",
        "INSERT INTO `pages` VALUES (1);",
        "INSERT INTO `pages` VALUES (0x32, 'a');",
        "INSERT INTO `pages` (`uid`, `uid`) VALUES (1, 2);",
        "INSERT INTO `other` VALUES (1, 'a');",
        "INSERT INTO `pages` VALUES (x'32', 'a');",
        "INSERT INTO `pages` VALUES (1, 'a",
        "USE `a`;\nUSE `b`;",
        "SET SQL_MODE='NO_BACKSLASH_ESCAPES';",
        "/*!40101 SET NAMES latin1 */;",
        "DELIMITER x",
        "\\! rm -rf /",
        "nonsense",
    ] {
        let file = dump(&case, statement);
        let error = message(case.import(|options| options.dump = Some(file)));
        assert!(error.contains("dump.sql:"), "{statement}: {error}");
        assert!(!error.contains("password-in-dump"), "{error}");
        assert!(!case.new_directory().exists(), "{statement}");
    }
}

#[test]
fn what_dumps_write_besides_tables() {
    let case = Case::new();
    let file = dump(
        &case,
        "/*M!999999\\- enable the sandbox mode */ \n/*!40101 SET NAMES utf8mb4 */;\n# a comment\n/* GRANT */\n
         CREATE DATABASE /*!32312 IF NOT EXISTS*/ `a` /*!40100 DEFAULT CHARACTER SET utf8mb4 */;\nUSE `a`;\n
         LOCK TABLES `pages` WRITE;\n/*!40000 ALTER TABLE `pages` DISABLE KEYS */;\n
         INSERT INTO `pages` VALUES (1,'it''s; \\'a\\' \\\\ -- \\Z\\n/*!'),\n(50,NULL);\n
         INSERT INTO `pages` (`title`, `uid`) VALUES (_binary 'b', 3), (x'c3a4', 4);\n
         UNLOCK TABLES;\n/*!50001 CREATE VIEW `v` AS SELECT \n 1 AS `a`*/;\n
         DELIMITER ;;\n/*!50003 CREATE*/ /*!50017 DEFINER=`root`@`%`*/ /*!50003 TRIGGER `t` AFTER INSERT ON `pages`\nFOR EACH ROW BEGIN DELETE FROM pages; DROP TABLE pages; END */;;\nDELIMITER ;\n",
    );
    let imported = case
        .import(|options| options.dump = Some(file))
        .unwrap_or_else(|error| panic!("{error}"));
    let titles = rows(&case.database(), "pages", "uid, title");
    assert_eq!(
        titles,
        [
            ["1", "it's; 'a' \\ -- \u{1a}\n/*!"],
            ["3", "b"],
            ["4", "ä"],
            ["50", ""]
        ]
    );
    assert_eq!(
        find(&imported.findings, "v").severity,
        Severity::Unsupported
    );
    assert!(
        find(&imported.findings, "Triggers and procedures")
            .detail
            .contains('1')
    );
    // `title` takes no NULL
    let title = find(&imported.findings, "pages.title");
    assert!(title.detail.contains("(uid 50)"), "{}", title.detail);
}

#[test]
fn nothing_outside_of_the_project_is_read() {
    let case = Case::new();
    let outside = case.root.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "OUTSIDE").unwrap();
    std::fs::write(
        outside.join("config.yaml"),
        "base: OUTSIDE\nrootPageId: 1\n",
    )
    .unwrap();
    let link = |target: &Path, name: &str| {
        std::os::unix::fs::symlink(target, case.old().join(name)).unwrap();
    };
    link(&outside, "fileadmin/linked");
    link(&outside.join("secret.txt"), "fileadmin/linked.txt");
    link(&case.old().join("typo3conf/system"), "fileadmin/inside");
    link(&case.old().join("fileadmin"), "fileadmin/again");
    link(Path::new("/nowhere"), "fileadmin/broken");
    link(&outside, "typo3conf/sites/other");
    case.write("typo3conf/shared/a.yaml", "settings: {a: 1}\n");
    case.write(
        "typo3conf/sites/main/imports.yaml",
        "imports:\n  - {resource: '../../shared/a.yaml'}\n",
    );
    let config = case.old().join("typo3conf/sites/main/config.yaml");
    let mut content = std::fs::read_to_string(&config).unwrap();
    content = content.replace(
        "imports:\n",
        "imports:\n  - { resource: './imports.yaml' }\n  - { resource: '../../../../outside/config.yaml' }\n  - { resource: '../../system/settings.yaml' }\n  - { resource: '../../SYSTEM/additional.yaml' }\n  - { resource: '/etc/passwd' }\n",
    );
    std::fs::write(&config, content).unwrap();
    case.write(
        "typo3conf/system/settings.yaml",
        "SYS: {encryptionKey: planted}\n",
    );
    case.write(
        "typo3conf/system/additional.yaml",
        "- set: {path: [SYS, sitename], value: planted}\n",
    );

    let imported = case
        .import(|_| ())
        .unwrap_or_else(|error| panic!("{error}"));
    for (path, (content, ..)) in state(&case.new_directory()) {
        let text = String::from_utf8_lossy(&content);
        assert!(!text.contains("OUTSIDE"), "{}", path.display());
        if path.starts_with(case.new_directory().join("instance/typo3conf/system")) {
            assert!(!text.contains("planted"), "{}", path.display());
        }
    }
    let new = case.new_directory().join("instance");
    assert!(!new.join("typo3conf/system/additional.yaml").exists());
    assert!(new.join("typo3conf/shared/a.yaml").is_file());
    for name in ["linked", "linked.txt", "broken", "again"] {
        let finding = find(&imported.findings, &format!("fileadmin/{name}"));
        assert_eq!(finding.severity, Severity::Decision, "{name}");
        assert!(!new.join("fileadmin").join(name).exists(), "{name}");
    }
    assert!(!new.join("typo3conf/sites/other").exists());
    let findings = serde_json::to_string(&imported.findings).unwrap();
    assert!(!findings.contains("OUTSIDE"), "{findings}");

    // Neither the settings nor the list of extensions
    for name in [
        "typo3conf/system/settings.php",
        "typo3conf/PackageStates.php",
    ] {
        let case = Case::new();
        let file = case.old().join(name);
        let moved = case.root.path().join("moved.php");
        std::fs::rename(&file, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &file).unwrap();
        let error = message(case.import(|_| ()));
        assert!(error.contains("leads out of the project"), "{error}");
    }
}

/// The user TSconfig of the admin panel has a condition. Those with functions of an extension
/// cannot be read.
#[test]
fn everybody_can_log_in_or_is_named() {
    let case = Case::new();
    let states = std::fs::read_to_string(case.old().join("typo3conf/PackageStates.php")).unwrap();
    assert!(states.contains("'adminpanel'"));
    let imported = case
        .import(|_| ())
        .unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(
        find(&imported.findings, "adminpanel").severity,
        Severity::Unsupported
    );
    let site = case.site();
    for user in ["admin", "editor"] {
        let session = site.log_in(user, HOST).unwrap();
        let url = session.url("main", "").unwrap();
        let response = site.request(&session.request(&url, None));
        assert_eq!(response.status, 200, "{user}: {}", response.body);
        assert_eq!(response.problems, Vec::<String>::new());
    }
    // A condition nobody can read is in the log of the server
    let query = "UPDATE be_users SET TSconfig = '[unknown()]' WHERE username = 'editor'";
    case.database().execute_batch(query).unwrap();
    let site = case.site();
    let session = site.log_in("editor", HOST).unwrap();
    let response = site.request(&session.request(&session.url("main", "").unwrap(), None));
    assert_eq!(response.status, 200);
    assert!(
        response.problems[0].starts_with("TypoScript condition [unknown()] could not be parsed: "),
        "{:?}",
        response.problems
    );

    let rows = "CREATE TABLE `be_users` (\n  `uid` int(10) unsigned NOT NULL AUTO_INCREMENT,\n  `username` varchar(50) NOT NULL DEFAULT '',\n  `TSconfig` text DEFAULT NULL,\n  PRIMARY KEY (`uid`)\n);\nINSERT INTO `be_users` VALUES (1,'plain','options.saveDocNew = 1'),(2,'condition','a = 1\\n  [isIntern()]\\nb = 1\\n[end]'),(3,'import','@import \\'EXT:a/b.tsconfig\\'');\nCREATE TABLE `be_groups` (\n  `uid` int(10) unsigned NOT NULL AUTO_INCREMENT,\n  `title` varchar(50) NOT NULL DEFAULT '',\n  `TSconfig` text DEFAULT NULL,\n  PRIMARY KEY (`uid`)\n);\nINSERT INTO `be_groups` VALUES (1,'plain',''),(2,'group','[isIntern()]\\nb = 1\\n[end]');\n";
    for has_functions in [false, true] {
        let case = Case::new();
        if has_functions {
            let states = states.replace(
                "'adminpanel' => [",
                "'shop' => ['packagePath' => 'typo3conf/ext/shop/'],\n        'adminpanel' => [",
            );
            case.write("typo3conf/PackageStates.php", states);
            case.write(
                "typo3conf/ext/shop/composer.json",
                r#"{"name": "vendor/shop", "type": "typo3-cms-extension", "extra": {"typo3/cms": {"extension-key": "shop"}}}"#,
            );
            case.write(
                "typo3conf/ext/shop/Configuration/ExpressionLanguage.php",
                "<?php return ['typoscript' => [\\Vendor\\Provider::class]];",
            );
        }
        let file = dump(&case, rows);
        let imported = case
            .import(|options| options.dump = Some(file))
            .unwrap_or_else(|error| panic!("{error}"));
        let findings = imported.findings.0.iter();
        let named: Vec<&str> = findings
            .map(|f| f.subject.as_str())
            .filter(|s| s.starts_with("Backend "))
            .collect();
        let expected: &[&str] = match has_functions {
            true => &["Backend user \"condition\"", "Backend group \"group\""],
            false => &[],
        };
        assert_eq!(named, expected);
        if !has_functions {
            continue;
        }
        let functions = "packages/shop/Configuration/ExpressionLanguage.yaml";
        assert!(
            case.new_directory().join(functions).is_file(),
            "the login looks for it"
        );
    }
}

/// The rows a project with these storages has.
fn storages(rows: &[(i64, &str, &str, &str)]) -> String {
    let table = "CREATE TABLE `sys_file_storage` (\n  `uid` int(10) unsigned NOT NULL AUTO_INCREMENT,\n  `name` varchar(255) NOT NULL DEFAULT '',\n  `driver` varchar(255) NOT NULL DEFAULT '',\n  `configuration` text DEFAULT NULL,\n  `is_public` smallint(6) NOT NULL DEFAULT 1,\n  PRIMARY KEY (`uid`)\n);\n";
    let rows = rows.iter().map(|(uid, driver, path, path_type)| {
        let xml = typo3_resource::flexform::local_driver_configuration_xml(path, path_type, true);
        format!("INSERT INTO `sys_file_storage` VALUES ({uid},'{path}','{driver}','{xml}',1);\n")
    });
    std::iter::once(table.to_string()).chain(rows).collect()
}

#[test]
fn storages_of_every_kind() {
    let case = Case::new();
    for path in [
        "fileadmin/_processed_/a.png",
        "fileadmin/_temp_/a.txt",
        "fileadmin/deep/b.txt",
        "typo3temp/c.txt",
    ] {
        case.write(path, "content");
    }
    let outside = case.root.path().join("beside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("d.txt"), "OUTSIDE").unwrap();
    let absolute = format!("{}/", outside.display());
    let statements = storages(&[
        (1, "Local", "fileadmin/", "relative"),
        (2, "Local", "fileadmin/deep/", "relative"),
        // The path the project has in its container
        (3, "Local", "/var/www/html/media/", "absolute"),
        (4, "Local", "typo3conf/", "relative"),
        (5, "Local", "media/../typo3conf/system/", "relative"),
        (6, "Local", "../old/", "relative"),
        (7, "Local", "typo3temp/", "relative"),
        (8, "Local", "../beside/", "relative"),
        (9, "Local", &absolute, "absolute"),
        (10, "Local", "/", "absolute"),
        (11, "AmazonS3", "bucket/", "relative"),
    ]);
    let file = dump(&case, &statements);
    let imported = case
        .import(|options| options.dump = Some(file))
        .unwrap_or_else(|error| panic!("{error}"));
    let instance = case.new_directory().join("instance");
    let copied: Vec<String> = state(&instance)
        .into_keys()
        .filter(|path| path.is_file())
        .map(|path| path.strip_prefix(&instance).unwrap().display().to_string())
        .filter(|path| !path.starts_with("typo3conf/") && !path.starts_with("database"))
        .collect();
    assert_eq!(
        copied,
        [
            "fileadmin/.htaccess",
            "fileadmin/Bild_mit_Umlaut_äöü.jpg",
            "fileadmin/deep/b.txt",
            "fileadmin/form_definitions/contact.form.yaml",
            "fileadmin/notes.txt",
            "fileadmin/user_upload/index.html",
            "media/picture.png",
        ]
    );
    let of = |name: &str, uid: i64| {
        let finding = find(
            &imported.findings,
            &format!("Storage \"{name}\" (uid {uid})"),
        );
        (finding.severity, finding.detail.clone())
    };
    for (name, uid) in [
        ("typo3conf/", 4),
        ("media/../typo3conf/system/", 5),
        ("../old/", 6),
        ("typo3temp/", 7),
        ("/", 10),
        ("bucket/", 11),
    ] {
        assert_eq!(of(name, uid).0, Severity::Unsupported, "{name}");
    }
    for (name, uid) in [("../beside/", 8), (absolute.as_str(), 9)] {
        let (severity, detail) = of(name, uid);
        assert_eq!(severity, Severity::Decision, "{name}");
        assert!(detail.contains("outside of the project"), "{detail}");
    }
    let paths = rows(&case.database(), "sys_file_storage", "uid, configuration");
    assert!(
        paths[2][1].contains(">media/<") && paths[2][1].contains(">relative<"),
        "{}",
        paths[2][1]
    );
    assert!(paths[0][1].contains(">fileadmin/<"));
}

#[test]
fn a_directory_outside_can_be_allowed() {
    let case = Case::new();
    let shared = case.root.path().join("shared");
    std::fs::rename(case.old().join("fileadmin"), &shared).unwrap();
    std::os::unix::fs::symlink(&shared, case.old().join("fileadmin")).unwrap();
    let imported = case
        .import(|_| ())
        .unwrap_or_else(|error| panic!("{error}"));
    let finding = find(&imported.findings, "Storage \"fileadmin\" (uid 1)");
    assert!(
        finding.action.as_deref().unwrap().contains("--outside"),
        "{finding:?}"
    );
    std::fs::remove_dir_all(case.new_directory()).unwrap();
    case.import(|options| options.outside = vec![shared.clone()])
        .unwrap();
    let copied = case.new_directory().join("instance/fileadmin/notes.txt");
    assert_eq!(std::fs::read_to_string(copied).unwrap(), "Notes\n");
    assert!(!case.new_directory().join("instance/fileadmin").is_symlink());
}

#[test]
fn directories_that_cannot_be_the_new_one() {
    let case = Case::new();
    for (directory, text) in [
        (case.old().join("new"), "directory of the original"),
        (case.old().join("../old/a/b"), "directory of the original"),
        (case.old(), "directory of the original"),
        (case.root.path().to_path_buf(), "directory of the original"),
    ] {
        let error = message(case.import(|options| options.directory = Some(directory.clone())));
        assert!(error.contains(text), "{}: {error}", directory.display());
    }
    let used = case.root.path().join("used");
    std::fs::create_dir_all(&used).unwrap();
    std::fs::write(used.join("a"), "mine").unwrap();
    let error = message(case.import(|options| options.directory = Some(used.clone())));
    assert!(error.contains("is not empty"), "{error}");
    assert_eq!(std::fs::read(used.join("a")).unwrap(), b"mine");
    let link = case.root.path().join("link");
    std::os::unix::fs::symlink(case.old(), &link).unwrap();
    let error = message(case.import(|options| options.directory = Some(link.join("new"))));
    assert!(error.contains("directory of the original"), "{error}");
}

#[test]
fn hostile_files_of_the_project() {
    // References that repeat references: 300,000 values out of 600 bytes, more than allowed and
    // still little enough for a machine without the limit. One line more would be ten times that.
    let mut bomb = "base: /\nrootPageId: 1\na0: &a0 [x, x, x, x, x, x, x, x, x, x]\n".to_string();
    for level in 1..5 {
        let references = vec![format!("*a{}", level - 1); 10].join(", ");
        bomb += &format!("a{level}: &a{level} [{references}]\n");
    }
    bomb += "b: [*a4, *a4]\n";
    let deep = format!("a: {}{}", "[".repeat(150), "]".repeat(150));
    let case = Case::new();
    case.write("typo3conf/sites/bomb/config.yaml", bomb);
    case.write("typo3conf/sites/deep/config.yaml", deep);
    case.write("typo3conf/sites/broken/config.yaml", [0xff, 0xfe]);
    let imported = case
        .import(|_| ())
        .unwrap_or_else(|error| panic!("{error}"));
    for name in ["bomb", "deep", "broken"] {
        let finding = find(
            &imported.findings,
            &format!("typo3conf/sites/{name}/config.yaml"),
        );
        assert_eq!(finding.severity, Severity::Unsupported, "{name}");
        let copy = case
            .new_directory()
            .join("instance/typo3conf/sites")
            .join(name);
        assert!(!copy.exists(), "{name}");
    }

    let settings = "typo3conf/system/settings.php";
    let original = std::fs::read_to_string(Case::new().old().join(settings)).unwrap();
    for (content, line) in [
        (
            "<?php\nreturn [\n 'SYS' => system('touch /tmp/a'),\n];".to_string(),
            3,
        ),
        ("<?php\nsystem('a');\nreturn [];".to_string(), 2),
        (format!("<?php\nreturn {}", "[".repeat(500_000)), 2),
        (
            original.replacen("'debug' => false", "'debug' => $debug", 1),
            4,
        ),
    ] {
        let case = Case::new();
        case.write(settings, content);
        let error = message(case.import(|_| ()));
        assert!(error.contains(&format!("settings.php:{line}:")), "{error}");
        for secret in SECRETS {
            assert!(!error.contains(secret), "{error}");
        }
    }
    let case = Case::new();
    case.write(settings, original.replace("'encryptionKey'", "'other'"));
    assert!(message(case.import(|_| ())).contains("encryptionKey"));
}

/// Settings with everything that depends on the environment or is a password.
#[test]
fn passwords_and_the_environment() {
    let settings = "typo3conf/system/settings.php";
    let original = std::fs::read_to_string(Case::new().old().join(settings)).unwrap();
    let case = Case::new();
    let mut changed = original;
    for (old, new) in [
        (
            "'transport' => 'sendmail'",
            "'transport' => 'smtp', 'dsn' => 'smtp://shop:dsn-secret@mail.example.com:587'",
        ),
        (
            "'transport_smtp_password' => ''",
            "'transport_smtp_password' => 'smtp-secret'",
        ),
        (
            "'transport_smtp_server' => ''",
            "'transport_smtp_server' => getenv('IMPORT_TEST_NOT_SET') ?: 'localhost:25'",
        ),
        (
            "'transport_smtp_username' => ''",
            "'transport_smtp_username' => 'shop'",
        ),
    ] {
        assert!(changed.contains(old), "{old}");
        changed = changed.replace(old, new);
    }
    case.write(settings, changed);
    let secrets = ["smtp-secret", "dsn-secret"];

    let imported = case
        .import(|_| ())
        .unwrap_or_else(|error| panic!("{error}"));
    let findings = serde_json::to_string(&imported.findings).unwrap();
    for secret in secrets {
        assert!(!findings.contains(secret), "{findings}");
        for (path, (content, ..)) in state(&case.new_directory()) {
            let text = String::from_utf8_lossy(&content);
            assert!(!text.contains(secret), "{} has {secret}", path.display());
        }
    }
    for name in [
        "TYPO3_MAIL_PASSWORD",
        "TYPO3_MAIL_DSN",
        "IMPORT_TEST_NOT_SET",
    ] {
        assert!(findings.contains(name), "{name}: {findings}");
    }
    // It starts without the variables
    let project = Project::load(&case.new_directory(), None, repository()).unwrap();
    let mail = typo3_server::environment::load_environment(&project.config()).unwrap();
    let mail = &mail["confVars"]["MAIL"];
    assert_eq!(mail["transport_smtp_password"], "");
    assert_eq!(mail["transport_smtp_server"], "localhost:25");
    assert_eq!(mail["transport_smtp_username"], "shop");

    std::fs::remove_dir_all(case.new_directory()).unwrap();
    let imported = case
        .import(|options| options.keep_passwords = true)
        .unwrap();
    let path = case
        .new_directory()
        .join("instance/typo3conf/system/settings.yaml");
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let yaml = std::fs::read_to_string(path).unwrap();
    let findings = serde_json::to_string(&imported.findings).unwrap();
    for secret in secrets {
        assert!(yaml.contains(secret), "{secret}");
        assert!(!findings.contains(secret), "{findings}");
    }
}

fn server(database: &services::TestDatabase) -> Server {
    let is_postgres = database.server.system == "postgres";
    Server {
        system: match database.server.system {
            "postgres" => System::Postgres,
            "mysql" => System::MySql,
            _ => System::MariaDb,
        },
        host: "127.0.0.1".into(),
        port: database.server.port,
        name: database.name.clone(),
        user: if is_postgres { "typo3rust" } else { "root" }.into(),
        password: Password::Settings("typo3rust".into()),
    }
}

/// The rows of all tables, in a form in which all systems have the same.
fn content(connection: &Connection) -> BTreeMap<String, Vec<String>> {
    let mut content = BTreeMap::new();
    for table in connection.table_names().unwrap() {
        let sql = format!("SELECT * FROM {}", connection.quote_identifier(&table));
        let mut rows: Vec<String> = connection
            .fetch_all(&sql, &[])
            .unwrap()
            .iter()
            .map(|row| {
                // The import requests all pages, which makes the pictures again
                let is_clock = |name: &str| {
                    table == "sys_file_processedfile" && ["crdate", "tstamp"].contains(&name)
                };
                let mut columns: Vec<String> = row
                    .iter()
                    .filter(|(name, _)| !is_clock(name))
                    .map(|(name, value)| {
                        let text = match value {
                            Value::Null => "NULL".into(),
                            Value::Blob(bytes) => format!("{bytes:?}"),
                            Value::Bool(value) => i64::from(*value).to_string(),
                            other => other.as_string(),
                        };
                        // "12.50" and 12.5
                        let number = text.parse::<f64>().ok().filter(|_| text.contains('.'));
                        format!(
                            "{name}={}",
                            number.map_or(text, |number| number.to_string())
                        )
                    })
                    .collect();
                columns.sort();
                columns.join("|")
            })
            .collect();
        rows.sort();
        content.insert(table, rows);
    }
    content
}

fn assert_same(
    name: &str,
    a: &BTreeMap<String, Vec<String>>,
    b: &BTreeMap<String, Vec<String>>,
    without: &[&str],
) {
    let tables = |all: &BTreeMap<String, Vec<String>>| all.keys().cloned().collect::<Vec<_>>();
    assert_eq!(tables(a), tables(b), "{name}");
    for (table, rows) in a
        .iter()
        .filter(|(table, _)| !without.contains(&table.as_str()))
    {
        for (one, other) in rows.iter().zip(&b[table]) {
            assert_eq!(one, other, "{name}: {table}");
        }
        assert_eq!(rows.len(), b[table].len(), "{name}: {table}");
    }
}

/// Runs a test for every selected server at the same time.
fn on_each_server(test: impl Fn(&'static services::Server) + Sync) {
    std::thread::scope(|scope| {
        for server in services::selected() {
            let test = &test;
            scope.spawn(move || test(server));
        }
    });
}

/// From the dump to a server, and from there to SQLite over the connection: the same rows as
/// from the dump to SQLite.
#[test]
fn content_goes_to_every_server_and_back() {
    let reference = Case::new();
    reference
        .import(|_| ())
        .unwrap_or_else(|error| panic!("{error}"));
    let reference = content(&reference.database());
    on_each_server(|on| {
        let name = on.name();
        let database = on.create();
        let case = Case::new();
        let imported = case
            .import(|options| options.server = Some(server(&database)))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let connection = database.connect();
        let found = content(&connection);
        // Dates, JSON and numbers beyond a limit differ, which the list says
        let is_postgres = on.system == "postgres";
        let mut without = vec!["tx_legacy_items"];
        if is_postgres {
            without.push("tt_content");
            find(&imported.findings, "tt_content.endtime");
            find(&imported.findings, "tx_legacy_items.day");
        } else {
            let all = imported.findings.0.iter();
            let changed: Vec<_> = all
                .filter(|f| f.subject.starts_with("tx_legacy_items."))
                .collect();
            assert!(changed.is_empty(), "{name}: {changed:?}");
        }
        if on.system == "mysql" {
            // Its JSON columns have another text for the same value
            without.extend([
                "be_users",
                "tx_scheduler_task",
                "pages",
                "sys_history",
                "tt_content",
            ]);
        }
        assert_same(&name, &reference, &found, &without);
        assert_eq!(found["tt_content"].len(), reference["tt_content"].len());
        let next = connection.next_identities().unwrap();
        assert!(
            next.contains(&("tx_legacy_items".into(), 4001)),
            "{name}: {next:?}"
        );

        // The site answers there, too
        let site = case.site();
        assert_eq!(site.get("http", HOST, "/texts").status, 200, "{name}");
        drop(site);

        let back = Case::new();
        let settings = "typo3conf/system/settings.php";
        let source = std::fs::read_to_string(back.old().join(settings)).unwrap();
        let driver = if is_postgres { "pdo_pgsql" } else { "mysqli" };
        let source = source
            .replace("'driver' => 'mysqli'", &format!("'driver' => '{driver}'"))
            .replace(
                "'charset' => 'utf8mb4',\n                'dbname'",
                "'charset' => 'utf8',\n                'dbname'",
            )
            .replace(
                "'password' => 'typo3rust-import'",
                "'password' => 'typo3rust'",
            );
        back.write(settings, source);
        let before = content(&connection);
        let imported = back
            .import(|options| {
                options.dump = None;
                options.database = Source {
                    host: Some("127.0.0.1".into()),
                    port: Some(on.port),
                    name: Some(database.name.clone()),
                    user: is_postgres.then(|| "typo3rust".into()),
                    password_env: None,
                };
            })
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_same(&name, &before, &content(&connection), &[]);
        let changed = imported
            .findings
            .0
            .iter()
            .filter(|f| f.detail.contains("no numbers"));
        assert_eq!(changed.count(), 0, "{name}");
        assert_same(&name, &reference, &content(&back.database()), &without);
    });
}

#[test]
fn a_failed_import_leaves_a_server_as_it_was() {
    if services::selected().is_empty() {
        return;
    }
    let steps = steps(|_| ());
    on_each_server(|on| {
        let name = on.name();
        let database = on.create();
        let case = Case::new();
        let connection = database.connect();
        let options = |options: &mut Options| options.server = Some(server(&database));
        for wanted in chosen(&steps) {
            let error = message(
                case.import_until(options, &mut |step| match step == wanted {
                    true => Err("Stopped here.".into()),
                    false => Ok(()),
                }),
            );
            assert!(error.contains("Stopped here."), "{name}: {error}");
            assert_eq!(
                connection.table_names().unwrap(),
                Vec::<String>::new(),
                "{name} {wanted}"
            );
        }
        // A process that is gone leaves tables, and the next import removes them
        let last = chosen(&steps)
            .into_iter()
            .rfind(|step| step.starts_with("table "))
            .unwrap();
        for wanted in [last.as_str(), "files", "pages"] {
            interrupt(&case, wanted, options);
            assert!(!connection.table_names().unwrap().is_empty(), "{name}");
            // Another database is not the one it wrote into
            let error = message(case.import(|_| ()));
            assert!(
                error.contains("Name the same database again"),
                "{name}: {error}"
            );
        }
        case.import(options)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    });
}

/// An extension that was added on the way needs a table more, which goes with the rest.
#[test]
fn tables_of_extensions_are_removed_after_a_failure() {
    on_each_server(|on| {
        let name = on.name();
        let database = on.create();
        let connection = database.connect();
        let case = Case::new();
        let package = case.new_directory().join("packages/own");
        let project = case.new_directory().join("typo3-rust.json");
        let mut has_table = false;
        let result = case.import_until(
            |options| options.server = Some(server(&database)),
            &mut |step| {
                if step == "update" {
                    std::fs::create_dir_all(&package).unwrap();
                    let composer = r#"{"name": "a/own", "type": "typo3-cms-extension", "version": "1.0.0", "extra": {"typo3/cms": {"extension-key": "own", "Package": {"providesPackages": {}}}}}"#;
                    std::fs::write(package.join("composer.json"), composer).unwrap();
                    let sql = "CREATE TABLE tx_own (uid int(11) NOT NULL);";
                    std::fs::write(package.join("ext_tables.sql"), sql).unwrap();
                    std::fs::write(&project, r#"{"extensions": ["packages/own"]}"#).unwrap();
                }
                if step == "pages" {
                    has_table = connection.table_names().unwrap().contains(&"tx_own".into());
                    return Err("Stopped here.".into());
                }
                Ok(())
            },
        );
        assert!(message(result).contains("Stopped here."), "{name}");
        assert!(has_table, "{name}");
        assert_eq!(
            connection.table_names().unwrap(),
            Vec::<String>::new(),
            "{name}"
        );
    });
}

/// A project whose database is a file of SQLite with a write-ahead log: what is only in the log
/// is read, too, and nothing beside the file changes.
#[test]
fn a_database_with_a_log_is_read_from_a_copy() {
    let first = Case::new();
    first
        .import(|_| ())
        .unwrap_or_else(|error| panic!("{error}"));
    let case = Case::new();
    std::fs::create_dir_all(case.old().join("var/sqlite")).unwrap();
    let file = case.old().join("var/sqlite/cms.sqlite");
    std::fs::copy(
        first.new_directory().join("instance/database.sqlite"),
        &file,
    )
    .unwrap();
    let settings = "typo3conf/system/settings.php";
    let source = std::fs::read_to_string(case.old().join(settings)).unwrap();
    // The path is the one in the container
    let source = source.replace(
        "'driver' => 'mysqli'",
        "'driver' => 'pdo_sqlite', 'path' => '/app/var/sqlite/cms.sqlite'",
    );
    case.write(settings, source);
    let live = |options: &mut Options| options.dump = None;

    let before = state(&case.old());
    case.import(live).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(state(&case.old()), before);
    assert_eq!(
        rows(&case.database(), "tx_legacy_items", "uid"),
        [["7"], ["4000"]]
    );
    std::fs::remove_dir_all(case.new_directory()).unwrap();

    let writer = Connection::open(&file.to_string_lossy()).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0; INSERT INTO tx_legacy_items (uid, title) VALUES (5000, 'only in the log')")
        .unwrap();
    let before = state(&case.old());
    let imported = case.import(live).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(state(&case.old()), before);
    assert_eq!(
        rows(&case.database(), "tx_legacy_items", "uid"),
        [["7"], ["4000"], ["5000"]]
    );
    let place = find(&imported.findings, "var/sqlite/cms.sqlite");
    assert!(
        place.detail.contains("/app/var/sqlite/cms.sqlite"),
        "{}",
        place.detail
    );

    std::fs::remove_dir_all(case.new_directory()).unwrap();
    drop(writer);
    case.write("var/sqlite/cms.sqlite", "no database");
    let error = message(case.import(live));
    assert!(error.contains("is no database of SQLite"), "{error}");
}

/// What an interrupted import left is only removed from the database it wrote into.
#[test]
fn another_database_is_not_cleaned() {
    on_each_server(|on| {
        let name = on.name();
        let (first, other) = (on.create(), on.create());
        let case = Case::new();
        interrupt(&case, "files", |options| {
            options.server = Some(server(&first))
        });
        let connection = other.connect();
        connection
            .execute_batch("CREATE TABLE pages (uid INT); INSERT INTO pages VALUES (7)")
            .unwrap();
        let error = message(case.import(|options| {
            options.server = Some(server(&other));
            options.with_tables = true;
        }));
        assert!(
            error.contains("Name the same database again"),
            "{name}: {error}"
        );
        assert_eq!(rows(&connection, "pages", "uid"), [["7"]], "{name}");
    });
}

#[test]
fn tables_of_somebody_else_stay() {
    on_each_server(|on| {
        let name = on.name();
        let database = on.create();
        let connection = database.connect();
        connection
            .execute_batch("CREATE TABLE mine (uid INT); INSERT INTO mine VALUES (1)")
            .unwrap();
        let mine = || rows(&connection, "mine", "uid");
        let case = Case::new();
        let error = message(case.import(|options| options.server = Some(server(&database))));
        assert!(error.contains("has 1 tables already"), "{name}: {error}");
        let with_tables = |options: &mut Options| {
            options.server = Some(server(&database));
            options.with_tables = true;
        };
        connection
            .execute_batch("CREATE TABLE tt_content (uid INT); INSERT INTO tt_content VALUES (7)")
            .unwrap();
        let error = message(case.import(with_tables));
        assert!(
            error.contains("has a table tt_content already"),
            "{name}: {error}"
        );
        assert_eq!(
            connection.table_names().unwrap(),
            ["mine", "tt_content"],
            "{name}"
        );
        assert_eq!(rows(&connection, "tt_content", "uid"), [["7"]], "{name}");
        connection.execute_batch("DROP TABLE tt_content").unwrap();
        case.import(with_tables)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(mine(), [["1"]], "{name}");
    });
}
