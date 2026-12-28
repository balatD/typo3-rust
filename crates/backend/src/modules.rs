//! Backend module requests: `BackendModuleValidator` (access, module data), `ModuleTemplate`
//! with the document header and its breadcrumb (`NullContextBreadcrumbProvider`,
//! `RecordBreadcrumbProvider` for pages), and a placeholder inside the module layout for the
//! modules whose content is not ported yet.

use typo3_backend_utility::record::{crop_to_title_length, get_record_title};
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::{to_int, to_string};
use crate::routing::{ReferenceType, RouteRedirect};
use crate::shell::Shell;
use crate::uri_builder::UriBuilder;
use crate::view::fluid_error;

/// `array_replace_recursive()` of two arrays.
pub(crate) fn replace_recursive(base: &Array, replacement: &Array) -> Array {
    let mut result = base.clone();
    for (key, value) in replacement.iter() {
        match (result.get(key), value) {
            (Some(Value::Array(existing)), Value::Array(inner)) => {
                let merged = replace_recursive(existing, inner);
                result.insert(key.clone(), Value::Array(merged));
            }
            _ => {
                result.insert(key.clone(), value.clone());
            }
        }
    }
    result
}

/// What `BackendModuleValidator` decides for a module route.
pub(crate) enum Validation {
    /// Continue with the module and its data; persist the user configuration afterwards.
    Continue {
        module: String,
        module_data: Array,
        persist: bool,
    },
    Respond(Box<Response>),
    /// A route without module (one that inherits the access of a module).
    Pass,
}

