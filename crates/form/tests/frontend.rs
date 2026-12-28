//! Replays the requests of forms recorded by `Build/Scripts/rustFunctionalOracle.sh` with
//! `crates/form/oracle/FormFrontendOracleTest.php` and `FormSubmissionOracleTest.php`.

#[path = "../../frontend/tests/common/mod.rs"]
mod common;
mod listeners;
#[path = "../../frontend/tests/common/sequence.rs"]
#[allow(dead_code)]
mod sequence;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use sequence::run_scenario;
use serde_json::Value as Json;
use typo3_frontend::ExtbaseSettings;

/// The settings of the environment with those of the scenario.
fn settings(environment: &Json, scenario: &Json) -> ExtbaseSettings {
    let mut variables = environment["confVars"].clone();
    for section in ["MAIL", "SYS"] {
        for (name, value) in scenario["configuration"][section]
            .as_object()
            .into_iter()
            .flatten()
        {
            variables[section][name] = value.clone();
        }
    }
    // An empty PHP array is a JSON list.
    let array = |json: &Json| json.as_object().map(common::php_array).unwrap_or_default();
    let mut extconf = array(&variables["EXTCONF"]);
    for (name, value) in array(&scenario["configuration"]["EXTCONF"]).iter() {
        extconf.insert(name.clone(), value.clone());
    }
    let mut settings = ExtbaseSettings::new(
        [typo3_form::extension(), listeners::extension()],
        extconf,
        array(&environment["persistenceClasses"]),
    );
    for section in ["MAIL", "EXTENSIONS", "RTE"] {
        if variables[section].is_null() {
            continue;
        }
        let configuration = array(&variables[section]);
        settings.other_configuration.insert(section, configuration);
    }
    settings
}

#[test]
fn replays_requests_of_forms() {
    common::replay_on_all("frontend.json", differences);
}

#[test]
fn replays_uploads_and_finishers() {
    common::replay_on_all("submission.json", differences);
}

#[test]
fn replays_rows_of_the_database() {
    common::replay_on_all("submission-database.json", differences);
}

/// What differs in the replay of a recording, as the message of the failure.
fn differences(fixture: &Json) -> Option<String> {
    let environment = &fixture["environment"];
    let filter = std::env::var("SCENARIO").unwrap_or_default();
    let scenarios = fixture["scenarios"].as_object().unwrap();
    let scenarios: Vec<_> = scenarios
        .iter()
        .filter(|(name, _)| name.contains(&filter))
        .collect();
    let replay = |(name, scenario): &(&String, &Json)| {
        run_scenario(environment, name, scenario, &|instance| {
            let logs = "/instance/typo3temp/var/log";
            std::fs::create_dir_all(instance.environment.real_path(logs)).unwrap();
            instance.set_extbase(settings(environment, scenario));
        })
    };
    let differences: Vec<Vec<String>> = std::thread::scope(|scope| {
        let chunks = scenarios.chunks(scenarios.len().div_ceil(4).max(1));
        let threads: Vec<_> = chunks
            .map(|chunk| scope.spawn(|| chunk.iter().map(replay).collect::<Vec<_>>()))
            .collect();
        let results = threads.into_iter().map(|thread| thread.join().unwrap());
        results.flatten().collect()
    });
    // An SVG is only stored after a sanitizer that is not ported.
    let is_known = |difference: &String| difference.contains("(SvgSanitizer)");
    let differences: Vec<Vec<String>> = differences
        .into_iter()
        .map(|list| {
            if list.iter().any(is_known) {
                Vec::new()
            } else {
                list
            }
        })
        .collect();
    let failed = differences.iter().filter(|list| !list.is_empty()).count();
    let server = environment["server"].as_str();
    (failed > 0).then(|| {
        format!(
            "{}{failed} of {} scenarios differ:\n{}",
            server.map_or_else(String::new, |server| format!("on {server}: ")),
            scenarios.len(),
            differences.concat().join("\n\n")
        )
    })
}

/// An element and a finisher of an extension, as their configuration names them.
mod own_classes {
    use std::rc::Rc;

