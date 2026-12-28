//! Compares the configuration of the form framework and the form definitions of all storages with
//! `Build/Scripts/rustFunctionalOracle.sh crates/form/oracle/FoundationOracleTest.php`.

#[path = "../../extbase/tests/host/mod.rs"]
mod base;
mod host;
#[path = "../../database/tests/services/recordings.rs"]
mod recordings;
#[path = "../../database/tests/services/mod.rs"]
mod services;

use std::rc::Rc;

use base::{difference, dump, fixture, outcome, value};
use host::{FormHost, backend_user};
use serde_json::{Value as Json, json};
use sha1::{Digest, Sha1};
use typo3_form::Forms;
use typo3_form::configuration::yaml_configuration;
use typo3_form::data::{FormMetadata, SearchCriteria};
use typo3_form::storage::{extract_metadata, protect, restore};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

fn cases(section: &Json) -> impl Iterator<Item = (&String, &Json)> {
    section.as_object().unwrap().iter()
}

fn array(json: &Json) -> Array {
    match value(json) {
        Value::Array(array) => array,
        other => panic!("{other:?} is no array"),
    }
}

fn result(outcome: (&'static str, Json)) -> Json {
    json!({outcome.0: outcome.1})
}

/// What the YAML parser says about a broken file is its own text, see `typo3_site::yaml`.
fn without_yaml_message(json: &Json) -> String {
    let text = json.to_string();
    match text.split_once("Indentation problem") {
        Some((before, after)) => {
            let end = after.find("\"]").unwrap_or(after.len());
            format!("{before}{}", &after[end..])
        }
        None => text,
    }
}

struct Comparison {
    count: usize,
    failures: Vec<String>,
}

impl Comparison {
    fn new() -> Self {
        Self {
            count: 0,
            failures: Vec::new(),
        }
    }

    fn check(&mut self, what: &str, expected: &Json, actual: &Json) {
        self.count += 1;
        if without_yaml_message(expected) != without_yaml_message(actual) {
            self.failures.push(difference(what, expected, actual));
        }
    }

    fn finish(self) {
        println!("{} compared", self.count);
        base::assert_no_failures(self.count, &self.failures);
    }
}

#[test]
fn extracts_metadata() {
    let fixture = fixture("foundation");
    let mut comparison = Comparison::new();
    for (name, case) in cases(&fixture["metadata"]) {
        let metadata = extract_metadata(case["definition"].as_str().unwrap());
        comparison.check(name, &case["metadata"], &dump(&metadata.into()));
    }
    comparison.finish();
}

#[test]
fn keeps_the_order_of_options() {
    let fixture = fixture("foundation");
    let mut comparison = Comparison::new();
    for (name, case) in cases(&fixture["keyOrder"]) {
        let definition = array(&case["definition"]);
        let both = restore(&protect(&definition));
        for (what, result) in [
            ("protected", protect(&definition)),
            ("restored", restore(&definition)),
            ("both", both),
        ] {
            let what = format!("{name}: {what}");
            let expected = &case[what.rsplit(' ').next().unwrap()];
            comparison.check(&what, expected, &dump(&result.into()));
        }
    }
    comparison.finish();
}

fn configuration(environment: &Json, case: &Array) -> typo3_extbase::Result<Array> {
    let mut environment = environment.clone();
    let disabled = case.at(&["disabledSets"]).cloned();
    let disabled = disabled.unwrap_or_else(|| Array::new().into());
    environment["confVars"]["EXTENSIONS"]["form"]["disabledSets"] = match &disabled {
        Value::Array(sets) => sets
            .values()
            .map(|set| match set {
                Value::Int(int) => json!(int),
                set => json!(set.as_str().unwrap()),
            })
            .collect(),
        set => json!(set.as_str().unwrap()),
    };
    let flag = |name: &str| case.at(&[name]).is_none_or(Value::to_bool);
    let extbase = FormHost::extbase(&environment, &json!({}), true);
    let mut request = extbase.services().request();
    let mut settings = typo3_site::Array::new();
    for (path, setting) in case.array_at(&["site"]).into_iter().flat_map(Array::iter) {
        let path = path.to_value();
        typo3_site::value::set_value_by_path(
            &mut settings,
            path.as_str().unwrap(),
            setting.as_str().unwrap().into(),
            '.',
        );
    }
    let configuration = [("base".into(), "/".into())].into_iter().collect();
    let settings = typo3_site::SiteSettings::from_settings_tree(settings);
    let site = typo3_site::Site::new(
        "oracle",
        1,
        configuration,
        Some(settings),
        None,
        None,
        &mut |_| Ok(false),
    );
    request.site = Some(Rc::new(site.ok().unwrap()));
    let typoscript = case.array_at(&["typoscript"]).cloned().unwrap_or_default();
    let request = (flag("frontend") && flag("request")).then_some(&request);
    // the second answer comes from the cache of the instance
    let _ = yaml_configuration(&extbase, &typoscript, flag("frontend"), request);
    yaml_configuration(&extbase, &typoscript, flag("frontend"), request)
}

#[test]
fn merges_the_configuration_of_all_extensions() {
    let fixture = fixture("foundation");
    let mut comparison = Comparison::new();
    for (name, case) in cases(&fixture["configuration"]) {
        let settings = configuration(&fixture["environment"], &array(&case["case"]));
        let expected = match case.get("exception") {
            Some(exception) => {
                let actual = outcome(settings.map(|_| Json::Null)).1;
                comparison.check(name, exception, &actual);
                continue;
            }
            None => &case["result"],
        };
        let settings = settings.unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut parts = Array::new();
        for key in ["persistenceManager", "mixins", "klaus01", "Form", "key05"] {
            if let Some(part) = settings.at(&[key]) {
                parts.insert(key, part.clone());
            }
        }
        for (prototype, part) in settings.array_at(&["prototypes"]).unwrap().iter() {
            let prototype = prototype.to_value();
            let prototype = prototype.as_str().unwrap();
            if prototype != "standard" {
                parts.set_at(&["prototypes", prototype], part.clone());
            }
        }
        let options = settings.at(&[
            "prototypes",
            "standard",
            "formElementsDefinition",
            "Form",
            "renderingOptions",
        ]);
        parts.insert("renderingOptions", options.cloned().unwrap_or(Value::Null));
        comparison.check(name, &expected["parts"], &dump(&parts.into()));
        let settings = Value::Array(settings);
        if let Some(full) = expected.get("settings") {
            comparison.check(name, full, &dump(&settings));
        }
        let hash = Sha1::digest(typo3_php::serialize::serialize(&settings));
        let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        comparison.check(name, &expected["sha1"], &json!(hash));
    }
    comparison.finish();
}

fn metadata(forms: Vec<FormMetadata>) -> Json {
    let forms: Array = forms.iter().map(FormMetadata::to_array).collect();
    dump(&forms.into())
}

/// On SQLite and the servers `TYPO3_RUST_TEST_DATABASES` names.
#[test]
fn reads_the_forms_of_all_storages() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/foundation.json"
    );
    let servers: Vec<String> = services::selected().iter().map(|s| s.name()).collect();
    let failures = recordings::replayed(
        path.as_ref(),
        &fixture("foundation"),
        servers.iter().map(String::as_str),
        compare_storages,
    );
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

