//! `typo3-rust update`: creates the instance of a project, or brings its list of extensions and its
//! database up to date. `start` and `dev` do the same.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value as Json, json};
use typo3_authentication::password_hashing::{Algorithm, PasswordHash};
use typo3_authentication::php::{gmdate, random_bytes, random_hex};
use typo3_configuration::{Array, Key, Value, from_json, settings};
use typo3_core::Tca;
use typo3_database::{Connection, Platform, Row};
use typo3_schema::reader::{create_table_statements, tables_definition};
use typo3_schema::{Plan, Table, Target, expected_tables_for, plan};
use typo3_server::database::connect;
use typo3_server::environment::{
    assemble_parts, environment_packages, extension_directory, extension_keys, migrate, to_json,
    write_extension_keys,
};

use crate::control::lock_instance;
use crate::files::failed;
use crate::project::{Project, read};
use crate::snapshots::recover;
use crate::{Error, Notes};

pub const DATABASE: &str = "database.sqlite";

/// The system extensions of a new instance besides those every instance has.
const EXTENSIONS: [&str; 8] = [
    "fluid_styled_content",
    "rte_ckeditor",
    "filelist",
    "info",
    "belog",
    "beuser",
    "tstemplate",
    "viewpage",
];

/// The administrator of a new instance, whose password nobody can read afterwards.
#[derive(Debug, Clone, PartialEq)]
pub struct Admin {
    pub user: String,
    pub password: String,
}

/// What an instance starts with.
pub struct NewInstance<'a> {
    pub site_name: &'a str,
    pub password: &'a str,
    /// `DB.Connections.Default` of a database server; `None` is the file of SQLite.
    pub database: Option<&'a Json>,
}

pub fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub fn database_error(error: typo3_database::Error) -> String {
    format!("database: {}", error.message)
}

