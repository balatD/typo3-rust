//! `crates/redirects/oracle/Extensions/rust_oracle_redirects` in Rust.

use typo3_console::Verbosity;
use typo3_extbase::command::{CommandContext, Input, Output};
use typo3_extbase::mvc::{Response, RouteContext};
use typo3_extbase::{Error, Extension, Registry, Result};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};
use typo3_redirects::event::{
    BeforeRedirectMatchDomainEvent, ModifyRedirectManagementControllerViewDataEvent,
    RedirectIntegrityCheckEvent, RedirectWasHitEvent,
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
        .listen(|event: &mut RedirectIntegrityCheckEvent, _| {
            let path = event.redirect.at(&["source_path"]).and_then(Value::as_str);
            event.integrity_status = match path.unwrap_or_default() {
                "/listener/status" => Some("found_by_listener".into()),
                "/listener/known" => Some("shadowed".into()),
                "/listener/none" => Some("no_conflict".into()),
                _ => None,
            };
            Ok(())
        })
        .backend_route(
            "TYPO3\\CMS\\RustOracleRedirects\\CommandController::run",
            run_command,
        )
}

fn run_command(context: &RouteContext) -> Result<Response> {
    let body = context.request.parsed_body.clone().unwrap_or_default();
    let name = body.at(&["command"]).and_then(Value::as_str);
    let tokens = match body.at(&["tokens"]) {
        Some(Value::Array(tokens)) => tokens.clone(),
        _ => Array::new(),
    };
    let tokens = tokens.values().filter_map(Value::as_str);
    let tokens: Vec<String> = tokens.map(str::to_string).collect();
    let registry = Registry::new([typo3_redirects::extension()]);
    let command = &registry.commands()[name.unwrap_or_default()];
    let output = Output::buffer(Verbosity::Normal, false);
    let host = CommandContext {
        extbase: context.extbase,
        host: context.host,
    };
    let input = Input::from_tokens(&tokens, command.definition.clone()).map_err(Error::from);
    let code = input.and_then(|mut input| (command.run)(&host, &mut input, &output));
    let mut result = Array::new();
    match code {
        Ok(code) => {
            result.insert("code", code);
            result.insert("output", output.fetch());
        }
        Err(Error::Exception(exception)) => {
            result.insert("exception", exception.class.to_string());
            result.insert("code", exception.code);
            if exception.class != "Doctrine\\DBAL\\Exception" {
                result.insert("message", exception.message);
            }
        }
        Err(error) => return Err(error),
    }
    let json = typo3_php::format::json_encode(&result.into(), 1 | 2 | 4 | 8 | 64).unwrap();
    Ok(Response::new("application/json; charset=utf-8", json))
}
