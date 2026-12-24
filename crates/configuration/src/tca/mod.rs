//! `TYPO3\CMS\Core\Configuration\Tca\TcaFactory`.
//!
//! `TcaMigration` is not ported: the TCA of the system extensions needs none, see
//! `docs/Configuration.md`.

use crate::array::{entry, set_at, writable};
use crate::operation::{Context, evaluate, run};
use crate::{Array, Error, Instance, Key, Value, list, load};

pub mod enrichment;
pub mod preparation;

/// `TcaFactory::create()`: the final TCA of the active extensions.
pub fn create(instance: Instance) -> Result<Array, Error> {
    let mut context = Context {
        instance,
        tca: Array::new(),
        localconf: None,
    };
    let mut tca = Array::new();
    each_file(instance, "Configuration/TCA", |name, value| {
        if let Value::Array(table) = evaluate(&context, &value)? {
            let (_, name) = name.rsplit_once('/').expect("a path");
            tca.insert(name, table.into());
        }
        Ok(())
    })?;
    add_schedulable_commands(instance, &mut tca)?;
    enrichment::enrich(instance, &mut tca)?;
    context.tca = tca;
    each_file(instance, "Configuration/TCA/Overrides", |_, value| {
        run(&mut context, &value)
    })?;
    validate_types(&context.tca)?;
    preparation::prepare(context.tca, false, instance.conf)
}

/// `TcaMigration::validateTcaType()`.
fn validate_types(tca: &Array) -> Result<(), Error> {
    for (table, definition) in tca.iter() {
        let Some(Value::Array(columns)) = definition.get("columns") else {
            continue;
        };
        for (field, column) in columns.iter() {
            if let Some(Value::Array(config)) = column.get("config")
                && !config.get("type").is_some_and(Value::truthy)
            {
                let (table, field) = (table.to_php_string(), field.to_php_string());
                return Err(Error::with_code(
                    format!(
                        "Missing \"type\" in TCA of field \"['{table}']['{field}']['config']\"."
                    ),
                    1482394401,
                ));
            }
        }
    }
    Ok(())
}

/// Calls the function with every file of a directory, by loading order and file name.
fn each_file(
    instance: Instance,
    directory: &str,
    mut function: impl FnMut(&str, Value) -> Result<(), Error>,
) -> Result<(), Error> {
    for package in &instance.packages.active {
        for name in list(package, directory)? {
            if let Some(value) = load(package, &name)? {
                function(&name, value)
                    .map_err(|error| error.at(format!("EXT:{}/{name}.yaml", package.key)))?;
            }
        }
    }
    Ok(())
}

/// The listener `AddSchedulableCommandsAsNativeTaskTypes` of the scheduler with the commands of
/// `Configuration/SchedulableCommands.yaml`.
fn add_schedulable_commands(instance: Instance, tca: &mut Array) -> Result<(), Error> {
    if !instance.packages.is_active("scheduler") {
        return Ok(());
    }
    let mut schedulable: Vec<(String, Value)> = Vec::new();
    for package in &instance.packages.active {
        let Some(commands) = load(package, "Configuration/SchedulableCommands")? else {
            continue;
        };
        let Value::Array(commands) = commands else {
            return Err(Error::new(format!(
                "EXT:{}/Configuration/SchedulableCommands.yaml: expected a mapping of commands",
                package.key
            )));
        };
        schedulable.extend(
            commands
                .into_iter()
                .map(|(name, description)| (name.to_php_string(), description)),
        );
    }
    // Registered by the ServiceProvider of the core, which comes after the services of all extensions
    let description = "Updates the language files of all activated extensions";
    schedulable.push(("language:update".to_string(), description.into()));

    let table = writable(entry(tca, &[Key::from("tx_scheduler_task")])?)?;
    for (command, description) in schedulable {
        let group = command.split(':').next().unwrap_or_default();
        let item: Array = [
            ("label", command.as_str().into()),
            ("description", description),
            ("value", command.as_str().into()),
            ("icon", "mimetypes-x-tx_scheduler_task_group".into()),
            ("group", group.into()),
        ]
        .into_iter()
        .map(|(key, value): (&str, Value)| (Key::from(key), value))
        .collect();
        let items = entry(
            table,
            &["columns", "tasktype", "config", "items"].map(Key::from),
        )?;
        writable(items)?.push(item.into());
        let definition = typo3_site::yaml::parse(COMMAND_TASK_TYPE, false).expect("valid YAML");
        set_at(table, &["types", &command], definition)?;
    }
    Ok(())
}

const COMMAND_TASK_TYPE: &str = include_str!("command_task_type.yaml");
