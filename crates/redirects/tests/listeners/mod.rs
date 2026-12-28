//! `crates/redirects/oracle/Extensions/rust_oracle_redirects` in Rust.

use typo3_extbase::Extension;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};
use typo3_redirects::event::{
    BeforeRedirectMatchDomainEvent, ModifyRedirectManagementControllerViewDataEvent,
    RedirectWasHitEvent,
};

fn redirect(target: String) -> Array {
    let mut redirect: Array = [
        ("uid", 900),
        ("target_statuscode", 302),
        ("force_https", 0),
        ("disable_hitcount", 1),
        ("keep_query_parameters", 1),
    ]
    .into_iter()
    .collect();
    redirect.insert("target", target.as_str());
    redirect
}

pub fn extension() -> Extension {
    Extension::new("rust_oracle_redirects")
        .listen_to_core(|event: &mut BeforeRedirectMatchDomainEvent, _| {
            let host = event.match_domain_name.as_str();
            match (event.path.as_str(), host) {
                ("/listener/match", _) => {
                    let target = format!(
                        "https://{}.example/{host}{}?{}",
                        event.domain, event.path, event.query
                    );
                    event.matched_redirect = Some(redirect(target));
                }
                ("/listener/any host", "*") => {
                    let target = "https://listener.example/".to_string();
                    event.matched_redirect = Some(redirect(target));
                }
                ("/listener/empty", _) => event.matched_redirect = Some(Array::new()),
                _ => {}
            }
            Ok(())
        })
        .listen_to_core(|event: &mut RedirectWasHitEvent, _| {
            if event.request.uri.path == "/listener/response" {
                let source = event.matched_redirect.at(&["source_path"]);
                let source = source.and_then(Value::as_str).unwrap_or_default();
                let value = format!("{source} to {}", event.target_url);
                event.response.status = 308;
                event.response.headers.push(("X-Listener".into(), value));
            }
            Ok(())
        })
        .listen(
            |event: &mut ModifyRedirectManagementControllerViewDataEvent, _| {
                if event.request.query_params.at(&["listener"]).is_none() {
                    return Ok(());
                }
                let named = |name: &str, value: Value| -> Array {
                    let entry: Array = [(name, value)].into_iter().collect();
                    [Value::Array(entry)].into_iter().collect()
                };
                event.redirects = event.redirects.values().take(1).cloned().collect();
                event.hosts = named("name", "listener.example".into());
                event.status_codes = named("code", 399.into());
                event.creation_types = [(7i64, Value::from("By a <listener>"))]
                    .into_iter()
                    .collect();
                event.integrity_status_codes = [("listened", "Listened")].into_iter().collect();
                let mut creator = Array::new();
                creator.insert("label", "Listener");
                creator.insert("avatar", "");
                creator.insert("filterValue", 77);
                event.creators.insert(77i64, creator);
                event.show_hit_counter = !event.show_hit_counter;
                Ok(())
            },
        )
}
