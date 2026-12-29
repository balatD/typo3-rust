//! Replays the scheduler recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/scheduler/oracle/SchedulerOracleTest.php`, with the tasks
//! and commands of its extension in Rust.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
#[path = "../../backend/tests/common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use std::cell::Cell;

use typo3_authentication::form_protection::{registry_get, registry_set};
use typo3_extbase::command::{Argument, Command, CommandContext, Opt};
use typo3_extbase::{Error, Extension, Result};
use typo3_fluid_typo3::php::{get, to_int, value_to_string};
use typo3_frontend::Instance;
use typo3_php::{Array, Value};
use typo3_scheduler::{
    CliScript, FrozenClock, ModifyNewSchedulerTaskWizardItemsEvent, Task, TaskClass,
    TaskDefinition, Tasks, WizardItem,
};

/// `AbstractTask::setTaskParameters()` for the properties of a class: what it does not have is lost.
fn properties(defaults: &[(&str, Value)], current: &Array, given: &Array) -> Array {
    let value = |name: &str, default: &Value| {
        let value = get(given, name).or_else(|| get(current, name));
        value.unwrap_or(default).clone()
    };
    let properties = defaults.iter();
    properties
        .map(|(name, default)| (*name, value(name, default)))
        .collect()
}

fn list<const N: usize>(values: [Value; N]) -> Value {
    let mut list = Array::new();
    values.into_iter().for_each(|value| list.push(value));
    list.into()
}

/// Adds an entry to a list in the registry.
fn note(context: &CommandContext, name: &str, entry: Value) -> Result<()> {
    let utility = context.host.utility();
    let runs = registry_get(&utility.auth, "rust_oracle_tasks", name)?;
    let mut runs = match runs {
        Some(Value::Array(runs)) => runs,
        _ => Array::new(),
    };
    runs.push(entry);
    registry_set(&utility.auth, "rust_oracle_tasks", name, &runs.into())?;
    Ok(())
}

struct NotingTask {
    progress: Option<f64>,
}

impl TaskClass for NotingTask {
    fn parameters(&self, current: &Array, given: &Array) -> Array {
        let defaults = [("oracle_note", "default".into()), ("times", 1.into())];
        properties(&defaults, current, given)
    }

    fn additional_information(&self, parameters: &Array, _: &Tasks) -> Result<String> {
        let text = value_to_string(get(parameters, "oracle_note").unwrap_or(&Value::Null))?;
        Ok(match text.is_empty() {
            true => text,
            false => format!("note: {text}"),
        })
    }

    fn progress(&self, _: &Array, _: &Tasks) -> Result<Option<f64>> {
        Ok(self.progress)
    }

    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool> {
        let value = |name: &str| get(&task.parameters, name).unwrap_or(&Value::Null).clone();
        let entry = list([
            task.uid.into(),
            value("oracle_note"),
            value("times"),
            task.is_disabled.into(),
            task.execution_time.into(),
        ]);
        note(context, "runs", entry)?;
        Ok(true)
    }
}

struct FailingTask;

impl TaskClass for FailingTask {
    fn parameters(&self, current: &Array, given: &Array) -> Array {
        properties(&[("way", "false".into())], current, given)
    }

    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool> {
        let way = value_to_string(get(&task.parameters, "way").unwrap_or(&Value::Null))?;
        let (class, code, message) = match way.as_str() {
            "exception" => (
                "RuntimeException",
                1748500000,
                "It <b>failed</b>: \"quoted\" & über",
            ),
            "unexpected" => ("UnexpectedValueException", 1748500001, "Unexpected"),
            "silent" => ("RuntimeException", 1748500002, ""),
            "error" => ("TypeError", 0, "Wrong type"),
            "stopped" => {
                let connection = context.extbase.services().connection();
                let stop = "UPDATE tx_scheduler_task SET serialized_executions = '' WHERE uid = ";
                connection.execute_batch(&format!("{stop}{}", task.uid))?;
                return Ok(false);
            }
            _ => return Ok(false),
        };
        Err(Error::new(class, code, message))
    }
}

