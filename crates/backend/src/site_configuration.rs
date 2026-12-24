//! `SiteConfigurationController` of `typo3/cms-backend` (module `site_configuration`): the
//! overview of the sites, the details of a site and the form of its configuration.

use typo3_database::{Order, Restriction, Restrictions};
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_site::{InvalidSite, Site};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::form_engine::FormEngine;
use crate::form_engine::data::CompilerInput;
use crate::form_engine::data::site::{SITE_GROUP, invalid_set_variables, site_variables};
use crate::php::{htmlspecialchars, key_string, to_int, to_string};
use crate::shell::Shell;
use crate::simple_data_handler::{parameter, sanitize_local_url};
use crate::site_writer::{reload, site_error};
use crate::template::{
    Breadcrumb, Button, DropDownButton, DropDownItem, DropDownKind, InputButton, LinkButton,
    ModuleTemplate,
};

pub(crate) const MODULE: &str = "site_configuration";
pub(crate) const LABELS: &str =
    "LLL:EXT:backend/Resources/Private/Language/locallang_siteconfiguration.xlf:";
pub(crate) const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

fn runtime(code: i64, message: impl Into<String>) -> Error {
    Error::exception("RuntimeException", code, message)
}

/// `resolveReturnUrl()`.
pub(crate) fn return_url(shell: &Shell<'_, '_>) -> Result<String, Error> {
    let request = shell.request;
    let url = parameter(request, "returnUrl").map_or(String::new(), |url| to_string(&url));
    let url = sanitize_local_url(&url, request, &shell.scope.instance.environment);
    if url.is_empty() || url == "0" {
        return shell.uri(MODULE, &Array::new());
    }
    Ok(url)
}

/// The URL of a route with the identifier of a site.
pub(crate) fn site_uri(
    shell: &Shell<'_, '_>,
    route: &str,
    site: &str,
    return_url: Option<&str>,
) -> Result<String, Error> {
    let mut parameters = Array::new();
    parameters.insert("site", site);
    if let Some(return_url) = return_url {
        parameters.insert("returnUrl", return_url);
    }
    shell.uri(&format!("{MODULE}.{route}"), &parameters)
}

/// `BackendUtility::getRecord('pages', $uid)`.
pub(crate) fn page_record(shell: &Shell<'_, '_>, uid: i64) -> Result<Option<Array>, Error> {
    typo3_backend_utility::record::get_record(
        &shell.utility(),
        "pages",
        &Value::Int(uid),
        "*",
        "",
        true,
    )
}

/// A link of the document header.
pub(crate) fn link_button(
    view: &ModuleTemplate<'_, '_, '_>,
    label: &str,
    icon: &str,
    href: String,
) -> Result<LinkButton, Error> {
    Ok(LinkButton {
        href,
        title: view.shell.sl(label)?,
        icon: Some(view.icon(icon, IconSize::Small)?),
        show_label_text: true,
        ..Default::default()
    })
}

/// `ComponentFactory::createSaveButton($form)`.
pub(crate) fn save_button(
    view: &ModuleTemplate<'_, '_, '_>,
    form: &str,
) -> Result<InputButton, Error> {
    Ok(InputButton {
        name: "_savedok".into(),
        value: "1".into(),
        title: view.shell.sl(&format!("{CORE}cm.save"))?,
        form: form.into(),
        show_label_text: true,
        ..Default::default()
    }
    .with_icon(view.icon("actions-document-save", IconSize::Small)?))
}

/// The radio buttons of the view menu: label, icon, URL and whether the mode is active.
pub(crate) fn view_mode_items(
    view: &ModuleTemplate<'_, '_, '_>,
    modes: [(&str, &str, String, bool); 2],
) -> Result<Vec<DropDownItem>, Error> {
    modes
        .into_iter()
        .map(|(label, icon, href, active)| {
            Ok(DropDownItem::new(DropDownKind::Radio)
                .with_active(active)
                .with_href(href)
                .with_label(view.shell.sl(label)?)
                .with_icon(view.icon(icon, IconSize::Small)?))
        })
        .collect()
}

