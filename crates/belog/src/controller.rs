//! `Controller\BackendLogController`.

use std::rc::Rc;

use typo3_authentication::Permission;
use typo3_authentication::user::row_to_array;
use typo3_backend_utility::record::{get_record_title, read_page_access};
use typo3_database::{Restriction, Restrictions};
use typo3_datahandler::php::string as to_string;
use typo3_extbase::Result;
use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::mvc::{ActionArguments, ActionContext, Controller, ModuleShortcut, Response};
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Type};
use typo3_fluid_typo3::php::to_int;
use typo3_php::array::ArrayPath;
use typo3_php::datetime::DateTime;
use typo3_php::{Array, Key, Value};

use crate::class;
use crate::constraint::{self, CONSTRAINT};
use crate::repository::{
    LogEntryRepository, backend_error, database_error, details, int, log_entry, text,
};

const DATE_TIME_CONVERTER: &str = "TYPO3\\CMS\\Extbase\\Property\\TypeConverter\\DateTimeConverter";
/// `DateTimeFormat::ISO8601_LOCALTIME`.
const LOCAL_TIME: &str = "Y-m-d\\TH:i:s";
const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

pub(crate) struct BackendLogController;

fn label(context: &ActionContext, key: &str) -> Result<String> {
    Ok(context.translate(key, "Belog", None)?.unwrap_or_default())
}

impl BackendLogController {
    fn list(&self, context: &mut ActionContext, arguments: &ActionArguments) -> Result<Response> {
        let extbase = context.extbase.clone();
        let host = context.module_host()?;
        let utility = host.utility();
        let constraint = if to_string(&arguments.value("operation")) == "reset-filters" {
            extbase.create(CONSTRAINT, Vec::new())?
        } else {
            match arguments.object("constraint") {
                Some(constraint) => constraint,
                None => stored_constraint(context)?,
            }
        };
        let page = to_int(&constraint.read("pageId")?);
        let access = has_access(context, page)?;
        if page == 0 {
            // without a page there are only the entries of the whole installation
            constraint.write("depth", 0)?;
        }
        let stored = constraint::serialize(&constraint)?;
        host.module_data()
            .borrow_mut()
            .insert("constraint", Value::String(stored));
        context.push_module_data()?;
        let start = constraint::timestamp(&constraint.read("manualDateStart")?).unwrap_or(0);
        let mut end = constraint::timestamp(&constraint.read("manualDateStop")?).unwrap_or(0);
        if end <= start {
            end = extbase.services().exec_time();
        }
        constraint.write("startTimestamp", start)?;
        constraint.write("endTimestamp", end)?;
        if extbase
            .services()
            .fluid()
            .services()
            .packages
            .is_active("workspaces")
        {
            return Err(typo3_extbase::Error::unsupported("the log of workspaces"));
        }
        let repository = LogEntryRepository { utility: &utility };
        let mut view = context.module_view("BackendLog/List");
        let mut variables: Array = [
            ("access", Value::Bool(access)),
            ("settings", Value::Array(context.settings.clone())),
            ("pageId", Value::Int(page)),
            ("constraint", constraint.to_value()),
            ("userGroups", Value::Array(users_and_groups(&utility)?)),
            (
                "selectableNumberOfLogEntries",
                Value::Array(numbers(context)?),
            ),
            ("workspaces", Value::Array(Array::new())),
            ("pageDepths", Value::Array(depths(context)?)),
            ("channels", Value::Array(repository.used_channels()?)),
            ("channel", constraint.read("channel")?),
            ("levels", Value::Array(repository.used_levels()?)),
            ("level", constraint.read("level")?),
            ("showWorkspaceSelector", Value::Bool(false)),
        ]
        .into_iter()
        .collect();
        if access {
            let mut days = Array::new();
            for row in repository.find_by_constraint(&constraint)? {
                let zone = typo3_php::datetime::default_timezone();
                let date = DateTime::new(int(&row, "tstamp"), zone);
                let day = zone.timestamp_of(date.local() - date.time_of_day());
                let day = day.to_string();
                let mut entries = match days.at(&["-1", &day]) {
                    Some(Value::Array(entries)) => entries.clone(),
                    _ => Array::new(),
                };
                entries.push(log_entry(&row));
                days.set_at(&["-1", &day], entries);
            }
            variables.insert("groupedLogEntries", days);
        }
        view.variables = variables;
        view.shows_flash_messages = true;
        let title = utility.sl("belog.module:title").map_err(backend_error)?;
        view.shortcut = Some(ModuleShortcut {
            route: "system_log".into(),
            display_name: title.clone(),
            arguments: Array::new(),
        });
        view.title = title;
        Ok(context.module_response(view))
    }

    fn delete_message(
        &self,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let host = context.module_host()?;
        let utility = host.utility();
        let repository = LogEntryRepository { utility: &utility };
        let uid = to_int(&arguments.value("errorUid"));
        match repository.find_by_uid(uid)? {
            None => {
                let message = label(context, "actions.delete.noRowFound")?;
                context.add_flash_message(&message, "", 1)?;
            }
            Some(entry) => {
                let count = repository.delete_by_message_details(&details(&entry))?;
                let message = label(context, "actions.delete.message")?;
                let message = crate::view_helpers::sprintf(&message, &[Value::Int(count)]);
                context.add_flash_message(&message, "", 0)?;
                host.set_update_signal("updateSystemInformationMenu")?;
            }
        }
        context.redirect("list", None, None, &Array::new())
    }
}

