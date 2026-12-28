//! Replays the requests recorded by `Build/Scripts/rustFunctionalOracle.sh` with the oracles
//! of `crates/redirects/oracle/`.

#[path = "../../backend/tests/common/mod.rs"]
mod common;
mod listeners;
#[path = "../../backend/tests/common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

fn replay(name: &str) {
    module_requests::replay(name, &|environment, instance| {
        let graphics = environment["confVars"]["GFX"].as_object().expect("GFX");
        let graphics = typo3_backend::snapshot::php_array(graphics);
        instance.set_fal(typo3_frontend::FalSettings {
            configuration: typo3_frontend::fal_configuration(
                &instance.system,
                &instance.backend,
                &graphics,
            ),
            case_sensitive_file_system: true,
            http_client: None,
        });
        let extensions = [typo3_redirects::extension(), listeners::extension()];
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
    });
}

#[test]
fn replays_hooks_of_the_data_handler() {
    replay("hooks.json");
}

#[test]
fn replays_requests_of_visitors() {
    replay("frontend.json");
}

#[test]
fn replays_changed_slugs() {
    replay("slugs.json");
}

#[test]
fn replays_modules() {
    replay("modules.json");
}

#[test]
fn replays_forms() {
    replay("forms.json");
}

#[test]
fn replays_commands() {
    replay("commands.json");
}

/// Their task types are part of the TCA, which `crates/configuration` compares.
#[test]
fn both_commands_can_be_tasks() {
    let registry = typo3_extbase::Registry::new([typo3_redirects::extension()]);
    let commands = registry.commands().iter();
    let schedulable: Vec<&str> = commands
        .filter(|(_, command)| command.is_schedulable)
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        schedulable,
        ["redirects:checkintegrity", "redirects:cleanup"]
    );
}

#[test]
fn rows_without_an_order_are_still_compared() {
    let table = |rows: &[&str]| {
        let rows = rows
            .iter()
            .map(|row| format!("<tr class=\"\">\n<td>{row}</td>\n</tr>\n"));
        module_requests::without_order_of_rows(&format!(
            "<table>{}</table>",
            rows.collect::<String>()
        ))
    };
    let expected = table(&["1 a", "2 b", "2 c"]);
    assert_eq!(table(&["2 c", "1 a", "2 b"]), expected);
    for (what, rows) in [
        ("missing", &["1 a", "2 b"][..]),
        ("additional", &["1 a", "2 b", "2 c", "2 c"]),
        ("changed", &["1 a", "2 b", "2 d"]),
        ("mixed up", &["1 a", "2 c", "2 c"]),
        ("exchanged values", &["1 b", "2 a", "2 c"]),
    ] {
        assert_ne!(table(rows), expected, "{what}");
    }
}