/// `BackendModuleValidator::process()` up to the request handler.
pub(crate) fn validate(scope: &Scope<'_>, request: &BackendRequest) -> Result<Validation, Error> {
    let route = &request.route.as_ref().expect("routed request").route;
    let shell = Shell::new(scope, request)?;
    let ctx = scope.auth();
    if let Some(inherited) = &route.inherit_access_from_module {
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        if !shell
            .modules()
            .access_granted(inherited, &shell.module_user(user)?)
        {
            return Ok(Validation::Respond(Box::new(Response::new(403))));
        }
    }
    let Some(identifier) = route.module.clone() else {
        return Ok(Validation::Pass);
    };
    let registry = &scope.backend.modules;
    let module = registry
        .module(&identifier)
        .ok_or_else(|| Error::unsupported(format!("the unregistered module {identifier}")))?;
    let mut persist = false;
    let mut module = module;
    let mut inaccessible = None;
    if registry.parent(&module.identifier).is_some()
        && !registry.sub_modules(&module.identifier).is_empty()
        && !module.show_submodule_overview
    {
        // the last used (or the first accessible) sub module opens
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        let module_user = shell.module_user(user)?;
        let provider = shell.modules();
        let action = match user.module_data(&ctx, &module.identifier, "") {
            Some(Value::Array(data)) => data
                .get(&Key::from("action"))
                .map(to_string)
                .unwrap_or_default(),
            _ => String::new(),
        };
        let subs = registry.sub_modules(&module.identifier);
        let mut selected = None;
        if subs.contains(&action) {
            if provider.access_granted(&action, &module_user) {
                selected = Some(action.clone());
            } else {
                inaccessible = Some(action.clone());
            }
        }
        if selected.is_none() {
            selected = subs
                .iter()
                .find(|sub| provider.access_granted(sub, &module_user))
                .cloned();
        }
        if let Some(selected) = selected {
            module = registry.module(&selected).expect("sub module");
        }
    } else if let Some(parent) = registry
        .parent(&module.identifier)
        .filter(|parent| *parent == route.identifier)
    {
        // the route of a parent module without routes: its last used sub module opens
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        let action = match user.module_data(&ctx, parent, "") {
            Some(Value::Array(data)) => data
                .get(&Key::from("action"))
                .map(to_string)
                .unwrap_or_default(),
            _ => String::new(),
        };
        if registry.sub_modules(parent).contains(&action) {
            module = registry.module(&action).expect("sub module");
        }
    }
    let granted = {
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        shell
            .modules()
            .access_granted(&module.identifier, &shell.module_user(user)?)
    };
    if !granted {
        let first = {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            shell
                .modules()
                .first_accessible_module(&shell.module_user(user)?)
                .map(|module| module.identifier.clone())
        };
        let Some(first) = first else {
            return Err(Error::exception(
                "TYPO3\\CMS\\Backend\\Exception\\NoAccessibleModuleException",
                1702480600,
                "You don't have access to any module.",
            ));
        };
        enqueue_redirect_message(&shell, &module.identifier, &first)?;
        let uri = shell.uri(&first, &Array::new())?;
        return Ok(Validation::Respond(Box::new(Response::redirect(
            &uri,
            302,
            &[],
        ))));
    }
    let id = request
        .query
        .get(&Key::from("id"))
        .or_else(|| {
            request
                .body
                .as_ref()
                .and_then(|body| body.get(&Key::from("id")))
        })
        .map(to_string)
        .unwrap_or_else(|| "0".into());
    if crate::php::can_be_interpreted_as_integer(&id)
        && to_int(&Value::from(id.as_str())) > 0
        && read_page_access(scope, to_int(&Value::from(id.as_str())))?.is_none()
        && !is_deleted_page(&shell, to_int(&Value::from(id.as_str())))?
    {
        return Err(Error::exception(
            "RuntimeException",
            1289917924,
            "You don't have access to this page",
        ));
    }
    if let Some(inaccessible) = inaccessible.filter(|sub| *sub != module.identifier) {
        enqueue_redirect_message(&shell, &inaccessible, &module.identifier)?;
    }
    if request.server.header_line("Sec-Fetch-Dest") == "document" {
        let redirect = RouteRedirect::from_route(route, request.query.clone());
        let uri = UriBuilder::new(scope, request).build_uri_with_redirect(
            "main",
            &Array::new(),
            Some(redirect),
            ReferenceType::AbsolutePath,
        )?;
        return Ok(Validation::Respond(Box::new(Response::redirect(
            &uri,
            302,
            &[],
        ))));
    }
    if let Some(parent) = registry.parent(&module.identifier)
        && registry.parent(parent).is_some()
    {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        let mut data = match user.module_data(&ctx, parent, "") {
            Some(Value::Array(data)) => data,
            _ => Array::new(),
        };
        if data.get(&Key::from("action")).map(to_string).as_deref()
            != Some(module.identifier.as_str())
        {
            data.insert("action", module.identifier.as_str());
            user.push_module_data(&ctx, parent, Value::Array(data), true)?;
            persist = true;
        }
    }
    let mut requested = Array::new();
    for (name, _) in module.default_module_data.iter() {
        let value = request
            .body
            .as_ref()
            .and_then(|body| body.get(name))
            .or_else(|| request.query.get(name))
            .filter(|value| !value.is_null());
        if let Some(value) = value {
            requested.insert(name.clone(), value.clone());
        }
    }
    let persisted = {
        let user = scope.user.borrow();
        match user
            .as_ref()
            .and_then(|user| user.module_data(&ctx, &module.identifier, ""))
        {
            Some(Value::Array(data)) => data,
            _ => Array::new(),
        }
    };
    let module_data = if requested.is_empty() {
        replace_recursive(&module.default_module_data, &persisted)
    } else {
        let data = replace_recursive(
            &module.default_module_data,
            &replace_recursive(&persisted, &requested),
        );
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        user.push_module_data(&ctx, &module.identifier, Value::Array(data.clone()), true)?;
        persist = true;
        data
    };
    Ok(Validation::Continue {
        module: module.identifier.clone(),
        module_data,
        persist,
    })
}