/// `addDocHeaderBreadcrumb()`: the module, the root page of the site and the current step.
pub(crate) fn set_breadcrumb(
    view: &mut ModuleTemplate<'_, '_, '_>,
    page: Option<&Array>,
    site: Option<&str>,
    step: Option<Value>,
) -> Result<(), Error> {
    let shell = view.shell;
    let mut nodes = crate::modules::breadcrumb(shell, MODULE, None)?;
    if let Some(page) = page {
        let uid = page.get(&Key::from("uid")).map_or(0, to_int);
        let icon = shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record("pages", page, IconSize::Small)
            .map_err(crate::view::fluid_error)?;
        nodes.push(crate::modules::node(
            &format!("site-root-page-{uid}"),
            &typo3_backend_utility::record::get_record_title(
                &shell.utility(),
                "pages",
                page,
                false,
                true,
            )?,
            icon.identifier(),
            None,
            site.map(|site| site_uri(shell, "detail", site, None))
                .transpose()?,
            false,
        ));
    }
    if let Some(step) = step {
        nodes.push(step);
    }
    view.doc_header.breadcrumb = Breadcrumb::Nodes(nodes);
    Ok(())
}

/// `getAllSitePages()`: the pages with `is_siteroot` and those on the root level.
fn site_pages(scope: &Scope<'_>) -> Result<Array, Error> {
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    restrictions.add(Restriction::Workspace {
        workspace_id: 0,
        include_all_versioned_records: false,
    });
    let mut query = scope.database.query_builder(restrictions);
    let expression = query.expr();
    // folders, separators and links
    let excluded = ["254", "199", "3"].map(str::to_string);
    let language = expression.eq("sys_language_uid", 0);
    let is_root = expression.or(vec![
        expression.and(vec![
            expression.eq("pid", 0),
            expression.not_in_list("doktype", &excluded),
        ]),
        expression.eq("is_siteroot", 1),
    ]);
    query
        .select(&["*"])
        .from("pages", None)
        .and_where(language)
        .and_where(is_root)
        .order_by("pid", Order::Asc)
        .order_by("sorting", Order::Asc);
    let rows = query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?;
    let mut pages = Array::new();
    for row in &rows {
        let mut page = typo3_authentication::row_to_array(row);
        let uid = page.get(&Key::from("uid")).map_or(0, to_int);
        let mut root_line = typo3_authentication::user::be_root_line(&scope.auth(), uid, "", &[])?;
        root_line.pop();
        root_line.reverse();
        page.insert("rootline", root_line.into_iter().collect::<Array>());
        pages.insert(uid, page);
    }
    Ok(pages)
}

/// `getDuplicatedEntryPoints()`: the bases of languages used more than once, whatever their scheme.
fn duplicated_entry_points<'s>(sites: impl Iterator<Item = &'s Site>, pages: &Array) -> Array {
    let mut entry_points = Array::new();
    for site in sites.filter(|site| pages.contains_key(&Key::Int(site.root_page_id))) {
        for language in site.languages.values() {
            let base = language.base.to_string();
            let entry_point = base.trim_end_matches('/');
            let scheme = if language.base.scheme.is_empty() {
                "//".to_string()
            } else {
                format!("{}://", language.base.scheme)
            };
            let path = [entry_point.replace(&scheme, ""), entry_point.to_string()];
            let path = [path[0].as_str(), path[1].as_str()];
            let count = entry_points.at(&path).map_or(0, to_int);
            entry_points.set_at(&path, count + 1);
        }
    }
    entry_points
        .iter()
        .filter(|(_, variants)| match variants {
            Value::Array(variants) => {
                variants.len() > 1 || variants.values().next().map_or(0, to_int) > 1
            }
            _ => false,
        })
        .map(|(key, variants)| (key.clone(), variants.clone()))
        .collect()
}

