//! `typo3-rust user`: the backend users of a site.

use clap::Subcommand;
use serde_json::json;
use typo3_project::Error;
use typo3_project::event::local;
use typo3_project::update::{Admin, generated_password};
use typo3_project::users;

use crate::ask;
use crate::command::{Context, show_login};
use crate::new::password_from_input;
use crate::ui::{self, Color, Step, ui};

#[derive(Subcommand)]
pub enum User {
    /// Show all backend users
    List,
    /// Create a backend user
    Create {
        username: String,
        /// The mail address
        #[arg(long, default_value = "")]
        email: String,
        /// With all rights
        #[arg(long)]
        admin: bool,
        /// Read the password from the standard input
        #[arg(long)]
        password_stdin: bool,
        /// Generate a password and show it once
        #[arg(long, conflicts_with = "password_stdin")]
        generate: bool,
    },
    /// Give a user a new password, which ends all their sessions
    Password {
        username: String,
        /// Read the password from the standard input
        #[arg(long)]
        password_stdin: bool,
        /// Generate a password and show it once
        #[arg(long, conflicts_with = "password_stdin")]
        generate: bool,
    },
}

pub fn run(user: User, context: &Context) -> Result<(), Error> {
    let project = context.project(None)?;
    match user {
        User::List => list(&users::list(&project)?),
        User::Create {
            username,
            email,
            admin,
            password_stdin,
            generate,
        } => {
            let (password, is_generated) = password(password_stdin, generate)?;
            let step = Step::start("Creating the user");
            let user = users::create(&project, &username, &email, &password, admin)?;
            step.done(&format!("Created the user `{username}`"));
            if !admin {
                ui::next(
                    "Without a group the user can do nothing yet. Give them one in the backend.",
                );
            }
            finish(json!({"user": user}), username, password, is_generated);
            Ok(())
        }
        User::Password {
            username,
            password_stdin,
            generate,
        } => {
            users::find(&project, &username)?;
            let (password, is_generated) = password(password_stdin, generate)?;
            let step = Step::start("Changing the password");
            let sessions = users::set_password(&project, &username, &password)?;
            step.done(&format!(
                "`{username}` has a new password. {}",
                match sessions {
                    0 => "Nobody was logged in as this user.".to_string(),
                    1 => "One session has ended.".into(),
                    count => format!("{count} sessions have ended."),
                }
            ));
            let result = json!({"username": username, "endedSessions": sessions});
            finish(result, username, password, is_generated);
            Ok(())
        }
    }
}

/// Shows a password only if nobody typed it.
fn finish(mut result: serde_json::Value, user: String, password: String, is_generated: bool) {
    if is_generated {
        result["generatedPassword"] = password.as_str().into();
        show_login(&Admin { user, password });
    }
    ui::result(result, "");
}

/// The new password and whether it was generated. Without options somebody is asked, and without a
/// terminal it is generated.
fn password(from_input: bool, generate: bool) -> Result<(String, bool), Error> {
    if from_input {
        return Ok((password_from_input()?, false));
    }
    if generate || !ui().interactive {
        return Ok((generated_password(), true));
    }
    match ask::password("New password, empty to generate one")? {
        password if password.is_empty() => Ok((generated_password(), true)),
        password => Ok((password, false)),
    }
}

fn list(users: &[users::User]) -> Result<(), Error> {
    let out = ui().out;
    let width = users.iter().map(|user| user.username.chars().count()).max();
    let width = width.unwrap_or(0);
    let lines: Vec<String> = users
        .iter()
        .map(|user| {
            let role = match (user.is_disabled, user.is_admin) {
                (true, _) => out.paint(Color::Muted, "disabled"),
                (_, true) => out.paint(Color::Orange, "admin   "),
                _ => "editor  ".into(),
            };
            let login = match user.last_login {
                0 => "never logged in".into(),
                time => local(time, "last login %Y-%m-%d %H:%M"),
            };
            format!(
                "  {}  {role}  {}  {}",
                out.bold(&format!("{:<width$}", user.username)),
                out.paint(Color::Muted, &login),
                user.email
            )
            .trim_end()
            .to_string()
        })
        .collect();
    ui::result(json!({"users": users}), &lines.join("\n"));
    Ok(())
}
