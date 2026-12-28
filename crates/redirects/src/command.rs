//! `redirects:checkintegrity` and `redirects:cleanup`.

use typo3_authentication::form_protection::registry_set;
use typo3_authentication::php::{to_int, to_string};
use typo3_database::{Row as DatabaseRow, Value as DatabaseValue};
use typo3_extbase::command::{Argument, Command, CommandContext, Input, Opt, Output, Row, Table};
use typo3_extbase::{Error, Extension, Result};
use typo3_php::{Array, Value};

use crate::demand::{DEFAULT_TYPE, Demand};
use crate::integrity::{self, Conflict, conflict};
use crate::repository;

const REGISTRY: &str = "tx_redirects";
const CONFLICTS: &str = "conflicting_redirects";
const LAST_CHECK: &str = "redirects_check_integrity_last_check";
const LABELS: &str = "LLL:EXT:redirects/Resources/Private/Language/locallang_db.xlf:sys_redirect.";

macro_rules! option_label {
    ($name:literal) => {
        concat!(
            "LLL:EXT:redirects/Resources/Private/Language/locallang.xlf:cleanupRedirectsCommand.label.",
            $name
        )
    };
}

pub(crate) fn register(extension: Extension) -> Extension {
    let site = Argument::optional(
        "site",
        "If set, then only pages of a specific site are checked",
    );
    let check = Command::new(
        "redirects:checkintegrity",
        "Checks integrity of redirects",
        check_integrity,
    );
    let clean = Command::new(
        "redirects:cleanup",
        "Periodically cleans up old redirects for constraints such as days, hit count or domains.",
        clean_up,
    );
    let extension =
        extension.listen(|event: &mut _, extbase| integrity::add_sub_pages(event, extbase));
    extension.command(check.argument(site.default(""))).command(
        clean
            .with_user()
            .option(Opt::optional("domain", Some("d"), option_label!("domain")).array())
            .option(Opt::optional("statusCode", Some("s"), option_label!("statusCode")).array())
            .option(Opt::optional("days", Some("a"), option_label!("days")))
            .option(Opt::optional(
                "hitCount",
                Some("c"),
                option_label!("hitCount"),
            ))
            .option(Opt::optional("path", Some("p"), option_label!("path")))
            .option(Opt::optional(
                "creationType",
                Some("t"),
                option_label!("creationType"),
            ))
            .option(Opt::optional(
                "integrityStatus",
                Some("i"),
                option_label!("integrityStatus"),
            ))
            .option(
                Opt::optional("redirectType", None, option_label!("redirectType"))
                    .default(DEFAULT_TYPE),
            ),
    )
}

/// `CheckIntegrityCommand`.
fn check_integrity(context: &CommandContext, input: &mut Input, output: &Output) -> Result<i64> {
    let extbase = context.extbase;
    let connection = extbase.services().connection();
    for key in [CONFLICTS, LAST_CHECK] {
        let entry = [("entry_namespace", REGISTRY), ("entry_key", key)];
        let entry = entry.map(|(name, value)| (name.to_string(), DatabaseValue::from(value)));
        connection.delete("sys_registry", &DatabaseRow::from(entry))?;
    }
    let utility = context.host.utility();
    let label = |name: &str| utility.sl(&format!("{LABELS}{name}"));
    let mut headers = Vec::new();
    for name in [
        "uid",
        "source_host",
        "source_path",
        "target",
        "integrity_status",
    ] {
        headers.push(label(name)?);
    }
    let site = input.argument_text("site");
    let site = Some(site.as_str()).filter(|site| !matches!(*site, "" | "0"));
    let mut rows: Vec<Row> = Vec::new();
    let mut list = Array::new();
    let mut uids = Vec::new();
    let mut report = |conflicts: Vec<Conflict>, has_target: bool| -> Result<()> {
        for conflict in conflicts {
            integrity::set_status(extbase, conflict.uid, &conflict.integrity_status)?;
            let status = label(&format!("integrity_status.{}", conflict.integrity_status))?;
            let status = match status.is_empty() {
                true => conflict.integrity_status.clone(),
                false => status,
            };
            rows.push(Row::from([
                conflict.uid.to_string(),
                conflict.source_host.clone(),
                conflict.source_path.clone(),
                conflict.target.clone(),
                status,
            ]));
            uids.push(conflict.uid);
            list.push(entry(conflict, has_target));
        }
        Ok(())
    };
    report(integrity::find_self_references(extbase, site)?, true)?;
    report(integrity::find_shadowed(extbase, &[])?, true)?;
    report(integrity::check_with_listeners(extbase)?, false)?;
    // Page conflicts of other sites are not checked when limited to a site, so keep their status
    let kept: &[&str] = match site {
        Some(_) => &[conflict::SELF_REFERENCE],
        None => &[],
    };
    integrity::reset_status(extbase, &uids, kept)?;
    if !rows.is_empty() {
        let mut table = Table::new(headers);
        table.rows = rows;
        table.render(output)?;
    }
    let set = |key: &str, value: Value| {
        registry_set(&utility.auth, REGISTRY, key, &value)
            .map_err(|error| Error::new("RuntimeException", 0, error.to_string()))
    };
    set(CONFLICTS, list.into())?;
    set(LAST_CHECK, extbase.services().now().into())?;
    Ok(0)
}