fn invalid_site_variables(site: &InvalidSite) -> Array {
    [
        ("identifier", Value::from(site.identifier.as_str())),
        (
            "rootPageId",
            site.root_page_id.map_or(Value::Null, Value::Int),
        ),
        ("type", Value::from(site.r#type.as_str())),
        ("code", Value::Int(site.code)),
        ("message", Value::from(site.message.as_str())),
        (
            "field",
            site.field
                .as_deref()
                .map_or(Value::Null, Value::from),
        ),
    ]
    .into_iter()
    .collect()
}

/// `overviewAction()`.
pub(crate) fn overview_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let view_mode = match crate::modules::module_data_of(request).get(&Key::from("viewMode")) {
        Some(mode) if to_string(mode) == "list" => "list",
        _ => "tiles",
    };
    reload(&shell)?;
    let sites = scope.instance.sites();
    let mut pages = site_pages(scope)?;
    let mut unassigned = Array::new();
    let mut duplicated_root_pages = Array::new();
    for (identifier, site) in &sites.sites {
        let Some(Value::Array(page)) = pages.get_mut(&Key::Int(site.root_page_id)) else {
            unassigned.push(site_variables(site));
            continue;
        };
        if let Some(other) = page.at(&["siteConfiguration", "identifier"]).cloned() {
            let mut identifiers = match duplicated_root_pages.get(&Key::Int(site.root_page_id)) {
                Some(Value::Array(identifiers)) => identifiers.clone(),
                _ => Array::new(),
            };
            identifiers.push(other);
            identifiers.push(site.identifier.as_str());
            duplicated_root_pages.insert(
                site.root_page_id,
                typo3_php::standard::array_unique(&identifiers),
            );
        }
        page.insert("siteIdentifier", identifier.as_str());
        page.insert("siteConfiguration", site_variables(site));
    }
    let mut invalid_sites = Array::new();
    for (identifier, site) in &sites.invalid_sites {
        let mut variables = invalid_site_variables(site);
        if let Some(Value::Array(page)) =
            pages.get_mut(&Key::Int(site.root_page_id.unwrap_or_default()))
        {
            page.insert("invalidSiteIdentifier", identifier.as_str());
            variables.insert("rootPage", page.clone());
        }
        invalid_sites.insert(identifier.as_str(), variables);
    }
    let (mut with_site, mut without_site) = (Array::new(), Array::new());
    for page in pages.values() {
        let Value::Array(fields) = page else {
            continue;
        };
        if fields.contains_key(&Key::from("siteConfiguration")) {
            with_site.push(page.clone());
        } else if !fields.contains_key(&Key::from("invalidSiteIdentifier")) {
            without_site.push(page.clone());
        }
    }
    let mut view = ModuleTemplate::new(&shell, MODULE)?;
    view.set_shortcut_context(
        MODULE,
        &shell.sl("backend.modules.site_configuration:short_description")?,
        &Array::new(),
    )?;
    let mode_uri = |mode: &str| {
        let parameters: Array = [("viewMode", mode)].into_iter().collect();
        shell.uri(MODULE, &parameters)
    };
    let items = view_mode_items(
        &view,
        [
            (
                &format!("{CORE}labels.view.tiles"),
                "actions-viewmode-tiles",
                mode_uri("tiles")?,
                view_mode == "tiles",
            ),
            (
                &format!("{CORE}labels.view.list"),
                "actions-viewmode-list",
                mode_uri("list")?,
                view_mode == "list",
            ),
        ],
    )?;
    let button = DropDownButton {
        label: shell.sl(&format!("{CORE}labels.view"))?,
        show_label_text: true,
        items,
        ..Default::default()
    }
    .with_icon(view.icon("actions-cog", IconSize::Medium)?);
    view.doc_header
        .add_button(Button::DropDown(button), "right", 2);
    view.set_title(&shell.sl("backend.modules.site_configuration:title")?, "");
    view.layout = "normal";
    view.shared_icons = true;
    let mut variables = Array::new();
    variables.set_at(&["viewMode", "value"], view_mode);
    let duplicated_entry_points = duplicated_entry_points(sites.sites.values(), &pages);
    for (name, value) in [
        ("pages", pages),
        ("unassignedSites", unassigned),
        ("invalidSites", invalid_sites),
        ("duplicatedRootPages", duplicated_root_pages),
        ("duplicatedEntryPoints", duplicated_entry_points),
        (
            "invalidSets",
            invalid_set_variables(scope.instance.set_registry.invalid_sets()),
        ),
        ("rootPagesWithSiteConfiguration", with_site),
        ("rootPagesWithoutSiteConfiguration", without_site),
    ] {
        variables.insert(name, value);
    }
    view.render_response(Some("SiteConfiguration/Overview"), None, variables)
}

/// The `site` query parameter, `None` when it is empty.
fn requested_site(request: &BackendRequest) -> Option<String> {
    request
        .query
        .get(&Key::from("site"))
        .filter(|site| site.to_bool())
        .map(to_string)
}

/// `detailAction()`.
pub(crate) fn detail_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let identifier = requested_site(request)
        .ok_or_else(|| runtime(1763919655, "Site identifier to show details must be set"))?;
    let sites = scope.instance.sites();
    if let Some(invalid) = sites.invalid_sites.get(&identifier) {
        let uri = if invalid.root_page_id.is_some() {
            site_uri(&shell, "edit", &identifier, None)?
        } else {
            shell.uri(MODULE, &Array::new())?
        };
        return Ok(Response::redirect(&uri, 302, &[]));
    }
    let site = sites.by_identifier(&identifier).map_err(site_error)?;
    let page = page_record(&shell, site.root_page_id)?;
    let categories = crate::site_settings::categories(&shell, site, true)?;
    let local_settings = crate::site_settings::local_settings(&shell, site)?;

    let mut view = ModuleTemplate::new(&shell, MODULE)?;
    let back = link_button(
        &view,
        &format!("{CORE}labels.goBack"),
        "actions-view-go-back",
        return_url(&shell)?,
    )?;
    view.doc_header.add_button(Button::Link(back), "left", 1);
    let detail_uri = site_uri(&shell, "detail", &identifier, None)?;
    for (label, icon, route, group) in [
        ("edit.site_configuration", "actions-open", "edit", 3),
        ("edit.editSiteSettings", "actions-cog", "editSettings", 5),
    ] {
        let button = link_button(
            &view,
            &format!("{LABELS}{label}"),
            icon,
            site_uri(&shell, route, &identifier, Some(&detail_uri))?,
        )?;
        view.doc_header
            .add_button(Button::Link(button), "left", group);
    }
    let arguments: Array = [("site", identifier.as_str())].into_iter().collect();
    view.set_shortcut_context(
        "site_configuration.detail",
        &crate::form_engine::sprintf(
            &shell.sl(&format!("{LABELS}labels.detail"))?,
            &[Value::from(identifier.as_str())],
        ),
        &arguments,
    )?;
    set_breadcrumb(&mut view, page.as_ref(), None, None)?;
    view.set_title(&shell.sl("backend.modules.site_settings:title")?, "");
    view.layout = "normal";
    view.shared_icons = true;
    let mut variables = Array::new();
    variables.insert("site", site_variables(site));
    variables.insert("page", page.unwrap_or_default());
    variables.insert("categories", categories);
    variables.set_at(&["localSettings", "map"], local_settings);
    view.render_response(Some("SiteConfiguration/Detail"), None, variables)
}

