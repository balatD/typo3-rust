//! `ManagementController`, `QrCodeModuleController` and `ShortUrlModuleController`: the modules
//! that list the redirects of a type.

use std::rc::Rc;

use typo3_authentication::php::{to_int, to_string};
use typo3_extbase::mvc::{ModuleButton, ModuleShortcut, ModuleView, Response, RouteContext};
use typo3_extbase::{Extbase, Extension, Result};
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::php::hsc;
use typo3_php::array::ArrayPath;
use typo3_php::format::{JSON_HEX_AMP, JSON_HEX_APOS, JSON_HEX_QUOT, JSON_HEX_TAG, json_encode};
use typo3_php::{Array, Key, Value};

use crate::demand::{CREATOR_NOT_FOUND, DEFAULT_TYPE, Demand, QR_CODE_TYPE, SHORT_URL_TYPE};
use crate::event::ModifyRedirectManagementControllerViewDataEvent;
use crate::integrity::conflict;
use crate::repository::Repository;
use crate::view_helper::TargetPageRecord;
use crate::{TABLE, class};

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";
const COMMON: &str = "LLL:EXT:redirects/Resources/Private/Language/locallang.xlf:";

/// What the modules do not have in common.
struct Module {
    identifier: &'static str,
    redirect_type: &'static str,
    template: &'static str,
    /// Labels of the button for a new record and of the confirmation to delete some.
    new: &'static str,
    delete_title: &'static str,
    delete_message: &'static str,
    button_group: i64,
}

const REDIRECTS: Module = Module {
    identifier: "redirects",
    redirect_type: DEFAULT_TYPE,
    template: "Management/Overview",
    new: "LLL:EXT:redirects/Resources/Private/Language/locallang_module_redirect.xlf:redirect_add_text",
    delete_title: "LLL:EXT:redirects/Resources/Private/Language/locallang_module_redirect.xlf:labels.delete.title",
    delete_message: "LLL:EXT:redirects/Resources/Private/Language/locallang_module_redirect.xlf:labels.delete.message",
    button_group: 1,
};

const QR_CODES: Module = Module {
    identifier: "qrcodes",
    redirect_type: QR_CODE_TYPE,
    template: "QrCode/Overview",
    new: "redirects.modules.qrcodes:add_text",
    delete_title: "redirects.modules.qrcodes:delete.title",
    delete_message: "redirects.modules.qrcodes:delete.message",
    button_group: 10,
};

const SHORT_URLS: Module = Module {
    identifier: "short_urls",
    redirect_type: SHORT_URL_TYPE,
    template: "ShortUrl/Overview",
    new: "redirects.modules.short_urls:add_text",
    delete_title: "redirects.modules.short_urls:delete.title",
    delete_message: "redirects.modules.short_urls:delete.message",
    button_group: 10,
};

pub(crate) fn register(extension: Extension) -> Extension {
    for (name, value) in [
        (
            class!("Repository\\Demand::DEFAULT_REDIRECT_TYPE"),
            DEFAULT_TYPE,
        ),
        (
            class!("Repository\\Demand::QRCODE_REDIRECT_TYPE"),
            QR_CODE_TYPE,
        ),
        (
            class!("Repository\\Demand::SHORT_URL_REDIRECT_TYPE"),
            SHORT_URL_TYPE,
        ),
    ] {
        typo3_fluid::view_helpers::register_constant(name, value.into());
    }
    extension
        .view_helper(class!("ViewHelpers\\TargetPageRecordViewHelper"), || {
            Rc::new(TargetPageRecord)
        })
        .backend_route(
            class!("Controller\\ManagementController::handleRequest"),
            redirects,
        )
        .backend_route(
            class!("Controller\\QrCodeModuleController::handleRequest"),
            |context| links(context, &QR_CODES),
        )
        .backend_route(
            class!("Controller\\ShortUrlModuleController::handleRequest"),
            |context| links(context, &SHORT_URLS),
        )
}

