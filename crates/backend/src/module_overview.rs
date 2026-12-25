//! The overview pages of modules with sub modules (`SubmoduleOverviewController`) and "About
//! TYPO3 CMS" (`AboutController`).

use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::module::{MenuModule, ModuleProvider, ModuleUser};
use crate::php::{to_int, to_string};
use crate::shell::Shell;
use crate::template::{Breadcrumb, ModuleTemplate};

/// `SubmoduleOverviewController::handleRequest()`.
pub(crate) fn overview_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
    identifier: &str,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let module = scope
        .backend
        .modules
        .module(identifier)
        .expect("registered module");
    let id = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("id")))
        .or_else(|| request.query.get(&Key::from("id")))
        .map_or(0, to_int);
    let mut view = ModuleTemplate::new(&shell, identifier)?;
    if let Some(page) = crate::modules::read_page_access(scope, id)?.filter(|page| !page.is_empty())
    {
        view.doc_header.breadcrumb = Breadcrumb::Page(page);
    }
    view.add_module_menu(&[("id", id)].into_iter().collect())?;
    let title = shell.sl(&module.title)?;
    view.set_shortcut_context(identifier, &title, &Array::new())?;
    view.set_title(&title, "");
    view.layout = "normal";
    let menu_module = |identifier: String| {
        shell.menu_module_value(&MenuModule {
            identifier,
            collapsed: false,
            sub_modules: Vec::new(),
        })
    };
    let sub_modules: Array = {
        let user = scope.user.borrow();
        let user = shell.module_user(user.as_ref().expect("backend user"))?;
        shell
            .modules()
            .accessible_sub_modules(identifier, &user)
            .into_iter()
            .map(menu_module)
            .collect()
    };
    let mut parameters = Array::new();
    if id != 0 {
        parameters.insert("id", id);
    }
    let variables: Array = [
        ("currentModule", menu_module(identifier.to_string())),
        ("additionalParameters", Value::Array(parameters)),
        ("submodules", Value::Array(sub_modules)),
        ("moduleTitle", Value::from(title)),
    ]
    .into_iter()
    .collect();
    let links = crate::view_helpers::transform::links(&shell)?;
    view.prepare_context = Some(Box::new(move |context| {
        links.register(context.view_helper_resolver().registry());
        Ok(())
    }));
    view.render_response(Some("SubmoduleOverview/Cards"), None, variables)
}

/// `AboutController::handleRequest()`.
pub(crate) fn about_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "about")?;
    view.layout = "normal";
    let modules: Array = {
        let user = scope.user.borrow();
        let user = shell.module_user(user.as_ref().expect("backend user"))?;
        let provider = shell.modules();
        provider
            .modules(&user)
            .into_iter()
            .map(|module| {
                let entry = with_sub_modules(&provider, &module.identifier, &user);
                (module.identifier.as_str(), shell.menu_module_value(&entry))
            })
            .collect()
    };
    let version = crate::shell::typo3_version(scope);
    let year = crate::php::date("Y", scope.globals.exec_time);
    let information: Array = [
        ("copyrightYear", format!("1998-{year}")),
        (
            "copyrightNotice",
            crate::controller::copyright_notice(scope, &shell.language())?,
        ),
    ]
    .into_iter()
    .map(|(name, value)| (name, Value::from(value)))
    .collect();
    let variables: Array = [
        ("typo3Info", Value::Array(information)),
        (
            "typo3Version",
            Value::Array([("version", version)].into_iter().collect()),
        ),
        (
            "donationUrl",
            Value::from("https://typo3.org/community/contribute/donate/"),
        ),
        ("trademarkUrl", Value::from("https://typo3.org/trademark")),
        ("loadedExtensions", Value::Array(loaded_extensions(scope)?)),
        ("messages", Value::Array(messages(&shell)?)),
        ("modules", Value::Array(modules)),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("About/Index"), None, variables)
}