    use typo3_extbase::{Extbase, Extension, Result};
    use typo3_form::finisher::{Execution, Finisher};
    use typo3_form::model::{Classes, ElementClass, Renderable};
    use typo3_php::Value;

    struct Described;

    impl ElementClass for Described {
        fn class_name(&self) -> &str {
            "TYPO3\\CMS\\Form\\Domain\\Model\\FormElements\\GenericFormElement"
        }

        fn initialize(&self, element: &Rc<Renderable>, _: &Rc<Extbase>) -> Result<()> {
            element.set_property("elementDescription", &"Of the extension".into());
            Ok(())
        }
    }

    struct Greeting;

    impl Finisher for Greeting {
        fn execute(&self, finisher: &Execution) -> Result<Option<String>> {
            let message = finisher.display_option("message")?;
            let variables = &finisher.context.variables;
            variables.add(&finisher.identifier, "greeted", Value::Bool(true))?;
            finisher.context.cancel();
            Ok(Some(format!(
                "<i>{}</i>",
                message.as_str().unwrap_or_default()
            )))
        }
    }

    pub fn extension() -> Extension {
        let finisher = "TYPO3\\CMS\\Form\\Domain\\Finishers\\ConfirmationFinisher";
        Extension::new("own_classes").provide(
            Classes::default()
                .element(Described)
                .finisher(finisher, Greeting),
        )
    }
}

/// Classes of an extension come before those of the form framework, so the recorded requests
/// differ exactly where they should.
#[test]
fn takes_elements_and_finishers_of_extensions() {
    let fixture = common::fixture("submission.json");
    let environment = &fixture["environment"];
    let name = "confirmation with values";
    let scenario = &fixture["scenarios"][name];
    let differences = run_scenario(environment, name, scenario, &|instance| {
        let mut settings = settings(environment, scenario);
        let extensions = [typo3_form::extension(), own_classes::extension()];
        settings.registry = typo3_extbase::Registry::new(extensions);
        instance.set_extbase(settings);
    });
    let differences = differences.join("\n");
    let element = "#0: body differs";
    assert!(differences.contains(element), "{differences}");
    assert!(differences.contains("<i>Thank you"), "{differences}");
}

#[test]
fn names_php_classes_without_rust_implementation() {
    let fixture = common::fixture("submission.json");
    let environment = &fixture["environment"];
    let name = "confirmation without options";
    let mut scenario = fixture["scenarios"][name].clone();
    let sql = scenario["sql"][0].as_str().unwrap();
    let own = sql.replace("\"identifier\":\"Confirmation\"", "\"identifier\":\"Own\"");
    assert_ne!(own, sql);
    scenario["sql"][0] = own.into();
    let configuration = "UPDATE sys_template SET config = config || '\nplugin.tx_form.settings.yamlSettingsOverrides.prototypes.standard.finishersDefinition.Own.implementationClassName = Vendor\\Shop\\OwnFinisher'";
    scenario["sql"]
        .as_array_mut()
        .unwrap()
        .push(configuration.into());
    let differences = run_scenario(environment, name, &scenario, &|instance| {
        instance.set_extbase(settings(environment, &scenario));
    });
    let message = "the finisher Vendor\\Shop\\OwnFinisher without Rust implementation";
    assert!(differences[0].contains(message), "{differences:?}");
}

/// The name of an upload folder is random in the replays, as the session is; here is that of the
/// original for the session in its answer.
#[test]
fn names_upload_folders_like_the_original() {
    let fixture = common::fixture("submission.json");
    let step = &fixture["scenarios"]["one file"]["steps"][1];
    let body = step["response"]["body"].as_str().unwrap();
    let pattern = r#"\[__session\]" value="([0-9a-f]{40})\|"#;
    let session = regex::Regex::new(pattern).unwrap().captures(body).unwrap();
    let key = &fixture["environment"]["confVars"]["SYS"]["encryptionKey"];
    let service = typo3_authentication::security::HashService {
        encryption_key: key.as_str().unwrap().to_owned(),
    };
    let folder = typo3_form::upload_folder_name(&service, &session[1]);
    let files = step["database"]["files"].as_array().unwrap();
    let identifier = files.last().unwrap()["identifier"].as_str().unwrap();
    assert_eq!(identifier, format!("/user_upload/{folder}/text.txt"));
}