fn compare_storages(fixture: &Json) -> Option<String> {
    let mut comparison = Comparison::new();
    for (name, recording) in cases(&fixture["storages"]) {
        let (user, context) = name.split_once(' ').unwrap();
        let user = &fixture["users"][user.parse::<usize>().unwrap()];
        let mut environment = fixture["environment"].clone();
        if context != "saving" {
            environment["confVars"]["EXTENSIONS"]["form"]["disabledSets"] =
                json!(["rust-oracle/saving"]);
        }
        let extbase = FormHost::extbase(&environment, user, context == "frontend");
        let forms = Forms::new(&extbase, backend_user(user));
        let manager = forms.persistence();
        let request = (context == "frontend").then(|| extbase.services().request());
        let overrides = array(&json!({"array": [["formDefinitionOverrides", {"array": [
            ["stored", {"array": [
                ["label", "Changed"],
                ["renderables", {"array": [[0, {"array": [
                    ["type", "__UNSET"],
                    ["label", {"array": [["_typoScriptNodeValue", "TEXT"], ["value", "rendered"]]}],
                ]}]]}],
            ]}],
            ["upload", {"array": []}],
        ]}]]}));
        for (identifier, expected) in cases(&recording["identifiers"]) {
            let mut check = |what: &str, actual| {
                let what = format!("{name}, {identifier:?}: {what}");
                let key = what.rsplit(' ').next().unwrap();
                comparison.check(&what, &expected[key], &result(outcome(actual)));
            };
            check(
                "load",
                manager
                    .load(identifier, None, None)
                    .map(|form| dump(&form.into())),
            );
            check(
                "loadWithRequest",
                manager
                    .load(identifier, Some(&overrides), request.as_ref())
                    .map(|form| dump(&form.into())),
            );
            check(
                "isAllowed",
                manager
                    .is_allowed_persistence_identifier(identifier)
                    .map(Json::from),
            );
            if expected["exists"].is_null() {
                continue;
            }
            let exists = manager
                .storage_for(identifier)
                .and_then(|storage| storage.exists(identifier));
            check("exists", exists.map(Json::from));
        }
        for (location, expected) in cases(&recording["locations"]) {
            let is_allowed = manager.is_allowed_storage_location(location);
            let what = format!("{name}: location {location:?}");
            comparison.check(
                &what,
                expected,
                &result(outcome(is_allowed.map(Json::from))),
            );
        }
        for (identifier, expected) in cases(&recording["formIdentifiers"]) {
            for (storage, expected) in manager.storages().iter().zip(expected.as_array().unwrap()) {
                let exists = storage.exists_by_form_identifier(identifier);
                let what = format!("{name}: {} has {identifier:?}", storage.type_identifier());
                comparison.check(&what, expected, &result(outcome(exists.map(Json::from))));
            }
        }
        for expected in recording["lists"].as_array().unwrap() {
            let criteria = &expected["criteria"];
            let text = |name: &str| criteria.get(name).and_then(Json::as_str);
            let search = SearchCriteria::new(
                text("searchTerm"),
                text("orderField"),
                text("orderDirection"),
                criteria.get("limit").and_then(Json::as_i64),
            );
            let list = manager.list_forms(&search).map(metadata);
            let what = format!("{name}: list {criteria}");
            comparison.check(&what, &expected["forms"], &result(outcome(list)));
        }
        let has_forms = manager.has_forms().map(Json::from);
        let what = format!("{name}: hasForms");
        comparison.check(&what, &recording["hasForms"], &result(outcome(has_forms)));
        for (storage, expected) in manager
            .storages()
            .iter()
            .zip(recording["options"].as_array().unwrap())
        {
            let options = storage
                .form_manager_options()
                .map(|options| dump(&options.into()));
            let what = format!("{name}: options of {}", storage.type_identifier());
            comparison.check(&what, expected, &result(outcome(options)));
        }
        let adapters = manager.accessible_storage_adapters();
        let adapters = result(outcome(adapters.map(|adapters| dump(&adapters.into()))));
        comparison.check(
            &format!("{name}: adapters"),
            &recording["adapters"],
            &adapters,
        );
    }
    let server = fixture["environment"]["server"]
        .as_str()
        .unwrap_or("sqlite");
    println!("{server}: {} compared", comparison.count);
    let failures = &comparison.failures;
    let summary = format!(
        "{} of {} differ on {server}",
        failures.len(),
        comparison.count
    );
    (!failures.is_empty()).then(|| format!("{summary}:\n{}", failures.join("\n")))
}
