//! The backend users of a site. Passwords go through the policy and the hashing of its
//! configuration.

use serde::Serialize;
use serde_json::{Value as Json, json};
use typo3_authentication::password_hashing::PasswordHashFactory;
use typo3_authentication::password_policy::{ContextData, PasswordPolicyValidator, PolicyMessage};
use typo3_database::Connection;
use typo3_php::{Array, Value};
use typo3_server::environment::load_environment;

use crate::event::{Event, Record};
use crate::update::{database_error, insert, open, text};
use crate::{Error, Project};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub uid: i64,
    pub username: String,
    pub email: String,
    pub is_admin: bool,
    pub is_disabled: bool,
    /// Seconds since 1970, 0 without a login.
    pub last_login: i64,
}

/// All backend users that are not deleted.
pub fn list(project: &Project) -> Result<Vec<User>, Error> {
    project.check_exists()?;
    read(&open(project)?)
}

fn read(connection: &Connection) -> Result<Vec<User>, Error> {
    let sql = "SELECT uid, username, email, admin, disable, lastlogin FROM be_users WHERE deleted = 0 ORDER BY username";
    let rows = connection.fetch_all(sql, &[]).map_err(database_error)?;
    let users = rows.iter().map(|row| User {
        uid: row["uid"].as_int(),
        username: row["username"].as_string(),
        email: row["email"].as_string(),
        is_admin: row["admin"].as_int() == 1,
        is_disabled: row["disable"].as_int() == 1,
        last_login: row["lastlogin"].as_int(),
    });
    Ok(users.collect())
}

/// The part of the configuration that decides about passwords.
struct Passwords {
    variables: Array,
}

impl Passwords {
    fn of(project: &Project) -> Result<Self, Error> {
        let environment = load_environment(&project.config()).map_err(text)?;
        let variables = json!({
            "SYS": environment["confVars"]["SYS"],
            "BE": environment["confVars"]["BE"],
        });
        match typo3_backend::snapshot::php_value(&variables) {
            Value::Array(variables) => Ok(Self { variables }),
            _ => Err("The configuration is empty.".into()),
        }
    }

    fn at(&self, path: &[&str]) -> Option<&Value> {
        typo3_authentication::php::path(&self.variables, path)
    }

    /// The hash of a password that the policy allows. `current` is the hash until now.
    fn hash(&self, password: &str, current: Option<&str>) -> Result<String, Error> {
        let factory = PasswordHashFactory {
            available: self
                .at(&["SYS", "availablePasswordHashAlgorithms"])
                .unwrap_or(&Value::Null),
            frontend: None,
            backend: self.at(&["BE", "passwordHashing"]),
        };
        let policy = match self.at(&["BE", "passwordPolicy"]) {
            None | Some(Value::Null) => "default",
            Some(policy) => policy.as_str().unwrap_or_default(),
        };
        let none = Array::new();
        let policies = match self.at(&["SYS", "passwordPolicies"]) {
            Some(Value::Array(policies)) => policies,
            _ => &none,
        };
        let action = match current {
            Some(_) => "updateUserPassword",
            None => "newUserPassword",
        };
        let context = ContextData {
            login_mode: "BE".into(),
            current_password_hash: current.unwrap_or_default().into(),
            data: Array::new(),
        };
        let violations = PasswordPolicyValidator::new(policies, action, policy)
            .and_then(|policy| policy.violations(password.as_bytes(), &context, &factory))
            .map_err(text)?;
        if !violations.is_empty() {
            let texts: Vec<String> = violations.iter().map(requirement).collect();
            return Err(
                Error::new(format!("The password needs {}.", texts.join(", ")))
                    .next("Choose another one, or have one generated."),
            );
        }
        factory
            .default_hash_instance("BE")
            .and_then(|algorithm| algorithm.hashed_password(password.as_bytes()))
            .map_err(text)?
            .ok_or_else(|| "The password cannot be hashed.".into())
    }
}

