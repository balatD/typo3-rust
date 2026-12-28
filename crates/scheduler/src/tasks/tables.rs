//! `TableGarbageCollectionTask`, `IpAnonymizationTask` and `OptimizeDatabaseTableTask`.

use std::net::IpAddr;

use typo3_backend_utility::TcaSchema;
use typo3_database::{ColumnType, Order, Platform, QueryBuilder, Value as DbValue};
use typo3_extbase::command::CommandContext;
use typo3_extbase::{Extbase, Result};
use typo3_fluid_typo3::php::{get, to_int};
use typo3_php::datetime::{DateTime, default_timezone};
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Value};

use super::{NAMESPACE, array, failed, int, joined, now, on_table, parts, table_error, value};
use crate::TABLE;
use crate::scheduler::message;
use crate::task::{Task, TaskClass, Tasks, options, set, text};

const LABELS: &str = "LLL:EXT:scheduler/Resources/Private/Language/locallang.xlf:label.";

fn labelled(tasks: &Tasks, label: &str, arguments: &[&str]) -> String {
    let label = tasks.label(&format!("{LABELS}{label}"));
    arguments.iter().fold(label, |label, argument| {
        let place = [label.find("%s"), label.find("%d")]
            .into_iter()
            .flatten()
            .min();
        place.map_or(label.clone(), |place| {
            format!("{}{argument}{}", &label[..place], &label[place + 2..])
        })
    })
}

/// `getTableConfiguration()`: `taskOptions/tables` of the type, and the deprecated options in `SC_OPTIONS`.
pub(crate) fn tables(extbase: &Extbase, class: &str) -> Array {
    let class = format!("{NAMESPACE}{class}");
    let at = |value: Option<Value>, name: &str| match value {
        Some(Value::Array(array)) => get(&array, name).cloned(),
        _ => None,
    };
    let schema = TcaSchema::get(&extbase.services().tca(), TABLE);
    let schema = schema.and_then(|schema| schema.sub_schema(&class));
    let configured = schema.and_then(|schema| schema.ctrl("taskOptions").cloned());
    let configured = match at(configured, "tables") {
        Some(Value::Array(tables)) => tables,
        _ => Array::new(),
    };
    let path = ["tasks", &class, "options", "tables"];
    match path.into_iter().fold(options(extbase), at) {
        Some(Value::Array(own)) => array_replace_recursive(&configured, &own),
        _ => configured,
    }
}

/// `(int)strtotime('-<days>days')`, on the clock of the time zone.
fn days_ago(context: &CommandContext, days: i64) -> Result<i64> {
    let now = DateTime::new(now(context)?, default_timezone());
    let local = now.local() - days * 86400;
    Ok(now.timezone.timestamp_of(local))
}

pub(super) struct TableGarbageCollection {
    /// `DELETE_BATCH_SIZE`.
    pub batch: u64,
}

pub(crate) const GARBAGE: &str = "TableGarbageCollectionTask";

/// Which rows are expired.
struct Expiration {
    field: String,
    time: i64,
    /// The field has the time at which the row expires, 0 for never, and not that of its last change.
    is_expire_field: bool,
}

impl Expiration {
    fn restrict(&self, query: &mut QueryBuilder<'_>) {
        let expr = query.expr();
        let time = query.create_named_parameter(self.time);
        if self.is_expire_field {
            let never = query.create_named_parameter(0);
            query.and_where(expr.lte(&self.field, &time));
            query.and_where(expr.gt(&self.field, &never));
        } else {
            query.and_where(expr.lt(&self.field, &time));
        }
    }
}

impl TaskClass for TableGarbageCollection {
    fn parameters(&self, _: &Array, given: &Array) -> Array {
        let all = value(given, "allTables", "all_tables").is_some_and(Value::to_bool);
        array([
            ("all_tables", all.into()),
            (
                "number_of_days",
                int(given, "numberOfDays", "number_of_days", 0).into(),
            ),
            (
                "selected_tables",
                text(value(given, "table", "selected_tables"))
                    .as_str()
                    .into(),
            ),
        ])
    }

