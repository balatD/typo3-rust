//! The nodes of FormEngine for the form of a task.

use typo3_console::{ErrorKind, Input, Opt, parameters_to_string};
use typo3_extbase::command::Command;
use typo3_extbase::form_node::{FormNodeContext, NodeResult, form_max_width};
use typo3_extbase::{Error, Extension, Result};
use typo3_fluid::TemplateView;
use typo3_fluid_typo3::TemplatePathsArray;
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::php::{get, hsc, to_int, value_to_string};
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::array::ArrayPath;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Value};

use crate::command_task::{LABELS, array, input};
use crate::execution::Execution;
use crate::module::{date_format, format};
use crate::scheduler::{Scheduler, with_tasks};
use crate::task::{Runner, Task, Tasks, set, text};
use crate::tasks::tables::{GARBAGE, tables};
use crate::wizard::ICON;

/// `ExtractorRegistry::getExtractors()`: the class of the core and its priority. Extensions cannot bring
/// any.
const EXTRACTOR: (&str, i64) = (
    "TYPO3\\CMS\\Core\\Resource\\OnlineMedia\\Metadata\\Extractor",
    10,
);

pub(crate) fn register(extension: Extension) -> Extension {
    let class = |name: &str| format!("TYPO3\\CMS\\Scheduler\\Form\\{name}");
    extension
        .form_node(&class("Element\\TimingOptionsElement"), timing_options)
        .form_node(
            &class("Element\\AdditionalSchedulerFieldsElement"),
            additional_fields,
        )
        .form_node(&class("Element\\TaskTypeInfoElement"), task_type)
        .form_node(&class("Element\\RegisteredExtractors"), extractors)
        .form_node(
            &class("FieldInformation\\ExpirePeriodInformation"),
            expire_period,
        )
        .form_node(
            &class("Element\\SchedulableCommandConfigurationElement"),
            command_configuration,
        )
}

fn label(context: &FormNodeContext, name: &str) -> Result<String> {
    Ok(context.host.utility().sl(&format!("{LABELS}{name}"))?)
}

/// `ViewFactoryInterface::create()` with the templates of the extension.
fn render(context: &FormNodeContext, template: &str, variables: &Array) -> Result<String> {
    let path = |name: &str| vec![(0, format!("EXT:scheduler/Resources/Private/{name}"))];
    let paths = TemplatePathsArray {
        template_root_paths: path("Templates"),
        partial_root_paths: path("Partials"),
        layout_root_paths: path("Layouts"),
    };
    let services = context.extbase.services();
    let rendering = services.fluid().create(&paths, Some(services.request()));
    let view = TemplateView::new(Some(rendering));
    view.assign_multiple(variables)?;
    Ok(value_to_string(&view.render(Some(template))?)?)
}

/// `$this->data['parameterArray'][$name]`.
fn parameter<'c>(context: &FormNodeContext<'c>, name: &str) -> Option<&'c Value> {
    context.data.at(&["parameterArray", name])
}

fn item_name(context: &FormNodeContext) -> String {
    text(parameter(context, "itemFormElName"))
}

/// `$this->data['databaseRow']['tasktype'][0] ?? ''`.
fn selected_type(context: &FormNodeContext) -> String {
    match context.data.at(&["databaseRow", "tasktype"]) {
        Some(Value::Array(types)) => text(types.get(&0i64.into())),
        // The offset of a string
        Some(Value::String(name)) => name
            .first()
            .map_or(String::new(), |&c| char::from(c).into()),
        _ => String::new(),
    }
}

/// The task of the form; `None` for a new one of an unknown type.
fn task_of(context: &FormNodeContext, tasks: &Tasks, task_type: &str) -> Result<Option<Task>> {
    let uid = context.data.at(&["databaseRow", "uid"]).map_or(0, to_int);
    match tasks.find(uid) {
        Err(Error::Exception(error)) if error.class == "OutOfBoundsException" => {}
        result => return result.map(Some),
    }
    match tasks.create(task_type) {
        Err(Error::Exception(error)) if error.class == crate::INVALID_TASK => Ok(None),
        result => result.map(Some),
    }
}

