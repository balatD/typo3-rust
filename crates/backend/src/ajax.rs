//! Small AJAX endpoints of the backend shell: `IconController::getIcon()`,
//! `UserSettingsController` with `BackendUserConfiguration`, `BookmarkController::listAction()`
//! and `LiveSearchController::formAction()`.

use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::to_string;
use crate::shell::{Shell, json_decode};
use crate::tree::json_response;
use crate::view::{fluid_error, value_string};

/// A request parameter from the parsed body, else the query.
fn parameter(request: &BackendRequest, name: &str) -> Option<Value> {
    request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(name)))
        .or_else(|| request.query.get(&Key::from(name)))
        .cloned()
}

/// `IconController::getIcon()`.
pub(crate) fn icon_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let requested = parameter(request, "icon")
        .map(|icon| to_string(&icon))
        .unwrap_or_default();
    let Some(Value::Array(requested)) = json_decode(&requested) else {
        return Err(Error::engine("Cannot destructure the requested icon"));
    };
    let part = |index: i64| {
        requested
            .get(&Key::Int(index))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let identifier = to_string(&part(0));
    let size =
        typo3_fluid_typo3::icon::IconSize::try_from(&to_string(&part(1))).ok_or_else(|| {
            Error::engine(format!(
                "\"{}\" is not a valid backing value for enum TYPO3\\CMS\\Core\\Imaging\\IconSize",
                to_string(&part(1))
            ))
        })?;
    let overlay = part(2);
    let overlay = (overlay.to_bool()).then(|| to_string(&overlay));
    let state = typo3_fluid_typo3::icon::IconState::try_from(&to_string(&part(3)));
    let alternative = to_string(&part(4));
    let icon = scope
        .backend
        .icon_factory
        .get_icon(&identifier, size, overlay.as_deref(), state)
        .map_err(fluid_error)?;
    let markup = icon
        .render((!alternative.is_empty()).then_some(alternative.as_str()))
        .map_err(fluid_error)?;
    Ok(Response::html(&markup, 200, &[]))
}

/// `UserSettingsController::processAjaxRequest()`.
pub(crate) fn user_settings_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let action = parameter(request, "action")
        .map(|action| to_string(&action))
        .unwrap_or_default();
    let allowed: &[&str] = match request.server.method.as_str() {
        "GET" => &["get", "getAll"],
        "POST" => &["set", "addToList", "removeFromList", "unset", "clear"],
        _ => &[],
    };
    let action = if allowed.contains(&action.as_str()) {
        action
    } else {
        String::new()
    };
    let key = parameter(request, "key")
        .map(|key| to_string(&key))
        .unwrap_or_default();
    let value = parameter(request, "value").unwrap_or_else(|| Value::from(""));
    let ctx = scope.auth();
    let mut user = scope.user.borrow_mut();
    let user = user.as_mut().expect("logged-in user");
    let content = match action.as_str() {
        "get" => get(&user.uc, &key),
        "getAll" => Value::Array(user.uc.clone()),
        "set" => {
            set(&mut user.uc, &key, value)?;
            user.write_uc(&ctx)?;
            Value::Array(user.uc.clone())
        }
        "addToList" => {
            let list = get(&user.uc, &key);
            let list = if list.is_null() {
                value
            } else {
                let list = to_string(&list);
                let item = to_string(&value);
                if list.split(',').any(|entry| entry == item) {
                    Value::from(list)
                } else {
                    Value::from(format!("{list},{item}"))
                }
            };
            set(&mut user.uc, &key, list)?;
            user.write_uc(&ctx)?;
            Value::Array(user.uc.clone())
        }
        "removeFromList" => {
            let list = to_string(&get(&user.uc, &key));
            let item = to_string(&value);
            if list.split(',').any(|entry| entry == item) {
                let remaining: Vec<&str> = list
                    .split(',')
                    .map(str::trim)
                    .filter(|entry| !entry.is_empty() && *entry != item)
                    .collect();
                set(&mut user.uc, &key, Value::from(remaining.join(",")))?;
                user.write_uc(&ctx)?;
            }
            Value::Array(user.uc.clone())
        }
        "unset" => {
            if user
                .uc
                .get(&Key::from(key.as_str()))
                .is_some_and(|value| !value.is_null())
            {
                user.uc.remove(&Key::from(key.as_str()));
                user.write_uc(&ctx)?;
            }
            Value::Array(user.uc.clone())
        }
        "clear" => return Err(Error::unsupported("resetting the user configuration")),
        _ => Value::Array([("result", false)].into_iter().collect()),
    };
    Ok(json_response(&content))
}

