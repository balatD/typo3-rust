//! `GuardedController` and `AccessService`.

use typo3_extbase::Result;
use typo3_extbase::mvc::{ActionArguments, ActionContext, Controller, Response};
use typo3_extbase::reflection::{Authorize, AuthorizeCallback, ClassSchema, Method, RateLimit};
use typo3_php::Value;

use super::class;

/// `AccessService::isAllowed()`.
pub fn is_member(context: &ActionContext) -> Result<bool> {
    let user = context
        .extbase
        .services()
        .fluid()
        .services()
        .frontend_user
        .id;
    let connection = context.extbase.services().connection();
    let rows = connection
        .fetch_all(
            "SELECT username FROM fe_users WHERE uid = :uid",
            &[(":uid".to_owned(), typo3_database::Value::Int(user))],
        )
        .expect("the users of the fixture");
    Ok(rows.first().and_then(|row| row.get("username"))
        == Some(&typo3_database::Value::Text("member".into())))
}

pub struct GuardedController;

fn groups(groups: Vec<Value>) -> Authorize {
    Authorize {
        require_groups: groups,
        ..Authorize::default()
    }
}

fn login() -> Authorize {
    Authorize {
        require_login: true,
        ..Authorize::default()
    }
}

fn callback(callback: AuthorizeCallback) -> Authorize {
    Authorize {
        callback: Some(callback),
        ..Authorize::default()
    }
}

fn may_pass() -> AuthorizeCallback {
    AuthorizeCallback::Method("mayPass".into())
}

impl Controller for GuardedController {
    fn schema(&self) -> ClassSchema {
        let service =
            AuthorizeCallback::Class(class!("Service\\AccessService").into(), "isAllowed".into());
        ClassSchema::controller(class!("Controller\\GuardedController"))
            .method(Method::action("openAction"))
            .method(Method::action("loginAction").authorize(login()))
            .method(Method::action("groupAction").authorize(groups(vec![2.into()])))
            .method(Method::action("groupNameAction").authorize(groups(vec!["Premium".into()])))
            .method(Method::action("groupsAction").authorize(groups(vec![
                99.into(),
                "Nobody".into(),
                "1".into(),
            ])))
            .method(Method::action("callbackAction").authorize(callback(may_pass())))
            .method(Method::action("serviceAction").authorize(callback(service)))
            .method(
                Method::action("severalAction")
                    .authorize(login())
                    .authorize(Authorize {
                        callback: Some(may_pass()),
                        ..groups(vec![1.into()])
                    }),
            )
            .method(Method::action("limitedAction").rate_limit(RateLimit {
                limit: 2,
                interval: "10 minutes".into(),
                ..RateLimit::default()
            }))
            .method(
                Method::action("limitedWithMessageAction")
                    .rate_limit(RateLimit {
                        limit: 1,
                        interval: "1 hour".into(),
                        message: "limited".into(),
                        ..RateLimit::default()
                    })
                    .authorize(callback(may_pass())),
            )
    }

    fn authorize(
        &self,
        callback: &str,
        context: &ActionContext,
        _: &ActionArguments,
    ) -> Result<bool> {
        assert_eq!(callback, "mayPass");
        Ok(context.request.argument("pass").and_then(Value::as_str) == Some("yes"))
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        _: &ActionArguments,
    ) -> Result<Response> {
        let action = method.trim_end_matches("Action");
        context.html_response(Some(&format!("<p>{action} allowed</p>")))
    }
}
