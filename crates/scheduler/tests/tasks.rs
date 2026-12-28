//! Replays the tasks of the scheduler itself, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/scheduler/oracle/TasksOracleTest.php`: what they change, and
//! what stays.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
#[path = "../../backend/tests/common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use std::cell::Cell;

use typo3_extbase::Extension;
use typo3_frontend::Instance;
use typo3_scheduler::FrozenClock;

fn prepare(environment: &serde_json::Value, instance: &mut Instance) {
    let clock = Extension::new("clock").provide(FrozenClock { naps: Cell::new(0) });
    let extensions = [typo3_scheduler::extension(), clock];
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
}

#[test]
fn tasks_change_what_the_original_changes() {
    // The width of the recorded terminal
    // SAFETY: no other test of this process reads or writes the environment by itself
    unsafe { std::env::set_var("COLUMNS", "80") };
    module_requests::replay("tasks.json", &prepare);
}

fn uids(instance: &Instance, query: &str) -> Vec<i64> {
    let rows = instance.connection.fetch_all(query, &[]).unwrap();
    rows.iter().map(|row| row[0].as_int()).collect()
}

/// TYPO3 takes the root of the server for the folder of such a storage and indexes all of it.
#[test]
fn a_storage_without_its_folder_is_not_indexed() {
    let fixture = module_requests::fixture("tasks.json");
    let directory = tempfile::TempDir::new().unwrap();
    let (instance, backend) =
        module_requests::instance_of(&fixture, "index of files", directory.path(), &prepare);
    let globals = &fixture["scenarios"]["index of files"]["steps"][0]["response"]["globals"];
    std::fs::remove_dir_all(directory.path().join("indexed")).unwrap();
    let files = "SELECT * FROM sys_file ORDER BY uid";
    let before = instance.connection.fetch_all(files, &[]).unwrap();
    for task in ["--task=50", "--task=60"] {
        let tokens = ["scheduler:run", "-f", task];
        let (code, _, errors) = module_requests::run_command(&instance, &backend, globals, &tokens);
        assert_eq!(code, Ok(1), "{task}");
        assert!(errors.contains("the storage 4 is"), "{task}: {errors}");
        assert_eq!(
            instance.connection.fetch_all(files, &[]).unwrap(),
            before,
            "{task}"
        );
    }
}

/// The time at which a file came into the recycler counts, not that of its last change.
#[test]
fn files_that_were_just_recycled_stay() {
    let fixture = module_requests::fixture("tasks.json");
    let directory = tempfile::TempDir::new().unwrap();
    let (instance, backend) =
        module_requests::instance_of(&fixture, "recyclers", directory.path(), &prepare);
    let now = std::time::SystemTime::now();
    let old = now - std::time::Duration::from_secs(365 * 86400);
    let recycled = [
        "fileadmin/_recycler_/old.txt",
        "fileadmin/_recycler_/emptied/old.txt",
    ];
    for file in recycled {
        let file = std::fs::File::options()
            .write(true)
            .open(directory.path().join(file))
            .unwrap();
        file.set_modified(old).unwrap();
    }
    let seconds = now.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let run = |days: i64| {
        let mut globals =
            fixture["scenarios"]["recyclers"]["steps"][0]["response"]["globals"].clone();
        globals["execTime"] = (seconds + days * 86400).into();
        let tokens = ["scheduler:run", "-f", "--task=40"];
        let (code, ..) = module_requests::run_command(&instance, &backend, &globals, &tokens);
        // Of the other files denied.php cannot be removed
        assert!(code.is_ok());
        recycled.map(|file| directory.path().join(file).exists())
    };
    assert_eq!(run(29), [true, true]);
    assert_eq!(run(31), [false, false]);
}

/// More rows than one statement deletes (10000), expired ones between others.
#[test]
fn many_expired_rows_are_deleted_in_batches() {
    let fixture = module_requests::fixture("tasks.json");
    let directory = tempfile::TempDir::new().unwrap();
    let (instance, backend) =
        module_requests::instance_of(&fixture, "negative days", directory.path(), &prepare);
    let globals = &fixture["scenarios"]["negative days"]["steps"][0]["response"]["globals"];
    let now = globals["execTime"].as_i64().unwrap();
    let rows = format!(
        "DELETE FROM sys_log; WITH RECURSIVE numbers(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM numbers WHERE n < 45000) \
         INSERT INTO sys_log (uid, tstamp) SELECT n, CASE WHEN n % 2 = 0 THEN {now} ELSE 5 END FROM numbers"
    );
    instance.connection.execute_batch(&rows).unwrap();
    let tokens = ["scheduler:run", "-f", "--task=1"];
    let (code, _, errors) = module_requests::run_command(&instance, &backend, globals, &tokens);
    assert_eq!((code, errors.as_str()), (Ok(0), ""));
    let rest = uids(&instance, "SELECT uid FROM sys_log ORDER BY uid");
    assert_eq!(rest, (1..=22500).map(|n| 2 * n).collect::<Vec<i64>>());
}