/// `BackendUserConfiguration::get()`.
fn get(uc: &Array, key: &str) -> Value {
    if !key.contains('.') {
        return uc.get(&Key::from(key)).cloned().unwrap_or(Value::Null);
    }
    let mut configuration = Value::Array(uc.clone());
    for subkey in key.split('.').map(str::trim) {
        match &configuration {
            Value::Array(array) => match array
                .get(&Key::from(subkey))
                .filter(|value| !value.is_null())
            {
                Some(value) => configuration = value.clone(),
                None => return Value::Array(Array::new()),
            },
            _ => return Value::Array(Array::new()),
        }
    }
    configuration
}

/// `BackendUserConfiguration::set()` without `writeUC()`.
fn set(uc: &mut Array, key: &str, value: Value) -> Result<(), Error> {
    if !key.contains('.') {
        uc.insert(key, value);
        return Ok(());
    }
    let subkeys: Vec<&str> = key
        .split('.')
        .map(str::trim)
        .filter(|subkey| !subkey.is_empty())
        .collect();
    let Some(last) = subkeys.last().copied() else {
        return Ok(());
    };
    fn descend(
        array: &mut Array,
        subkeys: &[&str],
        last: &str,
        value: &Value,
    ) -> Result<(), Error> {
        let Some((subkey, rest)) = subkeys.split_first() else {
            return Ok(());
        };
        if *subkey == last {
            array.insert(*subkey, value.clone());
            return descend(array, rest, last, value);
        }
        let mut child = match array.get(&Key::from(*subkey)) {
            Some(Value::Array(child)) => child.clone(),
            None | Some(Value::Null) => Array::new(),
            Some(_) => return Err(Error::engine("Cannot use a scalar value as an array")),
        };
        descend(&mut child, rest, last, value)?;
        array.insert(*subkey, Value::Array(child));
        Ok(())
    }
    descend(uc, &subkeys, last, &value)
}

/// `ColorSchemeController::updateAction()`: stores the color scheme in the user settings.
pub(crate) fn color_scheme_update_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let scheme = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("colorScheme")))
        .map(to_string)
        .unwrap_or_default();
    if request.server.method != "POST" || !matches!(scheme.as_str(), "auto" | "light" | "dark") {
        return Ok(crate::controller::json_response("null", 400));
    }
    let ctx = scope.auth();
    let mut user = scope.user.borrow_mut();
    let user = user.as_mut().expect("backend user");
    user.uc.insert("colorScheme", scheme.as_str());
    user.write_uc(&ctx)?;
    Ok(Response::new(200))
}

/// `BookmarkController::listAction()`.
pub(crate) fn bookmark_list_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let groups = crate::shell::bookmark_groups(&shell)?;
    let body: Array = [
        ("success", Value::Bool(true)),
        ("bookmarks", Value::Array(Array::new())),
        ("groups", Value::Array(groups.into_iter().collect())),
    ]
    .into_iter()
    .collect();
    Ok(json_response(&Value::Array(body)))
}

