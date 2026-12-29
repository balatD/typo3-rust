//! What a page leaves out without failing is among the problems of the response. There is no recording: TYPO3
//! runs the PHP code that has no Rust code here.

mod common;

/// The response of the page "Public" with this TypoScript behind that of an empty page.
fn response(type_script: &str) -> typo3_frontend::Response {
    let fixture = common::fixture("extension-files.json");
    let site = "rootPageId: 1\nbase: 'http://website.local/'\nlanguages:\n  - {languageId: 0, title: English, base: /, locale: en_US.UTF-8}\n";
    let boot = serde_json::json!({
        "database": fixture["environment"]["database"],
        "sites": {"oracle/config.yaml": site},
        "execTime": 1733400000,
    });
    let directory = tempfile::TempDir::new().unwrap();
    let instance = common::instance(&fixture["environment"], &boot, directory.path());
    let mut functions = typo3_frontend::UserFunctions::default();
    let known: typo3_frontend::UserFunction =
        std::rc::Rc::new(|_, _, _| Ok(typo3_frontend::Value::from("known")));
    functions.register("Vendor\\Site\\Functions->known", known);
    instance.set_user_functions(functions);
    let type_script = format!("page >\npage = PAGE\n{type_script}").replace('\'', "''");
    let template = format!("UPDATE sys_template SET config = '{type_script}'");
    instance.connection.execute_batch(&template).unwrap();
    let request = typo3_frontend::ServerRequest::get("http://website.local/public").unwrap();
    let globals = typo3_frontend::RequestGlobals::at(1733400000, common::request_id(""));
    typo3_frontend::Application::new(&instance)
        .handle(request, globals)
        .unwrap()
}

#[test]
fn user_functions_without_rust_code_are_reported_once() {
    let response = response(
        "page.10 = USER
page.10.userFunc = Vendor\\Site\\Functions->content
page.20 = USER_INT
page.20.userFunc = Vendor\\Site\\Functions->uncached
page.30 = TEXT
page.30.value = before
page.30.preUserFunc = Vendor\\Site\\Functions->change
page.40 = TEXT
page.40.value = after
page.40.postUserFunc = Vendor\\Site\\Functions->change
page.50 = TEXT
page.50.value = x
page.50.postUserFunc = Vendor\\Site\\Functions->known
page.60 = TEXT
page.60.value = last
page.60.postUserFuncInt = Vendor\\Site\\Functions->later",
    );
    assert_eq!(response.status, 200);
    let body = response.body.split("<body>").nth(1).unwrap();
    assert!(body.contains("beforeafterknownlast"), "{body}");
    assert_eq!(
        response.problems,
        [
            "Left out: the user function Vendor\\Site\\Functions->content",
            "Left out: the user function Vendor\\Site\\Functions->change",
            "Left out: the user function Vendor\\Site\\Functions->uncached",
            "Left out: the user function Vendor\\Site\\Functions->later",
        ]
    );
}

/// Extensions provide functions and variables for conditions in PHP. Without them the condition never matches.
#[test]
fn conditions_that_cannot_be_parsed_are_reported() {
    let response = response(
        "page.10 = TEXT
page.10.value = default
[isShop(\"a\")]
page.10.value = shop
[global]
[isShop(\"a\")]
page.20.value = shop
[global]
[shop.country == \"de\"]
page.10.value = country
[global]
[page[\"uid\"] == 2]
page.10.value = page
[global]",
    );
    assert!(response.body.contains("page"));
    let problems: Vec<&str> = response.problems.iter().map(String::as_str).collect();
    assert_eq!(problems.len(), 2, "{problems:#?}");
    let start = "TypoScript condition [isShop(\"a\")] could not be parsed: The function \"isShop\" does not exist";
    assert!(problems[0].starts_with(start), "{problems:#?}");
    let start = "TypoScript condition [shop.country == \"de\"] could not be parsed: Variable \"shop\" is not valid";
    assert!(problems[1].starts_with(start), "{problems:#?}");
}

/// Page 13 is a shortcut to a page with access restrictions: the original asks for the login page of the login
/// page and never ends.
#[test]
fn a_login_page_with_access_restrictions_does_not_loop() {
    let response = response(
        "config.typolinkLinkAccessRestrictedPages = 13
page.10 = TEXT
page.10.value = Members
page.10.typolink.parameter = 3",
    );
    assert_eq!(response.status, 200);
    let problem =
        "config.typolinkLinkAccessRestrictedPages leads to a page with access restrictions";
    assert_eq!(response.problems, [problem]);
}