/// `ManagementController::handleRequest()`.
fn redirects(context: &RouteContext) -> Result<Response> {
    let demand = Demand::from_request(context)?;
    let user = context.user()?;
    let may = |list: &str| user.check(list, TABLE);
    let may_edit = may("tables_modify");
    let view = module_view(context, &REDIRECTS, may_edit)?;
    if !may("tables_select") {
        return Ok(context.module_response(view));
    }
    let extbase = context.extbase;
    let repository = Repository::new(extbase)?;
    let kind = demand.redirect_type.as_str();
    let redirects = repository.find(&demand)?;
    let creators = creators(context, repository.creators(kind)?, &redirects)?;
    let redirects: Array = redirects.into_iter().map(Value::Array).collect();
    let hosts = repository.hosts(kind)?;
    let status_codes = repository.status_codes(kind)?;
    let creation_types = repository.labels("creation_type", kind)?;
    let integrity_status_codes = repository.labels("integrity_status", kind)?;
    let event = || ModifyRedirectManagementControllerViewDataEvent {
        redirects: redirects.clone(),
        hosts: hosts.clone(),
        status_codes: status_codes.clone(),
        creation_types: creation_types.clone(),
        integrity_status_codes: integrity_status_codes.clone(),
        creators: creators.clone(),
        show_hit_counter: counts_hits(context.extbase),
        demand: demand.clone(),
        view: view.clone(),
        request: context.request.clone(),
    };
    let event = extbase.dispatch(event)?.unwrap_or_else(event);
    let mut view = event.view;
    let variables = &mut view.variables;
    variables.insert("redirects", event.redirects);
    variables.insert("hosts", event.hosts);
    variables.insert("statusCodes", event.status_codes);
    variables.insert("creationTypes", event.creation_types);
    variables.insert("integrityStatusCodes", event.integrity_status_codes);
    variables.insert("creatorFilterOptions", creator_options(&event.creators));
    variables.insert("creators", event.creators);
    variables.insert("defaultIntegrityStatus", conflict::NO_CONFLICT);
    variables.insert("demand", event.demand.view());
    variables.insert("showHitCounter", event.show_hit_counter);
    variables.insert("canEditRedirects", may_edit);
    variables.insert("canListRedirects", true);
    let actions = match may_edit {
        true => actions(context, &REDIRECTS)?,
        false => Array::new(),
    };
    variables.insert("actions", actions);
    add_pagination(context, &REDIRECTS, &repository, &demand, variables)?;
    Ok(context.module_response(view))
}

/// `handleRequest()` of the modules for QR codes and short URLs. They rely on the access to the module
/// and on the hosts and targets of the user, not on the permission for the table.
fn links(context: &RouteContext, module: &Module) -> Result<Response> {
    let demand = Demand::from_request(context)?;
    let mut view = module_view(context, module, true)?;
    let repository = Repository::new(context.extbase)?;
    let redirects = repository.find(&demand)?.into_iter().map(Value::Array);
    let variables = &mut view.variables;
    variables.insert("redirects", redirects.collect::<Array>());
    variables.insert("hosts", repository.hosts(&demand.redirect_type)?);
    variables.insert("defaultIntegrityStatus", conflict::NO_CONFLICT);
    variables.insert("demand", demand.view());
    variables.insert("showHitCounter", counts_hits(context.extbase));
    variables.insert("actions", actions(context, module)?);
    if module.redirect_type == SHORT_URL_TYPE {
        let scheme = context.request.uri.split("://").next().unwrap_or_default();
        variables.insert("protocol", scheme);
    }
    add_pagination(context, module, &repository, &demand, variables)?;
    Ok(context.module_response(view))
}

pub(crate) fn counts_hits(extbase: &Extbase) -> bool {
    let configuration = extbase.services().configuration_variables();
    let feature = ["SYS", "features", "redirects.hitCount"];
    configuration.at(&feature).is_some_and(Value::to_bool)
}

fn label(context: &RouteContext, label: &str) -> Result<String> {
    Ok(context.host.utility().sl(label)?)
}

/// The title, the menu of the modules and the buttons.
fn module_view(context: &RouteContext, module: &Module, may_create: bool) -> Result<ModuleView> {
    let mut view = context.module_view(module.template);
    let labels = format!("redirects.modules.{}", module.identifier);
    view.title = label(context, &format!("{labels}:title"))?;
    view.shows_module_menu = true;
    view.has_content_links = true;
    if may_create {
        let mut parameters = Array::new();
        let new = Array::from_iter([(0i64, Value::from("new"))]);
        parameters.set_at(&["edit", TABLE], new);
        parameters.insert("module", module.identifier);
        parameters.set_at(&["defVals", TABLE, "redirect_type"], module.redirect_type);
        parameters.insert("returnUrl", context.uri(module.identifier, &Array::new())?);
        view.buttons.push(ModuleButton {
            icon: "actions-plus".into(),
            title: label(context, module.new)?,
            href: context.uri("record_edit", &parameters)?,
            group: module.button_group,
        });
    }
    view.shortcut = Some(ModuleShortcut {
        route: module.identifier.into(),
        display_name: label(context, &format!("{labels}:short_description"))?,
        arguments: Array::new(),
    });
    Ok(view)
}