    fn additional_information(&self, parameters: &Array, tasks: &Tasks) -> Result<String> {
        let label = "tableGarbageCollection.additionalInformation";
        Ok(
            match get(parameters, "all_tables").is_some_and(Value::to_bool) {
                true => labelled(tasks, &format!("{label}AllTables"), &[]),
                false => {
                    let table = text(get(parameters, "selected_tables"));
                    labelled(tasks, &format!("{label}Table"), &[&table])
                }
            },
        )
    }

    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool> {
        let parameters = &task.parameters;
        let is_all = get(parameters, "all_tables").is_some_and(Value::to_bool);
        let selected = text(get(parameters, "selected_tables"));
        let days = int(parameters, "", "number_of_days", 0);
        let mut is_handled = false;
        for (name, configuration) in tables(context.extbase, GARBAGE).iter() {
            let name = text(Some(&name.to_value()));
            if !is_all && name != selected {
                continue;
            }
            let none = Array::new();
            let configuration = match configuration {
                Value::Array(configuration) => configuration,
                _ => &none,
            };
            let days = (!is_all).then_some(days);
            let expiration = expiration(context, &name, configuration, days)?;
            let result = self.delete_expired(context, &name, &expiration);
            table_error(GARBAGE, 1308255491, &name, result)?;
            is_handled = true;
        }
        if !is_handled {
            let what = format!("misconfiguration: {selected} does not exist in configuration");
            return failed(GARBAGE, 1308354399, what);
        }
        Ok(true)
    }
}

/// `handleTable()`: `days` are those of the task, `None` if it cleans all tables.
fn expiration(
    context: &CommandContext,
    table: &str,
    configuration: &Array,
    days: Option<i64>,
) -> Result<Expiration> {
    let field = |name: &str| {
        let field = set(configuration, name).filter(|field| field.to_bool());
        field.map(|field| text(Some(field)))
    };
    if let Some(field) = field("expireField") {
        return Ok(Expiration {
            field,
            time: context.extbase.services().exec_time(),
            is_expire_field: true,
        });
    }
    let Some(field) = field("dateField") else {
        let what = "misconfiguration: Either expireField or dateField must be defined for table";
        return failed(GARBAGE, 1308355268, format!("{what} {table}"));
    };
    let period = set(configuration, "expirePeriod").map(to_int);
    let days = match (days, period) {
        (None, None) => {
            let what = "misconfiguration: No expirePeriod defined for table";
            return failed(GARBAGE, 1308355095, format!("{what} {table}"));
        }
        (None, Some(period)) => period,
        (Some(days), Some(period)) if days <= 0 => period,
        (Some(days), _) => days,
    };
    Ok(Expiration {
        field,
        time: days_ago(context, days)?,
        is_expire_field: false,
    })
}

impl TableGarbageCollection {
    /// `deleteExpiredRows()`: many rows in several statements, so that none locks the table for long.
    fn delete_expired(
        &self,
        context: &CommandContext,
        table: &str,
        expiration: &Expiration,
    ) -> Result<()> {
        on_table(context, table, |on| {
            let mut count = on.query();
            count.count("*").from(table, None);
            expiration.restrict(&mut count);
            let expired = count.fetch_one_value()?.map_or(0, |count| count.as_int());
            if expired == 0 {
                return Ok(());
            }
            let delete = |last: Option<&DbValue>| -> Result<u64> {
                let mut delete = on.query();
                delete.delete(table);
                expiration.restrict(&mut delete);
                if let Some(last) = last {
                    let last = delete.create_named_parameter(last.clone());
                    delete.and_where(delete.expr().lte("uid", &last));
                }
                Ok(delete.execute_statement()?)
            };
            // TYPO3 takes the primary key, whatever its name is
            let connection = context.extbase.services().connection();
            let has_uid =
                connection.table_info(table)?.column_type("uid") == Some(ColumnType::Integer);
            if has_uid && expired as u64 > self.batch {
                for _ in 0..=(expired as u64).div_ceil(self.batch) {
                    let mut last = on.query();
                    last.select(&["uid"]).from(table, None);
                    last.order_by("uid", Order::Asc);
                    last.set_first_result(self.batch - 1).set_max_results(1);
                    expiration.restrict(&mut last);
                    let Some(last) = last.fetch_one_value()? else {
                        break;
                    };
                    delete(Some(&last))?;
                }
            }
            delete(None)?;
            Ok(())
        })
    }
}

pub(super) struct IpAnonymization;

pub(crate) const ANONYMIZATION: &str = "IpAnonymizationTask";

impl TaskClass for IpAnonymization {
    fn parameters(&self, _: &Array, given: &Array) -> Array {
        let days = int(given, "numberOfDays", "number_of_days", 180);
        let table = text(value(given, "table", "selected_tables"));
        array([
            ("number_of_days", days.into()),
            ("ip_mask", int(given, "mask", "ip_mask", 2).into()),
            ("selected_tables", table.as_str().into()),
        ])
    }

