//! `ExpressionLanguage/`: `siteSetting()` and the variables for conditions.

use typo3_condition::objects::site_value;
use typo3_condition::{ConditionProvider, SiteOfPage};
use typo3_php::{Key, Value};

/// `ConditionProvider` with `FunctionsProvider`.
pub fn provider(site_of_page: &SiteOfPage) -> ConditionProvider {
    let site_of_page = site_of_page.clone();
    ConditionProvider::new("typoscript").function("siteSetting", move |variables, arguments| {
        let mut arguments = arguments.into_iter();
        let name = match arguments.next() {
            Some(Value::String(name)) => String::from_utf8_lossy(&name).into_owned(),
            _ => String::new(),
        };
        let default = arguments.next().unwrap_or(Value::Null);
        let page = match variables.get(&Key::from("page")) {
            Some(Value::Array(page)) => page.get(&Key::from("uid")).cloned(),
            _ => None,
        };
        let page = page.map_or(0, |uid| typo3_frontend::extension::php_int(&uid));
        let site = (page > 0).then(|| site_of_page(page)).flatten();
        let setting = site.and_then(|site| site.settings.get(&name).map(site_value));
        Ok(setting.unwrap_or(default))
    })
}
