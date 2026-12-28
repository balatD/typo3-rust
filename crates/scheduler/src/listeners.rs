//! The listeners for the backend: `ToolbarItemProvider` and `ReplaceAddNewButtonToFormEngine`.
//! `AddSchedulableCommandsAsNativeTaskTypes` is part of `typo3-configuration`.

use typo3_backend::event::{
    HeaderButton, InformationStatus, ModifyButtonBarEvent, SystemInformationEntry,
    SystemInformationToolbarCollectorEvent, SystemMessage,
};
use typo3_backend_utility::date::{diff, format_date_interval};
use typo3_extbase::{CoreServices, Extbase, Extension, Result};
use typo3_fluid_typo3::php::{get, to_int, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::datetime::{date, default_timezone};
use typo3_php::serialize::unserialize;
use typo3_php::{Array, Value};

use crate::TABLE;
use crate::command_task::LABELS;
use crate::module::{MODULE, format};
use crate::task::Tasks;

pub(crate) fn register(extension: Extension) -> Extension {
    extension
        .listen(add_last_run)
        .listen_to_core(replace_new_button)
}

/// `ToolbarItemProvider`: when the scheduler ran, if there are tasks.
fn add_last_run(
    event: &mut SystemInformationToolbarCollectorEvent,
    extbase: &Extbase,
) -> Result<()> {
    let services = extbase.services();
    let (connection, tca) = (services.connection(), services.tca());
    let time = services.exec_time();
    let registry = extbase.registry();
    let tasks = Tasks::new(&connection, &tca, registry, None, time, &str::to_string);
    if !tasks.has_tasks()? {
        return Ok(());
    }
    let fluid = services.fluid();
    let language = fluid.services().backend_language_service();
    let sl = |label: &str| language.sl(label);
    let entry = connection.fetch_all(
        "SELECT entry_value FROM sys_registry WHERE entry_namespace = 'tx_scheduler' AND entry_key = 'lastRun'",
        &[],
    )?;
    let entry = entry.first().map(|row| row["entry_value"].as_string());
    let run = match entry.and_then(|entry| unserialize(entry.as_bytes())) {
        Some(Value::Array(run)) => run,
        _ => Array::new(),
    };
    if run.is_empty() {
        let uris = fluid.services().backend_uri_builder.as_ref();
        let module = uris.map(|uris| uris.build_uri_from_route(MODULE, &Array::new(), "absolute"));
        let module = module.transpose()?.unwrap_or_default();
        let text = sl(&format!("{LABELS}systemmessage.noLastRun"))?;
        event.messages.push(SystemMessage {
            text: format(&text, &[module.into()])?,
            status: InformationStatus::Warning,
            count: 1,
            module: MODULE.into(),
            parameters: String::new(),
        });
        return Ok(());
    }
    let is_filled = |name: &str| get(&run, name).is_some_and(Value::to_bool);
    let (value, status) = if ["end", "start", "type"].into_iter().any(is_filled) {
        let time = |name: &str| get(&run, name).map_or(0, to_int);
        let (start, end) = (time("start"), time("end"));
        let configuration = services.configuration_variables();
        let formatted = |name: &str| -> Result<Value> {
            let format = configuration.at(&["SYS", name]).unwrap_or(&Value::Null);
            Ok(date(&value_to_string(format)?, start).into())
        };
        let mut duration = diff(end, start, default_timezone());
        duration.invert = false;
        let units = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.minutesHoursDaysYears";
        let duration = format_date_interval(duration, &sl(units)?);
        let kind = match get(&run, "type").and_then(Value::as_str) {
            Some("manual") => "label.manually",
            _ => "label.automatically",
        };
        let arguments = [
            formatted("ddmmyy")?,
            formatted("hhmm")?,
            duration.into(),
            sl(&format!("{LABELS}{kind}"))?.into(),
        ];
        let text = sl(&format!("{LABELS}systeminformation.lastRunValue"))?;
        (format(&text, &arguments)?, InformationStatus::Notice)
    } else {
        let text = sl(&format!("{LABELS}msg.incompleteLastRun"))?;
        (text, InformationStatus::Warning)
    };
    event.information.push(SystemInformationEntry {
        title: format!("{LABELS}systeminformation.lastRunLabel"),
        value,
        icon: "actions-play".into(),
        status,
    });
    Ok(())
}

/// `ReplaceAddNewButtonToFormEngine`: the button "New" of the form of a task opens the wizard.
fn replace_new_button(event: &mut ModifyButtonBarEvent, _: &CoreServices) -> Result<()> {
    let tables = event.query.array_at(&["edit"]);
    let is_task = tables.is_some_and(|tables| tables.len() == 1 && get(tables, TABLE).is_some());
    if event.route != "record_edit" || !is_task {
        return Ok(());
    }
    let parameters = [("returnUrl", event.return_url.as_str())];
    let parameters = parameters.into_iter().collect();
    let url = event
        .uris
        .uri("ajax_new_scheduler_task_wizard", &parameters)?;
    let label = event.labels.sl(&format!("{LABELS}function.add"))?;
    let module = "@typo3/scheduler/new-scheduler-task-wizard-button.js";
    event.java_script_modules.push(module.into());
    let left = event.buttons.get_mut("left").into_iter();
    for button in left.flat_map(|groups| groups.values_mut()).flatten() {
        if let HeaderButton::Core { classes } = button
            && classes.contains("t3js-editform-new")
        {
            *button = HeaderButton::Element {
                tag: "typo3-scheduler-new-task-wizard-button".into(),
                icon: "actions-plus".into(),
                label: label.clone(),
                attributes: vec![
                    ("url".into(), url.clone()),
                    ("subject".into(), label.clone()),
                ],
            };
        }
    }
    Ok(())
}