/// `editAction()`: the form of a new configuration or an existing one.
pub(crate) fn edit_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    reload(&shell)?;
    let sites = scope.instance.sites();
    let page_uid = request.query.get(&Key::from("pageUid")).map_or(0, to_int);
    let identifier = requested_site(request);
    let mut invalid_site = None;
    let mut invalid_field_label = String::new();
    let mut default_values = Array::new();
    let root_page_id = match &identifier {
        None if page_uid == 0 => {
            return Err(runtime(
                1521561148,
                "Either site identifier to edit a config or page uid to add new config must be set",
            ));
        }
        None => {
            default_values.set_at(&["site", "rootPageId"], page_uid);
            page_uid
        }
        Some(identifier) => {
            invalid_site = sites.invalid_sites.get(identifier);
            if let Some(field) = invalid_site.and_then(|site| site.field.as_deref())
                && invalid_site.is_some_and(|site| site.root_page_id.is_some())
            {
                let configuration = crate::site_writer::load(&shell, identifier)?;
                invalid_field_label = configuration_path_label(&shell, field, configuration)?;
            }
            sites
                .sites
                .get(identifier)
                .map(|site| site.root_page_id)
                .or_else(|| invalid_site.and_then(|site| site.root_page_id))
                .ok_or_else(|| {
                    runtime(
                        1521561226,
                        format!("Existing config for site {identifier} not found"),
                    )
                })?
        }
    };
    let page = page_record(&shell, root_page_id)?;
    let return_url = return_url(&shell)?;
    let engine = FormEngine::for_sites(&shell)?;
    let mut extra = Array::new();
    extra.set_at(
        &["customData", "siteIdentifier"],
        identifier.clone().unwrap_or_default(),
    );
    let mut data = engine.compile_group(
        CompilerInput {
            table: "site".into(),
            vanilla_uid: Value::Int(root_page_id),
            command: if identifier.is_none() { "new" } else { "edit" }.into(),
            return_url: Some(return_url.clone()),
            default_values: Some(default_values),
            override_values: None,
            extra,
        },
        SITE_GROUP,
    )?;
    data.set(&["renderType"], "formWrapContainer");
    let result = engine.render(&data)?;
    let step_label = shell.sl(if identifier.is_none() {
        "backend.siteconfiguration:edit.createNewSite"
    } else {
        "backend.siteconfiguration:edit.typeLabel"
    })?;
    let document_title = match &identifier {
        None => step_label.clone(),
        Some(identifier) => [identifier, &step_label]
            .into_iter()
            .filter(|part| !part.is_empty() && *part != "0")
            .cloned()
            .collect::<Vec<_>>()
            .join(" · "),
    };
    let html = format!(
        "<h1>{}</h1>{}",
        htmlspecialchars(&document_title),
        result.html
    );
    crate::edit_document::add_assets(&shell, &[result])?;

    let mut view = ModuleTemplate::new(&shell, MODULE)?;
    view.doc_header.automatic_reload_button = false;
    let mut close = link_button(
        &view,
        &format!("{CORE}labels.close"),
        "actions-close",
        "#".into(),
    )?;
    close.classes = "t3js-editform-close".into();
    view.doc_header.add_button(Button::Link(close), "left", 1);
    let save = save_button(&view, "siteConfigurationController")?;
    view.doc_header.add_button(Button::Input(save), "left", 2);
    if let Some(identifier) = identifier
        .as_deref()
        .filter(|identifier| sites.sites.contains_key(*identifier))
    {
        let edit_uri = site_uri(&shell, "edit", identifier, None)?;
        let button = link_button(
            &view,
            &format!("{LABELS}edit.editSiteSettings"),
            "actions-open",
            site_uri(&shell, "editSettings", identifier, Some(&edit_uri))?,
        )?;
        view.doc_header.add_button(Button::Link(button), "left", 3);
    }
    let site_argument = identifier.as_deref().map_or(Value::Null, Value::from);
    let arguments: Array = [("site", site_argument)].into_iter().collect();
    view.set_shortcut_context("site_configuration.edit", &document_title, &arguments)?;
    let step = crate::modules::node(
        "site-configuration-step",
        &step_label,
        if identifier.is_none() {
            "actions-plus"
        } else {
            "actions-open"
        },
        None,
        None,
        false,
    );
    set_breadcrumb(&mut view, page.as_ref(), identifier.as_deref(), Some(step))?;
    view.set_title(&document_title, "");
    view.layout = "normal";
    view.shared_icons = true;
    let variables: Array = [
        ("rootPageId", Value::Int(root_page_id)),
        ("returnUrl", Value::from(return_url)),
        ("formEngineHtml", Value::from(html)),
        ("formEngineFooter", Value::from("")),
        (
            "invalidSite",
            invalid_site.map_or(Value::Null, |site| {
                Value::Array(invalid_site_variables(site))
            }),
        ),
        ("invalidSiteFieldLabel", Value::from(invalid_field_label)),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("SiteConfiguration/Edit"), None, variables)
}