fn commands() -> [Command; 2] {
    let noting = Command::new(
        "oracle:note",
        "Notes its arguments",
        |context, input, output| {
            output.writeln("Never seen in a task")?;
            let options = ["flag", "level", "tag", "maybe", "code"];
            let options: Array = options
                .map(|name| (name, input.option(name)))
                .into_iter()
                .collect();
            let entry = list([
                input.argument("name"),
                input.argument("more"),
                options.into(),
                input.is_interactive.into(),
            ]);
            note(context, "commands", entry)?;
            Ok(to_int(&input.option("code")))
        },
    );
    let noting = noting
        .argument(Argument::required("name", "A name"))
        .argument(Argument::optional("more", "More names").array())
        .option(Opt::flag("flag", Some("f"), "A flag"))
        .option(Opt::required("level", Some("l"), "A level").default("low"))
        .option(Opt::required("tag", Some("t"), "Tags").array())
        .option(Opt::optional("maybe", None, "Maybe a value"))
        .option(Opt::required("code", None, "The exit code").default(0));
    let forbidden = Command::new(
        "oracle:forbidden",
        "Not for the scheduler",
        |context, _, _| {
            let utility = context.host.utility();
            registry_set(
                &utility.auth,
                "rust_oracle_tasks",
                "forbidden",
                &true.into(),
            )?;
            Ok(0)
        },
    );
    [noting, forbidden.not_schedulable()]
}

fn fixture_extension() -> Extension {
    let class = |name: &str| format!("TYPO3Tests\\RustOracleTasks\\Task\\{name}");
    let noting = |name: &str, progress| TaskDefinition::new(&class(name), NotingTask { progress });
    let extension = Extension::new("rust_oracle_tasks")
        .provide(noting("NotingTask", None))
        .provide(noting("LegacyTask", None))
        .provide(noting("ProgressTask", Some(33.33333)))
        .provide(TaskDefinition::new(&class("FailingTask"), FailingTask))
        // The recording ends the watch at the second table
        .provide(FrozenClock { naps: Cell::new(1) })
        .provide(CliScript {
            path: "/instance/typo3/sysext/core/bin/typo3".into(),
            is_executable: false,
        });
    commands().into_iter().fold(extension, Extension::command)
}

fn prepare(environment: &serde_json::Value, instance: &mut Instance) {
    let extensions = [typo3_scheduler::extension(), fixture_extension()];
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
}

/// An instance with the extension of the recording, but without its Rust code.
fn prepare_without_code(environment: &serde_json::Value, instance: &mut Instance) {
    let clock = Extension::new("clock").provide(FrozenClock { naps: Cell::new(0) });
    // Saves records given as JSON: the data map; the output are the errors
    let save = Command::new("test:save", "", |context, input, output| {
        let data = serde_json::from_str(&input.argument_text("data")).unwrap();
        let Value::Array(data) = typo3_fluid_typo3::php::json_to_value(&data) else {
            panic!("no data map");
        };
        let changes = context.host.change_records(data, Array::new())?;
        output.write_raw(&changes.errors.join("\n"))?;
        Ok(0)
    });
    let save = save.argument(Argument::required("data", "")).with_user();
    let extensions = [typo3_scheduler::extension(), clock.command(save)];
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
}

fn tasks(instance: &Instance) -> Vec<typo3_database::Row> {
    let query = "SELECT * FROM tx_scheduler_task ORDER BY uid";
    instance.connection.fetch_all(query, &[]).unwrap()
}

