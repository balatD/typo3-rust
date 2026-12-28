//! `scheduler:run`, `scheduler:execute` and `scheduler:list`.

use std::time::Duration;

use indexmap::IndexMap;
use typo3_console::{Verbosity, terminal_width, width};
use typo3_datahandler::php::can_be_interpreted_as_integer;
use typo3_extbase::command::{
    Cell as TableCell, Command, CommandContext, Input, Opt, Output, Row, Style, Table, choose,
};
use typo3_extbase::{Error, Result, is_php_error};
use typo3_fluid_typo3::php::to_int;
use typo3_php::Value;

use crate::repository::{GroupedTasks, Severity, TaskGroup};
use crate::scheduler::{message, with_tasks};
use crate::{FrozenClock, Scheduler, Task, Tasks, exception};

pub(crate) fn all() -> [Command; 3] {
    let run = Command::new(
        "scheduler:run",
        "Starts the TYPO3 Scheduler from the command line.",
        run,
    );
    let run = run
        .help(
            "If no parameter is given, the scheduler executes any tasks that are overdue to run.\n\
             Call it like this: typo3/sysext/core/bin/typo3 scheduler:run --task=13 -f",
        )
        .option(
            Opt::optional(
                "task",
                Some("i"),
                "UID of a specific task. Can be provided multiple times to execute multiple tasks sequentially.",
            )
            .array(),
        )
        .option(Opt::flag(
            "force",
            Some("f"),
            "Force execution of the task which is passed with --task option",
        ))
        .option(Opt::flag(
            "stop",
            Some("s"),
            "Stop the task which is passed with --task option",
        ));
    let execute = Command::new(
        "scheduler:execute",
        "Executes given TYPO3 Scheduler tasks.",
        execute,
    );
    let execute = execute.option(
        Opt::optional(
            "task",
            Some("t"),
            "Execute tasks by given id. To run all tasks of a group prefix the group id with \"g:\", e.g. \"g:1\"",
        )
        .array(),
    );
    let list = Command::new("scheduler:list", "Lists all TYPO3 Scheduler tasks.", list)
        .option(Opt::optional("group", Some("g"), "Show only groups with given uid").array())
        .option(Opt::optional(
            "watch",
            Some("w"),
            "Start watcher mode (polling)",
        ));
    [run, execute, list].map(|command| command.with_user().not_schedulable())
}

fn has_class(error: &Error, name: &str) -> bool {
    matches!(error, Error::Exception(exception) if exception.class == name)
}

fn is_error(error: &Error) -> bool {
    matches!(error, Error::Exception(exception) if is_php_error(&exception.class))
}

fn run(context: &CommandContext, input: &mut Input, output: &Output) -> Result<i64> {
    with_tasks(context.extbase, context.host, |tasks| {
        let scheduler = Scheduler::new(tasks, context.extbase, context.host, true)?;
        let options = input.option_list("task").into_iter();
        let mut uids: Vec<i64> = options
            .map(|uid| Value::from(uid.as_str()))
            .filter(can_be_interpreted_as_integer)
            .map(|uid| to_int(&uid))
            .collect();
        uids.reverse();
        let is_list = !uids.is_empty();
        let stops = input.has_flag("stop");
        let is_forced = stops || input.has_flag("force");
        // Each message has a style of its own, which does not know the lines before
        let errors = || Style::new(output).error_style();
        // Tasks that would come again and again: those that did not run, and those that were stopped
        let mut done: Vec<i64> = Vec::new();
        let mut has_error = false;
        loop {
            let next = match uids.pop() {
                Some(uid) => next_of_list(tasks, uid, is_forced),
                None if is_list => break,
                None => tasks.find_next(&done),
            };
            let mut task = match next {
                Ok(Some(task)) => task,
                Ok(None) => break,
                Err(error) if has_class(&error, "UnexpectedValueException") => {
                    errors().error(&message(&error))?;
                    has_error = true;
                    // `continue` of the original ends its loop, too
                    break;
                }
                Err(error) => return Err(error),
            };
            if stops {
                tasks.remove_all_executions(task.uid)?;
                done.push(task.uid);
                if output.is_very_verbose() {
                    output.writeln(&format!("Task #{} was stopped", task.uid))?;
                }
                continue;
            }
            let is_implemented = task.is_implemented();
            match scheduler.execute(&mut task) {
                Ok(_) => {
                    if output.is_very_verbose() {
                        output.writeln(&format!("Task #{} was executed", task.uid))?;
                    }
                }
                Err(error) if is_error(&error) => return Err(error),
                Err(error) => {
                    if !is_implemented {
                        done.push(task.uid);
                    }
                    let title = tasks.type_of_task(&task).map(|known| known.title.clone());
                    errors().errors(&[
                        format!("{}\n", message(&error)),
                        format!(
                            "Exception in scheduler task #{} ({} - {})",
                            task.uid,
                            task.task_type,
                            title.unwrap_or_default()
                        ),
                    ])?;
                    has_error = true;
                }
            }
        }
        scheduler.record_last_run("cron")?;
        Ok(i64::from(has_error))
    })
}