/// `resolveConfigurationPathLabel()`: "languages.1.base" as the labels of the form.
fn configuration_path_label(
    shell: &Shell<'_, '_>,
    path: &str,
    mut configuration: Array,
) -> Result<String, Error> {
    let engine = FormEngine::for_sites(shell)?;
    let mut table = "site".to_string();
    let mut labels = Vec::new();
    let mut segments: std::collections::VecDeque<&str> = path.split('.').collect();
    while let Some(segment) = segments.pop_front() {
        let column = engine
            .tca(&table)
            .and_then(|tca| tca.array_at(&["columns", segment]).cloned());
        let Some(column) = column else {
            // options the form does not manage are shown as they are
            labels.push(
                std::iter::once(segment)
                    .chain(segments)
                    .collect::<Vec<_>>()
                    .join("."),
            );
            break;
        };
        let label = column
            .get(&Key::from("label"))
            .map_or(segment.to_string(), to_string);
        labels.push(shell.sl(&label)?);
        let child_table =
            if column.at(&["config", "type"]).map(to_string).as_deref() == Some("siteLanguage") {
                Some("site_language".to_string())
            } else {
                column.at(&["config", "foreign_table"]).map(to_string)
            };
        if let Some(child_table) = child_table
            && let Some(index) = segments.pop_front()
        {
            configuration = configuration
                .array_at(&[segment, index])
                .cloned()
                .unwrap_or_default();
            labels.push(
                ["title", "condition"]
                    .into_iter()
                    .find_map(|name| {
                        configuration
                            .get(&Key::from(name))
                            .filter(|value| !value.is_null())
                    })
                    .map_or(index.to_string(), to_string),
            );
            table = child_table;
        }
    }
    Ok(labels.join(" › "))
}

/// The first entry of an array.
pub(crate) fn first_entry(array: &Array) -> Option<(String, &Value)> {
    array
        .iter()
        .next()
        .map(|(key, value)| (key_string(key), value))
}