/// No recording: PHP has the code of every task.
#[test]
fn tasks_without_rust_code_stay_as_they_are() {
    let fixture = module_requests::fixture("scheduler.json");
    let directory = tempfile::TempDir::new().unwrap();
    let (instance, backend) = module_requests::instance_of(
        &fixture,
        "due tasks",
        directory.path(),
        &prepare_without_code,
    );
    let globals = &fixture["scenarios"]["due tasks"]["steps"][0]["response"]["globals"];
    let run = |tokens: &[&str]| module_requests::run_command(&instance, &backend, globals, tokens);
    let before = {
        // Forgets the dead executions once
        run(&["scheduler:run", "--task=999"]).0.unwrap();
        tasks(&instance)
    };

    let (code, output, errors) = run(&["scheduler:run", "-vv"]);
    assert_eq!((code, output.as_str()), (Ok(1), ""));
    let due = [1, 2, 3, 4, 5, 6, 7, 21, 22, 23, 41];
    for uid in due {
        let message = format!("Exception in scheduler task #{uid} ");
        assert_eq!(errors.matches(&message).count(), 1, "{message}: {errors}");
    }
    assert_eq!(errors.matches("Exception in").count(), due.len());
    assert!(errors.contains("has no Rust implementation"), "{errors}");
    assert_eq!(tasks(&instance), before);

    for tokens in [
        ["scheduler:run", "--task=1"].as_slice(),
        &["scheduler:run", "-f", "--task=12"],
        &["scheduler:execute", "--task=2"],
    ] {
        let (_, output, errors) = run(tokens);
        let all = format!("{output}{errors}").replace(['\n', ' '], "");
        assert!(
            all.contains("noRustimplementation"),
            "{tokens:?}: {output}{errors}"
        );
        assert_eq!(tasks(&instance), before, "{tokens:?}");
    }

    let (_, list, _) = run(&["scheduler:list"]);
    assert!(list.contains("Legacy task"), "{list}");
    assert_eq!(list.matches("(not run:").count(), 19, "{list}");

    // A new one is refused; a change of an old one keeps what only its class understands
    let class = "TYPO3Tests\\\\RustOracleTasks\\\\Task\\\\LegacyTask";
    let new = format!(
        r#"{{"tx_scheduler_task":{{"NEW1":{{"pid":0,"tasktype":"{class}","execution_details":{{"start":"5","frequency":"60"}}}}}}}}"#
    );
    let (_, output, _) = run(&["test:save", &new]);
    assert!(output.contains("has no Rust implementation"), "{output}");
    assert_eq!(tasks(&instance), before);
    let change = new
        .replace("NEW1", "7")
        .replace("\"pid\":0", "\"disable\":1");
    let (_, output, _) = run(&["test:save", &change]);
    assert_eq!(output, "");
    let find = |rows: &[typo3_database::Row]| {
        let row = rows.iter().find(|row| row["uid"].as_int() == 7).unwrap();
        (row["parameters"].as_string(), row["disable"].as_int())
    };
    let parameters = find(&before).0;
    assert!(parameters.contains("unknown"), "{parameters}");
    assert_eq!(find(&tasks(&instance)), (parameters, 1));
}

/// `scheduler:run --stop` without a task, which never ends in TYPO3.
#[test]
fn stopping_all_due_tasks_ends() {
    let fixture = module_requests::fixture("scheduler.json");
    let directory = tempfile::TempDir::new().unwrap();
    let (instance, backend) =
        module_requests::instance_of(&fixture, "due tasks", directory.path(), &prepare);
    let globals = &fixture["scenarios"]["due tasks"]["steps"][0]["response"]["globals"];
    let tokens = ["scheduler:run", "--stop", "-vv"];
    let (code, output, errors) =
        module_requests::run_command(&instance, &backend, globals, &tokens);
    assert_eq!((code, errors.as_str()), (Ok(0), ""));
    assert_eq!(output.matches("was stopped").count(), 11, "{output}");
    assert_eq!(output.lines().count(), 11, "{output}");
}