/// Whether the page is deleted and the user could see it otherwise.
fn is_deleted_page(shell: &Shell<'_, '_>, id: i64) -> Result<bool, Error> {
    let utility = shell.utility();
    let clause = utility.page_perms_clause(typo3_authentication::Permission::PAGE_SHOW);
    let page = typo3_backend_utility::record::get_record(
        &utility,
        "pages",
        &Value::Int(id),
        "deleted",
        &format!(" AND {clause}"),
        false,
    )?;
    Ok(page.is_some_and(|page| page.get(&Key::from("deleted")).is_some_and(Value::to_bool)))
}

/// `enqueueRedirectMessage()`.
fn enqueue_redirect_message(
    shell: &Shell<'_, '_>,
    requested: &str,
    redirected: &str,
) -> Result<(), Error> {
    const LABELS: &str = "LLL:EXT:backend/Resources/Private/Language/locallang.xlf:module.noAccess";
    let title = |identifier: &str| {
        let module = shell.scope.backend.modules.module(identifier);
        shell.sl(&module.expect("registered module").title)
    };
    let message = crate::form_engine::sprintf(
        &shell.sl(&format!("{LABELS}.message"))?,
        &[
            Value::from(title(redirected)?),
            Value::from(title(requested)?),
        ],
    );
    crate::data_handler::enqueue_in_session(
        shell,
        crate::template::NOTIFICATION_QUEUE,
        typo3_fluid_typo3::messaging::FlashMessage {
            message,
            title: shell.sl(&format!("{LABELS}.title"))?,
            severity: typo3_fluid_typo3::messaging::Severity::Info,
            store_in_session: true,
        },
    )
}

/// `BackendUtility::readPageAccess($id, $permsClause)` for a page id: the page record when the
/// user may see it.
pub(crate) fn read_page_access(scope: &Scope<'_>, id: i64) -> Result<Option<Array>, Error> {
    let user = scope.user.borrow();
    let user = user.as_ref().expect("backend user");
    let ctx = scope.auth();
    if id == 0 {
        return Ok(user.is_admin().then(Array::new));
    }
    let clause = user.page_perms_clause(typo3_authentication::Permission::PAGE_SHOW);
    let mut restrictions = typo3_database::Restrictions::default();
    restrictions.add(typo3_database::Restriction::Deleted);
    let mut query = scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(id);
    let condition = query.expr().eq("uid", &parameter);
    query
        .select(&["*"])
        .from("pages", None)
        .and_where(condition)
        .and_where(clause.trim().to_string());
    let Some(row) = query
        .fetch_one()
        .map_err(typo3_authentication::database::database_error)?
    else {
        return Ok(None);
    };
    let record = typo3_authentication::row_to_array(&row);
    if user
        .is_in_web_mount(
            &ctx,
            typo3_authentication::user::PageReference::Row(&record),
        )?
        .is_none()
    {
        return Ok(None);
    }
    Ok(Some(record))
}

/// A breadcrumb node (`BreadcrumbNode`).
pub(crate) fn node(
    identifier: &str,
    label: &str,
    icon: &str,
    overlay: Option<String>,
    url: Option<String>,
    force_show_icon: bool,
) -> Value {
    Value::Array(
        [
            ("identifier", Value::from(identifier)),
            ("label", Value::from(label)),
            ("icon", Value::from(icon)),
            ("iconOverlay", overlay.map_or(Value::Null, Value::from)),
            ("url", url.map_or(Value::Null, Value::from)),
            ("forceShowIcon", Value::Bool(force_show_icon)),
        ]
        .into_iter()
        .collect(),
    )
}

