//! The TCA of sets of system extensions equals what `TcaFactory` computes.

mod common;
#[path = "common/recordings.rs"]
mod recordings;

#[test]
fn tca_of_system_extensions_equals_the_original() {
    let wrong = recordings::wrong_tca(&recordings::sysext);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