/// Whether the user may see the page; the whole log is for administrators.
fn has_access(context: &ActionContext, page: i64) -> Result<bool> {
    let utility = context.module_host()?.utility();
    if utility.is_admin() {
        return Ok(true);
    }
    if page == 0 {
        return Ok(false);
    }
    let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
    let record = read_page_access(&utility, page, &clause).map_err(backend_error)?;
    Ok(record.is_some_and(|record| !record.is_empty()))
}

/// `getConstraintFromBeUserData()`.
fn stored_constraint(context: &ActionContext) -> Result<Rc<DomainObject>> {
    let extbase = &context.extbase;
    let data = context.module_host()?.module_data().borrow().clone();
    if let Some(Value::String(stored)) = data.get(&Key::from("constraint"))
        && let Some(constraint) = constraint::unserialize(stored, extbase)?
    {
        return Ok(constraint);
    }
    extbase.create(CONSTRAINT, Vec::new())
}

/// `BackendUtility::getUserNames()` and `getGroupNames()`: the uids and titles.
fn records_sorted_by_title(
    utility: &typo3_backend_utility::Context<'_>,
    table: &str,
    field: &str,
) -> Result<Vec<Array>> {
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = utility.auth.database.query_builder(restrictions);
    query
        .select(&["*"])
        .from(table, None)
        .and_where("pid=0".to_string());
    let mut records = Vec::new();
    for row in query.fetch_all().map_err(database_error)? {
        let row = row_to_array(&row);
        let title = get_record_title(utility, table, &row, false, true).map_err(backend_error)?;
        let mut record = Array::new();
        record.insert("uid", int(&row, "uid"));
        record.insert(field, title);
        records.push(record);
    }
    records.sort_by_key(|record| text(record, field).to_ascii_lowercase());
    Ok(records)
}

/// `createUserAndGroupListForSelectOptions()`.
fn users_and_groups(utility: &typo3_backend_utility::Context<'_>) -> Result<Array> {
    let mut items = Array::new();
    for (table, field, group, prefix) in [
        ("be_groups", "title", "groups", "gr"),
        ("be_users", "username", "users", "us"),
    ] {
        let records = records_sorted_by_title(utility, table, field)?;
        for record in records {
            let title =
                get_record_title(utility, table, &record, false, true).map_err(backend_error)?;
            let key = format!("{prefix}-{}", int(&record, "uid"));
            items.set_at(&[group, &key], title);
        }
    }
    Ok(items)
}

/// `createSelectableNumberOfLogEntriesOptions()`.
fn numbers(context: &ActionContext) -> Result<Array> {
    let mut numbers = Array::new();
    for number in [50, 100, 200, 500, 1000] {
        numbers.insert(Key::Int(number), number);
    }
    numbers.insert(Key::Int(1_000_000), label(context, "any")?);
    Ok(numbers)
}

/// `createPageDepthOptions()`.
fn depths(context: &ActionContext) -> Result<Array> {
    let mut depths = Array::new();
    for (depth, name) in [
        (0, "0"),
        (1, "1"),
        (2, "2"),
        (3, "3"),
        (4, "4"),
        (999, "infi"),
    ] {
        let text = label(context, &format!("{CORE}labels.depth_{name}"))?;
        depths.insert(Key::Int(depth), text);
    }
    Ok(depths)
}

impl Controller for BackendLogController {
    fn schema(&self) -> ClassSchema {
        ClassSchema::controller(class!("Controller\\BackendLogController"))
            .method(
                Method::action("listAction")
                    .parameter(
                        Parameter::new("constraint", Type::object(CONSTRAINT).nullable())
                            .default(Value::Null),
                    )
                    .parameter(Parameter::new("operation", Type::string()).default("")),
            )
            .method(
                Method::action("deleteMessageAction")
                    .parameter(Parameter::new("errorUid", Type::int())),
            )
    }

    fn initialize_action(&self, method: &str, context: &mut ActionContext) -> Result<()> {
        if method == "deleteMessageAction" {
            return context.assert_allowed_http_method("POST");
        }
        let variables = context.extbase.services().configuration_variables();
        let system = |name: &str| variables.at(&["SYS", name]).map(to_string);
        let date = system("ddmmyy").filter(|format| !["", "0"].contains(&format.as_str()));
        for (name, format) in [
            ("dateFormat", date.unwrap_or_else(|| "d-m-Y".into())),
            ("timeFormat", system("hhmm").unwrap_or_default()),
        ] {
            let is_set = context
                .settings
                .get(&Key::from(name))
                .is_some_and(|value| !value.is_null());
            if !is_set {
                context.settings.insert(name, format);
            }
        }
        context.settings.insert("dateTimeFormat", "H:i d-m-Y");
        let Some(argument) = context.arguments.get_mut("constraint") else {
            return Ok(());
        };
        let configuration = &mut argument.property_mapping_configuration;
        configuration.allow_all_properties()?;
        for property in ["manualDateStart", "manualDateStop"] {
            configuration
                .for_property(property)?
                .set_type_converter_option(DATE_TIME_CONVERTER, "dateFormat", LOCAL_TIME.into())?;
        }
        Ok(())
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        match method {
            "listAction" => self.list(context, arguments),
            "deleteMessageAction" => self.delete_message(context, arguments),
            _ => context.unknown_action(method),
        }
    }
}