/// `LiveSearchController::formAction()`.
pub(crate) fn live_search_form_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    for name in ["query", "offset", "pageId", "searchProviders"] {
        if parameter(request, name).is_some() {
            return Err(Error::unsupported("live search form parameters"));
        }
    }
    let shell = Shell::new(scope, request)?;
    let hints = [
        "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:liveSearch_helpDescriptionPages",
        "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:liveSearch_helpDescriptionContent",
        "LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:liveSearch_help.shortcutOpen",
    ];
    let hint = hints[crate::php::random_bytes(1)[0] as usize % hints.len()];
    let mut providers = Array::new();
    let mut add = |class: &str, label: String| {
        let instance: Array = [("filterLabel", Value::from(label))].into_iter().collect();
        let state: Array = [
            ("instance", Value::Array(instance)),
            ("isActive", Value::Bool(false)),
        ]
        .into_iter()
        .collect();
        providers.insert(class, Value::Array(state));
    };
    add(
        "TYPO3\\CMS\\Backend\\Search\\LiveSearch\\PageRecordProvider",
        shell.sl("LLL:EXT:backend/Resources/Private/Language/locallang.xlf:liveSearch.pageRecordProvider.filterLabel")?,
    );
    add(
        "TYPO3\\CMS\\Backend\\Search\\LiveSearch\\DatabaseRecordProvider",
        shell.sl("LLL:EXT:backend/Resources/Private/Language/locallang.xlf:liveSearch.databaseRecordProvider.filterLabel")?,
    );
    if scope.instance.packages.is_active("filelist") {
        add(
            "TYPO3\\CMS\\Filelist\\Search\\LiveSearch\\FileProvider",
            shell.sl("filelist.messages:live_search.file_provider.filter_label")?,
        );
    }
    add(
        "TYPO3\\CMS\\Backend\\Search\\LiveSearch\\BackendModuleProvider",
        shell.sl("LLL:EXT:backend/Resources/Private/Language/locallang.xlf:liveSearch.backendModuleProvider.filterLabel")?,
    );
    if scope.instance.packages.is_active("workspaces") {
        return Err(Error::unsupported(
            "the live search provider of EXT:workspaces",
        ));
    }
    let demand: Array = [
        ("query", Value::from("")),
        ("offset", Value::Int(0)),
        ("pageId", Value::Int(0)),
    ]
    .into_iter()
    .collect();
    let view = shell.view()?;
    let variables: Array = [
        ("searchDemand", Value::Array(demand)),
        ("hint", Value::from(shell.sl(hint)?)),
        ("searchProviders", Value::Array(providers)),
        ("activeOptions", Value::Int(0)),
    ]
    .into_iter()
    .collect();
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let html = view.render(Some("LiveSearch/Form")).map_err(fluid_error)?;
    let mut response = Response::new(200);
    response.body = value_string(&html);
    Ok(response)
}

/// `JavaScriptLanguageDomainController::getLanguageDomainAction()` with
/// `JavaScriptLanguageDomainProvider`: the labels of a domain as JavaScript module.
pub(crate) fn language_domain_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let arguments = &request.route.as_ref().expect("routed request").arguments;
    let argument = |name: &str| arguments.get(&Key::from(name)).map(to_string);
    let domain = argument("domain").unwrap_or_default();
    let locale = argument("locale").unwrap_or_default();
    let localization = &scope.backend.localization;
    let locale = localization.locales.create_locale(&locale, None);
    let language =
        localization.create_language_service(typo3_localization::LocaleArgument::Locale(&locale));
    let valid = typo3_php::pcre::preg_match(b"/^[a-z0-9_]+(\\.[a-z0-9_]+)+$/", domain.as_bytes())
        .is_ok_and(|found| found.is_some());
    let (error, labels) = if valid {
        let labels: Array = language
            .labels_from_resource(&domain)
            .map_err(crate::controller::localization_error)?
            .into_iter()
            .map(|(key, label)| (key, label.map_or(Value::Null, Value::from)))
            .collect();
        ("", labels)
    } else {
        ("throw new Error(\"Invalid domain name\");", Array::new())
    };
    let object = if labels.is_empty() {
        "{}".to_string()
    } else {
        crate::shell::json(&Value::Array(labels), typo3_php::format::JSON_FORCE_OBJECT)
    };
    let contents = [
        "import { LabelProvider } from \"@typo3/backend/localization/label-provider.js\";"
            .to_string(),
        error.to_string(),
        "export default new LabelProvider(".to_string(),
        format!("    {object}"),
        ");".to_string(),
    ]
    .join("\n");
    let lifetime = 3600 * 24 * 365;
    let mut response = Response::new(200);
    response
        .headers
        .set("Content-Type", vec!["text/javascript".into()]);
    response
        .headers
        .set("Content-Length", vec![contents.len().to_string()]);
    response.headers.set(
        "Expires",
        vec![crate::php::gmdate(
            "D, d M Y H:i:s T",
            scope.globals.exec_time + lifetime,
        )],
    );
    response.headers.set(
        "Cache-Control",
        vec![format!("private, max-age={lifetime}")],
    );
    response.body = contents;
    Ok(response)
}

