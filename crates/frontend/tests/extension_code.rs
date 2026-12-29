//! Replays the requests recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ExtensionCodeOracleTest.php` with the Rust
//! code of the extension: a data processor, functions for conditions and hooks of the page renderer.

mod common;
#[path = "common/sequence.rs"]
mod sequence;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use sequence::{run_scenario, user_functions};
use typo3_condition::{ConditionProvider, Exception, typo3_php};
use typo3_extbase::Extension;
use typo3_frontend::extension::{DataProcessing, FrontendExtension};
use typo3_frontend::{ContentObjectRenderer, Error, ExtbaseSettings};
use typo3_php::{Array, Key, Value};

const NAMESPACE: &str = "TYPO3\\CMS\\RustOracleCode\\";

fn string_keys<'k>(keys: impl Iterator<Item = &'k Key>) -> String {
    let names = keys.filter_map(|key| match key {
        Key::String(name) => Some(String::from_utf8_lossy(name).into_owned()),
        Key::Int(_) => None,
    });
    names.collect::<Vec<_>>().join(",")
}

/// `NotesProcessor`
fn notes(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &DataProcessing<'_>,
    mut data: Array,
) -> Result<Array, Error> {
    if !configuration.applies(renderer)? {
        return Ok(data);
    }
    if configuration.processor.get("fail").is_some() {
        return Err(Error::Exception {
            code: 1766400001,
            message: "Oracle processor".into(),
        });
    }
    let name = configuration.text(renderer, "as", "notes")?;
    let text = configuration.text(renderer, "text", "none")?;
    let uid = renderer
        .data
        .get("uid")
        .map_or("0".into(), |uid| uid.to_php_string());
    let names = |typoscript: &typo3_typoscript::TypoScriptArray| {
        typoscript.keys().cloned().collect::<Vec<_>>().join(",")
    };
    let notes: Array = [
        ("text", text),
        ("record", format!("{}:{uid}", renderer.current_table())),
        ("known", string_keys(data.keys())),
        ("object", names(configuration.content_object)),
        ("own", names(configuration.processor)),
    ]
    .into_iter()
    .map(|(name, value)| (name, Value::from(value)))
    .collect();
    data.insert(name.as_str(), notes);
    Ok(data)
}

fn condition_functions(site_of_page: &typo3_condition::SiteOfPage) -> ConditionProvider {
    let site_of_page = site_of_page.clone();
    let numbers: Array = [Value::Int(1), Value::Int(2)].into_iter().collect();
    let variable: Array = [("name", Value::from("code")), ("numbers", numbers.into())]
        .into_iter()
        .collect();
    ConditionProvider::new("typoscript")
        .variable("oracle", variable.into())
        .function("oracleSite", move |variables, arguments| {
            let page = match variables.get(&Key::from("page")) {
                Some(Value::Array(page)) => page.get(&Key::from("uid")).cloned(),
                _ => None,
            };
            let page = page.map_or(0, |uid| typo3_frontend::extension::php_int(&uid));
            Ok(match site_of_page(page) {
                Some(site) => Value::from(site.identifier.as_str()),
                None => arguments.into_iter().next().unwrap_or("none".into()),
            })
        })
        .function("oracleFail", |_, _| {
            let message = "Oracle condition";
            Err(Exception::new("RuntimeException", 1766400002, message))
        })
}

fn extension() -> Extension {
    let name = |name: &str| format!("{NAMESPACE}{name}");
    Extension::new("rust_oracle_code")
        .data_processor(&name("NotesProcessor"), Some("oracle-notes"), notes)
        .condition_provider(condition_functions)
        .page_renderer_pre_process(&name("PageRendererHooks->before"), |_, assets| {
            for files in [&mut *assets.css_libs, &mut *assets.css_files] {
                *files = std::mem::take(files)
                    .into_iter()
                    .map(|(name, mut entry)| match name.contains("before.css") {
                        true => {
                            entry.file = entry.file.replace("before.css", "after.css");
                            entry.options.media = "print".into();
                            (entry.file.clone(), entry)
                        }
                        false => (name, entry),
                    })
                    .collect();
            }
            assets.header_data.push(format!(
                "<!-- before: {} {} {} -->",
                assets.js_files.len(),
                assets.js_inline.len(),
                assets.css_inline.len()
            ));
            Ok(())
        })
        .page_renderer_post_process(&name("PageRendererHooks->after"), |_, assets| {
            *assets.css_files = assets
                .css_files
                .replace("<link ", "<link data-oracle=\"1\" ");
            assets.header_data.push(format!(
                "<!-- after: {} {} {} {} -->",
                assets.css_libs.len(),
                assets.js_libs.len(),
                assets.js_footer_files.len(),
                assets.js_footer_inline.len()
            ));
            assets.footer_data.push("<!-- footer -->".into());
            Ok(())
        })
}

fn differences(fixture: &serde_json::Value) -> Option<String> {
    let mut fixture = fixture.clone();
    common::record_fixture_mtimes(&mut fixture, "rust_oracle_code");
    let hooks = &fixture["environment"]["pageRendererHooks"];
    let hooks: [Vec<String>; 2] = serde_json::from_value(hooks.clone()).unwrap();
    let filter = std::env::var("SCENARIO").unwrap_or_default();
    let scenarios = fixture["scenarios"].as_object().unwrap();
    let scenarios = scenarios.iter().filter(|(name, _)| name.contains(&filter));
    let failures: Vec<String> = scenarios
        .flat_map(|(name, scenario)| {
            run_scenario(&fixture["environment"], name, scenario, &|instance| {
                instance.set_user_functions(user_functions());
                let mut settings = ExtbaseSettings::new([extension()], Array::new(), Array::new());
                settings.page_renderer_hooks = hooks.clone();
                instance.set_extbase(settings);
            })
        })
        .collect();
    (!failures.is_empty()).then(|| failures.join("\n\n"))
}

#[test]
fn replays_pages_with_code_of_an_extension() {
    common::replay_on_all("extension-code.json", differences);
}