/// Updates the instance of the project and keeps its content, or creates it with a generated
/// password.
pub fn update(project: &Project, notes: Notes<'_>) -> Result<Option<Admin>, Error> {
    let _lock = lock_instance(&project.instance)?;
    recover(&project.instance)?;
    project.link_extensions()?;
    if !project.has_instance() {
        let password = generated_password();
        let new = NewInstance {
            site_name: "TYPO3 Rust project",
            password: &password,
            database: None,
        };
        return create_unlocked(project, &new).map(Some);
    }
    let config = project.config();
    let known = extension_keys_of(project);
    if migrate(&config, &known).map_err(text)? {
        notes(&format!(
            "{} has files of its own now, see typo3conf/system/. instance.json is not used any more and stays.",
            project.instance.display()
        ));
    }

    let current = extension_keys(&project.instance)
        .map_err(text)?
        .unwrap_or_default();
    let mut keys = current.clone();
    keys.retain(|key| {
        let exists = extension_directory(&config, key).is_some();
        if !exists {
            notes(&format!("The extension {key} is gone."));
        }
        exists
    });
    for key in known {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    let (environment, database) = assemble_parts(&config, &keys).map_err(text)?;
    let connection = connect(&database, Duration::ZERO).map_err(text)?;
    update_database(&project.instance, &connection, &environment, notes)?;
    drop(connection);
    if keys != current {
        write_extension_keys(&project.instance, &keys).map_err(text)?;
    }
    Ok(None)
}

fn extension_keys_of(project: &Project) -> Vec<String> {
    let packages = project.packages.iter();
    packages.map(|package| package.key.clone()).collect()
}

/// What the instance lacks for the extensions as they are now.
pub fn check(project: &Project) -> Result<Option<String>, String> {
    let config = project.config();
    let Some(keys) = extension_keys(&project.instance).map_err(text)? else {
        return Ok(None);
    };
    let (environment, database) = assemble_parts(&config, &keys).map_err(text)?;
    let connection = connect(&database, Duration::ZERO).map_err(text)?;
    let plan = plan(&connection, &tables(&environment, &connection)?).map_err(database_error)?;
    Ok(plan.changes.first().map(|(change, _)| {
        format!("The database is out of date ({change}). Run `typo3-rust update`.")
    }))
}

/// The database of the project: the one of its settings, or the SQLite file of the instance.
/// What `update` would change, and what differs and stays: both as sentences.
pub fn differences(project: &Project) -> Result<(Vec<String>, Vec<String>), String> {
    let config = project.config();
    let Some(keys) = extension_keys(&project.instance).map_err(text)? else {
        return Ok(Default::default());
    };
    let (environment, database) = assemble_parts(&config, &keys).map_err(text)?;
    let connection = connect(&database, Duration::ZERO).map_err(text)?;
    let plan = plan(&connection, &tables(&environment, &connection)?).map_err(database_error)?;
    let changes = plan.changes.iter().map(|(change, _)| change.to_string());
    let pending = plan.pending.iter().map(|pending| pending.to_string());
    Ok((changes.collect(), pending.collect()))
}

pub fn open(project: &Project) -> Result<Connection, String> {
    typo3_server::database::open(&project.config()).map_err(text)
}

/// The SQLite file of an instance or of a snapshot in a directory.
pub fn open_file(directory: &Path) -> Result<Connection, String> {
    Connection::open(&directory.join(DATABASE).to_string_lossy()).map_err(database_error)
}

/// The tables the active extensions need.
fn tables(environment: &Json, connection: &Connection) -> Result<Vec<Table>, String> {
    let definition =
        tables_definition(&environment_packages(environment), &environment["confVars"])
            .map_err(database_error)?;
    let tca = Tca::new(environment["tca"].as_object().cloned().unwrap_or_default());
    // Types, table options and the names of indexes are those of the system.
    let options = connection.default_table_options();
    let options: Vec<(&str, &str)> = options.iter().map(|(n, v)| (&**n, &**v)).collect();
    let target = Target::of(connection, &options).map_err(database_error)?;
    expected_tables_for(&create_table_statements(&definition), &tca, &target)
        .map_err(database_error)
}

/// Adds what is missing in the database. One with content is copied before.
fn update_database(
    instance: &Path,
    connection: &Connection,
    environment: &Json,
    notes: Notes<'_>,
) -> Result<(), String> {
    let tables = tables(environment, connection)?;
    let Plan { changes, pending } = plan(connection, &tables).map_err(database_error)?;
    if !changes.is_empty() {
        // The file of SQLite is copied; of a server only its administrator has a copy.
        if connection.platform() == Platform::Sqlite
            && let Some(copy) = back_up(instance, connection)?
        {
            notes(&format!("Copy of the database: {copy}"));
        }
        typo3_schema::update(connection, &tables).map_err(database_error)?;
    }
    for (change, _) in changes {
        notes(&format!("database: {change}"));
    }
    for difference in pending {
        notes(&format!("database, not changed: {difference}"));
    }
    Ok(())
}

/// Copies a database with content next to it and returns the name of the copy.
fn back_up(instance: &Path, connection: &Connection) -> Result<Option<String>, String> {
    let mut has_content = false;
    for table in connection.table_names().map_err(database_error)? {
        let table = connection.quote_identifier(&table);
        let sql = format!("SELECT COUNT(*) AS found FROM {table}");
        let rows = connection.fetch_all(&sql, &[]).map_err(database_error)?;
        has_content |= rows.first().is_some_and(|row| row["found"].as_int() > 0);
    }
    if !has_content {
        return Ok(None);
    }
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64);
    let base = format!("{DATABASE}.{}", gmdate("Ymd-His", time));
    let name = std::iter::once(base.clone())
        .chain((2..).map(|number| format!("{base}-{number}")))
        .find(|name| !instance.join(name).exists())
        .unwrap_or(base);
    let copy = instance.join(&name);
    // An existing file is an error
    connection.copy_into(&copy).map_err(database_error)?;
    let original = instance.join(DATABASE);
    let permissions = original
        .metadata()
        .map_err(failed(&original))?
        .permissions();
    std::fs::set_permissions(&copy, permissions).map_err(failed(&copy))?;
    Ok(Some(name))
}