/// `fetchNextTask()` for a uid of the option `--task`.
fn next_of_list(tasks: &Tasks, uid: i64, is_forced: bool) -> Result<Option<Task>> {
    let task = match is_forced {
        true => Some(tasks.find(uid)?),
        false => tasks.find_next_by_uid(uid)?,
    };
    if task.is_none() {
        let message = format!("The task #{uid} is not scheduled for execution or does not exist.");
        return exception("UnexpectedValueException", 1547675557, &message);
    }
    Ok(task)
}

fn execute(context: &CommandContext, input: &mut Input, output: &Output) -> Result<i64> {
    with_tasks(context.extbase, context.host, |tasks| {
        let scheduler = Scheduler::new(tasks, context.extbase, context.host, true)?;
        let groups = tasks.grouped()?.groups;
        let selected = input.option_list("task");
        if !selected.is_empty() {
            let mut resolved: IndexMap<i64, Task> = IndexMap::new();
            let mut names = uids_of_selection(&selected, &groups)?;
            names.sort_keys();
            for name in names.values() {
                let uid = to_int(&name.as_str().into());
                if !resolved.contains_key(&uid) {
                    resolved.insert(uid, tasks.find(uid)?);
                }
            }
            let uids = resolved.keys().map(i64::to_string).collect();
            run_tasks(uids, resolved, tasks, &scheduler, output)?;
            return Ok(0);
        }
        let selectable = selectable(context, &groups)?;
        if selectable.is_empty() {
            Style::new(output).note("No tasks available.")?;
            return Ok(0);
        }
        let question = "Run tasks (comma-separated list): ";
        let Some(selected) = choose(input, output, question, &selectable)? else {
            return exception("TypeError", 0, "No tasks were selected");
        };
        let uids = uids_of_selection(&selected, &groups)?;
        let uids = uids.into_values().collect();
        run_tasks(uids, IndexMap::new(), tasks, &scheduler, output)?;
        Ok(0)
    })
}

/// `runTasks()`: a task that fails is a line of the output, not an error of the command.
fn run_tasks(
    uids: Vec<String>,
    mut resolved: IndexMap<i64, Task>,
    tasks: &Tasks,
    scheduler: &Scheduler,
    output: &Output,
) -> Result<()> {
    let columns = uids.last().map_or(0, String::len);
    for uid in uids {
        let mut run = || {
            let uid = to_int(&uid.as_str().into());
            let mut task = match resolved.swap_remove(&uid) {
                Some(task) => task,
                None => tasks.find(uid)?,
            };
            let information = task.additional_information(tasks)?;
            let information = match information.is_empty() {
                true => information,
                false => format!(" ({information})"),
            };
            let title = tasks.type_of_task(&task).map(|known| known.title.clone());
            let uid = task.uid.to_string();
            // The width is that of the last task: longer uids before it are an error in TYPO3, too
            let Some(space) = columns.checked_sub(uid.len()) else {
                return exception(
                    "ValueError",
                    0,
                    "str_repeat(): Argument #2 ($times) must be greater than or equal to 0",
                );
            };
            output.writeln(&format!(
                "[ <fg=green>TASK:{uid}{}</> ] Running \"{}{information}\"",
                " ".repeat(space),
                title.unwrap_or_default()
            ))?;
            scheduler.execute(&mut task)
        };
        if let Err(error) = run() {
            output.writeln(&message(&error))?;
        }
    }
    Ok(())
}