    fn additional_information(&self, parameters: &Array, tasks: &Tasks) -> Result<String> {
        let table = text(get(parameters, "selected_tables"));
        let days = text(get(parameters, "number_of_days"));
        let label = "ipAnonymization.additionalInformationTable";
        Ok(labelled(tasks, label, &[&table, &days]))
    }

    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool> {
        let table = text(get(&task.parameters, "selected_tables"));
        let tables = tables(context.extbase, ANONYMIZATION);
        let configuration = match get(&tables, &table) {
            Some(Value::Array(configuration)) if !configuration.is_empty() => configuration,
            _ => {
                let what = format!("misconfiguration: {table} does not exist in configuration");
                return failed(ANONYMIZATION, 1524502548, what);
            }
        };
        let field = |name: &str, code: i64| {
            let field = set(configuration, name).filter(|field| field.to_bool());
            match field {
                Some(field) => Ok(text(Some(field))),
                None => {
                    let what = format!("\"{name}\" must be defined for table {table}");
                    failed(ANONYMIZATION, code, format!("misconfiguration: {what}"))
                }
            }
        };
        let date = field("dateField", 1524502549)?;
        let ip = field("ipField", 1524502666)?;
        let before = days_ago(context, int(&task.parameters, "", "number_of_days", 180))?;
        let mask = int(&task.parameters, "", "ip_mask", 2);
        let result = anonymize(context, &table, &date, &ip, before, mask);
        table_error(ANONYMIZATION, 1524502550, &table, result)?;
        Ok(true)
    }
}

fn anonymize(
    context: &CommandContext,
    table: &str,
    date: &str,
    ip: &str,
    before: i64,
    mask: i64,
) -> Result<()> {
    on_table(context, table, |on| {
        let mut rows = on.query();
        let expr = rows.expr();
        let before = rows.create_named_parameter(before);
        let empty = rows.create_named_parameter("");
        let anonymous = if mask == 2 { "%.0.0" } else { "%.0" };
        let anonymous = rows.create_named_parameter(anonymous);
        let anonymous_v6 = rows.create_named_parameter("%::");
        rows.select(&["uid", ip]).from(table, None);
        for condition in [
            expr.lt(date, &before),
            expr.neq(ip, &empty),
            expr.is_not_null(ip),
            expr.not_like(ip, &anonymous),
            expr.not_like(ip, &anonymous_v6),
        ] {
            rows.and_where(condition);
        }
        for row in rows.fetch_all()? {
            let address = anonymize_ip(&row[ip].as_string(), mask)?;
            let mut update = on.query();
            update.update(table).set(ip, address.as_str());
            let uid = update.create_named_parameter(row["uid"].clone());
            update.and_where(expr.eq("uid", &uid));
            update.execute_statement()?;
        }
        Ok(())
    })
}

/// `IpAnonymizationUtility::anonymizeIp()`: mask 1 keeps three parts of an address of version 4 and four of
/// version 6, mask 2 two and three. What is no address becomes empty.
fn anonymize_ip(address: &str, mask: i64) -> Result<String> {
    if !(0..=2).contains(&mask) {
        let message =
            format!("The provided value \"{mask}\" is not an allowed value for the IP mask.");
        return crate::exception("UnexpectedValueException", 1519739203, &message);
    }
    if mask == 0 {
        return Ok(address.to_string());
    }
    let removed = 8 * mask as u32;
    Ok(match address.parse() {
        Ok(IpAddr::V4(address)) => {
            let bits = u32::from(address) & (u32::MAX << removed);
            std::net::Ipv4Addr::from(bits).to_string()
        }
        Ok(IpAddr::V6(address)) => {
            let bits = u128::from(address) & (u128::MAX << (48 + 16 * mask as u32));
            std::net::Ipv6Addr::from(bits).to_string()
        }
        Err(_) => String::new(),
    })
}

pub(super) struct Optimization;

impl TaskClass for Optimization {
    fn parameters(&self, _: &Array, given: &Array) -> Array {
        let tables = joined(value(given, "selected_tables", "tables"));
        array([("selected_tables", tables.as_str().into())])
    }

    fn additional_information(&self, parameters: &Array, _: &Tasks) -> Result<String> {
        Ok(parts(parameters, "selected_tables").join(", "))
    }

    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool> {
        let connection = context.extbase.services().connection();
        for table in parts(&task.parameters, "selected_tables") {
            let result = on_table(context, &table, |_| {
                if matches!(connection.platform(), Platform::MariaDb | Platform::MySql) {
                    let table = connection.quote_identifier(&table);
                    connection.fetch_all(&format!("OPTIMIZE TABLE {table}"), &[])?;
                }
                Ok(())
            });
            // The original names the other class
            if let Err(error) = result {
                let what = format!("failed for: {table}: {}", message(&error));
                return failed(GARBAGE, 1441390263, what);
            }
        }
        Ok(true)
    }
}