/// The breadcrumb of a module of the page tree: the module, then the root line of the page
/// (`RecordBreadcrumbProvider`) or the root of the tree (`NullContextBreadcrumbProvider`).
pub(crate) fn breadcrumb(
    shell: &Shell<'_, '_>,
    module: &str,
    page: Option<&Array>,
) -> Result<Array, Error> {
    let scope = shell.scope;
    let registry = &scope.backend.modules;
    // routes without a module link the root line to the Page module
    let without_module = registry.module(module).is_none();
    let page_tree = without_module
        || registry.navigation_component(module) == "@typo3/backend/tree/page-tree-element";
    let module = if without_module { "web_layout" } else { module };
    // extractRouteIdentifier(): a route of the module that needs no further parameters is kept
    let request = shell.request;
    let route = match &request.route {
        Some(result)
            if page.is_some()
                && request.module.as_deref() == Some(module)
                && request.query.keys().all(|name| {
                    *name == Key::from("token") || (page_tree && *name == Key::from("id"))
                }) =>
        {
            result.route.identifier.as_str()
        }
        _ => module,
    };
    let mut nodes = Array::new();
    if without_module && page.is_some() {
        let parameters: Array = [("id", "0")].into_iter().collect();
        nodes.push(node(
            "0",
            &crate::page::sitename(scope),
            "apps-pagetree-root",
            None,
            Some(shell.uri(module, &parameters)?),
            false,
        ));
    }
    // buildModuleHierarchy(): the module and its parents without the main module
    let mut chain = if without_module {
        Vec::new()
    } else {
        vec![module.to_string()]
    };
    while let Some(parent) = chain.last().and_then(|last| registry.parent(last)) {
        chain.push(parent.to_string());
    }
    chain.reverse();
    if chain.len() > 1 {
        chain.remove(0);
    }
    for identifier in &chain {
        let definition = registry.module(identifier).expect("registered module");
        let parameters: Array = if registry.navigation_component(identifier)
            == "@typo3/backend/tree/page-tree-element"
        {
            [("id", "0")].into_iter().collect()
        } else {
            Array::new()
        };
        nodes.push(node(
            identifier,
            &shell.sl(&definition.title)?,
            &registry.icon_identifier(identifier),
            None,
            Some(shell.uri(
                if identifier == module {
                    route
                } else {
                    identifier
                },
                &parameters,
            )?),
            true,
        ));
    }
    if page.is_none()
        && !without_module
        && registry.navigation_component(module)
            == "@typo3/backend/tree/file-storage-tree-container"
    {
        let id = shell.request.query.get(&Key::from("id")).cloned();
        let mut label = shell.sl(&registry.module(module).expect("registered module").title)?;
        let mut icon = "apps-filetree-folder";
        if let Some(id) = &id {
            let fal = crate::fal::fal(shell)?;
            if let Some(storage) = typo3_resource::storage_repository::find_by_combined_identifier(
                &fal.fal,
                &to_string(id),
            )
            .map_err(crate::fal::fal_error)?
            {
                label = storage.name();
                if !storage.is_online(&fal.fal) || !storage.is_browsable(&fal.fal) {
                    icon = "apps-filetree-folder-locked";
                }
            }
        }
        nodes.push(node(
            &id.as_ref().map(to_string).unwrap_or_default(),
            &label,
            icon,
            None,
            None,
            false,
        ));
    }
    match page {
        None => {
            if page_tree {
                nodes.push(node(
                    "0",
                    &crate::page::sitename(scope),
                    "apps-pagetree-root",
                    None,
                    None,
                    false,
                ));
            }
        }
        Some(page) => {
            // RecordBreadcrumbProvider: the root line of the parent page, then the page itself
            let pid = page.get(&Key::from("pid")).map(to_int).unwrap_or(0);
            let ctx = scope.auth();
            let mut ancestors = typo3_authentication::user::be_root_line(&ctx, pid, "", &[])?;
            ancestors.pop();
            ancestors.reverse();
            let mut entries: Vec<(Array, Value)> = ancestors
                .into_iter()
                .map(|record| {
                    let uid = record
                        .get(&Key::from("uid"))
                        .cloned()
                        .unwrap_or(Value::Null);
                    (record, uid)
                })
                .collect();
            let uid = page
                .get(&Key::from("uid"))
                .map(to_string)
                .unwrap_or_default();
            entries.push((page.clone(), Value::from(uid)));
            let last = entries.len() - 1;
            for (index, (record, id)) in entries.into_iter().enumerate() {
                let icon = scope
                    .backend
                    .icon_factory
                    .get_icon_for_record("pages", &record, typo3_fluid_typo3::icon::IconSize::Small)
                    .map_err(fluid_error)?;
                let utility = shell.utility();
                let title = if index == last {
                    get_record_title(&utility, "pages", &record, false, true)?
                } else {
                    typo3_backend_utility::php::get_string(&record, "title")
                };
                let title = crop_to_title_length(&utility, &title, 0);
                let parameters: Array = [("id", id.clone())].into_iter().collect();
                nodes.push(node(
                    &to_string(&id),
                    &title,
                    icon.identifier(),
                    icon.overlay_icon()
                        .map(|overlay| overlay.identifier().to_string()),
                    Some(shell.uri(route, &parameters)?),
                    false,
                ));
            }
        }
    }
    Ok(nodes)
}

