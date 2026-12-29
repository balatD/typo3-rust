//! `UserTsConfigFactory` with `TsConfigTreeBuilder::getUserTsConfigTree()`: the user TSconfig of
//! the packages, the groups and the user, with imports, included files and conditions.
//!
//! Conditions see the user whose TSconfig is read, whoever sends the request, and neither a page
//! nor a site nor a request. One with a syntax error, an unknown name or a constant does not
//! match, and is reported.

use std::rc::Rc;

use typo3_condition::objects::{
    Aspects, Context as Aspect, DateTimeAspect, LanguageAspect, UserAspect, VisibilityAspect,
    WorkspaceAspect,
};
use typo3_condition::{ConditionMatcher, Environment};
use typo3_core::path::{FileNameValidator, canonical_path};
use typo3_php::datetime::{DateTime, default_timezone};
use typo3_php::{Array, Value};

use typo3_typoscript::include_tree;

use crate::event::BeforeLoadedUserTsConfigEvent;
use crate::php::to_string;
use crate::user::field;
use crate::{BackendUser, Context, Error, typoscript_array};

/// The name, the path (empty here) and the content of a part.
type Source = (String, String, String);

/// `empty($text)`.
fn is_empty(text: &str) -> bool {
    matches!(text, "" | "0")
}

/// `create()`: the TSconfig, and what its conditions have to report.
pub(crate) fn create(ctx: &Context<'_>, user: &BackendUser) -> Result<(Array, Vec<String>), Error> {
    let sources = sources(ctx, user)?;
    let matcher = ConditionMatcher::new(
        [("page", Value::Array(Array::new())), ("pageId", 0.into())]
            .into_iter()
            .collect(),
        &environment(ctx, user),
    )
    .map_err(condition_error)?;
    let mut reports = Vec::new();
    let mut failure = None;
    let mut evaluate = |expression: &str| {
        let (verdict, report) = matcher.verdict(expression).map_err(|error| {
            failure = Some(error);
            typo3_typoscript::Error {
                code: 0,
                message: "",
            }
        })?;
        reports.extend(report);
        Ok(verdict)
    };
    let context = include_tree::Context {
        environment: ctx.environment.clone(),
        packages: ctx.packages.clone(),
        file_name_validator: FileNameValidator::new(&ctx.be_string(&["fileDenyPattern"])),
        ..include_tree::Context::default()
    };
    let result = typo3_typoscript::page_ts_config::create(&context, &sources, &[], &mut evaluate);
    match (result, failure) {
        (_, Some(error)) => Err(condition_error(error)),
        (Err(error), None) => Err(Error::exception(
            "TYPO3\\CMS\\Core\\TypoScript\\Exception",
            error.code as i64,
            error.message,
        )),
        (Ok(ts_config), None) => {
            check_own_functions(ctx, user, &reports)?;
            Ok((typoscript_array(&ts_config), reports))
        }
    }
}

/// An exception a condition threw. It ends the login, as in the original.
fn condition_error(error: typo3_condition::Exception) -> Error {
    match error.class.as_str() {
        "TYPO3\\CMS\\Rust\\NotPortedException" => Error::unsupported(format!(
            "a condition in the user TSconfig: {}",
            error.message
        )),
        class => Error::exception(class, error.code, error.message),
    }
}

/// An extension that adds functions to the conditions, which are PHP code.
fn own_functions<'a>(ctx: &Context<'a>) -> Option<&'a str> {
    let has_file = |path: &str| {
        // An import leaves the PHP file behind and writes the other one
        ["php", "yaml"].iter().any(|suffix| {
            let file = format!("{path}Configuration/ExpressionLanguage.{suffix}");
            ctx.environment.is_file(&file)
        })
    };
    let mut packages = ctx.packages.active.iter();
    packages
        .find(|package| !["core", "form"].contains(&&*package.key) && has_file(&package.path))
        .map(|package| package.key.as_str())
}

