//! Violation reports (`Report`, `ReportDetails`, `ReportRepository`, `sys_http_report`), what the
//! reporting endpoint does with one (`AbstractContentSecurityPolicyReporter`), and accepted
//! resolutions (`Resolution`, `ResolutionRepository`, `sys_csp_resolution`).

use typo3_authentication::security::{HashAlgo, HashService};
use typo3_database::{Connection, Row, Value as DatabaseValue};
use typo3_php::{Array, Key, Value};
use typo3_site::uri::Uri;

use crate::policy::{Mutations, json, mutations_from_value, mutations_to_value, text};
use crate::{Disposition, Error};

const REPORTER: &str = "TYPO3\\CMS\\Core\\Middleware\\AbstractContentSecurityPolicyReporter";
const TYPE: &str = "csp-report";
/// The nesting of JSON a report may have.
const DEPTH: usize = 16;
/// The bytes a report may have. The original has no limit of its own.
pub const MAX_REPORT_SIZE: usize = 64 * 1024;

/// `json_decode()` as PHP array.
pub(crate) fn decode(json: &str) -> Option<Value> {
    typo3_site::value::json_decode(json, DEPTH).map(php_value)
}

fn php_value(value: typo3_site::Value) -> Value {
    use typo3_site::Value as Site;
    match value {
        Site::Null => Value::Null,
        Site::Bool(value) => Value::Bool(value),
        Site::Int(value) => Value::Int(value),
        Site::Float(value) => Value::Float(value),
        Site::String(value) => Value::from(value),
        Site::Array(array) | Site::Object(array) => Value::Array(
            array
                .into_iter()
                .map(|(key, value)| {
                    let key = match key {
                        typo3_site::Key::Int(key) => Key::Int(key),
                        typo3_site::Key::String(key) => Key::from(key.as_str()),
                    };
                    (key, php_value(value))
                })
                .collect(),
        ),
    }
}

fn decoded_array(json: &str) -> Result<Array, Error> {
    match decode(json) {
        Some(Value::Array(array)) => Ok(array),
        Some(_) => Ok(Array::new()),
        None => Err(Error::exception(4, "Syntax error")),
    }
}

/// The address in a policy violations are sent to: the endpoint with the time of the request and
/// its signature, without which a report is not stored.
pub fn reporting_uri(base: &str, microtime: i64, hash: &HashService) -> String {
    let time = microtime.to_string();
    let signature = hash.hmac(&time, REPORTER, HashAlgo::Sha1);
    format!("{base}&requestTime={time}&requestHash={signature}")
}

/// `ReportStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    New = 0,
    Handled = 1,
    Muted = 2,
    Deleted = 9,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub uuid: String,
    pub status: i64,
    pub created: i64,
    pub changed: i64,
    pub scope: String,
    pub request_time: i64,
    pub meta: Array,
    pub details: Array,
    pub summary: String,
}

/// A violation as a browser sends it.
pub struct Submission<'r> {
    pub scope: &'r str,
    pub payload: &'r str,
    /// The query parameters `requestTime` and `requestHash`.
    pub request_time: &'r str,
    pub request_hash: &'r str,
    /// Already anonymized.
    pub address: &'r str,
    pub user_agent: &'r str,
    pub now: i64,
}

impl Report {
    /// `persistCspReport()`: `None` for a submission that is not stored, because it is no JSON or
    /// has no valid signature.
    pub fn receive(submission: &Submission<'_>, hash: &HashService) -> Result<Option<Self>, Error> {
        let Some(payload) = decode(submission.payload) else {
            return Ok(None);
        };
        let signature = hash.hmac(submission.request_time, REPORTER, HashAlgo::Sha1);
        if !hash_equals(&signature, submission.request_hash) {
            return Ok(None);
        }
        let details = match payload {
            Value::Array(payload) => payload.get(&Key::from("csp-report")).cloned(),
            _ => None,
        };
        let mut details = match details {
            None | Some(Value::Null) => Array::new(),
            Some(Value::Array(details)) => details,
            Some(_) => return Err(Error::value("the report is not an object")),
        };
        for name in ["document-uri", "report-uri", "blocked-uri", "referrer"] {
            match details.get(&Key::from(name)) {
                None | Some(Value::Null) => {}
                Some(Value::String(uri)) => {
                    let uri = without_token(&String::from_utf8_lossy(uri));
                    details.insert(name, uri);
                }
                Some(_) => return Err(Error::value(format!("{name} is not a string"))),
            }
        }
        let violated = details.get(&Key::from("violated-directive")).cloned();
        let effective = details.get(&Key::from("effective-directive"));
        if let Some(violated) = violated.filter(Value::to_bool)
            && effective.is_none_or(Value::is_null)
        {
            details.insert("effective-directive", violated);
        }
        let detail = |name: &str| {
            details
                .get(&Key::from(name))
                .cloned()
                .unwrap_or(Value::Null)
        };
        let summary: Array = [
            Value::from(submission.scope),
            detail("effective-directive"),
            detail("blocked-uri"),
            detail("script-sample"),
        ]
        .into_iter()
        .collect();
        let summary = hash.hmac(&json(&Value::Array(summary)), REPORTER, HashAlgo::Sha1);
        let meta = [
            ("addr", Value::from(submission.address)),
            ("agent", Value::from(submission.user_agent)),
        ];
        Ok(Some(Self {
            uuid: uuid_v4()?,
            status: Status::New as i64,
            created: submission.now,
            changed: submission.now,
            scope: submission.scope.to_string(),
            request_time: submission.request_time.parse().unwrap_or(0),
            meta: meta.into_iter().collect(),
            details,
            summary,
        }))
    }

