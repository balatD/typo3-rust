//! The evaluators handed to `typo3-site` (base variants) and `typo3-routing` (`limitToPages`).

use std::rc::Rc;

use typo3_condition::objects::{
    Aspects, Context, DateTimeAspect, LanguageAspect, UserAspect, VisibilityAspect,
    WorkspaceAspect, to_site_array,
};
use typo3_condition::typo3_php::datetime::{DateTime, TimeZone};
use typo3_condition::typo3_php::{Array, Value};
use typo3_condition::typo3_site::Site;
use typo3_condition::{Environment, routing_evaluator, site_evaluator};
use typo3_page::{Field, Record};

fn environment(application_context: &str) -> Environment {
    Environment {
        application_context: application_context.to_string(),
        version: "14.3.13".to_string(),
        branch: "14.3".to_string(),
        dev_ip_mask: String::new(),
        features: Array::new(),
        env: Array::new(),
        packages: vec!["core".to_string()],
        context: Rc::new(Context::new(Aspects {
            date: DateTimeAspect::new(DateTime::new(1_700_000_000, TimeZone::Utc)),
            visibility: VisibilityAspect::default(),
            frontend_user: UserAspect::default(),
            backend_user: UserAspect::default(),
            workspace: WorkspaceAspect::default(),
            language: LanguageAspect::default(),
        })),
        extensions: Vec::new(),
    }
}

fn site(environment: &Environment) -> Site {
    let variant = |base: &str, condition: &str| -> Value {
        Value::Array(
            [
                ("base", Value::from(base)),
                ("condition", Value::from(condition)),
            ]
            .into_iter()
            .collect(),
        )
    };
    let language: Array = [
        ("languageId", Value::Int(0)),
        ("locale", Value::from("en_US.UTF-8")),
        ("base", Value::from("/")),
    ]
    .into_iter()
    .collect();
    let variants = [
        variant("https://broken.example.com/", "not an expression"),
        variant(
            "https://dev.example.com/",
            r#"applicationContext == "Development""#,
        ),
    ];
    let configuration: Array = [
        ("base", Value::from("https://example.com/")),
        ("baseVariants", Value::Array(variants.into_iter().collect())),
        (
            "languages",
            Value::Array([Value::Array(language)].into_iter().collect()),
        ),
    ]
    .into_iter()
    .collect();
    Site::new(
        "main",
        1,
        to_site_array(&configuration),
        None,
        None,
        None,
        &mut site_evaluator(environment),
    )
    .unwrap()
}

#[test]
fn site_base_variants_use_the_site_context() {
    assert_eq!(
        site(&environment("Production")).base.to_string(),
        "https://example.com/"
    );
    assert_eq!(
        site(&environment("Development")).base.to_string(),
        "https://dev.example.com/"
    );
}

#[test]
fn routing_expressions_see_page_site_and_language() {
    let environment = environment("Production");
    let site = site(&environment);
    let page: Record = [("uid", Field::Int(5)), ("title", Field::from("Features"))]
        .into_iter()
        .map(|(column, field)| (column.to_string(), field))
        .collect();
    let evaluate = routing_evaluator(&environment);
    let language = &site.languages[&0];
    let expression = r#"page["uid"] == 5 && page["title"] == "Features" && site.getIdentifier() == "main" && siteLanguage.getLanguageId() == 0"#;
    assert_eq!(evaluate(expression, &page, &site, language), Ok(true));
    assert_eq!(
        evaluate(r#"page["uid"] == 6"#, &page, &site, language),
        Ok(false)
    );
    // The routing context has no TYPO3 condition functions.
    let error = evaluate(r#"site("identifier")"#, &page, &site, language).unwrap_err();
    assert_eq!(
        error.class,
        "Symfony\\Component\\ExpressionLanguage\\SyntaxError"
    );
}
