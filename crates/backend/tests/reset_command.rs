//! Replays the command `backend:resetpassword`, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/ResetCommandOracleTest.php`.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

fn prepare(environment: &serde_json::Value, instance: &mut typo3_frontend::Instance) {
    let log = instance
        .environment
        .real_path("/instance/typo3temp/var/log");
    std::fs::create_dir_all(log).unwrap();
    let extensions = [typo3_backend::extension()];
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
}

#[test]
fn the_command_sends_the_mails_of_the_original() {
    // The width of the recorded terminal
    // SAFETY: the only test of this process
    unsafe { std::env::set_var("COLUMNS", "80") };
    module_requests::replay("reset-command.json", &prepare);
}

/// TYPO3 sends "https://www.example.com/cms/typo3/typo3/login/…" for the address its help names.
#[test]
fn the_address_of_the_backend_leads_to_the_backend() {
    let fixture = module_requests::fixture("reset-command.json");
    let directory = tempfile::TempDir::new().unwrap();
    let (instance, backend) =
        module_requests::instance_of(&fixture, "mails", directory.path(), &prepare);
    let globals = &fixture["scenarios"]["mails"]["steps"][0]["response"]["globals"];
    let url = "https://www.example.com/cms/typo3/";
    let tokens = ["backend:resetpassword", url, "editor@example.com"];
    let (code, ..) = module_requests::run_command(&instance, &backend, globals, &tokens);
    assert_eq!(code, Ok(0));
    let mails = directory.path().join("typo3temp/var/log/mails.mbox");
    let mails = std::fs::read_to_string(mails)
        .unwrap()
        .replace("=\r\n", "")
        .replace("=\n", "");
    let link = "https://www.example.com/cms/typo3/login/password-reset/validate";
    assert!(mails.contains(link), "{mails}");
}
