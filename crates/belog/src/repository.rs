//! `LogEntryRepository` and `LogEntry`.

use typo3_authentication::Permission;
use typo3_authentication::user::row_to_array;
use typo3_backend_utility::Context;
use typo3_database::{Order, Restriction, Restrictions, Value as DbValue};
use typo3_datahandler::php::string as to_string;
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::php::to_int;
use typo3_php::{Array, Key, Value};

/// The PSR-3 levels, the most severe first.
const LEVELS: [&str; 8] = [
    "emergency",
    "alert",
    "critical",
    "error",
    "warning",
    "notice",
    "info",
    "debug",
];

pub(crate) struct LogEntryRepository<'c, 'u> {
    pub utility: &'c Context<'u>,
}

pub(crate) fn database_error(error: typo3_database::Error) -> Error {
    Error::new(
        "Doctrine\\DBAL\\Exception",
        error.code as i64,
        error.message,
    )
}

/// An error of the backend services as an Extbase error.
pub(crate) fn backend_error(error: typo3_authentication::Error) -> Error {
    match error {
        typo3_authentication::Error::Exception {
            class,
            code,
            message,
        }
        | typo3_authentication::Error::Status {
            class,
            code,
            message,
            ..
        } => Error::new(class, code, message),
        typo3_authentication::Error::Engine(message) => {
            Error::new(typo3_php::Error::ERROR, 0, message)
        }
        typo3_authentication::Error::Unsupported(what) => Error::unsupported(what),
    }
}

/// `(int)substr($userOrGroup, 3)`.
fn uid_of(user_or_group: &str) -> i64 {
    to_int(&Value::from(&user_or_group[3..]))
}

impl LogEntryRepository<'_, '_> {
    fn rows(&self, sql: &str, parameters: &[(String, DbValue)]) -> Result<Vec<Array>> {
        let connection = self.utility.auth.database.connection;
        let rows = connection
            .fetch_all(sql, parameters)
            .map_err(database_error)?;
        Ok(rows.iter().map(row_to_array).collect())
    }

    /// `findByUid()`.
    pub fn find_by_uid(&self, uid: i64) -> Result<Option<Array>> {
        let rows = self.rows(
            "SELECT * FROM sys_log WHERE uid = :uid",
            &[(":uid".into(), DbValue::Int(uid))],
        )?;
        Ok(rows.into_iter().next())
    }

    /// `findByConstraint()`.
    pub fn find_by_constraint(&self, constraint: &DomainObject) -> Result<Vec<Array>> {
        let text = |name: &str| Ok::<_, Error>(to_string(&constraint.read(name)?));
        let int = |name: &str| Ok::<_, Error>(to_int(&constraint.read(name)?));
        let mut query = self
            .utility
            .auth
            .database
            .query_builder(Restrictions::default());
        query.select(&["*"]).from("sys_log", None);
        if let Some(users) = self.users_of(&text("userOrGroup")?)? {
            let condition = query.expr().in_list("userid", &users);
            query.and_where(condition);
        }
        let workspace = int("workspaceUid")?;
        if workspace != -99 {
            let parameter = query.create_named_parameter(workspace);
            let condition = query.expr().eq("workspace", &parameter);
            query.and_where(condition);
        }
        let channel = text("channel")?;
        if !["", "0"].contains(&channel.as_str()) {
            let parameter = query.create_named_parameter(channel);
            let condition = query.expr().eq("channel", &parameter);
            query.and_where(condition);
        }
        let level = text("level")?;
        if !["", "0"].contains(&level.as_str()) {
            let position = LEVELS.iter().position(|known| *known == level);
            let position = position.ok_or_else(|| {
                Error::new(
                    "Psr\\Log\\InvalidArgumentException",
                    1550247164,
                    format!("Invalid Log Level {level}"),
                )
            })?;
            let levels: Vec<String> = LEVELS[..=position]
                .iter()
                .map(|level| query.create_named_parameter(*level))
                .collect();
            let condition = query.expr().in_list("level", &levels);
            query.and_where(condition);
        }
        let start = query.create_named_parameter(int("startTimestamp")?);
        let end = query.create_named_parameter(int("endTimestamp")?);
        let conditions = [
            query.expr().gte("tstamp", &start),
            query.expr().lt("tstamp", &end),
        ];
        for condition in conditions {
            query.and_where(condition);
        }
        let pages = self.pages_of(int("pageId")?, int("depth")?)?;
        if !pages.is_empty() {
            let pages: Vec<String> = pages.iter().map(i64::to_string).collect();
            let condition = query.expr().in_list("event_pid", &pages);
            query.and_where(condition);
        }
        query.order_by("uid", Order::Desc);
        // a negative limit is none for SQLite
        if let Ok(number) = u64::try_from(int("number")?) {
            query.set_max_results(number);
        }
        let rows = query.fetch_all().map_err(database_error)?;
        Ok(rows.iter().map(row_to_array).collect())
    }

