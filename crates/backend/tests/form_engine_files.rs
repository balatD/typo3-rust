//! Replays the FAL parts of the backend around FormEngine recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/FormEngineFilesOracleTest.php`
//! (file fields with their file references and AJAX routes, the image manipulation wizard, the
//! element browser, thumbnails and their processing, file metadata, the file editor) through
//! the Rust entry point.

mod common;
#[path = "common/file_requests.rs"]
mod file_requests;

#[test]
fn replays_recorded_requests() {
    file_requests::replay("form-engine-files.json");
}
