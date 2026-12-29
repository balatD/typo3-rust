//! The providers of multi-factor authentication without the controllers, which refuse most of this
//! before they ask a provider.

use std::cell::RefCell;

use typo3_authentication::mfa::{Provider, Submission, Totp, UserProviders};
use typo3_authentication::security::HashService;
use typo3_authentication::{Context, Database};
use typo3_core::{Environment, PackageManager, Tca};
use typo3_php::{Array, Value};

const NOW: i64 = 1_700_000_010;
const SECRET: &str = "KRMVATZTJFZUC53FONXW2ZJB";
const RECOVERY_CODE: &str = "11111111";

/// Runs `test` with a user whose properties `change` has changed. Both providers are active.
fn with_user(change: impl Fn(&mut serde_json::Value), test: impl Fn(&mut UserProviders<'_, '_>)) {
    let connection = typo3_database::Connection::open_in_memory().unwrap();
    connection
        .execute_batch("CREATE TABLE be_users (uid INTEGER, mfa BLOB)")
        .unwrap();
    let (empty, tca) = (Array::new(), Tca::default());
    let class = "TYPO3\\CMS\\Core\\Crypto\\PasswordHashing\\BcryptPasswordHash";
    let array = |name: &str, value: Value| -> Array { [(name, value)].into_iter().collect() };
    let mut hashing = array("className", class.into());
    hashing.insert("options", Array::new());
    let backend = array("passwordHashing", hashing.into());
    let algorithms: Array = [Value::from(class)].into_iter().collect();
    let system = array("availablePasswordHashAlgorithms", algorithms.into());
    let ctx = Context {
        database: Database {
            connection: &connection,
            tca: &tca,
        },
        backend: &backend,
        system: &system,
        frontend: &empty,
        hash: &HashService {
            encryption_key: "key".into(),
        },
        environment: &Environment::default(),
        packages: &PackageManager::default(),
        tca: &tca,
        application_context: "Production",
        env: &Default::default(),
        exec_time: NOW,
        now: NOW,
        remote_address: "",
        log_ip: String::new(),
        security: &RefCell::default(),
        form_protection_token: &RefCell::default(),
        events: &Default::default(),
    };
    let factory = ctx.password_hash_factory();
    let hash = factory.default_hash_instance("BE").unwrap();
    let hash = hash.hashed_password(RECOVERY_CODE.as_bytes()).unwrap();
    let mut mfa = serde_json::json!({
        "totp": {"secret": SECRET, "active": true, "attempts": 2},
        "recovery-codes": {"codes": [hash.unwrap()], "active": true, "attempts": 2},
    });
    change(&mut mfa);
    let mut user: Array = [("uid", Value::Int(1)), ("mfa", mfa.to_string().into())]
        .into_iter()
        .collect();
    test(&mut UserProviders {
        ctx: &ctx,
        user: &mut user,
        table: "be_users",
    });
}

/// Whether the right code of each provider is accepted, and whether the attempt changed the user.
fn verify_right_codes(change: impl Fn(&mut serde_json::Value)) -> [(bool, bool); 2] {
    let codes = [
        (
            Provider::Totp,
            "totp",
            Totp::new(SECRET).code(NOW / 30).unwrap(),
        ),
        (Provider::RecoveryCodes, "rc", RECOVERY_CODE.to_owned()),
    ];
    codes.map(|(provider, name, code)| {
        let result = RefCell::new((false, false));
        with_user(&change, |providers| {
            let body: Array = [(name, code.as_str())].into_iter().collect();
            let request = Submission {
                query: &Array::new(),
                body: Some(&body),
            };
            let before = format!("{:?}", providers.user);
            let is_valid = providers.verify(provider, request).unwrap();
            *result.borrow_mut() = (is_valid, before != format!("{:?}", providers.user));
        });
        result.into_inner()
    })
}

#[test]
fn right_codes_are_accepted() {
    assert_eq!(verify_right_codes(|_| {}), [(true, true); 2]);
}

#[test]
fn locked_providers_refuse_right_codes() {
    let verdicts = verify_right_codes(|mfa| {
        mfa["totp"]["attempts"] = 3.into();
        mfa["recovery-codes"]["attempts"] = 3.into();
    });
    assert_eq!(verdicts, [(false, false); 2]);
}

#[test]
fn inactive_providers_refuse_right_codes() {
    let verdicts = verify_right_codes(|mfa| {
        mfa["totp"]["active"] = false.into();
        mfa["recovery-codes"]["active"] = false.into();
    });
    assert_eq!(verdicts, [(false, false); 2]);
    // Recovery codes need another active provider.
    let verdicts = verify_right_codes(|mfa| mfa["totp"]["active"] = false.into());
    assert_eq!(verdicts, [(false, false); 2]);
}

#[test]
fn locked_providers_cannot_be_changed() {
    let lock = |mfa: &mut serde_json::Value| mfa["totp"]["attempts"] = 3.into();
    with_user(lock, |providers| {
        let body: Array = [("name", "New name")].into_iter().collect();
        let request = Submission {
            query: &Array::new(),
            body: Some(&body),
        };
        let change = providers.update(Provider::Totp, request).unwrap();
        assert!(!change.is_done);
        assert!(providers.properties().get(Provider::Totp, "name").is_none());
    });
}