    fn from_row(row: &Row) -> Result<Self, Error> {
        let text = |name: &str| row.get(name).map(DatabaseValue::as_string);
        let int = |name: &str| row.get(name).map_or(0, DatabaseValue::as_int);
        let array = |name: &str| decoded_array(&text(name).unwrap_or_default());
        Ok(Self {
            uuid: text("uuid").unwrap_or_default(),
            status: int("status"),
            created: int("created"),
            changed: int("changed"),
            scope: text("scope").unwrap_or_default(),
            request_time: int("request_time"),
            meta: array("meta")?,
            details: array("details")?,
            summary: text("summary").unwrap_or_default(),
        })
    }

    pub fn detail(&self, name: &str) -> Result<String, Error> {
        match self.details.get(&Key::from(name)) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(value)) => Ok(String::from_utf8_lossy(value).into_owned()),
            Some(_) => Err(Error::value(format!("{name} is not a string"))),
        }
    }

    /// `ReportDetails::resolveDisposition()`.
    pub fn disposition(&self) -> Disposition {
        match text(&self.details, "disposition").as_str() {
            "report" => Disposition::Report,
            _ => Disposition::Enforce,
        }
    }

    /// `jsonSerialize()`; `date` formats a time as `DateTimeInterface::ATOM`.
    pub fn to_value(&self, date: &dyn Fn(i64) -> String) -> Array {
        let details: Array = self
            .details
            .iter()
            .map(|(key, value)| {
                let key = match key {
                    Key::Int(key) => key.to_string(),
                    Key::String(key) => String::from_utf8_lossy(key).into_owned(),
                };
                (Key::from(camel_case(&key).as_str()), value.clone())
            })
            .collect();
        [
            ("uuid", Value::from(self.uuid.as_str())),
            ("status", Value::Int(self.status)),
            ("created", Value::from(date(self.created))),
            ("changed", Value::from(date(self.changed))),
            ("scope", Value::from(self.scope.as_str())),
            ("request_time", Value::Int(self.request_time)),
            ("meta", Value::Array(self.meta.clone())),
            ("details", Value::Array(details)),
            ("summary", Value::from(self.summary.as_str())),
        ]
        .into_iter()
        .collect()
    }
}

/// `lcfirst(str_replace('-', '', ucwords($value, '-')))`.
fn camel_case(value: &str) -> String {
    let mut out = String::new();
    for (index, word) in value.split('-').enumerate() {
        let mut characters = word.chars();
        if let Some(first) = characters.next() {
            match index {
                0 => out.push(first.to_ascii_lowercase()),
                _ if out.is_empty() => out.push(first.to_ascii_lowercase()),
                _ => out.push(first.to_ascii_uppercase()),
            }
        }
        out.extend(characters);
    }
    out
}

/// `anonymizeUri()`: the address without the CSRF token of a backend route.
fn without_token(value: &str) -> String {
    let Ok(mut uri) = Uri::parse_any_scheme(value) else {
        return String::new();
    };
    if uri.query.is_empty() {
        return value.to_string();
    }
    let mut query = typo3_routing::php::parse_str(&uri.query);
    query.remove("token");
    uri.query = typo3_routing::php::http_build_query(&query);
    uri.to_string()
}

/// `hash_equals()`: takes as long for a signature that is nearly right.
pub fn hash_equals(known: &str, given: &str) -> bool {
    let difference = known
        .bytes()
        .zip(given.bytes())
        .fold(0, |all, (a, b)| all | (a ^ b));
    known.len() == given.len() && difference == 0
}

