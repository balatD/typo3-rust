//! The fixture extensions of the request oracles, declared in Rust: `rust_oracle_extbase` of
//! this crate and upstream's `action_controller_test`, `action_controller_argument_test` and
//! `test_validators`.

mod backend;
mod events;
mod guarded;
mod plugin;
mod upstream;

#[path = "../upload_extension/mod.rs"]
mod upload_extension;

use typo3_extbase::Extension;

/// The full name of a class of `rust_oracle_extbase`.
macro_rules! class {
    ($name:literal) => {
        concat!("TYPO3\\CMS\\RustOracleExtbase\\", $name)
    };
}
pub(crate) use class;

pub fn extensions() -> Vec<Extension> {
    let own = Extension::new("rust_oracle_extbase")
        .controller(plugin::PluginController)
        .controller(plugin::OtherController)
        .controller(plugin::JsonController)
        .controller(plugin::PresetController)
        .controller(guarded::GuardedController)
        .controller(backend::ModuleController)
        .controller(backend::SecondController)
        .authorization(
            class!("Service\\AccessService"),
            "isAllowed",
            |context, _| guarded::is_member(context),
        );
    vec![
        upstream::action_controller_test(),
        upstream::action_controller_argument_test(),
        upload_extension::extbase_upload(),
        events::listeners(own).expect("the port dispatches these events"),
    ]
}
