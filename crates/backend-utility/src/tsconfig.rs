//! `BackendUtility::getPagesTSconfig()`: the root line, the full page record and the `page.`
//! overrides of the user TSconfig for the `PageTsConfigFactory` of the host.

use std::rc::Rc;

use typo3_php::{Array, Value};

use crate::php::to_string;
use crate::{Context, Error};

/// `BackendUtility::getPagesTSconfig($pageUid)`: the page TSconfig of a page, with dots.
pub fn pages_ts_config(ctx: &Context<'_>, page_uid: i64) -> Result<Rc<Array>, Error> {
    if let Some(cached) = ctx.cached_page_ts_config(page_uid) {
        return Ok(cached);
    }
    let mut root_line = typo3_authentication::user::be_root_line(&ctx.auth, page_uid, "", &[])?;
    root_line.reverse();
    let overrides = page_overrides(ctx)?;
    let factory = (ctx.hooks.page_ts_config.as_ref())
        .ok_or_else(|| Error::unsupported("page TSconfig without a factory"))?;
    let last = root_line
        .last()
        .map_or(0, |page| crate::php::get_int(page, "uid"));
    let page = crate::record::get_record(ctx, "pages", &Value::Int(last), "*", "", true)?
        .unwrap_or_default();
    let array = Rc::new(factory(page_uid, &root_line, &page, &overrides)?);
    ctx.cache_page_ts_config(page_uid, array.clone());
    Ok(array)
}

/// The `page.` settings of the user TSconfig as TSconfig.
pub fn page_overrides(ctx: &Context<'_>) -> Result<String, Error> {
    let mut overrides = String::new();
    for (identifier, value) in flatten(&ctx.user_ts_config()?, "") {
        if let Some(path) = identifier.strip_prefix("page.") {
            overrides.push_str(&format!("{path} = {value}\n"));
        }
    }
    Ok(overrides)
}

/// `AstBuilder::flatten()` of a TypoScript array with dots: identifier paths with their values.
fn flatten(array: &Array, prefix: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (key, value) in array.iter() {
        let key = crate::php::to_string(&match key {
            typo3_php::Key::Int(i) => Value::Int(*i),
            typo3_php::Key::String(s) => Value::String(s.clone()),
        });
        match value {
            Value::Array(inner) => {
                let name = key.strip_suffix('.').unwrap_or(&key).replace('.', "\\.");
                out.extend(flatten(inner, &format!("{prefix}{name}.")));
            }
            other => {
                let name = key.replace('.', "\\.");
                out.push((format!("{prefix}{name}"), to_string(other)));
            }
        }
    }
    out
}

/// `mod.{module}` of the page TSconfig without dots (`PageContext::getModuleTsConfig()`).
pub fn module_ts_config(page_ts_config: &Array, module: &str) -> Array {
    match crate::php::path(page_ts_config, &["mod.", &format!("{module}.")]) {
        Some(Value::Array(config)) => crate::php::remove_dots_from_ts(config),
        _ => Array::new(),
    }
}
