//! `BackendUtility::getPagesTSconfig()` with `PageTsConfigFactory` and `TsConfigTreeBuilder`:
//! the `page.tsconfig` files of the packages, the `TSconfig` field of the pages in the root line
//! and the `page.` overrides of the user TSconfig. Site sets and site `page.tsconfig` files,
//! `tsconfig_includes` of pages, conditions and imports are not supported.

use std::rc::Rc;

use typo3_php::{Array, Value};

use crate::php::{get_string, to_string};
use crate::{Context, Error};

/// `BackendUtility::getPagesTSconfig($pageUid)`: the page TSconfig of a page, with dots.
pub fn pages_ts_config(ctx: &Context<'_>, page_uid: i64) -> Result<Rc<Array>, Error> {
    if let Some(cached) = ctx.cached_page_ts_config(page_uid) {
        return Ok(cached);
    }
    let mut root_line = typo3_authentication::user::be_root_line(&ctx.auth, page_uid, "", &[])?;
    root_line.reverse();
    let mut sources: Vec<String> = Vec::new();
    for package in &ctx.auth.packages.active {
        for file in ["Configuration/page.tsconfig", "Configuration/Page.tsconfig"] {
            let path = format!("{}{file}", package.path);
            if ctx.auth.environment.is_file(&path) {
                if let Ok(contents) = std::fs::read_to_string(ctx.auth.environment.real_path(&path))
                {
                    sources.push(contents);
                }
                break;
            }
        }
    }
    for page in &root_line {
        if crate::php::get_int(page, "uid") == 0 {
            continue;
        }
        if !get_string(page, "tsconfig_includes").trim().is_empty() {
            return Err(Error::unsupported("tsconfig_includes of pages"));
        }
        let ts_config = get_string(page, "TSconfig");
        if !ts_config.is_empty() && ts_config != "0" {
            sources.push(ts_config);
        }
    }
    let user_ts_config = ctx.user_ts_config()?;
    let mut overrides = String::new();
    for (identifier, value) in flatten(&user_ts_config, "") {
        if let Some(path) = identifier.strip_prefix("page.") {
            overrides.push_str(&format!("{path} = {value}\n"));
        }
    }
    if !overrides.is_empty() {
        sources.push(overrides);
    }
    let mut combined = String::new();
    for source in &sources {
        if source.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with('[')
                || line.starts_with("@import")
                || line.starts_with("<INCLUDE_TYPOSCRIPT")
        }) {
            return Err(Error::unsupported(
                "conditions and imports in page TSconfig",
            ));
        }
        combined.push_str(source);
        combined.push('\n');
    }
    let ast =
        typo3_typoscript::parse(&combined, &std::collections::HashMap::new()).map_err(|error| {
            Error::exception(
                "TYPO3\\CMS\\Core\\TypoScript\\Exception",
                error.code as i64,
                error.message,
            )
        })?;
    let array = Rc::new(typo3_authentication::typoscript_array(&ast.to_array()));
    ctx.cache_page_ts_config(page_uid, array.clone());
    Ok(array)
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
                let name = key.trim_end_matches('.');
                out.extend(flatten(inner, &format!("{prefix}{name}.")));
            }
            other => out.push((format!("{prefix}{key}"), to_string(other))),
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