/// `getTaskUidsFromSelection()`: by their number, where a second group only adds what is beyond the
/// first one (`+=` of the original).
fn uids_of_selection(
    selected: &[String],
    groups: &IndexMap<i64, TaskGroup>,
) -> Result<IndexMap<usize, String>> {
    let mut uids: IndexMap<usize, String> = IndexMap::new();
    for name in selected {
        let mut parts = name.split(':');
        if parts.next() != Some("g") {
            let next = uids.keys().max().map_or(0, |last| last + 1);
            uids.insert(next, name.clone());
            continue;
        }
        let group = parts.next().unwrap_or_default();
        let index = groups.keys().find(|uid| uid.to_string() == group);
        let Some(index) = index else {
            let message = format!("Group with id \"{group}\" does not exist.");
            return exception("InvalidArgumentException", 1679683415, &message);
        };
        for (number, task) in groups[index].tasks.iter().enumerate() {
            uids.entry(number).or_insert_with(|| task.uid.to_string());
        }
    }
    Ok(uids)
}

/// `LanguageServiceFactory->create('en')`.
fn english(context: &CommandContext, label: &str) -> String {
    let utility = context.host.utility();
    let language = utility.language.in_english();
    language.sl(label).unwrap_or_else(|_| label.into())
}

fn selectable(
    context: &CommandContext,
    groups: &IndexMap<i64, TaskGroup>,
) -> Result<IndexMap<String, String>> {
    let mut selectable = IndexMap::new();
    for (uid, group) in groups {
        let name = group.name.clone();
        let name = name.unwrap_or_else(|| english(context, "scheduler.messages:label.noGroup"));
        selectable.insert(format!("g:{uid}"), format!("<fg=yellow>{name}</>"));
        for task in &group.tasks {
            let information = match task.additional_information.as_str() {
                "" => String::new(),
                information => format!(" ({information})"),
            };
            let title = format!("{}{information}", task.full_title);
            selectable.insert(task.uid.to_string(), title);
        }
    }
    Ok(selectable)
}

fn list(context: &CommandContext, input: &mut Input, output: &Output) -> Result<i64> {
    let label = |label: &str| english(context, &format!("scheduler.messages:{label}"));
    let headers = [
        "label.id",
        "task",
        "label.description",
        "label.frequency",
        "status",
    ];
    let mut table = Table::new(headers.map(label));
    for column in [1, 2, 4] {
        table.max_widths.insert(column, 50);
    }
    let groups = input.option_list("group");
    let mut render = || {
        table.rows = with_tasks(context.extbase, context.host, |tasks| {
            rows(&tasks.grouped()?, &groups, &label)
        })?;
        let buffer = Output::buffer(Verbosity::Normal, true);
        table.render(&buffer)?;
        Ok::<String, Error>(buffer.fetch())
    };
    let mut shown = render()?;
    output.writeln(&shown)?;
    if !input.has_parameter_option(&["--watch", "-w"]) {
        return Ok(0);
    }
    let seconds = input.option_text("watch");
    let seconds = seconds.map_or(0, |seconds| to_int(&seconds.as_str().into()));
    let seconds = u64::try_from(seconds).ok().filter(|seconds| *seconds > 0);
    let seconds = seconds.unwrap_or(1);
    let about = format!("Watching tasks every {seconds} seconds, press CTRL+C to stop watching");
    output.write(&about)?;
    if output.is_decorated() {
        output.writeln("")?;
    }
    // `ConsoleSectionOutput::overwrite()` for the section above that text
    let overwrite = |shown: &str, text: &str| {
        if !output.is_decorated() {
            return output.writeln(text);
        }
        let text = output.formatter().format(text)?;
        let lines = height(shown) + height(&about);
        output.write_raw(&format!("\u{1b}[{lines}A\u{1b}[0J{text}\n{about}\n"))
    };
    loop {
        sleep(context, seconds)?;
        overwrite(&shown, "")?;
        shown = render()?;
        overwrite("", &shown)?;
    }
}

