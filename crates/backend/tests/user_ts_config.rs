//! Replays the user TSconfig recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/UserTsConfigOracleTest.php`:
//! conditions, imports, included files, groups, and what they decide about rights and logins.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "common/tsconfig_extension.rs"]
mod tsconfig_extension;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use serde_json::Value as Json;
use typo3_frontend::Instance;

fn prepare(environment: &Json, instance: &mut Instance) {
    let extensions = [tsconfig_extension::extension()];
    instance.set_extbase(typo3_backend::snapshot::extbase(environment, extensions));
}

#[test]
fn replays_recorded_requests() {
    module_requests::replay("user-tsconfig.json", &prepare);
}