    /// `addUsersAndGroupsToQueryConstraints()`: the uids of the users, `None` for all.
    fn users_of(&self, user_or_group: &str) -> Result<Option<Vec<String>>> {
        let users = if user_or_group.starts_with("gr-") {
            let users = self.users_in_group(uid_of(user_or_group))?;
            if users.is_empty() { vec![-1] } else { users }
        } else if user_or_group.starts_with("us-") {
            vec![uid_of(user_or_group)]
        } else if user_or_group == "-1" {
            let user = self.utility.user.borrow();
            vec![user.as_ref().and_then(|user| user.user_id()).unwrap_or(0)]
        } else {
            return Ok(None);
        };
        Ok(Some(users.iter().map(i64::to_string).collect()))
    }

    /// `GroupResolver::findAllUsersInGroups()`: the users of a group and of the groups that
    /// have it as sub group.
    fn users_in_group(&self, group: i64) -> Result<Vec<i64>> {
        let active = |table: &str| {
            let now = self.utility.auth.access_time();
            let times = if table == "be_users" {
                format!(
                    " AND starttime <= {now} AND (endtime = 0 OR endtime > {now}) AND disable = 0"
                )
            } else {
                " AND hidden = 0".to_string()
            };
            format!("deleted = 0{times}")
        };
        let uids = |sql: String| -> Result<Vec<i64>> {
            let rows = self.rows(&sql, &[])?;
            Ok(rows
                .iter()
                .filter_map(|row| row.get(&Key::from("uid")).map(to_int))
                .collect())
        };
        let expr = self.utility.auth.database.connection.expr();
        let in_set = |field: &str, groups: &[i64]| {
            let conditions: Vec<String> = groups
                .iter()
                .map(|group| expr.in_set(field, &expr.literal(&group.to_string())))
                .collect::<std::result::Result<_, _>>()
                .expect("numbers");
            conditions.join(" OR ")
        };
        let mut groups = uids(format!(
            "SELECT uid FROM be_groups WHERE uid = {group} AND {}",
            active("be_groups")
        ))?;
        let mut added = groups.clone();
        while !added.is_empty() {
            let parents = uids(format!(
                "SELECT uid FROM be_groups WHERE ({}) AND {}",
                in_set("subgroup", &added),
                active("be_groups")
            ))?;
            added = parents
                .into_iter()
                .filter(|parent| !groups.contains(parent))
                .collect();
            groups.extend(&added);
        }
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        uids(format!(
            "SELECT uid FROM be_users WHERE ({}) AND {}",
            in_set("usergroup", &groups),
            active("be_users")
        ))
    }

    /// `addPageTreeConstraintsToQuery()`: the page and the visible pages below it.
    fn pages_of(&self, page: i64, depth: i64) -> Result<Vec<i64>> {
        let mut pages = Vec::new();
        if depth > 0 {
            pages.extend(self.visible_pages("uid", &[page])?);
            let mut parents = vec![page];
            for _ in 0..depth {
                if parents.is_empty() {
                    break;
                }
                parents = self.visible_pages("pid", &parents)?;
                pages.extend(&parents);
            }
        }
        if page != 0 {
            pages.push(page);
        }
        Ok(pages)
    }