fn requirement(violation: &PolicyMessage) -> String {
    let name = violation.identifier.rsplit('.').next().unwrap_or_default();
    match name {
        "minimumLength" => {
            let length = violation.minimum_length.unwrap_or_default();
            format!("at least {length} characters")
        }
        "upperCaseCharacterRequired" => "an upper case letter".into(),
        "lowerCaseCharacterRequired" => "a lower case letter".into(),
        "digitCharacterRequired" => "a digit".into(),
        "specialCharacterRequired" => "a special character".into(),
        "notCurrentPassword" => "to be another one than the current password".into(),
        name => name.into(),
    }
}

fn now() -> i64 {
    Record::now(Event::Note {
        text: String::new(),
    })
    .time
}

/// Creates a backend user and returns it.
pub fn create(
    project: &Project,
    username: &str,
    email: &str,
    password: &str,
    is_admin: bool,
) -> Result<User, Error> {
    check_username(username)?;
    project.check_exists()?;
    let connection = open(project)?;
    let find = |connection: &Connection| -> Result<Option<User>, Error> {
        let users = read(connection)?;
        Ok(users.into_iter().find(|user| user.username == username))
    };
    if find(&connection)?.is_some() {
        return Err(
            Error::new(format!("There is a user `{username}` already.")).next(format!(
                "`typo3-rust user password {username}` gives them a new password."
            )),
        );
    }
    let hash = Passwords::of(project)?.hash(password, None)?;
    let now = now();
    let row: Json = json!({
        "username": username,
        "email": email,
        "password": hash,
        "admin": i64::from(is_admin),
        // The mounts of the groups, as TYPO3 creates users
        "options": 3,
        "crdate": now,
        "tstamp": now,
    });
    insert(&connection, "be_users", &row)?;
    find(&connection)?.ok_or_else(|| "The user was not created.".into())
}

/// The field has the evaluation "nospace,trim,lower,unique" and at most 50 characters.
fn check_username(username: &str) -> Result<(), Error> {
    let is_valid = (1..=50).contains(&username.chars().count())
        && username.to_lowercase() == username
        && !username.contains(|c: char| c.is_whitespace() || c.is_control());
    is_valid.then_some(()).ok_or_else(|| {
        Error::new(format!("`{username}` cannot be a user name."))
            .next("Use up to 50 characters, without spaces and upper case letters.")
    })
}

/// Changes the password of a user and ends all their sessions. Returns how many there were.
pub fn set_password(project: &Project, username: &str, password: &str) -> Result<usize, Error> {
    let user = find(project, username)?;
    let connection = open(project)?;
    let fetch = |sql: String| connection.fetch_all(&sql, &[]).map_err(database_error);
    let uid = user.uid;
    let rows = fetch(format!("SELECT password FROM be_users WHERE uid = {uid}"))?;
    let current = rows
        .first()
        .map(|row| row["password"].as_string())
        .unwrap_or_default();
    let hash = Passwords::of(project)?.hash(password, Some(&current))?;
    let sessions = fetch(format!(
        "SELECT ses_id FROM be_sessions WHERE ses_userid = {uid}"
    ))?;
    // Both or nothing; the hash is bound, so that no error can repeat it.
    let changed = connection.transactional(|connection| {
        let values = [
            (
                ":password".to_string(),
                typo3_database::Value::from(hash.as_str()),
            ),
            (":time".to_string(), typo3_database::Value::Int(now())),
            (":uid".to_string(), typo3_database::Value::Int(uid)),
        ];
        connection.execute_statement(
            "UPDATE be_users SET password = :password, tstamp = :time WHERE uid = :uid",
            &values,
        )?;
        connection.execute_statement(
            "DELETE FROM be_sessions WHERE ses_userid = :uid",
            &values[2..],
        )?;
        Ok::<_, typo3_database::Error>(())
    });
    changed.map_err(database_error)?;
    Ok(sessions.len())
}

pub fn find(project: &Project, username: &str) -> Result<User, Error> {
    let users = list(project)?;
    let found = users.into_iter().find(|user| user.username == username);
    found.ok_or_else(|| {
        Error::new(format!("There is no backend user `{username}`."))
            .next("`typo3-rust user list` shows all of them.")
    })
}