/// The lines a text takes in the terminal.
fn height(text: &str) -> usize {
    let columns = terminal_width().max(1);
    let lines = text.split('\n').map(|line| {
        let mut parts = line.split('\u{1b}');
        let first = parts.next().unwrap_or_default();
        let others = parts.filter_map(|part| part.split_once('m').map(|(_, text)| text));
        let columns_used: usize = width(first) + others.map(width).sum::<usize>();
        columns_used.div_ceil(columns).max(1)
    });
    lines.sum()
}

fn sleep(context: &CommandContext, seconds: u64) -> Result<()> {
    if let Some(clock) = context.extbase.registry().provided::<FrozenClock>().next() {
        let Some(naps) = clock.naps.get().checked_sub(1) else {
            return exception("RuntimeException", 1767000000, "The watch is over");
        };
        clock.naps.set(naps);
        return Ok(());
    }
    std::thread::sleep(Duration::from_secs(seconds));
    Ok(())
}

/// `getTableRows()`.
fn rows(
    grouped: &GroupedTasks,
    shown: &[String],
    label: &dyn Fn(&str) -> String,
) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for (uid, group) in &grouped.groups {
        let is_shown = |shown: &String| {
            typo3_fluid_typo3::php::loose_equals(&Value::Int(*uid), &shown.as_str().into())
        };
        if !shown.is_empty() && !shown.iter().any(is_shown) {
            continue;
        }
        let hidden = match group.is_hidden {
            true => format!("<fg=yellow>{}</>", label("status.disabled")),
            false => String::new(),
        };
        let name = group.name.clone().unwrap_or_else(|| label("label.noGroup"));
        rows.push(Row::Cells(vec![TableCell::separator(5)]));
        let title = format!("<options=bold>{name} (id:{uid}) {hidden}</>");
        rows.push(Row::Cells(vec![TableCell::spanning(&title, 5)]));
        rows.push(Row::Cells(vec![TableCell::separator(5)]));
        for task in &group.tasks {
            let statuses = task.statuses.iter().map(|status| {
                let color = match status.severity {
                    Severity::Notice => "gray",
                    Severity::Info => "blue",
                    Severity::Warning => "yellow",
                    Severity::Error => "red",
                };
                let english = |reference: &str| {
                    label(
                        reference
                            .strip_prefix("scheduler.messages:")
                            .unwrap_or(reference),
                    )
                };
                let mut text = english(status.label);
                if let Some(progress) = task.progress.filter(|progress| *progress != 0.0)
                    && status.kind == "running"
                {
                    text.push_str(&format!(" ({progress})"));
                }
                if !status.message.is_empty() {
                    let message = status.report(&english)?;
                    text.push_str(&format!(" ({message})"));
                }
                Ok(format!("<fg={color}>{text}</>"))
            });
            let statuses: Vec<String> = statuses.collect::<Result<_>>()?;
            let title = match task.additional_information.as_str() {
                "" | "0" => task.full_title.clone(),
                information => format!("{} ({information})", task.full_title),
            };
            rows.push(Row::Cells(vec![
                task.uid.to_string().into(),
                title.into(),
                task.description.clone().into(),
                task.frequency.clone().into(),
                statuses.join(", ").into(),
            ]));
        }
    }
    Ok(rows)
}