/// Starts an instance: directories, settings with an own encryption key, tables. `fill` adds the
/// content, and the list of extensions comes at last, as it makes the instance usable.
pub fn create_instance(
    project: &Project,
    keys: &[String],
    additional: &Json,
    fill: impl FnOnce(&Connection, &Json) -> Result<(), String>,
) -> Result<(), String> {
    let instance = &project.instance;
    if instance.join(DATABASE).exists() {
        return Err(format!(
            "{} exists without an instance around it",
            instance.join(DATABASE).display()
        ));
    }
    for directory in ["typo3conf/sites", "typo3temp", "fileadmin/user_upload"] {
        let directory = instance.join(directory);
        std::fs::create_dir_all(&directory).map_err(failed(&directory))?;
    }
    let config = project.config();
    let core = environment_packages(&json!({"packages": [{
        "key": "core",
        "realPath": format!("{}/typo3/sysext/core/", project.repository.display()),
    }]}));
    let factory = typo3_configuration::load(&core.active[0], "Configuration/FactoryConfiguration");
    let Some(Value::Array(mut settings)) = factory.map_err(text)? else {
        return Err("The factory configuration is missing.".into());
    };
    // The database of the factory is the one of PHP; `additional` names another than the file.
    settings.remove("DB");
    let own = json!({
        "SYS": {
            "encryptionKey": random_hex(96),
            // The server does not know its own name, which the default compares with
            "trustedHostsPattern": ".*",
        },
        "GFX": {"processor": "GraphicsMagick"},
    });
    for values in [&own, additional] {
        merge(&mut settings, values);
    }
    let config_path = instance.join("typo3conf");
    // An existing file has the key of this instance
    settings::create_file(&config_path.to_string_lossy(), &settings).map_err(text)?;

    let (environment, database) = assemble_parts(&config, keys).map_err(text)?;
    let connection = connect(&database, Duration::ZERO).map_err(text)?;
    // Tables that are there belong to somebody: they stay, whatever happens.
    let had_tables = !connection.table_names().map_err(database_error)?.is_empty();
    let result = tables(&environment, &connection)
        .and_then(|tables| typo3_schema::update(&connection, &tables).map_err(database_error))
        .and_then(|_| fill(&connection, &environment))
        .and_then(|()| connection.advance_identities().map_err(database_error));
    if let Err(error) = result {
        // The next attempt starts from the beginning
        match connection.platform() {
            Platform::Sqlite => {
                drop(connection);
                let _ = std::fs::remove_file(instance.join(DATABASE));
            }
            _ if !had_tables => crate::database::remove_own_tables(&connection),
            _ => {}
        }
        return Err(error);
    }
    drop(connection);
    write_extension_keys(instance, keys).map_err(text)
}

fn merge(target: &mut Array, values: &Json) {
    for (key, value) in values.as_object().into_iter().flatten() {
        let key = Key::from(key.as_str());
        match (target.get_mut(key.clone()), value) {
            (Some(Value::Array(target)), Json::Object(_)) => merge(target, value),
            _ => target.insert(key, from_json(value)),
        }
    }
}

/// A password with 100 random bits, in groups that can be typed. It has what the default password
/// policy requires.
pub fn generated_password() -> String {
    // Without characters that look alike
    const CHARACTERS: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let limit = 256 - 256 % CHARACTERS.len();
    loop {
        let bytes = random_bytes(64);
        let usable = bytes
            .iter()
            .filter(|byte| usize::from(**byte) < limit)
            .map(|byte| char::from(CHARACTERS[usize::from(*byte) % CHARACTERS.len()]));
        let characters: Vec<char> = usable.take(20).collect();
        let has = |check: fn(&char) -> bool| characters.iter().any(check);
        if characters.len() == 20
            && has(char::is_ascii_uppercase)
            && has(char::is_ascii_lowercase)
            && has(char::is_ascii_digit)
        {
            let groups: Vec<String> = characters.chunks(5).map(String::from_iter).collect();
            return groups.join("-");
        }
    }
}

pub fn password_hash(password: &str) -> Result<String, String> {
    PasswordHash::new(Algorithm::Argon2i, &typo3_php::Array::new())
        .and_then(|algorithm| algorithm.hashed_password(password.as_bytes()))
        .map_err(text)?
        .ok_or_else(|| "The password cannot be hashed.".into())
}

pub fn insert(connection: &Connection, table: &str, values: &Json) -> Result<i64, String> {
    let row: Row = values
        .as_object()
        .into_iter()
        .flatten()
        .map(|(column, value)| {
            let value = match value {
                Json::Null | Json::Array(_) | Json::Object(_) => typo3_database::Value::Null,
                Json::Bool(value) => typo3_database::Value::Int((*value).into()),
                Json::Number(number) => match number.as_i64() {
                    Some(int) => typo3_database::Value::Int(int),
                    None => typo3_database::Value::Float(number.as_f64().unwrap_or_default()),
                },
                Json::String(value) => typo3_database::Value::from(value.as_str()),
            };
            (column.clone(), value)
        })
        .collect();
    connection
        .insert_typed(table, &row)
        .map_err(database_error)?;
    // A given uid is the answer; a table without a counter has none.
    match values.get("uid").and_then(Json::as_i64) {
        Some(uid) => Ok(uid),
        None => Ok(connection.last_insert_id().unwrap_or(0)),
    }
}

/// The instance of a project: the page "Home", a page with each plugin of the extensions and the
/// administrator "admin". The site uses the site sets of the extensions.
pub fn create(project: &Project, new: &NewInstance<'_>) -> Result<Admin, Error> {
    let _lock = lock_instance(&project.instance)?;
    create_unlocked(project, new)
}

