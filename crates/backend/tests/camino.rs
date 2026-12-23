//! Replays editing a website with the default theme EXT:theme_camino recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/CaminoOracleTest.php` (Page
//! module, new content element wizard, forms of its content types and list items, page
//! properties, slug suggestions, moving content between columns, conditions, imports and
//! constants of page TSconfig) through the Rust entry point.

mod common;
#[path = "common/file_requests.rs"]
mod file_requests;

#[test]
fn replays_recorded_requests() {
    file_requests::replay("camino.json");
}