/// The placeholder of module content the port does not render yet.
const PLACEHOLDER: &str = r#"<html
    xmlns:f="http://typo3.org/ns/TYPO3/CMS/Fluid/ViewHelpers"
    data-namespace-typo3-fluid="true"
>
<f:layout name="Module" />
<f:section name="Before">
    <f:if condition="{pageTree}">
        <f:asset.module identifier="@typo3/backend/element/immediate-action-element.js"/>
        <f:variable name="immediateActionArgs" value="{0: 'web', 1: pageId}" />
        <typo3-immediate-action
            action="TYPO3.Backend.Storage.ModuleStateStorage.update"
            args="{immediateActionArgs -> f:format.json() -> f:format.htmlspecialchars()}"
        ></typo3-immediate-action>
    </f:if>
</f:section>
<f:section name="Content">
    <h1>{pageTitle}</h1>
    <f:be.infobox title="{moduleTitle}" message="{message}" state="{f:constant(name: 'TYPO3\CMS\Core\Type\ContextualFeedbackSeverity::NOTICE')}" />
</f:section>
</html>"#;

/// A module page: the no-access message of the page module as upstream, otherwise the module
/// layout (document header with breadcrumb, page title) around a placeholder for the content
/// the port does not render yet.
pub(crate) fn module_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
    module: &str,
    _module_data: &Array,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let registry = &scope.backend.modules;
    let page_tree =
        registry.navigation_component(module) == "@typo3/backend/tree/page-tree-element";
    let id = request
        .query
        .get(&Key::from("id"))
        .or_else(|| {
            request
                .body
                .as_ref()
                .and_then(|body| body.get(&Key::from("id")))
        })
        .map(to_int)
        .unwrap_or(0);
    let page = if page_tree && id > 0 {
        read_page_access(scope, id)?
    } else {
        None
    };
    let module_title = shell.sl(&registry.module(module).expect("module").title)?;
    let mut view = crate::template::ModuleTemplate::new(&shell, module)?;
    let heading = match &page {
        Some(page) => {
            let title = page
                .get(&Key::from("title"))
                .map(to_string)
                .unwrap_or_default();
            view.set_title(&module_title, &title);
            view.doc_header.breadcrumb = crate::template::Breadcrumb::Page(page.clone());
            title
        }
        None if page_tree => {
            view.set_title(&module_title, "");
            crate::page::sitename(scope)
        }
        None => {
            view.set_title(&module_title, "");
            module_title.clone()
        }
    };
    let message = format!(
        "The content of the {module_title} module is not ported to Rust yet. The page tree, the context menu, the module menu and the toolbar work."
    );
    let variables: Array = [
        ("pageId", Value::Int(page.as_ref().map_or(0, |_| id))),
        ("pageTitle", Value::from(heading.as_str())),
        ("moduleTitle", Value::from(module_title.as_str())),
        ("message", Value::from(message)),
        ("pageTree", Value::Bool(page_tree)),
    ]
    .into_iter()
    .collect();
    view.render_response(None, Some(PLACEHOLDER), variables)
}

/// The module data of a request as the controller reads it.
pub(crate) fn module_data_of(request: &BackendRequest) -> Array {
    request.module_data.clone().unwrap_or_default()
}