fn create_unlocked(project: &Project, new: &NewInstance<'_>) -> Result<Admin, Error> {
    project.link_extensions()?;
    let mut keys: Vec<String> = EXTENSIONS.map(str::to_string).to_vec();
    keys.extend(extension_keys_of(project));
    let mut additional = json!({"SYS": {"sitename": new.site_name}});
    if let Some(database) = new.database {
        additional["DB"] = json!({"Connections": {"Default": database}});
    }
    create_instance(project, &keys, &additional, |connection, environment| {
        let admin = json!({"username": "admin", "password": password_hash(new.password)?, "admin": 1, "options": 3});
        insert(connection, "be_users", &admin)?;
        // StorageRepository would otherwise create one and probe the file system
        insert(
            connection,
            "sys_file_storage",
            &json!({
                "name": "fileadmin",
                "driver": "Local",
                "configuration": STORAGE,
                "is_default": 1,
                "is_browsable": 1,
                "is_public": 1,
                "is_writable": 1,
                "is_online": 1,
            }),
        )?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let now = now.map_or(0, |time| time.as_secs());
        let page = |values: Json| {
            let mut page = json!({"doktype": 1, "perms_userid": 1, "perms_user": 31, "tstamp": now, "crdate": now});
            for (key, value) in values.as_object().into_iter().flatten() {
                page[key] = value.clone();
            }
            insert(connection, "pages", &page)
        };
        let home = match content(project)? {
            Some(tables) => {
                for (table, records) in &tables {
                    for record in records.as_array().into_iter().flatten() {
                        match table.as_str() {
                            "pages" => page(record.clone())?,
                            _ => insert(connection, table, record)?,
                        };
                    }
                }
                tables["pages"][0]["uid"].as_i64().unwrap_or(1)
            }
            None => {
                let home = page(json!({"title": "Home", "slug": "/", "is_siteroot": 1}))?;
                let hello =
                    json!({"pid": home, "CType": "text", "header": "Hello from TYPO3 Rust"});
                insert(connection, "tt_content", &hello)?;
                home
            }
        };
        // After the pages of a theme
        let mut sorting = 100;
        for (extension, plugin) in plugins(environment) {
            sorting += 1;
            let content_type = format!("{extension}_{plugin}").to_lowercase();
            let uid = page(json!({
                "pid": home,
                "title": format!("{extension} {plugin}"),
                "slug": format!("/{}", content_type.replace('_', "-")),
                "sorting": sorting,
            }))?;
            let element = json!({"pid": uid, "CType": content_type, "pages": uid.to_string()});
            insert(connection, "tt_content", &element)?;
        }
        write_site(project, home)
    })?;
    Ok(Admin {
        user: "admin".into(),
        password: new.password.into(),
    })
}

/// The first records of a new instance, which a theme may bring: a list for each table.
pub const CONTENT: &str = "Initialisation/content.yaml";

/// The records of the first extension that has some.
fn content(project: &Project) -> Result<Option<serde_json::Map<String, Json>>, String> {
    let mut files = project
        .packages
        .iter()
        .map(|package| package.directory.join(CONTENT));
    let Some(file) = files.find(|file| file.is_file()) else {
        return Ok(None);
    };
    let content = typo3_site::yaml::parse(&read(&file)?, false)
        .map_err(|error| format!("{}: {}", file.display(), error.message))?;
    match to_json(&content) {
        Json::Object(tables)
            if tables
                .get("pages")
                .is_some_and(|pages| pages[0]["uid"].is_i64()) =>
        {
            Ok(Some(tables))
        }
        _ => Err(format!(
            "{}: the first record of pages has to be the start page, with a uid",
            file.display()
        )),
    }
}

const STORAGE: &str = "<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\" ?><T3FlexForms><data><sheet index=\"sDEF\"><language index=\"lDEF\">\
<field index=\"basePath\"><value index=\"vDEF\">fileadmin/</value></field>\
<field index=\"pathType\"><value index=\"vDEF\">relative</value></field>\
<field index=\"caseSensitive\"><value index=\"vDEF\">1</value></field>\
</language></sheet></data></T3FlexForms>";

/// The registered plugins as extension and plugin name.
fn plugins(environment: &Json) -> Vec<(String, String)> {
    let registered = &environment["confVars"]["EXTCONF"]["extbase"]["extensions"];
    registered
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(extension, configuration)| {
            let plugins = configuration["plugins"].as_object().into_iter().flatten();
            plugins.map(|(plugin, _)| (extension.clone(), plugin.clone()))
        })
        .collect()
}