/// Stores the report of a submission; the status of the response.
pub fn receive(
    connection: &Connection,
    limiter: &crate::ReportLimiter,
    hash: &HashService,
    submission: &Submission<'_>,
) -> Result<u16, Error> {
    if submission.payload.len() > MAX_REPORT_SIZE {
        return Ok(413);
    }
    if !limiter.accept(submission.address, submission.now) {
        return Ok(429);
    }
    if let Some(report) = Report::receive(submission, hash)? {
        let rows = connection.fetch_all("SELECT COUNT(*) AS count FROM sys_http_report", &[])?;
        let count = rows.first().map_or(0, |row| row["count"].as_int());
        if count >= crate::limiter::MAX_STORED_REPORTS {
            return Ok(429);
        }
        Reports(connection).add(&report)?;
    }
    Ok(201)
}

/// `new UuidV4()`.
pub fn uuid_v4() -> Result<String, Error> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| Error::value(error.to_string()))?;
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// `Uuid::isValid()` for version 4 in its usual form.
pub fn is_uuid_v4(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            14 => byte == b'4',
            19 => b"89abAB".contains(&byte),
            _ => byte.is_ascii_hexdigit(),
        })
}

fn parameters(values: &[&str]) -> (String, Vec<(String, DatabaseValue)>) {
    let parameters: Vec<_> = values
        .iter()
        .enumerate()
        .map(|(index, value)| (format!(":value{index}"), DatabaseValue::from(*value)))
        .collect();
    let names: Vec<&str> = parameters.iter().map(|(name, _)| name.as_str()).collect();
    (names.join(", "), parameters)
}

/// `ReportRepository`.
pub struct Reports<'c>(pub &'c Connection);

impl Reports<'_> {
    fn fetch(&self, sql: &str, values: &[(String, DatabaseValue)]) -> Result<Vec<Report>, Error> {
        let rows = self.0.fetch_all(sql, values)?;
        rows.iter().map(Report::from_row).collect()
    }

    /// `findAllSummarized()`: the last report of each summary that is new, with their number.
    pub fn new_by_summary(&self, scope: Option<&str>) -> Result<Vec<(Report, i64)>, Error> {
        let mut values = Vec::new();
        let mut condition = String::new();
        if let Some(scope) = scope {
            condition = " AND report.scope = :scope".into();
            values.push((":scope".into(), DatabaseValue::from(scope)));
        }
        let reports = self.fetch(
            &format!(
                "SELECT report.* FROM sys_http_report report INNER JOIN (
                    SELECT MAX(tab_uuid.uuid) AS uuid FROM sys_http_report tab_uuid INNER JOIN (
                        SELECT MAX(tab_summary.created) AS created, summary
                        FROM sys_http_report tab_summary GROUP BY summary
                    ) res_summary ON (tab_uuid.summary = res_summary.summary) AND (tab_uuid.created = res_summary.created)
                    GROUP BY tab_uuid.summary
                ) res_uuid ON report.uuid = res_uuid.uuid
                WHERE (report.type = '{TYPE}') AND (report.status = 0){condition}
                ORDER BY report.created DESC"
            ),
            &values,
        )?;
        let counts = self.0.fetch_all(
            "SELECT summary, COUNT(summary) AS count FROM sys_http_report GROUP BY summary",
            &[],
        )?;
        let count = |summary: &str| {
            let row = counts
                .iter()
                .find(|row| row["summary"].as_string() == summary);
            row.map_or(0, |row| row["count"].as_int())
        };
        Ok(reports
            .into_iter()
            .map(|report| {
                let count = count(&report.summary);
                (report, count)
            })
            .collect())
    }

    pub fn by_uuid(&self, uuid: &str) -> Result<Option<Report>, Error> {
        let values = [(":uuid".to_string(), DatabaseValue::from(uuid))];
        let sql = "SELECT * FROM sys_http_report WHERE uuid = :uuid";
        Ok(self.fetch(sql, &values)?.into_iter().next())
    }

    /// The identifiers of all reports with these summaries.
    pub fn uuids_by_summary(&self, summaries: &[&str]) -> Result<Vec<String>, Error> {
        if summaries.is_empty() {
            return Ok(Vec::new());
        }
        let (names, values) = parameters(summaries);
        let sql = format!(
            "SELECT * FROM sys_http_report WHERE (type = '{TYPE}') AND (summary IN ({names})) ORDER BY created DESC"
        );
        let reports = self.fetch(&sql, &values)?;
        Ok(reports.into_iter().map(|report| report.uuid).collect())
    }

    pub fn add(&self, report: &Report) -> Result<(), Error> {
        let row: Row = [
            ("uuid", DatabaseValue::from(report.uuid.as_str())),
            ("status", DatabaseValue::Int(report.status)),
            ("created", DatabaseValue::Int(report.created)),
            ("changed", DatabaseValue::Int(report.changed)),
            ("scope", DatabaseValue::from(report.scope.as_str())),
            ("request_time", DatabaseValue::Int(report.request_time)),
            (
                "meta",
                DatabaseValue::Text(json(&Value::Array(report.meta.clone()))),
            ),
            (
                "details",
                DatabaseValue::Text(json(&Value::Array(report.details.clone()))),
            ),
            ("summary", DatabaseValue::from(report.summary.as_str())),
            ("type", DatabaseValue::from(TYPE)),
        ]
        .into_iter()
        .map(|(column, value)| (column.to_string(), value))
        .collect();
        Ok(self.0.insert("sys_http_report", &row)?)
    }

    pub fn update_status(&self, status: Status, uuids: &[String], now: i64) -> Result<(), Error> {
        if uuids.is_empty() {
            return Ok(());
        }
        let uuids: Vec<&str> = uuids.iter().map(String::as_str).collect();
        let (names, values) = parameters(&uuids);
        let sql = format!(
            "UPDATE sys_http_report SET status = {}, changed = {now} WHERE uuid IN ({names})",
            status as i64
        );
        self.0.execute_statement(&sql, &values)?;
        Ok(())
    }

    /// `removeAll()`: the number of removed reports.
    pub fn remove_all(&self, scope: Option<&str>) -> Result<u64, Error> {
        let (condition, values) = match scope {
            Some(scope) => (
                " WHERE scope = :scope",
                vec![(":scope".to_string(), DatabaseValue::from(scope))],
            ),
            None => ("", Vec::new()),
        };
        let sql = format!("DELETE FROM sys_http_report{condition}");
        Ok(self.0.execute_statement(&sql, &values)?)
    }
}