/// What the status report shows of a conflict.
fn entry(conflict: Conflict, has_target: bool) -> Array {
    let mut redirect = Array::new();
    redirect.insert("integrity_status", conflict.integrity_status);
    redirect.insert("source_host", conflict.source_host);
    redirect.insert("source_path", conflict.source_path);
    if has_target {
        redirect.insert("target", conflict.target);
    }
    redirect.insert("uid", conflict.uid);
    if let Some(uid) = conflict.shadowed_by {
        redirect.insert("shadowed_by", uid);
    }
    let mut entry = Array::new();
    entry.insert("uri", conflict.uri);
    entry.insert("redirect", redirect);
    entry
}

/// `CleanupRedirectsCommand`. As in the original, `--redirectType` has no effect, and without
/// `--creationType` only redirects the system has created are removed.
fn clean_up(context: &CommandContext, input: &mut Input, _: &Output) -> Result<i64> {
    // An option without a value is `null` in the list, which no redirect has
    let list = |name: &str| -> Option<Vec<Value>> {
        let Value::Array(values) = input.option(name) else {
            return Some(Vec::new());
        };
        let given: Vec<Value> = values
            .values()
            .filter(|value| !value.is_null())
            .cloned()
            .collect();
        (!given.is_empty() || values.is_empty()).then_some(given)
    };
    let (Some(domains), Some(codes)) = (list("domain"), list("statusCode")) else {
        return Ok(0);
    };
    let demand = Demand {
        source_hosts: domains.iter().map(to_string).collect(),
        max_hits: to_int(&input.option("hitCount")),
        older_than: Some(days_ago(context, &input.option("days"))?),
        source_path: input.option_text("path").unwrap_or_default(),
        creation_type: Some(to_int(&input.option("creationType"))).filter(|kind| *kind != -1),
        integrity_status: input.option_text("integrityStatus").unwrap_or_default(),
        ..Demand::default()
    };
    let services = context.extbase.services();
    let codes: Vec<String> = codes.iter().map(to_string).collect();
    repository::remove(&services.connection(), &services.tca(), &demand, &codes)?;
    Ok(0)
}

/// `new \\DateTimeImmutable($days . ' days ago')`, 90 days without a number.
fn days_ago(context: &CommandContext, days: &Value) -> Result<i64> {
    let days = match days.to_bool() {
        true => to_string(days),
        false => "90".to_string(),
    };
    let number: i64 = days.trim().parse().map_err(|_| {
        Error::unsupported(format!(
            "the number of days \"{days}\", which is no whole number"
        ))
    })?;
    let now = context.extbase.services().now();
    Ok(now.saturating_sub(number.saturating_mul(86_400)))
}