/// `TimingOptionsElement`.
fn timing_options(context: &FormNodeContext) -> Result<NodeResult> {
    let mut result = NodeResult::default();
    let services = context.extbase.services();
    let now = services.exec_time();
    let execution = match parameter(context, "itemFormElValue") {
        Some(Value::Array(details)) if !details.is_empty() => Execution::from_details(details),
        // "In 5 minutes"
        _ => Execution {
            start: now - now % 60 + 300,
            ..Execution::default()
        },
    };
    let item = |name: &str, value: i64| -> Result<Value> {
        let entries: [(&str, Value); 2] = [
            ("label", label(context, name)?.into()),
            ("value", value.into()),
        ];
        Ok(Value::Array(entries.into_iter().collect()))
    };
    let running_types: Array = [
        item("label.type.single", 1)?,
        item("label.type.recurring", 2)?,
    ]
    .into_iter()
    .collect();
    let start = match execution.start {
        0 => now,
        start => start,
    };
    let end = match execution.end {
        0 => Value::Null,
        end => context.form.date(end)?,
    };
    let frequency = match execution.cron.as_str() {
        "" | "0" => execution.interval.into(),
        cron => cron.into(),
    };
    let is_recurring = if execution.is_recurring() { 2 } else { 1 };

    // Render type, name, label, value, class around it, options, and whether changes are ignored
    let mut fields = String::new();
    let mut field = |render_type: &str,
                     name: &str,
                     title: &str,
                     value: Value,
                     class: &str,
                     option: Option<(&str, Value)>,
                     ignores_changes: bool|
     -> Result<()> {
        let mut data = context.data.clone();
        data.insert("renderType", render_type);
        data.insert("containerFieldName", name);
        let title = hsc(&label(context, title)?);
        data.set_at(&["parameterArray", "fieldConf", "label"], title);
        let item_name = format!("{}[{name}]", item_name(context));
        data.set_at(&["parameterArray", "itemFormElName"], item_name);
        data.set_at(&["parameterArray", "itemFormElValue"], value);
        if let Some((option, value)) = option {
            data.set_at(&["parameterArray", "fieldConf", "config", option], value);
        }
        if ignores_changes {
            data.set_at(&["parameterArray", "fieldChangeFunc"], Array::new());
        }
        let field = ["parameterArray", "fieldConf"];
        let overrides = [&field[..], &["config", "overrideFieldTca", name]].concat();
        if let Some(overrides) = context.data.array_at(&overrides) {
            let configuration = data.array_at(&field).cloned().unwrap_or_default();
            data.set_at(&field, array_replace_recursive(&configuration, overrides));
        }
        let element = context.form.render(&data)?;
        result
            .java_script_modules
            .extend(element.java_script_modules);
        let html = match name {
            "runningType" => element
                .html
                .replace("\"form-check\"", "\"form-check form-inline me-2\""),
            _ => element.html,
        };
        fields.push_str(&format!("<div class=\"form-group {class}\">{html}</div>"));
        Ok(())
    };
    field(
        "radio",
        "runningType",
        "runningType",
        is_recurring.into(),
        "col-sm-6 t3js-timing-options-runningType",
        Some(("items", running_types.into())),
        true,
    )?;
    field(
        "check",
        "multiple",
        "label.parallel.long",
        execution.multiple.into(),
        "col-sm-6 t3js-timing-options-parallel",
        Some(("items", Array::new().into())),
        true,
    )?;
    field(
        "datetime",
        "start",
        "scheduledFrom",
        context.form.date(start)?,
        "col-sm-6 t3js-timing-options-start",
        None,
        false,
    )?;
    field(
        "datetime",
        "end",
        "scheduledUntil",
        end,
        "col-sm-6 t3js-timing-options-end",
        None,
        false,
    )?;
    field(
        "input",
        "frequency",
        "label.frequency.long",
        frequency,
        "t3js-timing-options-frequency",
        Some(("size", 40.into())),
        true,
    )?;
    let information = context.field_information(Array::new(), &mut result)?;
    let formats = date_format(context.extbase);
    let variables = [("dateFormat", formats)].into_iter().collect();
    let server_time = render(context, "ServerTime", &variables)?;
    let html = [
        format!(
            "<typo3-formengine-element-timing-options class=\"formengine-field-item t3js-formengine-field-item\" fieldPrefix=\"{}\">",
            hsc(&item_name(context))
        ),
        information,
        format!(
            "<div class=\"form-control-wrap\" style=\"max-width: {}px\">",
            form_max_width(45)
        ),
        "<div class=\"form-wizards-wrap\">".into(),
        "<div class=\"form-wizards-item-element\">".into(),
        format!("<div class=\"row\">{fields}{server_time}</div>"),
        "</div>".into(),
        "</div>".into(),
        "</div>".into(),
        "</typo3-formengine-element-timing-options>".into(),
    ];
    result.html = context.fieldset(&html.join("\n"))?;
    let module = "@typo3/scheduler/form-engine/element/timing-options-element.js";
    result.module(JavaScriptModuleInstruction::create(module, None));
    Ok(result)
}

