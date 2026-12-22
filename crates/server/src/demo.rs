//! The user functions of the demo sitepackage (`demo/Extensions/rust_demo/Classes/`), which
//! upstream runs as PHP.

use std::rc::Rc;

use typo3_frontend::{Error, UserFunctions, Value};

pub(crate) fn user_functions() -> UserFunctions {
    let mut functions = UserFunctions::default();
    functions.register(
        "TYPO3\\CMS\\RustDemo\\LoginForm->requestToken",
        Rc::new(|renderer, _, _| {
            renderer
                .request()
                .request_token("core/user-auth/fe", Default::default())
                .map(Value::String)
                .ok_or_else(|| Error::Unsupported("request token outside of a request".into()))
        }),
    );
    functions
}