    /// `PageTreeRepository::getPageRecords()` in the live workspace.
    fn visible_pages(&self, field: &str, ids: &[i64]) -> Result<Vec<i64>> {
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        restrictions.add(Restriction::Workspace {
            workspace_id: 0,
            include_all_versioned_records: false,
        });
        let mut query = self.utility.auth.database.query_builder(restrictions);
        let ids: Vec<String> = ids.iter().map(i64::to_string).collect();
        let condition = query.expr().in_list(field, &ids);
        query
            .select(&["uid"])
            .from("pages", None)
            .and_where("sys_language_uid = 0".to_string())
            .and_where(self.utility.page_perms_clause(Permission::PAGE_SHOW))
            .and_where(condition);
        let rows = query.fetch_all().map_err(database_error)?;
        Ok(rows
            .iter()
            .filter_map(|row| row.get("uid").map(DbValue::as_int))
            .collect())
    }

    /// `deleteByMessageDetails()`: the number of deleted entries.
    pub fn delete_by_message_details(&self, details: &str) -> Result<i64> {
        let connection = self.utility.auth.database.connection;
        connection
            .execute_statement(
                "DELETE FROM sys_log WHERE details = :details",
                &[(":details".into(), DbValue::Text(details.into()))],
            )
            .map(|count| count as i64)
            .map_err(database_error)
    }

    /// `getUsedChannels()`.
    pub fn used_channels(&self) -> Result<Array> {
        let rows = self.rows(
            "SELECT DISTINCT channel FROM sys_log ORDER BY channel ASC",
            &[],
        )?;
        Ok(rows
            .iter()
            .map(|row| text(row, "channel"))
            .map(|channel| (Key::from(channel.as_str()), Value::from(channel)))
            .collect())
    }

    /// `getUsedLevels()`, the most severe first.
    pub fn used_levels(&self) -> Result<Array> {
        let rows = self.rows("SELECT DISTINCT level FROM sys_log", &[])?;
        let used: Vec<String> = rows.iter().map(|row| text(row, "level")).collect();
        Ok(LEVELS
            .iter()
            .filter(|level| used.iter().any(|used| used == *level))
            .map(|level| (*level, Value::from(*level)))
            .collect())
    }
}

pub(crate) fn text(row: &Array, field: &str) -> String {
    row.get(&Key::from(field))
        .map(to_string)
        .unwrap_or_default()
}

pub(crate) fn int(row: &Array, field: &str) -> i64 {
    row.get(&Key::from(field)).map_or(0, to_int)
}

/// `getDetails()`: the message with the address of the client.
pub(crate) fn details(row: &Array) -> String {
    let details = text(row, "details");
    if int(row, "type") == 255 {
        return details.replace("###IP###", &text(row, "IP"));
    }
    details
}

/// `getLogData()`.
fn log_data(row: &Array) -> Array {
    let data = text(row, "log_data");
    if data.is_empty() {
        return Array::new();
    }
    let data = typo3_php::serialize::unserialize(data.as_bytes())
        .filter(|value| !matches!(value, Value::Bool(false)))
        .or_else(|| typo3_datahandler::php::json_decode(&data));
    match data {
        Some(Value::Array(data)) => data,
        _ => Array::new(),
    }
}

/// A `LogEntry` as the templates read it.
pub(crate) fn log_entry(row: &Array) -> Array {
    let icon = match int(row, "error") {
        1 => "status-dialog-warning",
        2 | 3 => "status-dialog-error",
        _ => "empty-empty",
    };
    [
        ("uid", Value::Int(int(row, "uid"))),
        ("backendUserUid", Value::Int(int(row, "userid"))),
        ("tableName", Value::from(text(row, "tablename"))),
        ("error", Value::Int(int(row, "error"))),
        ("errorIconClass", Value::from(icon)),
        ("details", Value::from(details(row))),
        ("tstamp", Value::Int(int(row, "tstamp"))),
        ("type", Value::Int(int(row, "type"))),
        ("channel", Value::from(text(row, "channel"))),
        ("level", Value::from(text(row, "level"))),
        ("logData", Value::Array(log_data(row))),
        ("workspaceUid", Value::Int(int(row, "workspace"))),
    ]
    .into_iter()
    .collect()
}