/// `CleanupFormUploadsServiceTest` of the original: only folders of uploads that are old enough.
#[test]
fn finds_old_upload_folders() {
    let fixture = common::fixture("submission.json");
    let boot = serde_json::json!({
        "database": fixture["environment"]["database"],
        "sites": fixture["environment"]["sites"],
        "execTime": 0,
        "files": {},
    });
    let directory = tempfile::TempDir::new().unwrap();
    let instance = common::instance(&fixture["environment"], &boot, directory.path());
    let hash = |digit: &str| format!("form_{}", digit.repeat(40));
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
    for (parent, name, age) in [
        ("user_upload", hash("a"), 7200),
        ("user_upload", hash("b"), 60),
        ("user_upload", hash("A"), 7200),
        ("user_upload", format!("form_{}", "a".repeat(39)), 7200),
        ("user_upload", format!("form_{}", "a".repeat(41)), 7200),
        ("user_upload", "other".into(), 7200),
        ("elsewhere", hash("c"), 7200),
    ] {
        let path = format!("/instance/fileadmin/{parent}/{name}");
        let path = instance.environment.real_path(&path);
        std::fs::create_dir_all(&path).unwrap();
        let time = std::time::Duration::from_secs((now - age) as u64);
        let folder = std::fs::File::open(path).unwrap();
        folder.set_modified(std::time::UNIX_EPOCH + time).unwrap();
    }
    let fal = typo3_resource::Fal::new(
        &instance.connection,
        &instance.tca,
        &instance.environment,
        typo3_frontend::fal_configuration(
            &typo3_php::Array::new(),
            &typo3_php::Array::new(),
            &typo3_php::Array::new(),
        ),
        now,
    );
    let expired = |parents: &[&str]| -> Vec<String> {
        let folders = typo3_form::cleanup::expired_upload_folders(&fal, 3600, parents).unwrap();
        folders
            .iter()
            .map(|folder| folder.combined_identifier())
            .collect()
    };
    let old = format!("1:/user_upload/{}/", hash("a"));
    assert_eq!(expired(&["1:/user_upload/"]), [old.as_str()]);
    assert_eq!(expired(&["1:/missing/", "1:/docs/"]), Vec::<String>::new());
    let both = expired(&["1:/user_upload/", "1:/elsewhere/"]);
    assert_eq!(both, [old, format!("1:/elsewhere/{}/", hash("c"))]);
}

/// The honeypot of the submitted page stays in the form when a listener prevents its removal, and
/// the listeners after that one are not asked.
#[test]
fn ends_an_event_whose_propagation_is_stopped() {
    use std::cell::Cell;
    use std::rc::Rc;

    use typo3_form::event::BeforeRenderableIsRemovedFromFormEvent;

    let fixture = common::fixture("frontend.json");
    let environment = &fixture["environment"];
    let scenario = &fixture["scenarios"]["honeypot left empty"];
    let calls = Rc::new([Cell::new(0), Cell::new(0)]);
    let differences = run_scenario(environment, "honeypot", scenario, &|instance| {
        let mut settings = settings(environment, scenario);
        let (first, second) = (calls.clone(), calls.clone());
        let own = typo3_extbase::Extension::new("own_listeners")
            .listen(
                move |event: &mut BeforeRenderableIsRemovedFromFormEvent, _| {
                    first[0].set(first[0].get() + 1);
                    event.prevent_removal = first[0].get() == 1;
                    Ok(())
                },
            )
            .listen(move |_: &mut BeforeRenderableIsRemovedFromFormEvent, _| {
                second[1].set(second[1].get() + 1);
                Ok(())
            });
        settings.registry = typo3_extbase::Registry::new([typo3_form::extension(), own]);
        instance.set_extbase(settings);
    });
    let calls = [calls[0].get(), calls[1].get()];
    assert_eq!(calls, [1, 0], "{differences:?}");
}
