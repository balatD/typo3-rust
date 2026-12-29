//! Replays the pages recorded with the original extension by
//! `Build/Scripts/rustFunctionalOracle.sh crates/bootstrap-package/oracle/BootstrapPackageOracleTest.php`.

#[path = "../../frontend/tests/common/mod.rs"]
mod common;

use serde_json::{Value as Json, json};
use typo3_frontend::{Application, Error, ExtbaseSettings, RequestGlobals, ServerRequest};
use typo3_php::Array;

/// The templates and images of the original that the ViewHelpers read.
const FILES: &str = "/repository/crates/bootstrap-package/oracle/Extensions/bootstrap_package/";

/// What differs from scssphp: functions of CSS are calculated when their values are known, and a value ends
/// before a comment.
const DIFFERENCES: [(&str, &str); 3] = [
    ("e:min(1px,2px)", "e:1px"),
    ("f:max(3,2)", "f:3"),
    ("width:1px /* * 2", "width:2px"),
];

/// Without what only the notation changes: spaces, the zero before a point, long colors and the mark of
/// UTF-8.
fn css(content: &str) -> String {
    let content = content.trim_start_matches('\u{feff}');
    let content = content.trim_start_matches("@charset \"UTF-8\";").trim();
    let replace = |text: &str, pattern: &str, by: &str| {
        let pattern = regex::Regex::new(pattern).unwrap();
        pattern.replace_all(text, by).into_owned()
    };
    let content = replace(content, r"\s*([,:;{}>~+])\s*", "$1");
    let content = replace(&content, r"\b0\.(\d)", ".$1");
    let content = replace(&content, r"(\.\d{8})\d+", "$1");
    let color = regex::Regex::new("#[0-9A-Fa-f]{6}").unwrap();
    let content = color.replace_all(&content, |found: &regex::Captures| {
        let color = found[0].to_ascii_lowercase();
        let digits = color.as_bytes();
        match digits[1] == digits[2] && digits[3] == digits[4] && digits[5] == digits[6] {
            true => format!("#{}{}{}", &color[1..2], &color[3..4], &color[5..6]),
            false => color,
        }
    });
    content.into_owned()
}

fn body(content: &str) -> String {
    let pattern = r"(bootstrappackage/css/[a-z-]+-)[0-9a-f]{64}(\.css\?)\d+";
    let links = regex::Regex::new(pattern).unwrap();
    let images = regex::Regex::new(r"(rust_oracle_scss/[A-Za-z/.-]+\?)\d+").unwrap();
    let content = links.replace_all(content, "${1}<hash>$2<time>");
    common::normalize(&images.replace_all(&content, "${1}<time>"))
}

fn response(environment: &Json, scenario: &Json) -> Json {
    let directory = tempfile::tempdir().unwrap();
    let mut instance = common::instance(environment, scenario, directory.path());
    let extensions = [typo3_bootstrap_package::extension()];
    let mut settings = ExtbaseSettings::new(extensions, Array::new(), Array::new());
    settings.page_renderer_hooks[0] = ["GoogleFontHook", "PreProcessHook"]
        .map(|class| format!("BK2K\\BootstrapPackage\\Hooks\\PageRenderer\\{class}->execute"))
        .to_vec();
    instance.set_extbase(settings);
    let time = |name: &str| scenario[name].as_i64().unwrap();
    let id = common::request_id(scenario["response"]["body"].as_str().unwrap());
    let globals = RequestGlobals {
        sim_access_time: time("simAccessTime"),
        ..RequestGlobals::at(time("execTime"), id)
    };
    let request = ServerRequest::get(scenario["url"].as_str().unwrap()).unwrap();
    let mut response = match Application::new(&instance).handle(request, globals) {
        Ok(response) => json!({"status": response.status, "body": body(&response.body)}),
        Err(Error::Exception { code, message }) => json!({"exception": code, "message": message}),
        Err(Error::Engine(message)) => json!({"exception": 0, "message": message}),
        Err(error) => json!({"error": error.to_string()}),
    };
    let files = directory
        .path()
        .join("typo3temp/assets/bootstrappackage/css");
    for file in std::fs::read_dir(files).into_iter().flatten().flatten() {
        let name = file.file_name().into_string().unwrap();
        // "-", the hash and the extension
        if let Some(name) = name
            .strip_suffix(".css")
            .map(|name| &name[..name.len() - 65])
        {
            response["css"][name] = css(&std::fs::read_to_string(file.path()).unwrap()).into();
        }
    }
    response
}

fn expected(name: &str, scenario: &Json) -> Json {
    let recorded = &scenario["response"];
    let mut expected = match recorded["exception"].is_null() {
        true => {
            json!({"status": recorded["status"], "body": body(recorded["body"].as_str().unwrap())})
        }
        false => json!({"exception": recorded["exception"], "message": recorded["message"]}),
    };
    for (file, content) in scenario["css"].as_object().into_iter().flatten() {
        let mut content = css(content.as_str().unwrap());
        for (original, own) in DIFFERENCES {
            content = content.replace(original, own);
        }
        expected["css"][file] = content.into();
    }
    // Both refuse the file, in their own words
    if name.starts_with("scss: ") && !expected["exception"].is_null() {
        expected["message"] = "refused".into();
    }
    expected
}

#[test]
fn pages_are_those_of_the_original() {
    let mut fixture = common::fixture("bootstrap-package.json");
    let shared = fixture["environment"]["shared"].take();
    let packages = fixture["environment"]["packages"].as_array_mut().unwrap();
    let is_original = |package: &&mut Json| package["key"] == "bootstrap_package";
    packages.iter_mut().find(is_original).unwrap()["realPath"] = FILES.into();
    fixture["environment"]["confVars"]["SYS"]["fluid"]["namespaces"] =
        json!({"bk2k": ["BK2K\\BootstrapPackage\\ViewHelpers"]});
    let only = std::env::var("SCENARIO").unwrap_or_default();
    let scenarios = fixture["scenarios"].as_object().unwrap();
    assert!(scenarios.len() > 180);
    let mut failures = Vec::new();
    for (name, scenario) in scenarios.iter().filter(|(name, _)| name.contains(&only)) {
        let mut scenario = scenario.clone();
        for part in ["database", "files"] {
            scenario[part] = shared[part].clone();
        }
        let expected = expected(name, &scenario);
        let mut actual = response(&fixture["environment"], &scenario);
        if expected["message"] == "refused" && actual["message"].is_string() {
            actual["message"] = "refused".into();
        }
        if actual != expected {
            failures.push(format!(
                "{name}:\n  expected {expected}\n  actual   {actual}"
            ));
        }
    }
    let count = failures.len();
    assert!(count == 0, "{count} differences:\n{}", failures.join("\n"));
}