/// `AdditionalSchedulerFieldsElement`: the fields of an `AdditionalFieldProviderInterface`, which is
/// deprecated and not ported.
fn additional_fields(context: &FormNodeContext) -> Result<NodeResult> {
    let task_type = selected_type(context);
    with_tasks(context.extbase, context.host, |tasks| {
        // The original creates the controller of the module for it
        Scheduler::new(tasks, context.extbase, context.host, false)?;
        match tasks.type_of(&task_type).map(|known| &known.provider) {
            Some(provider) if !matches!(provider.as_str(), "" | "0") => Err(Error::unsupported(
                format!("the additional fields of {provider}"),
            )),
            _ => Ok(NodeResult::default()),
        }
    })
}

/// `TaskTypeInfoElement`.
fn task_type(context: &FormNodeContext) -> Result<NodeResult> {
    let value = parameter(context, "itemFormElValue").filter(|value| value.to_bool());
    let selected = match value {
        Some(Value::Array(values)) => text(values.get(&0i64.into())),
        value => text(value),
    };
    let known = with_tasks(context.extbase, context.host, |tasks| {
        Ok(tasks.type_of(&selected).cloned())
    })?;
    let mut html = match known {
        Some(known) => {
            let icon = match known.icon.as_str() {
                "" | "0" => ICON,
                icon => icon,
            };
            let fluid = context.extbase.services().fluid();
            let icons = &fluid.services().icon_factory;
            let icon = icons.get_icon(icon, IconSize::Medium, None, None)?;
            format!(
                "
                <div class=\"card mb-0\">
                    <div class=\"card-header\">
                        <div class=\"card-icon\">
                            {}
                        </div>
                        <div class=\"card-header-body\">
                            <h2 class=\"card-title\">{}</h2>
                            <span class=\"card-subtitle\">{}</span>
                        </div>
                    </div>
                </div>
            ",
                icon.render(None)?,
                hsc(&known.title),
                hsc(&known.description)
            )
        }
        None => format!(
            "<div class=\"alert alert-warning\">{}: <code>{}</code></div>",
            hsc(&label(context, "msg.invalidTaskType")?),
            hsc(&selected)
        ),
    };
    html.push_str(&format!(
        "<input type=\"hidden\" name=\"{}\" value=\"{}\" />",
        item_name(context),
        hsc(&selected)
    ));
    Ok(NodeResult {
        html,
        ..NodeResult::default()
    })
}