/// An accepted suggestion, whose mutations are part of the policies of its scope.
pub struct Resolution {
    pub summary: String,
    pub scope: String,
    pub identifier: String,
    pub mutations: Mutations,
}

/// `ResolutionRepository`.
pub struct Resolutions<'c>(pub &'c Connection);

impl Resolutions<'_> {
    /// `findAll()`.
    pub fn all(&self) -> Result<Vec<Resolution>, Error> {
        let sql = "SELECT * FROM sys_csp_resolution ORDER BY created ASC";
        let rows = self.0.fetch_all(sql, &[])?;
        rows.iter()
            .map(|row| {
                let text = |name: &str| {
                    row.get(name)
                        .map(DatabaseValue::as_string)
                        .unwrap_or_default()
                };
                let collection = decoded_array(&text("mutation_collection"))?;
                Ok(Resolution {
                    summary: text("summary"),
                    scope: text("scope"),
                    identifier: text("mutation_identifier"),
                    mutations: mutations_from_value(Some(&Value::Array(collection)))?,
                })
            })
            .collect()
    }

    /// Adds a resolution unless there is one with its summary.
    pub fn add(&self, resolution: &Resolution, initiators: &[&str], now: i64) -> Result<(), Error> {
        let values = [(
            ":summary".to_string(),
            DatabaseValue::from(resolution.summary.as_str()),
        )];
        let sql = "SELECT summary FROM sys_csp_resolution WHERE summary = :summary";
        if !self.0.fetch_all(sql, &values)?.is_empty() {
            return Ok(());
        }
        let initiators: Array = initiators.iter().map(|value| Value::from(*value)).collect();
        let meta: Array = [("initiators", Value::Array(initiators))]
            .into_iter()
            .collect();
        let row: Row = [
            ("summary", DatabaseValue::from(resolution.summary.as_str())),
            ("created", DatabaseValue::Int(now)),
            ("scope", DatabaseValue::from(resolution.scope.as_str())),
            (
                "mutation_identifier",
                DatabaseValue::from(resolution.identifier.as_str()),
            ),
            (
                "mutation_collection",
                DatabaseValue::Text(json(&mutations_to_value(&resolution.mutations))),
            ),
            ("meta", DatabaseValue::Text(json(&Value::Array(meta)))),
        ]
        .into_iter()
        .map(|(column, value)| (column.to_string(), value))
        .collect();
        Ok(self.0.insert("sys_csp_resolution", &row)?)
    }
}
