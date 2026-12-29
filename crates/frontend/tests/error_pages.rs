//! Replays the requests recorded by
//! `Build/Scripts/rustFunctionalOracle.sh` with `ErrorPagesOracleTest.php` and `PageRedirectsOracleTest.php` of
//! `crates/frontend/oracle/`: errors on sites with error handlers, and pages of type "Link", "Shortcut" and
//! mount points, with the sessions, users and page cache entries after every request.

mod common;
#[path = "common/sequence.rs"]
mod sequence;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use std::rc::Rc;

use sequence::{run_scenario, user_functions};
use typo3_resource::online_media::{HttpAnswer, HttpClient};

/// `Classes/ErrorPageServer.php` of the fixture extension "rust_oracle_login" with the client that
/// follows its redirects.
#[derive(Debug)]
struct OtherServer;

impl HttpClient for OtherServer {
    fn get(&self, _: &str) -> Result<Option<Vec<u8>>, typo3_resource::Error> {
        unreachable!("error pages are requested with headers")
    }

    fn request(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpAnswer, String> {
        let html = "text/html; charset=utf-8";
        let answer = |status, content_type: &str, body: &str| {
            let content_type = Some(content_type).filter(|value| !value.is_empty());
            Ok(HttpAnswer {
                status,
                content_type: content_type.into_iter().map(str::to_string).collect(),
                body: body.into(),
            })
        };
        let target = url.split_once("//").map_or(url, |(_, target)| target);
        let path = target.split_once('/').map_or("", |(_, path)| path);
        match path.split('?').next().unwrap() {
            "ok" | "moved" => answer(200, html, "<p>Error page of another server</p>"),
            "plain" => answer(200, "text/plain", "Plain"),
            "untyped" => answer(200, "", "Untyped"),
            "empty" => answer(204, html, ""),
            "headers" => {
                let mut seen = format!(r#"{{"method":"GET","uri":"{}""#, url.replace('/', "\\/"));
                for name in ["Content-Type", "Requested-By"] {
                    let value = headers.iter().find(|(header, _)| *header == name);
                    let value = value.map_or(String::new(), |(_, value)| {
                        format!("\"{}\"", value.replace('/', "\\/"))
                    });
                    seen.push_str(&format!(r#","{name}":[{value}]"#));
                }
                answer(
                    200,
                    html,
                    &format!(r#"{seen},"User-Agent":["TYPO3"],"Cookie":[]}}"#),
                )
            }
            "refused" => Err("Connection refused".into()),
            "circle" => Err("Will not follow more than 5 redirects".into()),
            _ => answer(404, html, "Missing"),
        }
    }
}

fn differences(fixture: &serde_json::Value) -> Option<String> {
    let filter = std::env::var("SCENARIO").unwrap_or_default();
    let scenarios = fixture["scenarios"].as_object().unwrap();
    let scenarios = scenarios.iter().filter(|(name, _)| name.contains(&filter));
    let failures: Vec<String> = scenarios
        .flat_map(|(name, scenario)| {
            run_scenario(&fixture["environment"], name, scenario, &|instance| {
                instance.set_user_functions(user_functions());
                instance.set_fal(typo3_frontend::FalSettings {
                    configuration: typo3_frontend::fal_configuration(
                        &instance.system,
                        &instance.backend,
                        &typo3_php::Array::new(),
                    ),
                    case_sensitive_file_system: true,
                    http_client: Some(Rc::new(OtherServer)),
                });
            })
        })
        .collect();
    (!failures.is_empty()).then(|| failures.join("\n\n"))
}

#[test]
fn replays_error_pages() {
    common::replay_on_all("error-pages.json", differences);
}

#[test]
fn replays_redirects_of_pages() {
    common::replay_on_all("page-redirects.json", differences);
}

fn answer(
    handlers: &str,
    address: &str,
) -> Result<typo3_frontend::Response, typo3_frontend::Error> {
    let request = typo3_frontend::ServerRequest::get(address).unwrap();
    answer_of("http://website.local/", handlers, request)
}

/// The answer of a site with this base and these error handlers, without a network.
fn answer_of(
    base: &str,
    handlers: &str,
    request: typo3_frontend::ServerRequest,
) -> Result<typo3_frontend::Response, typo3_frontend::Error> {
    let fixture = common::fixture("error-pages.json");
    let environment = &fixture["environment"];
    let site = format!(
        "rootPageId: 1\nbase: '{base}'\nlanguages:\n  - {{languageId: 0, title: English, base: /, locale: en_US.UTF-8}}\nerrorHandling:\n{handlers}"
    );
    let boot = serde_json::json!({
        "database": environment["database"],
        "sites": {"oracle/config.yaml": site},
        "execTime": 1733400000,
    });
    let directory = tempfile::TempDir::new().unwrap();
    let instance = common::instance(environment, &boot, directory.path());
    instance.set_user_functions(user_functions());
    let visitor = "page.90 = COA_INT\npage.90.10 = TEXT\npage.90.10.dataWrap = [{GP:foo}/{getIndpEnv:REMOTE_ADDR}]";
    let template = format!("UPDATE sys_template SET config = config || '\n{visitor}'");
    instance.connection.execute_batch(&template).unwrap();
    let request_id = common::request_id("");
    let globals = typo3_frontend::RequestGlobals::at(1733400000, request_id);
    typo3_frontend::Application::new(&instance).handle(request, globals)
}

/// The original asks for the two pages in turns until its memory is used up.
#[test]
fn error_pages_that_lead_to_each_other_end() {
    let response = answer(
        "  - {errorCode: 404, errorHandler: Page, errorContentSource: 't3://page?uid=43'}
  - {errorCode: 403, errorHandler: Page, errorContentSource: 't3://page?uid=44'}\n",
        "http://website.local/nowhere",
    )
    .unwrap();
    assert_eq!(response.status, 404);
    let message = "the error page itself is not accessible";
    assert!(response.body.contains(message), "{}", response.body);
    let report = "leads to itself through other error pages";
    let reported = |problem: &String| problem.contains(report);
    assert!(response.problems.iter().any(reported));
}

/// This server would wait for its own answer.
#[test]
fn addresses_of_own_pages_are_answered_without_a_request() {
    let handler = |source: &str| {
        format!("  - {{errorCode: 404, errorHandler: Page, errorContentSource: '{source}'}}\n")
    };
    let missing = "http://website.local/nowhere";
    for source in ["not-found", "shortcut-error", "?id=40"] {
        let handler = handler(&format!("http://website.local/{source}"));
        let response = answer(&handler, missing).unwrap();
        assert_eq!(response.status, 404, "{source}");
        assert!(response.body.contains("Nothing here"), "{source}");
        let headers: Vec<_> = response.headers.all().keys().collect();
        assert_eq!(headers, ["Content-Type"], "{source}");
    }
    for source in ["members-error", "elsewhere"] {
        let handler = handler(&format!("http://website.local/{source}"));
        let response = answer(&handler, missing).unwrap();
        assert_eq!(response.status, 404, "{source}");
        let message = "the error page itself is not accessible";
        assert!(response.body.contains(message), "{source}");
    }
    let error = answer(&handler("https://external.example/ok"), missing).unwrap_err();
    assert!(error.to_string().contains("requests to other servers"));
}

/// A page as static route is requested like any other address. The recording has no server for it.
#[test]
fn pages_as_static_routes_are_answered_inside() {
    let routes = |source: &str| {
        format!("  []\nroutes:\n  - {{route: my-route, type: uri, source: '{source}'}}\n")
    };
    let address = "http://website.local/my-route";
    let response = answer(&routes("t3://page?uid=40"), address).unwrap();
    let headers: Vec<_> = response.headers.all().keys().collect();
    assert_eq!(response.status, 200);
    assert_eq!(headers, ["Content-Type"]);
    assert!(response.body.contains("Nothing here"));
    let response = answer(&routes("t3://page?uid=40&type=98"), address).unwrap();
    assert!(
        response.body.contains("</time>Not found\n"),
        "{}",
        response.body
    );
    let error = answer(&routes("t3://page?uid=43"), address).unwrap_err();
    assert!(
        error.to_string().contains("/members-error?type=0"),
        "{error}"
    );
}

/// Neither the host of the request nor another scheme, port or name makes an address the own one.
#[test]
fn only_configured_addresses_are_the_own_ones() {
    for (base, requested, source) in [
        (
            "/",
            "http://claimed.example/nowhere",
            "http://claimed.example/not-found",
        ),
        (
            "http://website.local/",
            "http://website.local/nowhere",
            "https://website.local/not-found",
        ),
        (
            "http://website.local/",
            "http://website.local/nowhere",
            "http://website.local:81/not-found",
        ),
        (
            "http://website.local/",
            "http://website.local/nowhere",
            "http://website.local.evil.example/not-found",
        ),
        (
            "http://website.local/sub/",
            "http://website.local/sub/nowhere",
            "http://website.local/subway",
        ),
    ] {
        let handler =
            format!("  - {{errorCode: 404, errorHandler: Page, errorContentSource: '{source}'}}\n");
        let request = typo3_frontend::ServerRequest::get(requested).unwrap();
        let error = answer_of(base, &handler, request).unwrap_err();
        let error = error.to_string();
        assert!(
            error.contains("requests to other servers"),
            "{source}: {error}"
        );
    }
}

/// The request for an own address has nothing of the visitor, that for a page has what the original passes on.
#[test]
fn own_addresses_are_requested_without_what_the_visitor_has() {
    for (source, expected) in [
        ("http://website.local/not-found", "[/0.0.0.0]"),
        ("t3://page?uid=40", "[posted/10.0.0.1]"),
    ] {
        let handler =
            format!("  - {{errorCode: 404, errorHandler: Page, errorContentSource: '{source}'}}\n");
        let address = "http://website.local/nowhere";
        let mut request = typo3_frontend::ServerRequest::get(address).unwrap();
        request.method = "POST".into();
        let body = [(
            typo3_site::Key::from("foo"),
            typo3_site::Value::from("posted"),
        )];
        request.parsed_body = Some(body.into_iter().collect());
        let address = request.server_params.get_mut("REMOTE_ADDR").unwrap();
        *address = "10.0.0.1".into();
        let response = answer_of("http://website.local/", &handler, request).unwrap();
        assert_eq!(response.status, 404);
        assert!(response.body.contains(expected), "{}", response.body);
    }
}

#[test]
fn a_class_without_rust_code_is_named_and_leaves_the_other_handlers() {
    let handlers =
        "  - {errorCode: 404, errorHandler: PHP, errorPhpClassFQCN: 'Vendor\\Site\\Handler'}
  - {errorCode: 403, errorHandler: Page, errorContentSource: 't3://page?uid=41'}\n";
    let error = answer(handlers, "http://website.local/nowhere").unwrap_err();
    assert_eq!(
        error,
        typo3_frontend::Error::Unsupported(
            "the page error handler Vendor\\Site\\Handler for the status 404".into()
        )
    );
    let response = answer(handlers, "http://website.local/members").unwrap();
    assert_eq!(response.status, 403);
    assert!(response.body.contains("Log in to see this"));
}

/// Recorded with `StaticRoutesOracleTest.php`.
#[test]
fn replays_static_routes() {
    common::replay_on_all("static-routes.json", differences);
}

/// Recorded with `RouteEnhancersOracleTest.php`.
#[test]
fn replays_route_enhancers() {
    common::replay_on_all("route-enhancers.json", differences);
}

/// Recorded with `MountPointLinksOracleTest.php`.
#[test]
fn replays_links_through_mount_points() {
    common::replay_on_all("mount-point-links.json", differences);
}