/// A module with those of its sub modules the user has access to, on all levels.
fn with_sub_modules(
    provider: &ModuleProvider<'_>,
    identifier: &str,
    user: &ModuleUser<'_>,
) -> MenuModule {
    MenuModule {
        identifier: identifier.to_string(),
        collapsed: false,
        sub_modules: provider
            .accessible_sub_modules(identifier, user)
            .iter()
            .map(|sub_module| with_sub_modules(provider, sub_module, user))
            .collect(),
    }
}

/// `getLoadedExtensions()`: the active packages that are not part of TYPO3.
fn loaded_extensions(scope: &Scope<'_>) -> Result<Array, Error> {
    let instance = scope.instance;
    let mut extensions = Array::new();
    for package in &instance.packages.active {
        let file = instance
            .environment
            .real_path(&format!("{}composer.json", package.path));
        let manifest = std::fs::read_to_string(&file)
            .ok()
            .and_then(|manifest| crate::shell::json_decode(&manifest));
        let Some(Value::Array(manifest)) = manifest else {
            return Err(Error::engine(format!(
                "the composer.json of the package {} cannot be read",
                package.key
            )));
        };
        let text = |name: &str| {
            manifest
                .get(&Key::from(name))
                .filter(|value| !value.is_null())
                .map(to_string)
        };
        if text("type").as_deref() == Some("typo3-cms-framework") {
            continue;
        }
        let description = text("description");
        let title = match description
            .as_deref()
            .and_then(|text| text.split_once(" - "))
        {
            Some((title, _)) => Some(title.to_string()),
            None => text("title").or(description),
        };
        let extension: Array = [
            ("key", Value::from(package.key.as_str())),
            ("title", title.map_or(Value::Null, Value::from)),
            (
                "authors",
                manifest
                    .get(&Key::from("authors"))
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
        ]
        .into_iter()
        .collect();
        extensions.push(extension);
    }
    Ok(extensions)
}

/// The messages of `ModifyGenericBackendMessagesEvent`: the listener of EXT:reports for the
/// highest severity of the last status report (`WarningsForAboutModule`).
fn messages(shell: &Shell<'_, '_>) -> Result<Array, Error> {
    let mut messages = Array::new();
    let scope = shell.scope;
    if !scope.instance.packages.is_active("reports") || !shell.is_admin() {
        return Ok(messages);
    }
    let rows = scope
        .instance
        .connection
        .fetch_all(
            "SELECT entry_value FROM sys_registry WHERE entry_namespace = 'tx_reports' AND entry_key = 'status.highestSeverity'",
            &[],
        )
        .map_err(typo3_authentication::database::database_error)?;
    let stored = rows.first().and_then(|row| match row.get("entry_value")? {
        typo3_database::Value::Blob(value) => typo3_php::serialize::unserialize(value),
        typo3_database::Value::Text(value) => typo3_php::serialize::unserialize(value.as_bytes()),
        _ => None,
    });
    let severity = stored.as_ref().map_or(0, to_int);
    if severity <= 0 {
        return Ok(messages);
    }
    let text = crate::form_engine::sprintf(
        &shell.sl("LLL:EXT:reports/Resources/Private/Language/locallang_reports.xlf:status_problemNotification")?,
        &[
            Value::from("<a href=\"#\" data-dispatch-action=\"TYPO3.ModuleMenu.showModule\" data-dispatch-args-list=\"system_reports_status\">"),
            Value::from("</a>"),
        ],
    );
    let message: Array = [
        ("title", Value::from("")),
        ("message", Value::from(text)),
        ("severity", Value::Int(severity.min(2))),
    ]
    .into_iter()
    .collect();
    messages.push(message);
    Ok(messages)
}

/// Whether the module shows an overview of its sub modules.
pub(crate) fn has_overview(scope: &Scope<'_>, identifier: &str) -> bool {
    let module = scope.backend.modules.module(identifier);
    module.is_some_and(|module| module.show_submodule_overview)
}