/// `ClearCacheController::flushCacheGroupPagesAction()`/`flushCacheGroupAllAction()`.
pub(crate) fn clear_cache_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
    group: &str,
) -> Result<Response, Error> {
    clear_cache_command(scope, Value::from(group))?;
    let shell = Shell::new(scope, request)?;
    let body: Array = [
        ("success", Value::Bool(true)),
        (
            "title",
            Value::from(shell.sl(&format!(
                "core.cache:notification.group.{group}.success.title"
            ))?),
        ),
        (
            "message",
            Value::from(shell.sl(&format!(
                "core.cache:notification.group.{group}.success.message"
            ))?),
        ),
    ]
    .into_iter()
    .collect();
    Ok(json_response(&Value::Array(body)))
}

/// `ClearCacheController::flushCachePageAction()`.
pub(crate) fn clear_page_cache_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let id = parameter(request, "id")
        .map(|id| crate::php::to_int(&id))
        .unwrap_or(0);
    let shell = Shell::new(scope, request)?;
    let page = if id != 0 {
        crate::modules::read_page_access(scope, id)?
    } else {
        None
    };
    let allowed = match &page {
        Some(page) => {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            user.does_user_have_access(
                &scope.auth(),
                page,
                typo3_authentication::Permission::PAGE_SHOW,
            )?
        }
        None => false,
    };
    let body: Array = if let (true, Some(page)) = (allowed, page) {
        clear_cache_command(scope, Value::Int(id))?;
        let title = page
            .get(&Key::from("title"))
            .map(to_string)
            .unwrap_or_default();
        let message = typo3_php::format::sprintf(
            shell
                .sl("core.cache:notification.page.success.message")?
                .as_bytes(),
            &[Value::from(title)],
            typo3_php::format::FormatArguments::Variadic,
            &mut typo3_php::Warnings(&mut Vec::new()),
        )
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
        [
            ("success", Value::Bool(true)),
            (
                "title",
                Value::from(shell.sl("core.cache:notification.page.success.title")?),
            ),
            ("message", Value::from(message)),
        ]
        .into_iter()
        .collect()
    } else {
        [
            ("success", Value::Bool(false)),
            (
                "title",
                Value::from(shell.sl("core.cache:notification.page.error.title")?),
            ),
            (
                "message",
                Value::from(shell.sl("core.cache:notification.page.error.message")?),
            ),
        ]
        .into_iter()
        .collect()
    };
    Ok(json_response(&Value::Array(body)))
}

/// `DataHandler::clear_cacheCmd()`.
fn clear_cache_command(scope: &Scope<'_>, command: Value) -> Result<(), Error> {
    let user = scope.user.borrow();
    let user = user.as_ref().expect("backend user");
    typo3_datahandler::cache::flush_by_command(
        user,
        &to_string(&command),
        &scope.instance.page_cache,
    );
    let data: Array = [
        (
            "username",
            user.user_field("username").cloned().unwrap_or(Value::Null),
        ),
        ("command", command),
    ]
    .into_iter()
    .collect();
    user.writelog_data(
        &scope.auth(),
        3,
        1,
        0,
        "User {username} has cleared the cache (cacheCmd={command})",
        data,
    )
}

/// `LiveSearchController::searchAction()` without search providers: the record, page and
/// module searches are not ported, every query finds nothing.
pub(crate) fn live_search_action(
    _scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let query = parameter(request, "query")
        .map(|query| to_string(&query))
        .unwrap_or_default();
    if query.is_empty() {
        return Ok(Response::new(400));
    }
    let pagination: Array = [
        ("itemsPerPage", Value::Int(20)),
        ("currentPage", Value::Int(1)),
        ("firstPage", Value::Int(1)),
        ("lastPage", Value::Int(1)),
        (
            "allPageNumbers",
            Value::Array([(1, Value::Int(1))].into_iter().collect()),
        ),
        ("previousPageNumber", Value::Null),
        ("nextPageNumber", Value::Null),
        ("hasMorePages", Value::Bool(false)),
        ("hasLessPages", Value::Bool(false)),
    ]
    .into_iter()
    .collect();
    let body: Array = [
        ("pagination", Value::Array(pagination)),
        ("results", Value::Array(Array::new())),
    ]
    .into_iter()
    .collect();
    Ok(json_response(&Value::Array(body)))
}