/// `RegisteredExtractors`.
fn extractors(context: &FormNodeContext) -> Result<NodeResult> {
    const PREFIX: &str = "label.fileStorageExtraction.registeredExtractors";
    let (class, priority) = EXTRACTOR;
    let name = class.rsplit('\\').next().unwrap_or(class);
    let entry = label(context, &format!("{PREFIX}.extractor"))?;
    let entry = format(&entry, &[name.into(), priority.into()])?;
    let is_debug = context.host.utility().shall_display_debug_information();
    let class_name = match is_debug {
        true => format!(" <code>[{class}]</code>"),
        false => String::new(),
    };
    let html = format!(
        "
            <fieldset>
                <legend class=\"form-label t3js-formengine-label\">
                    {}
                </legend>
                
                <div class=\"form-description\">{}</div>
                <ul class=\"list-group mt-2\"><li class=\"list-group-item\" title=\"{class}\">{entry}{class_name}</li></ul>
            
            </fieldset>
        ",
        hsc(&label(context, PREFIX)?),
        hsc(&label(context, &format!("{PREFIX}.with_extractors"))?)
    );
    Ok(NodeResult {
        html,
        ..NodeResult::default()
    })
}

/// `ExpirePeriodInformation`: the period of the table that counts without one of the task.
fn expire_period(context: &FormNodeContext) -> Result<NodeResult> {
    let mut result = NodeResult::default();
    let is = |name: &str, value: &str| text(set(context.data, name)) == value;
    let value = parameter(context, "itemFormElValue").map_or(0, to_int);
    if !is("command", "edit") || !is("tableName", crate::TABLE) || value > 0 {
        return Ok(result);
    }
    let options = ["renderData", "fieldInformationOptions", "refField"];
    let field = text(context.data.at(&options));
    let table = match context.data.at(&["databaseRow", &field]) {
        Some(Value::Array(tables)) => text(tables.get(&0i64.into())),
        value => text(value),
    };
    let tables = tables(context.extbase, GARBAGE);
    let period = tables.at(&[&table, "expirePeriod"]);
    if let Some(period) = period.filter(|period| !period.is_null()) {
        let arguments = [to_int(period).into(), table.into()];
        result.html = format!(
            "
            <div class=\"badge badge-info mb-2\">
                {}
            </div>",
            format(&label(context, "msg.defaultExpirePeriod")?, &arguments)?
        );
    }
    Ok(result)
}

/// `SchedulableCommandConfigurationElement`: the arguments and options of a command.
fn command_configuration(context: &FormNodeContext) -> Result<NodeResult> {
    let mut result = NodeResult::default();
    let task_type = selected_type(context);
    if task_type.is_empty() {
        return Ok(result);
    }
    let html = with_tasks(context.extbase, context.host, |tasks| {
        let Some(task) = task_of(context, tasks, &task_type)? else {
            return Ok(None);
        };
        if !matches!(task.runner, Runner::Command) {
            return Ok(match task.is_implemented() {
                true => None,
                false => Some((hsc(&task.missing()), None)),
            });
        }
        let Some(command) = tasks.registry.commands().get(&task_type) else {
            return Ok(None);
        };
        let fields = command_fields(command, &task);
        if fields.is_empty() {
            return Ok(None);
        }
        let entries: [(&str, Value); 4] = [
            ("taskType", task_type.as_str().into()),
            ("fields", fields.into()),
            ("itemName", item_name(context).into()),
            (
                "renderDebug",
                context
                    .host
                    .utility()
                    .shall_display_debug_information()
                    .into(),
            ),
        ];
        let variables = entries.into_iter().collect();
        let fields = render(context, "CommandConfiguration", &variables)?;
        let is_edit = text(set(context.data, "command")) == "edit";
        let command_line = is_edit.then(|| command_line(context, command, &task));
        Ok(Some((fields, command_line.transpose()?)))
    })?;
    let Some((fields, command_line)) = html else {
        return Ok(result);
    };
    let information = context.field_information(Array::new(), &mut result)?;
    let mut html = vec![
        "<div class=\"formengine-field-item t3js-formengine-field-item\">".to_string(),
        information,
        "<div class=\"form-wizards-wrap\">".into(),
        fields,
        "</div>".into(),
    ];
    html.extend(command_line);
    html.push("</div>".into());
    result.html = context.fieldset(&html.join("\n"))?;
    Ok(result)
}

