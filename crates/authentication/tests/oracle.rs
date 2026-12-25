//! Compares codes of TOTP and QR codes with those recorded by
//! `Build/Scripts/rustOracle.sh authentication`.

use serde_json::Value as Json;
use typo3_authentication::Error;
use typo3_authentication::mfa::Totp;
use typo3_authentication::qr_code;

fn fixture(name: &str) -> Vec<Json> {
    let fixture: Json = serde_json::from_str(include_str!("fixtures/oracle.json")).unwrap();
    fixture[name].as_array().unwrap().clone()
}

fn text(json: &Json) -> &str {
    json.as_str().unwrap()
}

#[test]
fn codes_like_typo3() {
    for case in fixture("codes") {
        let secret = text(&case[0]);
        match Totp::new(secret).code(case[1].as_i64().unwrap()) {
            Ok(code) => assert_eq!(code, case[2], "{case}"),
            Err(Error::Exception { class, message, .. }) => {
                assert_eq!(class, case[2]["class"], "{case}");
                assert_eq!(message, case[2]["message"], "{case}");
            }
            Err(error) => panic!("{case}: {error:?}"),
        }
    }
}

#[test]
fn codes_of_neighbouring_periods_are_valid() {
    let totp = Totp::new("KRMVATZTJFZUC53FONXW2ZJB");
    let now = 1_700_000_010;
    for (period, is_valid) in [(-2, false), (-1, true), (0, true), (1, true), (2, false)] {
        let code = totp.code(now / 30 + period).unwrap();
        assert_eq!(totp.verify(&code, now).unwrap(), is_valid, "{period}");
        assert!(!totp.verify(&code[1..], now).unwrap());
        assert!(!totp.verify(&format!("{code}0"), now).unwrap());
    }
    assert!(!totp.verify("", now).unwrap());
}

#[test]
fn links_like_typo3() {
    for case in fixture("urls") {
        let totp = Totp::new("KRMVATZTJFZUC53FONXW2ZJB");
        assert_eq!(totp.auth_url(text(&case[0]), text(&case[1])), case[2]);
    }
}

#[test]
fn qr_codes_like_typo3() {
    for case in fixture("images") {
        assert_eq!(
            qr_code::svg(text(&case[0])).unwrap(),
            case[1],
            "{}",
            case[0]
        );
    }
}