/// Processes that start and end the same task at the same time.
#[test]
fn executions_of_several_processes_do_not_get_lost() {
    const PROCESSES: i64 = 4;
    const RUNS: i64 = 15;
    let fixture = module_requests::fixture("scheduler.json");
    let directory = tempfile::TempDir::new().unwrap();
    let file = directory.path().join("database.sqlite");
    let open = || typo3_database::Connection::open(&file.to_string_lossy()).unwrap();
    let connection = open();
    for statement in fixture["environment"]["schema"].as_array().unwrap() {
        connection
            .execute_batch(statement.as_str().unwrap())
            .unwrap();
    }
    connection
        .execute_batch("INSERT INTO tx_scheduler_task (uid) VALUES (1)")
        .unwrap();
    let tca = fixture["environment"]["tca"].to_string();
    let process = |keeps: bool| {
        let (connection, registry) = (open(), typo3_extbase::Registry::new([]));
        let tca = typo3_core::Tca::from_json(&tca).unwrap();
        let label = |label: &str| label.to_string();
        let tasks = Tasks::new(&connection, &tca, &registry, None, 1000, &label);
        let mut numbers = Vec::new();
        for _ in 0..RUNS {
            let number = tasks.add_execution(1, true).unwrap();
            numbers.push(number);
            if !keeps {
                tasks.remove_execution(1, number, Some(b"")).unwrap();
            }
        }
        numbers
    };
    let run = |keeps: bool| -> Vec<i64> {
        std::thread::scope(|scope| {
            let process = &process;
            let threads: Vec<_> = (0..PROCESSES)
                .map(|_| scope.spawn(move || process(keeps)))
                .collect();
            threads
                .into_iter()
                .flat_map(|thread| thread.join().unwrap())
                .collect()
        })
    };
    let mut numbers = run(true);
    numbers.sort_unstable();
    assert_eq!(numbers, (0..PROCESSES * RUNS).collect::<Vec<_>>());
    connection
        .execute_batch("UPDATE tx_scheduler_task SET serialized_executions = NULL")
        .unwrap();
    run(false);
    let rest = "SELECT serialized_executions FROM tx_scheduler_task";
    let rest = connection.fetch_all(rest, &[]).unwrap();
    assert_eq!(rest[0]["serialized_executions"].as_string(), "");
}

/// Two processes that start and end between reading and writing leave the same value behind: the
/// execution still has to go.
#[test]
fn an_execution_ends_although_the_same_value_is_there_again() {
    let fixture = module_requests::fixture("scheduler.json");
    let connection = typo3_database::Connection::open(":memory:").unwrap();
    for statement in fixture["environment"]["schema"].as_array().unwrap() {
        connection
            .execute_batch(statement.as_str().unwrap())
            .unwrap();
    }
    let tca = typo3_core::Tca::from_json(&fixture["environment"]["tca"].to_string()).unwrap();
    let registry = typo3_extbase::Registry::new([]);
    let label = |label: &str| label.to_string();
    let tasks = Tasks::new(&connection, &tca, &registry, None, 1000, &label);
    connection
        .execute_batch("INSERT INTO tx_scheduler_task (uid) VALUES (1)")
        .unwrap();
    let number = tasks.add_execution(1, true).unwrap();
    // The first update finds another value
    connection
        .execute_batch(
            "CREATE TABLE misses (count INTEGER); INSERT INTO misses VALUES (1);
            CREATE TRIGGER miss BEFORE UPDATE ON tx_scheduler_task WHEN (SELECT count FROM misses) > 0
            BEGIN UPDATE misses SET count = count - 1; SELECT RAISE(IGNORE); END",
        )
        .unwrap();
    tasks.remove_execution(1, number, Some(b"")).unwrap();
    let rest = "SELECT serialized_executions FROM tx_scheduler_task";
    let rest = connection.fetch_all(rest, &[]).unwrap();
    assert_eq!(rest[0]["serialized_executions"].as_string(), "");
}

#[test]
fn tasks_are_saved_and_run_like_in_typo3() {
    // The width of the recorded terminal
    // SAFETY: no other test of this process reads or writes the environment by itself
    unsafe { std::env::set_var("COLUMNS", "80") };
    module_requests::replay("scheduler.json", &prepare);
}

#[test]
fn the_module_and_the_forms_are_those_of_typo3() {
    module_requests::replay("module.json", &prepare);
}

/// The recording with only the login and one request of a scenario.
fn request_of(scenario: &str, number: usize) -> serde_json::Value {
    let mut fixture = module_requests::fixture("module.json");
    let steps = fixture["scenarios"][scenario]["steps"].as_array_mut();
    let steps = steps.unwrap();
    let step = steps.swap_remove(number + 3);
    steps.truncate(3);
    steps.push(step);
    fixture
}