/// The site configuration with the site sets of the extensions, and a PAGE if none has one.
fn write_site(project: &Project, root_page: i64) -> Result<(), String> {
    let mut sets = vec![Value::from("typo3/fluid-styled-content")];
    let mut has_page = false;
    for package in &project.packages {
        let directory = package.directory.join("Configuration/Sets");
        let mut entries: Vec<_> = std::fs::read_dir(&directory)
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .collect();
        entries.sort();
        for set in entries {
            let file = set.join("config.yaml");
            if !file.is_file() {
                continue;
            }
            let definition = typo3_site::yaml::parse(&read(&file)?, false)
                .map_err(|error| format!("{}: {}", file.display(), error.message))?;
            sets.extend(definition.get("name").cloned());
            for entry in std::fs::read_dir(&set).map_err(failed(&set))? {
                let path = entry.map_err(failed(&set))?.path();
                if path.extension().is_some_and(|name| name == "typoscript") {
                    has_page |= defines_page(&read(&path)?);
                }
            }
        }
    }
    let language = [
        ("languageId", Value::Int(0)),
        ("title", "English".into()),
        ("navigationTitle", "English".into()),
        ("websiteTitle", "".into()),
        ("base", "/".into()),
        ("locale", "en_US.UTF-8".into()),
        ("flag", "global".into()),
    ];
    let mapping = |entries: Vec<(&str, Value)>| -> Value {
        let entries = entries.into_iter().map(|(key, value)| (key.into(), value));
        Value::Array(entries.collect())
    };
    let configuration = mapping(vec![
        ("base", "/".into()),
        ("dependencies", Array::list(sets).into()),
        (
            "languages",
            Array::list([mapping(language.to_vec())]).into(),
        ),
        ("rootPageId", Value::Int(root_page)),
    ]);
    let directory = project.instance.join("typo3conf/sites/main");
    std::fs::create_dir_all(&directory).map_err(failed(&directory))?;
    let write = |name: &str, content: &str| {
        let path = directory.join(name);
        std::fs::write(&path, content).map_err(failed(&path))
    };
    let yaml = typo3_site::yaml_dump::dump(&configuration, false);
    write("config.yaml", &yaml)?;
    if !has_page {
        write("setup.typoscript", SIMPLE_PAGE)?;
    }
    Ok(())
}

/// The page of a site whose extensions define none.
pub const SIMPLE_PAGE: &str = "page = PAGE\npage.10 < styles.content.get\n";

/// Whether TypoScript has a line such as `page = PAGE`.
pub fn defines_page(typoscript: &str) -> bool {
    typoscript.lines().any(|line| {
        line.split_once('=')
            .is_some_and(|(_, value)| value.split_whitespace().next() == Some("PAGE"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_with_content_is_copied_before() {
        let directory = tempfile::TempDir::new().unwrap();
        let connection = open_file(directory.path()).unwrap();
        connection.execute_batch("CREATE TABLE a (b TEXT)").unwrap();
        assert_eq!(back_up(directory.path(), &connection), Ok(None));
        connection
            .execute_batch("INSERT INTO a VALUES ('kept')")
            .unwrap();
        // Two in the same second are two files
        let names = [0, 1].map(|_| back_up(directory.path(), &connection).unwrap().unwrap());
        assert_ne!(names[0], names[1]);
        for name in names {
            let copy = Connection::open(&directory.path().join(name).to_string_lossy()).unwrap();
            let rows = copy.fetch_all("SELECT b FROM a", &[]).unwrap();
            assert_eq!(rows[0]["b"].as_string(), "kept");
        }
    }

    #[test]
    fn generated_passwords_differ_and_meet_the_default_policy() {
        let passwords = [0; 50].map(|_| generated_password());
        for (index, password) in passwords.iter().enumerate() {
            assert_eq!(password.len(), 23, "{password}");
            assert!(!passwords[..index].contains(password));
            for check in [
                char::is_ascii_uppercase,
                char::is_ascii_lowercase,
                char::is_ascii_digit,
                char::is_ascii_punctuation,
            ] {
                assert!(password.chars().any(|c| check(&c)), "{password}");
            }
        }
    }

    #[test]
    fn page_objects_in_typoscript() {
        assert!(defines_page("a = 1\npage = PAGE\n"));
        assert!(defines_page("page=PAGE // comment"));
        assert!(!defines_page("page = PAGEVIEW"));
        assert!(!defines_page("page.10 = TEXT"));
    }
}