/// `ModulePaginationService::preparePagination()` and the address of this page of the list.
fn add_pagination(
    context: &RouteContext,
    module: &Module,
    repository: &Repository,
    demand: &Demand,
    variables: &mut Array,
) -> Result<()> {
    let count = repository.count(demand)?;
    let (page, limit) = (demand.page, demand.limit());
    let pages = (count + limit - 1) / limit;
    let mut pagination = Array::new();
    pagination.insert("current", page);
    pagination.insert("numberOfPages", Value::Float(pages as f64));
    pagination.insert("hasLessPages", page > 1);
    pagination.insert("hasMorePages", page < pages);
    pagination.insert("startRecord", demand.offset().saturating_add(1));
    pagination.insert(
        "endRecord",
        demand.offset().saturating_add(limit).min(count),
    );
    if page < pages {
        pagination.insert("nextPage", page + 1);
    }
    if page > 1 {
        pagination.insert("previousPage", page - 1);
    }
    let mut parameters = Array::new();
    parameters.insert("page", page);
    parameters.insert("demand", demand.parameters());
    parameters.insert("orderField", demand.order_field.as_str());
    parameters.insert("orderDirection", demand.order_direction());
    variables.insert("returnUrl", context.uri(module.identifier, &parameters)?);
    variables.insert("pagination", pagination);
    Ok(())
}

/// The actions for selected records.
fn actions(context: &RouteContext, module: &Module) -> Result<Array> {
    let return_url = context.request.normalized_params.request_uri.as_str();
    let mut edit = Array::new();
    edit.insert("idField", "uid");
    edit.insert("tableName", TABLE);
    let mut delete = edit.clone();
    edit.insert("returnUrl", return_url);
    for (name, text) in [
        ("title", module.delete_title),
        ("content", module.delete_message),
        ("ok", &format!("{CORE}cm.delete")),
        ("cancel", &format!("{CORE}labels.cancel")),
    ] {
        delete.insert(name, label(context, text)?);
    }
    delete.insert("returnUrl", return_url);
    let action = |name: &str, configuration: Array, icon: &str| -> Result<Value> {
        let fluid = context.extbase.services().fluid();
        let icon = fluid
            .services()
            .icon_factory
            .get_icon(icon, IconSize::Small, None, None)?
            .render(None)?;
        let flags = JSON_HEX_AMP | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_HEX_TAG;
        let configuration = json_encode(&Value::Array(configuration), flags).unwrap_or_default();
        let configuration = hsc(&String::from_utf8_lossy(&configuration));
        let mut action = Array::new();
        action.insert("name", name);
        action.insert("configuration", configuration);
        action.insert("icon", icon);
        action.insert("label", label(context, &format!("{CORE}cm.{name}"))?);
        Ok(action.into())
    };
    Ok([
        action("edit", edit, "actions-open")?,
        action("delete", delete, "actions-edit-delete")?,
    ]
    .into_iter()
    .collect())
}

/// `prepareCreators()`: only those of a listed redirect have an avatar.
fn creators(
    context: &RouteContext,
    records: Vec<(i64, Array)>,
    redirects: &[Array],
) -> Result<Array> {
    let mut creators = Array::new();
    for (uid, user) in records {
        let mut creator = Array::new();
        if user.is_empty() {
            let (text, filter) = match uid {
                0 => ("not_tracked", 0),
                _ => ("user_not_found", CREATOR_NOT_FOUND),
            };
            creator.insert("label", label(context, &format!("{COMMON}{text}"))?);
            creator.insert("avatar", "");
            creator.insert("filterValue", filter);
        } else {
            let text = |name: &str| user.at(&[name]).map(to_string).unwrap_or_default();
            let (real_name, name) = (text("realName"), text("username"));
            let shown = match real_name.is_empty() {
                true => name,
                false => format!("{real_name} ({name})"),
            };
            let has_created =
                |redirect: &Array| redirect.at(&["createdby"]).map_or(0, to_int) == uid;
            let avatar = match redirects.iter().any(has_created) {
                true => avatar(context.extbase, &user, 16, false)?,
                false => String::new(),
            };
            creator.insert("label", shown);
            creator.insert("avatar", avatar);
            creator.insert("filterValue", uid);
        }
        creators.insert(uid, creator);
    }
    Ok(creators)
}

/// `Avatar::render()`.
pub(crate) fn avatar(
    extbase: &Extbase,
    user: &Array,
    size: i64,
    with_icon: bool,
) -> Result<String> {
    let services = extbase.services();
    let fluid = services.fluid();
    let avatar = typo3_fluid_typo3::view_helpers::backend::render_avatar(
        || Ok(services.files()?),
        fluid.services(),
        Some(&services.request()),
        user,
        size,
        with_icon,
    );
    Ok(avatar?)
}

/// `buildCreatorFilterOptions()`.
fn creator_options(creators: &Array) -> Array {
    let mut options = Array::new();
    for creator in creators.values() {
        let Value::Array(creator) = creator else {
            continue;
        };
        let part = |name: &str| creator.at(&[name]).cloned().unwrap_or(Value::Null);
        options.insert(
            Key::from(to_string(&part("filterValue")).as_str()),
            part("label"),
        );
    }
    options
}