fn set_statement(fixture: &mut serde_json::Value, scenario: &str, statement: &str) {
    let request = &mut fixture["scenarios"][scenario]["steps"][3]["request"];
    request["sql"] = serde_json::json!([statement]);
}

/// TYPO3 prints the values of a command into the page as they are.
#[test]
fn the_command_line_in_the_form_is_escaped() {
    let scenario = "forms of commands";
    let mut fixture = request_of(scenario, 0);
    let parameters = r#"{"arguments":{"name":"<img src=x onerror=alert(1)>&"}}"#;
    let statement =
        format!("UPDATE tx_scheduler_task SET parameters = '{parameters}' WHERE uid = 5");
    set_statement(&mut fixture, scenario, &statement);
    let (response, _) = module_requests::last_answer(&fixture, scenario, &prepare);
    let body = response.unwrap().body;
    assert!(!body.contains("<img src=x"), "{body}");
    let escaped = "oracle:note '&lt;img src=x onerror=alert(1)&gt;&amp;'</code>";
    assert!(body.contains(escaped), "{body}");
}

/// `AdditionalFieldProviderInterface` is not ported: neither the form nor the DataHandler may go on without it.
#[test]
fn a_class_with_additional_fields_is_named() {
    for (scenario, number) in [("new forms", 2), ("saving", 2)] {
        let mut fixture = request_of(scenario, number);
        let tasks =
            &mut fixture["environment"]["taskConfiguration"]["SC_OPTIONS"]["scheduler"]["tasks"];
        let task = &mut tasks["TYPO3Tests\\RustOracleTasks\\Task\\LegacyTask"];
        assert!(task.is_object());
        task["additionalFields"] = "Vendor\\Fields".into();
        let (_, differences) = module_requests::last_answer(&fixture, scenario, &prepare);
        let differences = differences.join("\n");
        let message = "the additional fields of Vendor\\Fields";
        assert!(differences.contains(message), "{scenario}: {differences}");
    }
}

#[test]
fn the_setup_check_names_this_server() {
    let fixture = request_of("list in Berlin", 1);
    let (response, _) =
        module_requests::last_answer(&fixture, "list in Berlin", &prepare_without_code);
    let body = response.unwrap().body;
    let server = std::env::current_exe().unwrap();
    let command = format!("\"{} command scheduler:run\"", server.display());
    assert!(body.contains(&command), "{body}");
    assert!(body.contains("allowed execute this script"), "{body}");
}

#[test]
fn the_module_shows_tasks_without_rust_code_and_does_not_run_them() {
    let fixture = request_of("run", 0);
    let (response, _) = module_requests::last_answer(&fixture, "run", &prepare_without_code);
    let body = response.unwrap().body;
    let missing =
        "The class TYPO3Tests\\RustOracleTasks\\Task\\NotingTask has no Rust implementation";
    assert!(
        body.contains(&missing.replace("The class", "not run: the class")),
        "{body}"
    );
    assert!(body.contains("it stays as it is"), "{body}");
    assert!(!body.contains("has been executed"), "{body}");
}

#[test]
fn listeners_change_the_wizard() {
    let fixture = request_of("wizard", 1);
    let prepare = |environment: &serde_json::Value, instance: &mut Instance| {
        let listener = Extension::new("listener").listen(
            |event: &mut ModifyNewSchedulerTaskWizardItemsEvent, _| {
                event
                    .wizard_items
                    .retain(|name, _| name.starts_with("oracle"));
                let added = WizardItem::Task {
                    title: "Added".into(),
                    description: String::new(),
                    icon: String::new(),
                    icon_overlay: String::new(),
                    task_type: "added:task".into(),
                };
                event.wizard_items.insert("added".into(), added);
                Ok(())
            },
        );
        let extensions = [typo3_scheduler::extension(), fixture_extension(), listener];
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
    };
    let (response, _) = module_requests::last_answer(&fixture, "wizard", &prepare);
    let body = response.unwrap().body;
    assert!(
        body.contains("added:task") && body.contains("oracle:note"),
        "{body}"
    );
    assert!(!body.contains("NotingTask"), "{body}");
}