/// `getCommandArgumentFields()` and `getCommandOptionFields()`.
fn command_fields(command: &Command, task: &Task) -> Array {
    let value_of = |values: &str, name: &str, default: &Value, is_array: bool| {
        let values = array(&task.parameters, values);
        let value = values
            .and_then(|values| set(values, name))
            .unwrap_or(default);
        match value {
            Value::Array(parts) if is_array => {
                let parts: Vec<String> = parts.values().map(|part| text(Some(part))).collect();
                parts.join(",").into()
            }
            value => value.clone(),
        }
    };
    let description = |text: &str| {
        let text = typo3_php::string::strip_tags(text.as_bytes(), None);
        Value::String(text)
    };
    let mut fields = Array::new();
    let mut arguments = Array::new();
    for one in &command.definition.arguments {
        let name = one.name.as_str();
        let entries: [(&str, Value); 4] = [
            ("label", format!("Argument \"{name}\"").into()),
            ("description", description(&one.description)),
            (
                "value",
                value_of("arguments", name, &one.default, one.is_array),
            ),
            ("required", one.is_required.into()),
        ];
        arguments.insert(name, entries.into_iter().collect::<Array>());
    }
    let enabled = array(&task.parameters, "options");
    let mut options = Array::new();
    for one in &command.definition.options {
        let name = one.name.as_str();
        let is_enabled = enabled.and_then(|options| get(options, name));
        let takes_value = |option: &Opt| option.accepts_value() || option.is_array;
        let entries: [(&str, Value); 5] = [
            ("label", format!("Option \"{name}\"").into()),
            ("description", description(&one.description)),
            ("enabled", is_enabled.is_some_and(Value::to_bool).into()),
            (
                "value",
                value_of("optionValues", name, &one.default, one.is_array),
            ),
            ("valueOption", takes_value(one).into()),
        ];
        options.insert(name, entries.into_iter().collect::<Array>());
    }
    for (name, list) in [("arguments", arguments), ("options", options)] {
        if !list.is_empty() {
            fields.insert(name, list);
        }
    }
    fields
}

/// `getRunOnCliInfo()`.
fn command_line(context: &FormNodeContext, command: &Command, task: &Task) -> Result<String> {
    let parameters = input(task, true);
    let html = match Input::from_parameters(&parameters, command.definition.clone()) {
        Ok(_) => {
            // The original does not escape the values of the task
            let line = format!("{} {}", command.name, parameters_to_string(&parameters));
            let line = line
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            format!(
                "<pre class=\"language-bash mt-2 mb-0\"><code class=\"language-bash\">{line}</code></pre>"
            )
        }
        Err(error) => {
            let name = match error.kind {
                ErrorKind::InvalidOption => "msg.errorParsingOptions",
                _ => "msg.errorParsingArguments",
            };
            let message = format(&label(context, name)?, &[error.message.into()])?;
            format!(
                "<div class=\"badge badge-warning mt-2\">{}</div>",
                hsc(&message)
            )
        }
    };
    Ok(format!(
        "
            <div class=\"card mt-3 mb-0\">
                <div class=\"card-header\">
                    <div class=\"card-header-body\">
                        <h2 class=\"card-title\">{}</h2>
                        {html}
                    </div>
                </div>
            </div>
        ",
        hsc(&label(context, "label.runOnCli")?)
    ))
}