/// The original may know a name that is unknown here, and nobody can tell which branch it takes.
/// Only an administrator, who has all rights anyway, logs in with the wrong one, to change it.
fn check_own_functions(
    ctx: &Context<'_>,
    user: &BackendUser,
    reports: &[String],
) -> Result<(), Error> {
    let is_unknown_name = |report: &&String| {
        ["parsed: The function \"", "parsed: Variable \""]
            .iter()
            .any(|message| report.contains(message))
    };
    let Some(report) = reports.iter().find(is_unknown_name) else {
        return Ok(());
    };
    match own_functions(ctx).filter(|_| !user.is_admin()) {
        None => Ok(()),
        Some(extension) => Err(Error::unsupported(format!(
            "functions for conditions of the extension {extension}. In the user TSconfig: {report}"
        ))),
    }
}

/// The parts in the order they are read: a later one wins.
fn sources(ctx: &Context<'_>, user: &BackendUser) -> Result<Vec<Source>, Error> {
    let event = ctx.events.dispatch(|| BeforeLoadedUserTsConfigEvent {
        ts_config: Vec::new(),
    })?;
    let mut sources: Vec<Source> = Vec::new();
    let mut add = |name: String, content: String| {
        if !is_empty(&content) {
            sources.push((name, String::new(), content));
        }
    };
    let event = event.map_or_else(Vec::new, |event| event.ts_config);
    for (key, content) in event.into_iter().enumerate() {
        add(key.to_string(), content);
    }
    for package in &ctx.packages.active {
        let file = ["user.tsconfig", "User.tsconfig"]
            .map(|name| format!("{}Configuration/{name}", package.path))
            .into_iter()
            .find(|file| ctx.environment.file_exists(file));
        if let Some(file) = file {
            let content = ctx.environment.read(&file).unwrap_or_default();
            add(format!("userTsConfig-package-{}", package.key), content);
        }
    }
    let text = |record: &Array, name: &str| field(record, name).map(to_string).unwrap_or_default();
    let mut add_record = |record: &Array, name: String, include: &str| {
        add(name, text(record, "TSconfig"));
        let includes = text(record, "tsconfig_includes");
        if is_empty(includes.trim()) {
            return;
        }
        let files = includes.split(',').map(str::trim);
        for (key, file) in files.filter(|file| !file.is_empty()).enumerate() {
            add(format!("{include}{key}"), included_file(ctx, file));
        }
    };
    for uid in &user.user_groups_uid {
        if let Some(group) = user.user_groups.get(uid) {
            let name = format!("userTsConfig-group-{uid}");
            add_record(group, name, "userTsConfig-include-group");
        }
    }
    if let Some(record) = &user.user {
        let name = "userTsConfig-user".to_string();
        add_record(record, name, "userTsConfig-include-user");
    }
    Ok(sources)
}

/// `getContentOfTsconfigFile()`: a file of an active extension, which `..` does not leave.
fn included_file(ctx: &Context<'_>, path: &str) -> String {
    let Some((key, file)) = path
        .strip_prefix("EXT:")
        .and_then(|path| path.split_once('/'))
    else {
        return String::new();
    };
    let mut packages = ctx.packages.active.iter();
    let Some(package) = packages.find(|package| package.key == key && !file.is_empty()) else {
        return String::new();
    };
    let path = canonical_path(&format!("{}{file}", package.path));
    match path.starts_with(&package.path) && ctx.environment.file_exists(&path) {
        true => ctx.environment.read(&path).unwrap_or_default(),
        false => String::new(),
    }
}

/// The `Context` while the TSconfig is parsed: `backend.user` is the user it belongs to.
fn environment(ctx: &Context<'_>, user: &BackendUser) -> Environment {
    let aspects = Aspects {
        date: DateTimeAspect::new(DateTime::new(ctx.exec_time, default_timezone())),
        visibility: VisibilityAspect::default(),
        frontend_user: UserAspect::default(),
        backend_user: user.aspect(),
        workspace: WorkspaceAspect { id: 0 },
        language: LanguageAspect {
            id: 0,
            content_id: 0,
            overlay_type: "off".to_string(),
            fallback_chain: Array::new(),
        },
    };
    Environment::new(
        ctx.application_context,
        ctx.system,
        ctx.env,
        ctx.packages.active.iter().map(|p| p.key.clone()).collect(),
        Rc::new(Aspect::new(aspects)),
    )
}
