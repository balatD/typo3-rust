//! The backend shell: `BackendController` (`mainAction`, `getModuleMenu`, `getTopbar`), the
//! sidebar with the module menu (`SidebarFactory`, `ModuleMenuSidebarComponent`), the toolbar
//! items of the backend (`ToolbarItemsRegistry`) and `SystemInformationController`.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_fluid::TemplateView;
use typo3_frontend::Response;
use typo3_page_renderer::{JavaScriptModuleInstruction, PageRenderer};
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope, backend_path_from_request};
use crate::module::{MenuModule, ModuleProvider, ModuleUser};
use crate::page::{
    backend_settings, page_renderer_error, resource_request, set_up_basic_page_renderer, sitename,
    system_resource_uri,
};
use crate::php::{htmlspecialchars, path, to_int, to_string};
use crate::routing::{ReferenceType, RouteRedirect};
use crate::uri_builder::{DetachedUriBuilder, UriBuilder};
use crate::view::{fluid_error, value_string};

/// `Typo3Version::getVersion()`.
pub(crate) fn typo3_version(scope: &Scope<'_>) -> String {
    scope
        .backend
        .configuration
        .package_versions
        .get("core")
        .cloned()
        .unwrap_or_default()
}

/// The JSON of a PHP value as `json_encode()` writes it.
pub(crate) fn json(value: &Value, flags: u32) -> String {
    typo3_php::format::json_encode(value, flags)
        .map(|json| String::from_utf8_lossy(&json).into_owned())
        .unwrap_or_default()
}

/// `GeneralUtility::jsonEncodeForHtmlAttribute($value, false)`.
pub(crate) fn json_for_html_attribute(value: &Value) -> String {
    use typo3_php::format::{JSON_HEX_AMP, JSON_HEX_APOS, JSON_HEX_QUOT, JSON_HEX_TAG};
    json(
        value,
        JSON_HEX_TAG | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_HEX_AMP,
    )
}

/// `json_decode($json, true)` of a JSON string, `None` for invalid JSON.
pub(crate) fn json_decode(json: &str) -> Option<Value> {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .map(|json| crate::snapshot::php_value(&json))
}

/// The request-scoped services of the views and controllers of a logged-in user:
/// `$GLOBALS['LANG']`, the shared `PageRenderer` and the `UriBuilder`.
pub(crate) struct Shell<'s, 'a> {
    pub scope: &'s Scope<'a>,
    pub request: &'s BackendRequest,
    pub locale: typo3_localization::Locale,
    pub renderer: Rc<RefCell<PageRenderer>>,
    pub uri: DetachedUriBuilder,
    /// The `FlashMessageService` of the request.
    pub flash_messages: Rc<typo3_fluid_typo3::messaging::FlashMessageService>,
    ts_config: Array,
}

impl<'s, 'a> Shell<'s, 'a> {
    pub(crate) fn new(scope: &'s Scope<'a>, request: &'s BackendRequest) -> Result<Self, Error> {
        let locale = scope
            .backend
            .localization
            .locales
            .create_locale_from_user_preferences(Some(&scope.language.borrow()));
        let mut renderer = crate::view::page_renderer(scope.instance, scope.backend)?;
        renderer.set_label_loader(Rc::new(Labels {
            localization: scope.backend.localization.clone(),
        }));
        let uri = UriBuilder::new(scope, request).detached()?;
        let ts_config = {
            let mut user = scope.user.borrow_mut();
            match user.as_mut() {
                Some(user) => user.ts_config(&scope.auth())?,
                None => Array::new(),
            }
        };
        Ok(Self {
            scope,
            request,
            locale,
            renderer: Rc::new(RefCell::new(renderer)),
            uri,
            flash_messages: Rc::new(typo3_fluid_typo3::messaging::FlashMessageService::new()),
            ts_config,
        })
    }

    /// `$GLOBALS['LANG']`.
    pub(crate) fn language(&self) -> typo3_localization::LanguageService<'_> {
        self.scope
            .backend
            .localization
            .create_language_service(typo3_localization::LocaleArgument::Locale(&self.locale))
    }

    /// The helpers of `typo3-backend-utility` with the user, language and clock of this request.
    pub(crate) fn utility(&self) -> typo3_backend_utility::Context<'_> {
        let mut context = typo3_backend_utility::Context::new(
            self.scope.auth(),
            &self.scope.user,
            self.language(),
            &self.scope.backend.configuration.system_information.timezone,
        );
        context.hooks.system_language_title = Some(Box::new(|page_id, language_id| {
            Ok(
                crate::record_list::translation::system_languages(self, page_id)?
                    .get(&language_id)
                    .map(|language| language.title.clone()),
            )
        }));
        context.hooks.country_label = Some(|code| {
            let country = typo3_extbase::domain::Country::by_iso_code(code)?;
            Some(country.localized_name_label())
        });
        context.hooks.items_processor = Some(Box::new(|table, field, row, items| {
            crate::items_processors::process(self, table, field, row, items)
        }));
        context.hooks.page_ts_config = Some(Box::new(|page_id, root_line, page, overrides| {
            typo3_frontend::backend_page_ts_config(
                self.scope.instance,
                &crate::extbase::context(self.scope),
                self.scope.user.borrow().as_ref(),
                page_id,
                root_line,
                page,
                overrides,
            )
            .map_err(crate::extbase::frontend_error)
        }));
        context
    }

    /// `$GLOBALS['LANG']->sL()`.
    pub(crate) fn sl(&self, label: &str) -> Result<String, Error> {
        self.language()
            .sl(label)
            .map_err(crate::controller::localization_error)
    }

    /// `UriBuilder::buildUriFromRoute()` as absolute path.
    pub(crate) fn uri(&self, route: &str, parameters: &Array) -> Result<String, Error> {
        self.uri
            .build(route, parameters, ReferenceType::AbsolutePath)
    }

    /// The backend user's TSconfig (`getTSConfig()`).
    pub(crate) fn ts_config(&self) -> Result<Array, Error> {
        Ok(self.ts_config.clone())
    }

    /// `$backendUser->uc`.
    pub(crate) fn uc(&self) -> Array {
        self.scope
            .user
            .borrow()
            .as_ref()
            .map(|user| user.uc.clone())
            .unwrap_or_default()
    }

    pub(crate) fn is_admin(&self) -> bool {
        self.scope
            .user
            .borrow()
            .as_ref()
            .is_some_and(typo3_authentication::BackendUser::is_admin)
    }

    /// `BackendViewFactory::create()` for this request: the templates of EXT:backend and of
    /// the route's package.
    pub(crate) fn view(&self) -> Result<TemplateView, Error> {
        self.view_with_renderer(self.renderer.clone())
    }

    pub(crate) fn view_with_renderer(
        &self,
        renderer: Rc<RefCell<PageRenderer>>,
    ) -> Result<TemplateView, Error> {
        crate::view::create_backend_view(self, renderer, &self.view_packages())
    }

    /// [`Shell::view()`] for a further view of the request: the icon instances the request
    /// created stay shared, as upstream.
    pub(crate) fn view_keeping_icons(&self) -> Result<TemplateView, Error> {
        crate::view::create_backend_view_keeping_icons(
            self,
            self.renderer.clone(),
            &self.view_packages(),
        )
    }

    fn view_packages(&self) -> Vec<String> {
        let package = self
            .request
            .route
            .as_ref()
            .map(|result| result.route.package_name.clone())
            .unwrap_or_default();
        let mut packages = vec!["typo3/cms-backend".to_string()];
        if !package.is_empty() && !packages.contains(&package) {
            packages.push(package);
        }
        packages
    }

    /// The module access subject of the user.
    pub(crate) fn module_user<'u>(
        &self,
        user: &'u typo3_authentication::BackendUser,
    ) -> Result<ModuleUser<'u>, Error> {
        let ts_config = self.ts_config()?;
        let hide_modules = trim_explode(
            &path(&ts_config, &["options.", "hideModules"])
                .map(to_string)
                .unwrap_or_default(),
        );
        let collapsed = match user.uc.get(&Key::from("modulemenu")) {
            Some(Value::String(state)) => match json_decode(&String::from_utf8_lossy(state)) {
                Some(Value::Array(state)) => state
                    .iter()
                    .map(|(key, _)| crate::php::key_string(key))
                    .collect(),
                _ => Vec::new(),
            },
            Some(Value::Array(state)) => state
                .iter()
                .map(|(key, _)| crate::php::key_string(key))
                .collect(),
            _ => Vec::new(),
        };
        Ok(ModuleUser {
            user,
            is_system_maintainer: user.is_system_maintainer(&self.scope.auth()),
            hide_modules,
            collapsed,
        })
    }

    pub(crate) fn modules(&self) -> ModuleProvider<'_> {
        ModuleProvider {
            registry: &self.scope.backend.modules,
            workspaces: self.scope.instance.packages.is_active("workspaces"),
        }
    }

    /// A Fluid value of a menu module (the getters of `MenuModule`).
    pub(crate) fn menu_module_value(&self, module: &MenuModule) -> Value {
        let registry = &self.scope.backend.modules;
        let Some(definition) = registry.module(&module.identifier) else {
            return Value::Null;
        };
        let sub_modules: Array = module
            .sub_modules
            .iter()
            .map(|sub| (sub.identifier.as_str(), self.menu_module_value(sub)))
            .collect();
        let has_parent = registry.parent(&module.identifier).is_some();
        let entries: Vec<(&str, Value)> = vec![
            ("identifier", Value::from(module.identifier.as_str())),
            (
                "iconIdentifier",
                Value::from(registry.icon_identifier(&module.identifier)),
            ),
            ("title", Value::from(definition.title.as_str())),
            ("description", Value::from(definition.description.as_str())),
            (
                "shortDescription",
                Value::from(definition.short_description.as_str()),
            ),
            ("standalone", Value::Bool(definition.standalone)),
            ("component", Value::from(definition.component.as_str())),
            (
                "navigationComponent",
                Value::from(registry.navigation_component(&module.identifier)),
            ),
            ("path", Value::from(definition.path.as_str())),
            ("subModules", Value::Array(sub_modules)),
            ("collapsed", Value::Bool(module.collapsed)),
            ("isCollapsed", Value::Bool(module.collapsed)),
            (
                "shouldBeLinked",
                Value::Bool(definition.standalone || has_parent),
            ),
            ("parentModule", Value::Null),
            ("appearance", Value::Array(definition.appearance.clone())),
        ];
        Value::Array(entries.into_iter().collect())
    }
}

/// `GeneralUtility::trimExplode(',', $list, true)`.
pub(crate) fn trim_explode(list: &str) -> Vec<String> {
    list.split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

/// `getLabelsFromResource()` of the page renderer's language.
struct Labels {
    localization: Rc<typo3_localization::Localization>,
}

impl typo3_page_renderer::LabelLoader for Labels {
    fn labels(&self, file_reference: &str, locale: &typo3_page_renderer::Locale) -> Array {
        let locale = self.localization.locales.create_locale(&locale.name, None);
        let language = self
            .localization
            .create_language_service(typo3_localization::LocaleArgument::Locale(&locale));
        language
            .labels_from_resource(file_reference)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, label)| (key, label.map_or(Value::Null, Value::from)))
            .collect()
    }
}

/// The sidebar (`Sidebar::render()`).
pub(crate) struct Sidebar {
    pub html: String,
    pub modules: Vec<String>,
    pub accessible: bool,
    pub expanded: bool,
}

impl Sidebar {
    fn value(&self) -> Value {
        let modules: Array = self
            .modules
            .iter()
            .map(|m| Value::from(m.as_str()))
            .collect();
        Value::Array(
            [
                ("html", Value::from(self.html.as_str())),
                ("modules", Value::Array(modules)),
                ("accessible", Value::Bool(self.accessible)),
                ("expanded", Value::Bool(self.expanded)),
            ]
            .into_iter()
            .collect(),
        )
    }
}

/// `SidebarFactory::create()->render()` with the module menu component.
pub(crate) fn sidebar(shell: &Shell<'_, '_>) -> Result<Sidebar, Error> {
    let menu = module_menu_html(shell)?;
    let uc = shell.uc();
    let collapsed = path(
        &uc,
        &["BackendComponents", "States", "typo3-sidebar", "collapsed"],
    );
    let expanded = !matches!(collapsed, Some(Value::Bool(true)))
        && !matches!(collapsed, Some(Value::String(s)) if s == b"true");
    Ok(match menu {
        Some(html) => Sidebar {
            html: format!(
                "<div class=\"sidebar-container\"><div class=\"sidebar-component\" data-identifier=\"module-menu\">{html}</div></div>"
            ),
            modules: vec!["@typo3/backend/module-menu.js".to_string()],
            accessible: true,
            expanded,
        },
        None => Sidebar {
            html: String::new(),
            modules: Vec::new(),
            accessible: false,
            expanded,
        },
    })
}

/// `ModuleMenuSidebarComponent::getResult()`: `None` without accessible modules.
fn module_menu_html(shell: &Shell<'_, '_>) -> Result<Option<String>, Error> {
    let user = shell.scope.user.borrow();
    let Some(user) = user.as_ref() else {
        return Ok(None);
    };
    let module_user = shell.module_user(user)?;
    let provider = shell.modules();
    let modules = provider.modules_for_module_menu(&module_user);
    if modules.is_empty() {
        return Ok(None);
    }
    let registry = &shell.scope.backend.modules;
    let mut information = Array::new();
    for module in provider.flat_modules(&module_user) {
        let identifier = &module.identifier;
        let has_parent = registry.parent(identifier).is_some();
        let linked = module.standalone || has_parent;
        let aliases: Array = module
            .aliases
            .iter()
            .map(|a| Value::from(a.as_str()))
            .collect();
        let entry: Array = [
            ("name", Value::from(identifier.as_str())),
            ("aliases", Value::Array(aliases)),
            ("component", Value::from(module.component.as_str())),
            (
                "navigationComponentId",
                Value::from(registry.navigation_component(identifier)),
            ),
            (
                "parent",
                Value::from(if has_parent {
                    module.parent.as_str()
                } else {
                    ""
                }),
            ),
            (
                "link",
                Value::from(if linked {
                    shell.uri(identifier, &Array::new())?
                } else {
                    String::new()
                }),
            ),
        ]
        .into_iter()
        .collect();
        information.insert(identifier.as_str(), entry);
    }
    let modules: Array = modules
        .iter()
        .map(|module| (module.identifier.as_str(), shell.menu_module_value(module)))
        .collect();
    let view = shell.view()?;
    let variables: Array = [
        ("modules", Value::Array(modules)),
        (
            "modulesInformation",
            Value::from(json_for_html_attribute(&Value::Array(information))),
        ),
    ]
    .into_iter()
    .collect();
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let html = view
        .render(Some("Backend/ModuleMenu"))
        .map_err(fluid_error)?;
    Ok(Some(value_string(&html)))
}

const TOOLBAR_ITEM_INTERFACE: &str = "TYPO3\\CMS\\Backend\\Toolbar\\ToolbarItemInterface";

/// A toolbar item for the templates: the rendered item and drop-down with the JavaScript
/// modules their templates add, registered when the topbar template reads them.
struct ToolbarItem {
    class: &'static str,
    item: Rendered,
    drop_down: Option<Rendered>,
    attributes: Array,
    index: i64,
    renderer: Rc<RefCell<PageRenderer>>,
}

impl ToolbarItem {
    fn register(&self, modules: &[String]) {
        let mut renderer = self.renderer.borrow_mut();
        for module in modules {
            renderer.asset_collector.add_java_script_module(module);
        }
    }
}

impl typo3_php::Object for ToolbarItem {
    fn class_name(&self) -> &str {
        self.class
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class)
            || class.eq_ignore_ascii_case(TOOLBAR_ITEM_INTERFACE)
            || class.eq_ignore_ascii_case(
                "TYPO3\\CMS\\Backend\\Toolbar\\RequestAwareToolbarItemInterface",
            )
    }

    fn has_method(&self, name: &str) -> bool {
        [
            "getItem",
            "getDropDown",
            "hasDropDown",
            "getAdditionalAttributes",
            "getIndex",
            "checkAccess",
        ]
        .iter()
        .any(|method| method.eq_ignore_ascii_case(name))
    }

    fn call_method(&self, name: &str, _arguments: Vec<Value>) -> Result<Value, typo3_php::Error> {
        let name = name.to_ascii_lowercase();
        Ok(match name.as_str() {
            "getitem" => {
                self.register(&self.item.1);
                Value::from(self.item.0.as_str())
            }
            "getdropdown" => match &self.drop_down {
                Some((html, modules)) => {
                    self.register(modules);
                    Value::from(html.as_str())
                }
                None => Value::from(""),
            },
            "hasdropdown" => Value::Bool(self.drop_down.is_some()),
            "getadditionalattributes" => Value::Array(self.attributes.clone()),
            "getindex" => Value::Int(self.index),
            "checkaccess" => Value::Bool(true),
            _ => {
                return Err(typo3_php::Error::new(
                    typo3_php::Error::ERROR,
                    format!("Call to undefined method {}::{name}()", self.class),
                ));
            }
        })
    }
}

/// Rendered HTML with the JavaScript modules its templates added.
type Rendered = (String, Vec<String>);

/// Renders a template of a toolbar item with its own asset collection.
fn render_toolbar_template(
    shell: &Shell<'_, '_>,
    template: &str,
    variables: Array,
) -> Result<Rendered, Error> {
    let renderer = Rc::new(RefCell::new(crate::view::page_renderer(
        shell.scope.instance,
        shell.scope.backend,
    )?));
    let view = shell.view_with_renderer(renderer.clone())?;
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let html = view.render(Some(template)).map_err(fluid_error)?;
    let modules = renderer.borrow().asset_collector.java_script_modules();
    Ok((value_string(&html), modules))
}

/// A cache action of the clear cache menu.
struct CacheAction {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    endpoint: String,
    severity: &'static str,
}

impl CacheAction {
    fn value(&self) -> Value {
        Value::Array(
            [
                ("id", Value::from(self.id)),
                ("title", Value::from(self.title)),
                ("description", Value::from(self.description)),
                ("endpoint", Value::from(self.endpoint.as_str())),
                ("severity", Value::from(self.severity)),
                ("iconIdentifier", Value::from("actions-bolt-alt")),
            ]
            .into_iter()
            .collect(),
        )
    }
}

/// The toolbar items the user has access to, ordered by their index
/// (`BackendController::getToolbarItems()`).
fn toolbar_items(shell: &Shell<'_, '_>) -> Result<Vec<ToolbarItem>, Error> {
    let ts_config = shell.ts_config()?;
    let is_admin = shell.is_admin();
    let option = |name: &str| path(&ts_config, &["options.", "clearCache.", name]);
    let mut items = Vec::new();
    let item = |class: &'static str,
                item: Rendered,
                drop_down: Option<Rendered>,
                attributes: Array,
                index: i64| ToolbarItem {
        class,
        item,
        drop_down,
        attributes,
        index,
        renderer: shell.renderer.clone(),
    };
    // LiveSearchToolbarItem (10)
    let records = {
        let user = shell.scope.user.borrow();
        match user.as_ref() {
            Some(user) => shell
                .modules()
                .access_granted("records", &shell.module_user(user)?),
            None => false,
        }
    };
    if records {
        items.push(item(
            "TYPO3\\CMS\\Backend\\Backend\\ToolbarItems\\LiveSearchToolbarItem",
            render_toolbar_template(shell, "ToolbarItems/LiveSearchToolbarItem", Array::new())?,
            None,
            [("class", "t3js-toolbar-item-search")]
                .into_iter()
                .collect(),
            10,
        ));
    }
    // ClearCacheToolbarItem (20)
    let mut actions = Vec::new();
    if is_admin || option("pages").is_some_and(Value::to_bool) {
        actions.push(CacheAction {
            id: "pages",
            title: "core.cache:group.pages.label",
            description: "core.cache:group.pages.description",
            endpoint: shell.uri("ajax_clearcache_group_pages", &Array::new())?,
            severity: "success",
        });
    }
    if option("all").is_some_and(Value::to_bool)
        || (is_admin && option("all").is_none_or(Value::to_bool))
    {
        actions.push(CacheAction {
            id: "all",
            title: "core.cache:group.all.label",
            description: "core.cache:group.all.description",
            endpoint: shell.uri("ajax_clearcache_group_all", &Array::new())?,
            severity: "danger",
        });
    }
    let clear_cache_access = is_admin
        || actions
            .iter()
            .any(|action| option(action.id).is_some_and(Value::to_bool));
    if clear_cache_access {
        let class = "TYPO3\\CMS\\Backend\\Backend\\ToolbarItems\\ClearCacheToolbarItem";
        if actions.len() > 1 {
            let list: Array = actions.iter().map(CacheAction::value).collect();
            items.push(item(
                class,
                render_toolbar_template(shell, "ToolbarItems/ClearCacheToolbarItem", Array::new())?,
                Some(render_toolbar_template(
                    shell,
                    "ToolbarItems/ClearCacheToolbarItemDropDown",
                    [("cacheActions", Value::Array(list))].into_iter().collect(),
                )?),
                Array::new(),
                20,
            ));
        } else {
            let variables: Array = match actions.last() {
                Some(action) => [
                    ("endpoint", Value::from(action.endpoint.as_str())),
                    ("title", Value::from(action.title)),
                    ("iconIdentifier", Value::from("actions-bolt-alt")),
                ]
                .into_iter()
                .collect(),
                None => [
                    ("endpoint", Value::Null),
                    ("title", Value::Null),
                    ("iconIdentifier", Value::Null),
                ]
                .into_iter()
                .collect(),
            };
            items.push(item(
                class,
                render_toolbar_template(
                    shell,
                    "ToolbarItems/ClearCacheToolbarItemSingle",
                    variables,
                )?,
                None,
                Array::new(),
                20,
            ));
        }
    }
    // SystemInformationToolbarItem (30)
    if is_admin {
        items.push(item(
            "TYPO3\\CMS\\Backend\\Backend\\ToolbarItems\\SystemInformationToolbarItem",
            render_toolbar_template(
                shell,
                "ToolbarItems/SystemInformationToolbarItem",
                Array::new(),
            )?,
            Some(system_information_drop_down(shell)?),
            Array::new(),
            30,
        ));
    }
    // BookmarkToolbarItem (40)
    if path(&ts_config, &["options.", "enableBookmarks"]).is_some_and(Value::to_bool) {
        items.push(item(
            "TYPO3\\CMS\\Backend\\Backend\\ToolbarItems\\BookmarkToolbarItem",
            render_toolbar_template(shell, "ToolbarItems/BookmarkToolbarItemItem", Array::new())?,
            Some(render_toolbar_template(
                shell,
                "ToolbarItems/BookmarkToolbarItemDropDown",
                Array::new(),
            )?),
            Array::new(),
            40,
        ));
    }
    // UserToolbarItem (90)
    let (user_item, user_drop_down) = user_toolbar_item(shell, &ts_config)?;
    let switched = shell
        .scope
        .user
        .borrow()
        .as_ref()
        .and_then(|user| user.original_user_id_when_in_switch_user_mode())
        .is_some();
    let class = if switched {
        "toolbar-item-user su-user"
    } else {
        "toolbar-item-user"
    };
    items.push(item(
        "TYPO3\\CMS\\Backend\\Backend\\ToolbarItems\\UserToolbarItem",
        user_item,
        Some(user_drop_down),
        [("class", class)].into_iter().collect(),
        90,
    ));
    Ok(items)
}

/// The users an administrator switched to before, without those that may no longer log in, which
/// are also removed from the user configuration.
fn recently_switched_users(shell: &Shell<'_, '_>, uc: &Array) -> Result<Array, Error> {
    let Some(Value::Array(recent)) = uc.get(&Key::from("recentSwitchedToUsers")) else {
        return Ok(Array::new());
    };
    let scope = shell.scope;
    let recent: Vec<i64> = recent.values().map(crate::php::to_int).collect();
    let restrictions = typo3_database::Restrictions::default_container(scope.globals.access_time());
    let mut query = scope.database.query_builder(restrictions);
    let uids = query.create_named_parameter_array(recent.iter().copied());
    let condition = query.expr().in_list("uid", &uids);
    query
        .select(&["uid", "username", "realName"])
        .from("be_users", None)
        .and_where(condition);
    let rows = query
        .fetch_all()
        .map_err(typo3_backend_utility::database_error)?;
    let records: Vec<Array> = rows
        .iter()
        .map(typo3_authentication::row_to_array)
        .collect();
    let mut users = Array::new();
    for uid in &recent {
        let record = records
            .iter()
            .find(|record| record.get(&Key::from("uid")).map(crate::php::to_int) == Some(*uid));
        if let Some(record) = record {
            users.insert(*uid, record.clone());
        }
    }
    if recent
        .iter()
        .any(|uid| !users.contains_key(&Key::Int(*uid)))
    {
        let available: Array = users.keys().map(|uid| uid.to_value()).collect();
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        user.uc.insert("recentSwitchedToUsers", available);
        user.write_uc(&scope.auth())?;
    }
    Ok(users)
}

/// `UserToolbarItem::getItem()` and `getDropDown()`.
fn user_toolbar_item(
    shell: &Shell<'_, '_>,
    ts_config: &Array,
) -> Result<(Rendered, Rendered), Error> {
    let (record, switch_user, uc, modules, help_modules) = {
        let user = shell.scope.user.borrow();
        let user = user
            .as_ref()
            .ok_or_else(|| Error::unsupported("toolbar without user"))?;
        let module_user = shell.module_user(user)?;
        let provider = shell.modules();
        let sub_modules = |identifier: &str| -> Value {
            match provider.module_for_menu(identifier, &module_user) {
                Some(menu) => Value::Array(
                    menu.sub_modules
                        .iter()
                        .map(|module| (module.identifier.as_str(), shell.menu_module_value(module)))
                        .collect(),
                ),
                None => Value::Null,
            }
        };
        (
            user.user.clone().unwrap_or_default(),
            user.original_user_id_when_in_switch_user_mode(),
            user.uc.clone(),
            sub_modules("user"),
            sub_modules("help"),
        )
    };
    let recent_users = if shell.is_admin() && switch_user.is_none() {
        recently_switched_users(shell, &uc)?
    } else {
        Array::new()
    };
    let item = render_toolbar_template(
        shell,
        "ToolbarItems/UserToolbarItem",
        [
            ("currentUser", Value::Array(record)),
            ("switchUserMode", Value::Int(switch_user.unwrap_or(0))),
        ]
        .into_iter()
        .collect(),
    )?;
    let disabled = path(
        ts_config,
        &["setup.", "fields.", "colorScheme.", "disabled"],
    );
    let color_scheme_switch = disabled.is_none_or(|disabled| to_string(disabled) != "1");
    let mut schemes = Array::new();
    for (value, label, icon) in [
        ("auto", "colorScheme.auto", "actions-circle-half"),
        ("light", "colorScheme.light", "actions-brightness-high"),
        ("dark", "colorScheme.dark", "actions-moon"),
    ] {
        let label = shell.sl(&format!(
            "LLL:EXT:backend/Resources/Private/Language/locallang.xlf:{label}"
        ))?;
        let scheme: Array = [
            ("label", Value::from(label)),
            ("value", Value::from(value)),
            ("icon", Value::from(icon)),
        ]
        .into_iter()
        .collect();
        schemes.push(Value::Array(scheme));
    }
    let active = uc
        .get(&Key::from("colorScheme"))
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or_else(|| Value::from("auto"));
    let drop_down = render_toolbar_template(
        shell,
        "ToolbarItems/UserToolbarItemDropDown",
        [
            ("modules", modules),
            ("helpModules", help_modules),
            ("switchUserMode", Value::Bool(switch_user.is_some())),
            ("recentUsers", Value::Array(recent_users)),
            ("colorSchemeSwitchEnabled", Value::Bool(color_scheme_switch)),
            ("activeColorScheme", active),
            ("colorSchemes", Value::Array(schemes)),
        ]
        .into_iter()
        .collect(),
    )?;
    Ok((item, drop_down))
}

/// `SystemInformationToolbarItem::getDropDown()` with `collectInformation()`.
fn system_information_drop_down(shell: &Shell<'_, '_>) -> Result<Rendered, Error> {
    let information = &shell.scope.backend.configuration.system_information;
    let label = |key: &str| {
        format!(
            "LLL:EXT:backend/Resources/Private/Language/locallang_toolbar.xlf:toolbarItems.sysinfo.{key}"
        )
    };
    let entry = |title: String, value: String, icon: &str, extra: Vec<(&str, Value)>| -> Value {
        let mut array: Array = [
            ("title", Value::from(title)),
            ("value", Value::from(value)),
            ("iconIdentifier", Value::from(icon)),
        ]
        .into_iter()
        .collect();
        for (key, value) in extra {
            array.insert(key, value);
        }
        Value::Array(array)
    };
    let mut entries = Array::new();
    entries.push(entry(
        label("typo3-version"),
        typo3_version(shell.scope),
        "information-typo3-version",
        vec![],
    ));
    let mode = if information.composer_mode {
        "composer"
    } else {
        "classic"
    };
    entries.push(entry(
        label("installationMethod"),
        shell.sl(&label(&format!("installationMethod.{mode}")))?,
        "actions-package",
        vec![],
    ));
    entries.push(entry(
        label("webserver"),
        information.web_server.clone(),
        "information-webserver",
        vec![],
    ));
    entries.push(entry(
        label("phpversion"),
        information.php_version.clone(),
        "information-php-version",
        vec![],
    ));
    for debugger in &information.debuggers {
        entries.push(entry(
            label("debugger"),
            debugger.clone(),
            "information-debugger",
            vec![],
        ));
    }
    for (connection, version) in &information.databases {
        // title, titleAddition, value, status, iconIdentifier
        let array: Array = [
            ("title", Value::from(label("database"))),
            ("titleAddition", Value::from(connection.as_str())),
            ("value", Value::from(version.as_str())),
            ("status", Value::from("")),
            ("iconIdentifier", Value::from("information-database")),
        ]
        .into_iter()
        .collect();
        entries.push(Value::Array(array));
    }
    let context = shell.scope.instance.application_context.clone();
    let status = if context == "Production" || context.starts_with("Production/") {
        ""
    } else {
        "warning"
    };
    let array: Array = [
        ("title", Value::from(label("applicationcontext"))),
        ("value", Value::from(context.as_str())),
        ("status", Value::from(status)),
        (
            "iconIdentifier",
            Value::from("information-application-context"),
        ),
    ]
    .into_iter()
    .collect();
    entries.push(Value::Array(array));
    let icon = match information.operating_system_family.as_str() {
        "Linux" => "linux",
        "Darwin" => "apple",
        "Windows" => "windows",
        _ => "unknown",
    };
    entries.push(entry(
        label("operatingsystem"),
        information.operating_system.clone(),
        &format!("information-os-{icon}"),
        vec![],
    ));
    let mut messages = Array::new();
    let mut total = 0;
    let mut highest = -1; // InformationStatus::INFO
    if shell.scope.instance.packages.is_active("belog") {
        let count = latest_errors(shell)?;
        if count > 0 {
            let link = shell.uri(
                "system_log",
                &[(
                    "constraint",
                    Value::Array([("channel", "php")].into_iter().collect()),
                )]
                .into_iter()
                .collect(),
            )?;
            let text = shell
                .language()
                .translate(
                    "systemmessage.errorsInPeriod",
                    "belog.messages",
                    &[Value::Int(count), Value::from(link)].into_iter().collect(),
                    None,
                )
                .map_err(crate::controller::localization_error)?
                .unwrap_or_default();
            total += count;
            highest = 2;
            let message: Array = [
                ("module", Value::from("system_log")),
                ("params", Value::from("constraint%5Bchannel%5D=php")),
                ("count", Value::Int(count)),
                ("status", Value::from("danger")),
                ("text", Value::from(text)),
            ]
            .into_iter()
            .collect();
            messages.push(Value::Array(message));
        }
    }
    let badge = match highest {
        -1 => "badge-info",
        2 => "badge-danger",
        _ => "",
    };
    let count = if total > 99 {
        Value::from("99+")
    } else {
        Value::Int(total)
    };
    render_toolbar_template(
        shell,
        "ToolbarItems/SystemInformationDropDown",
        [
            ("messages", Value::Array(messages)),
            ("count", count),
            ("severityBadgeClass", Value::from(badge)),
            ("systemInformation", Value::Array(entries)),
        ]
        .into_iter()
        .collect(),
    )
}

/// `SystemInformationEventListener` of EXT:belog: PHP errors in `sys_log` since the user
/// last looked at the log.
fn latest_errors(shell: &Shell<'_, '_>) -> Result<i64, Error> {
    let uc = shell.uc();
    let last_access = match uc.get(&Key::from("systeminformation")) {
        Some(value) => match json_decode(&to_string(value)) {
            Some(Value::Array(information)) => path(&information, &["system_log", "lastAccess"])
                .map(to_int)
                .unwrap_or(0),
            _ => 0,
        },
        None => 0,
    };
    let rows = shell
        .scope
        .instance
        .connection
        .fetch_all(
            "SELECT COUNT(\"error\") AS \"count\" FROM \"sys_log\" WHERE (\"tstamp\" >= :time) AND (\"error\" IN (-1, 1, 2)) AND (\"channel\" = 'php')",
            &[(":time".into(), typo3_database::Value::Int(last_access))],
        )
        .map_err(typo3_authentication::database::database_error)?;
    Ok(rows
        .first()
        .and_then(|row| row.get("count"))
        .map(typo3_database::Value::as_int)
        .unwrap_or(0))
}

/// `assignTopbarDetailsToView()`.
fn topbar_variables(shell: &Shell<'_, '_>, sidebar: &Sidebar) -> Result<Array, Error> {
    let extension = shell.scope.backend.backend_extension_configuration();
    let configured = extension
        .get(&Key::from("backendLogo"))
        .map(to_string)
        .unwrap_or_default();
    if !configured.is_empty() {
        return Err(Error::unsupported(
            "a custom backend logo (image dimensions)",
        ));
    }
    let logo = system_resource_uri(
        shell.scope,
        shell.request,
        "EXT:backend/Resources/Public/Images/typo3_logo_orange.svg",
    )?;
    let items: Array = toolbar_items(shell)?
        .into_iter()
        .map(|item| (item.index, Value::Object(Rc::new(item))))
        .collect();
    let switched = shell
        .scope
        .user
        .borrow()
        .as_ref()
        .and_then(|user| user.original_user_id_when_in_switch_user_mode())
        .is_some();
    Ok([
        ("sidebar", sidebar.value()),
        ("logoUrl", Value::from(logo)),
        ("logoWidth", Value::Int(22)),
        ("logoHeight", Value::Int(22)),
        (
            "applicationVersion",
            Value::from(typo3_version(shell.scope)),
        ),
        ("siteName", Value::from(sitename(shell.scope))),
        ("toolbarItems", Value::Array(items)),
        ("isImpersonated", Value::Bool(switched)),
    ]
    .into_iter()
    .collect())
}

/// `getStartupModule()`: the identifier of the module to open and its URL.
fn startup_module(shell: &Shell<'_, '_>) -> Result<(Option<String>, Option<String>), Error> {
    let scope = shell.scope;
    let request = shell.request;
    let mut start: Option<String> = None;
    let mut parameters: Value = Value::Array(Array::new());
    if let Some(mut redirect) = RouteRedirect::from_query(&request.query)?
        && request.server.method == "GET"
    {
        if !redirect.resolve(&scope.backend.router) {
            return Err(Error::unsupported("a redirect to an unknown route"));
        }
        let module = scope
            .backend
            .router
            .route(&redirect.name)
            .and_then(|route| route.module.clone());
        let granted = match &module {
            None => true,
            Some(module) => {
                let user = scope.user.borrow();
                let user = user.as_ref().expect("logged-in user");
                shell
                    .modules()
                    .access_granted(module, &shell.module_user(user)?)
            }
        };
        if granted {
            start = Some(redirect.name.clone());
            parameters = Value::Array(redirect.parameters.clone());
        } else if module.is_some() {
            return Err(Error::unsupported(
                "the redirect message to an inaccessible module",
            ));
        }
    }
    if start.is_none() {
        let uc = shell.uc();
        if let Some(first_login) = uc
            .get(&Key::from("startModuleOnFirstLogin"))
            .filter(|v| !v.is_null())
        {
            start = Some(to_string(first_login));
            let mut user = scope.user.borrow_mut();
            if let Some(user) = user.as_mut() {
                user.uc.remove(&Key::from("startModuleOnFirstLogin"));
                user.write_uc(&scope.auth())?;
            }
        } else {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("logged-in user");
            let module_user = shell.module_user(user)?;
            let provider = shell.modules();
            match uc.get(&Key::from("startModule")).filter(|v| !v.is_null()) {
                Some(module) if provider.access_granted(&to_string(module), &module_user) => {
                    start = Some(to_string(module));
                }
                _ => {
                    start = provider
                        .first_accessible_module(&module_user)
                        .map(|module| module.identifier.clone());
                }
            }
        }
        if let Some(identifier) = start.clone()
            && let Some((identifier, module_parameters)) = identifier.split_once("->")
        {
            start = Some(identifier.to_string());
            if !parameters.to_bool() && !module_parameters.is_empty() {
                parameters = Value::from(module_parameters);
            }
        }
    }
    let Some(mut identifier) = start else {
        return Ok((None, None));
    };
    if scope.backend.modules.has_module(&identifier) {
        let user = scope.user.borrow();
        let user = user.as_ref().expect("logged-in user");
        let module_user = shell.module_user(user)?;
        if shell.modules().access_granted(&identifier, &module_user) {
            identifier = scope
                .backend
                .modules
                .module(&identifier)
                .map(|module| module.identifier.clone())
                .unwrap_or(identifier);
        } else {
            return Err(Error::unsupported("an inaccessible start module"));
        }
    }
    let parameters = match parameters {
        Value::Array(array) => array,
        other => crate::routing::site_to_php(&typo3_routing::php::parse_str(&to_string(&other))),
    };
    match shell.uri(&identifier, &parameters) {
        Ok(link) => Ok((Some(identifier), Some(link))),
        Err(Error::Exception {
            code: 1476050190, ..
        }) => Ok((None, None)),
        Err(error) => Err(error),
    }
}

/// `DateConfigurationFactory::getConfiguration('javascript')`.
fn date_configuration(scope: &Scope<'_>, timezone: &str) -> Array {
    let date = scope
        .sys(&["ddmmyy"])
        .map(to_string)
        .unwrap_or_else(|| "Y-m-d".into());
    let time = scope
        .sys(&["hhmm"])
        .map(to_string)
        .unwrap_or_else(|| "H:i".into());
    let date = php_format_to_luxon(&date);
    let time = php_format_to_luxon(&time);
    let formats: Array = [
        ("date", Value::from(date.as_str())),
        ("time", Value::from(time.as_str())),
        ("datetime", Value::from(format!("{date} {time}"))),
    ]
    .into_iter()
    .collect();
    [
        ("timezone", Value::from(timezone)),
        ("formats", Value::Array(formats)),
    ]
    .into_iter()
    .collect()
}

/// `DateFormatter::convertPhpFormatToLuxon()`.
fn php_format_to_luxon(format: &str) -> String {
    let mut out = String::new();
    for c in format.bytes() {
        let mapped = match c {
            b'd' => "dd",
            b'D' => "EEE",
            b'j' => "d",
            b'l' => "EEEE",
            b'N' => "E",
            b'S' => "o",
            b'w' => "E",
            b'z' => "o",
            b'W' => "WW",
            b'F' => "MMMM",
            b'm' => "MM",
            b'M' => "MMM",
            b'n' => "M",
            b't' => "",
            b'L' => "",
            b'o' => "GGGG",
            b'Y' => "yyyy",
            b'y' => "yy",
            b'a' => "a",
            b'A' => "a",
            b'B' => "",
            b'g' => "h",
            b'G' => "H",
            b'h' => "hh",
            b'H' => "HH",
            b'i' => "mm",
            b's' => "ss",
            b'u' => "SSS",
            b'e' => "ZZZZ",
            b'I' => "",
            b'O' | b'P' | b'p' | b'Z' => "ZZ",
            b'T' => "ZZZ",
            b'c' => "yyyy-MM-dd'T'HH:mm:ssZZ",
            b'r' => "EEE, dd MMM yyyy HH:mm:ss ZZ",
            b'U' => "X",
            other => {
                out.push('\'');
                out.push(other as char);
                out.push('\'');
                continue;
            }
        };
        out.push_str(mapped);
    }
    out
}

/// The bookmark groups of the user (`BookmarkService::getGroups()`).
pub(crate) fn bookmark_groups(shell: &Shell<'_, '_>) -> Result<Vec<Value>, Error> {
    let ts_config = shell.ts_config()?;
    let is_admin = shell.is_admin();
    let uid = shell
        .scope
        .user
        .borrow()
        .as_ref()
        .and_then(typo3_authentication::BackendUser::user_id)
        .unwrap_or(0);
    let groups_of_user = shell
        .scope
        .instance
        .connection
        .fetch_all(
            "SELECT * FROM \"sys_be_shortcuts_group\" WHERE \"userid\" = :uid ORDER BY \"sorting\" ASC",
            &[(":uid".into(), typo3_database::Value::Int(uid))],
        )
        .unwrap_or_default();
    if !groups_of_user.is_empty() {
        return Err(Error::unsupported("user-created bookmark groups"));
    }
    let global = shell.sl("core.bookmarks:global")?;
    let mut groups: Vec<(i64, i64, i64, Value)> = Vec::new();
    let group = |id: i64,
                 label: String,
                 kind: &str,
                 priority: i64,
                 sorting: i64|
     -> (i64, i64, i64, Value) {
        let selectable = id >= 0 || is_admin;
        let array: Array = [
            ("id", Value::Int(id)),
            ("label", Value::from(label)),
            ("type", Value::from(kind)),
            ("priority", Value::Int(priority)),
            ("sorting", Value::Int(sorting)),
            ("editable", Value::Bool(false)),
            ("selectable", Value::Bool(selectable)),
        ]
        .into_iter()
        .collect();
        (priority, sorting, id, Value::Array(array))
    };
    if let Some(Value::Array(configured)) = path(&ts_config, &["options.", "bookmarkGroups."]) {
        let mut index = 0;
        for (key, label) in configured.iter() {
            let id = crate::php::bytes_to_int(crate::php::key_string(key).as_bytes());
            let label_text = to_string(label);
            if id <= 0 || id == 100 || label.is_null() || label_text.is_empty() || label_text == "0"
            {
                continue;
            }
            if matches!(label, Value::Array(_)) {
                continue;
            }
            let label = shell.sl(&label_text)?;
            let sorting = index;
            index += 1;
            groups.push(group(id, label.clone(), "system", 1, sorting));
            groups.push(group(
                -id,
                format!("{global}: {label}"),
                "global",
                2,
                sorting,
            ));
        }
    }
    groups.push(group(
        -100,
        format!("{global}: {}", shell.sl("core.bookmarks:all")?),
        "global",
        2,
        0,
    ));
    groups.push(group(
        0,
        shell.sl("core.bookmarks:group_default")?,
        "system",
        1,
        100,
    ));
    // array_multisort() by priority and sorting; equal keys compare the group objects, whose
    // first property is the id
    groups.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    Ok(groups.into_iter().map(|(_, _, _, value)| value).collect())
}

/// `BackendController::mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let builder = UriBuilder::new(scope, request);
    {
        let mut renderer = shell.renderer.borrow_mut();
        renderer.set_apply_nonce_hint(true);
        set_up_basic_page_renderer(scope, request, &mut renderer, shell.locale.name())?;
    }
    let (username, uc, bookmarks_enabled) = {
        let user = scope.user.borrow();
        let user = user.as_ref().expect("logged-in user");
        (
            user.user_field("username")
                .map(to_string)
                .unwrap_or_default(),
            user.uc.clone(),
            path(&shell.ts_config()?, &["options.", "enableBookmarks"]).is_some_and(Value::to_bool),
        )
    };
    let session_timeout = scope.backend.be_int(&["sessionTimeout"]);
    let login_refresh: Array = [
        (
            "intervalTime",
            Value::Int((session_timeout - 60).clamp(60, 2_000_000_000)),
        ),
        (
            "requestTokenUrl",
            Value::from(builder.build_uri_from_route(
                "login_request_token",
                &Array::new(),
                ReferenceType::AbsolutePath,
            )?),
        ),
        (
            "loginFramesetUrl",
            Value::from(builder.build_uri_from_route(
                "login_frameset",
                &Array::new(),
                ReferenceType::AbsolutePath,
            )?),
        ),
        (
            "logoutUrl",
            Value::from(builder.build_uri_from_route(
                "logout",
                &Array::new(),
                ReferenceType::AbsolutePath,
            )?),
        ),
    ]
    .into_iter()
    .collect();
    let bookmark_groups = if bookmarks_enabled {
        Some(bookmark_groups(&shell)?)
    } else {
        None
    };
    {
        let mut renderer = shell.renderer.borrow_mut();
        let window: Array = [
            ("name", Value::from("typo3-backend")),
            ("opener", Value::Null),
        ]
        .into_iter()
        .collect();
        renderer
            .java_script_renderer_mut()
            .add_global_assignment([("window", Value::Array(window))].into_iter().collect());
        let mut instruction =
            JavaScriptModuleInstruction::create("@typo3/backend/login-refresh.js", None);
        instruction.invoke(Some("initialize"), vec![Value::Array(login_refresh)]);
        renderer
            .add_java_script_module_instruction(instruction)
            .map_err(page_renderer_error)?;
        let mut instruction =
            JavaScriptModuleInstruction::create("@typo3/backend/broadcast-service.js", None);
        instruction.invoke(Some("listen"), Vec::new());
        renderer
            .add_java_script_module_instruction(instruction)
            .map_err(page_renderer_error)?;
        for module in [
            "@typo3/backend/hotkeys/negotiator.js",
            "@typo3/backend/hotkeys.js",
            "@typo3/backend/user-settings-manager.js",
            "@typo3/backend/storage/persistent.js",
        ] {
            renderer
                .add_java_script_module_instruction(JavaScriptModuleInstruction::create(
                    module, None,
                ))
                .map_err(page_renderer_error)?;
        }
        if let Some(groups) = bookmark_groups {
            if bookmarks_of_user(scope)? {
                return Err(Error::unsupported("bookmarks of the user"));
            }
            let mut instruction = JavaScriptModuleInstruction::create(
                "@typo3/backend/bookmark/bookmark-store.js",
                None,
            );
            instruction.invoke(
                Some("initialize"),
                vec![
                    Value::Array(Array::new()),
                    Value::Array(groups.into_iter().collect()),
                ],
            );
            renderer
                .add_java_script_module_instruction(instruction)
                .map_err(page_renderer_error)?;
        }
        let configuration: Array = [
            ("username", Value::from(htmlspecialchars(&username))),
            (
                "showRefreshLoginPopup",
                Value::Bool(
                    scope
                        .backend
                        .be(&["showRefreshLoginPopup"])
                        .is_some_and(Value::to_bool),
                ),
            ),
        ]
        .into_iter()
        .collect();
        let persistent: Array = [("uc", Value::Array(uc))].into_iter().collect();
        let settings: Array = [("Persistent", Value::Array(persistent))]
            .into_iter()
            .collect();
        let typo3: Array = [
            ("configuration", Value::Array(configuration)),
            ("settings", Value::Array(settings)),
        ]
        .into_iter()
        .collect();
        renderer
            .java_script_renderer_mut()
            .add_global_assignment([("TYPO3", Value::Array(typo3))].into_iter().collect());
        renderer
            .java_script_renderer_mut()
            .import_map_mut()
            .include_all_imports();
        for file in [
            "EXT:core/Resources/Private/Language/locallang_core.xlf",
            "EXT:core/Resources/Private/Language/locallang_misc.xlf",
            "EXT:backend/Resources/Private/Language/locallang_layout.xlf",
            "EXT:backend/Resources/Private/Language/locallang_settingseditor.xlf",
            "EXT:core/Resources/Private/Language/locallang_mod_web_list.xlf",
            "EXT:core/Resources/Private/Language/wizard.xlf",
        ] {
            renderer.add_inline_language_label_file(file, "", "");
        }
    }
    for (namespace, key, route) in [
        ("ShowItem", "moduleUrl", "show_item"),
        ("Resource", "thumbnailUrl", "resource_request_thumbnail"),
        ("RecordHistory", "moduleUrl", "record_history"),
        ("NewRecord", "moduleUrl", "db_new"),
        ("FormEngine", "moduleUrl", "record_edit"),
        ("FormEngine", "contextualUrl", "record_edit_contextual"),
        ("RecordCommit", "moduleUrl", "tce_db"),
        ("FileCommit", "moduleUrl", "tce_file"),
        ("Clipboard", "moduleUrl", "clipboard_process"),
        ("Wizards", "elementBrowserUrl", "wizard_element_browser"),
    ] {
        let url =
            builder.build_uri_from_route(route, &Array::new(), ReferenceType::AbsolutePath)?;
        shell
            .renderer
            .borrow_mut()
            .add_inline_setting(Some(namespace), key, Value::from(url))
            .map_err(page_renderer_error)?;
    }
    let timezone = scope
        .backend
        .configuration
        .system_information
        .timezone
        .clone();
    shell
        .renderer
        .borrow_mut()
        .add_inline_setting(
            None,
            "DateConfiguration",
            Value::Array(date_configuration(scope, &timezone)),
        )
        .map_err(page_renderer_error)?;
    let version = format!("TYPO3 CMS {}", typo3_version(scope));
    let site = sitename(scope);
    let title = if site.is_empty() || site == "0" {
        version
    } else {
        format!("{site} [{version}]")
    };
    shell.renderer.borrow_mut().set_title(&title);
    let sidebar = sidebar(&shell)?;
    let mut variables = topbar_variables(&shell, &sidebar)?;
    let (startup_identifier, startup_link) = startup_module(&shell)?;
    let no_module_access = startup_identifier.is_none() && {
        let user = scope.user.borrow();
        let user = user.as_ref().expect("logged-in user");
        shell
            .modules()
            .modules_for_module_menu(&shell.module_user(user)?)
            .is_empty()
    };
    let workspace = scope
        .user
        .borrow()
        .as_ref()
        .map_or(0, |user| user.workspace);
    let startup: Array = [
        startup_identifier.map_or(Value::Null, Value::from),
        startup_link.map_or(Value::Null, Value::from),
    ]
    .into_iter()
    .collect();
    let uc = shell.uc();
    for (name, value) in [
        ("startupModule", Value::Array(startup)),
        ("noModuleAccess", Value::Bool(no_module_access)),
        (
            "workspaceAccessDenied",
            Value::Bool(no_module_access && workspace == -99),
        ),
        (
            "entryPoint",
            Value::from(backend_path_from_request(scope, request)),
        ),
        (
            "stateTracker",
            Value::from(builder.build_uri_from_route(
                "state-tracker",
                &Array::new(),
                ReferenceType::AbsolutePath,
            )?),
        ),
        ("sitename", Value::from(title.as_str())),
        (
            "sitenameFirstInBackendTitle",
            Value::Bool(
                uc.get(&Key::from("backendTitleFormat"))
                    .is_some_and(|format| to_string(format) == "sitenameFirst"),
            ),
        ),
        ("sidebar", sidebar.value()),
    ] {
        variables.insert(name, value);
    }
    let view = shell.view()?;
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let content = view.render(Some("Backend/Main")).map_err(fluid_error)?;
    after_backend_page_render(&shell)?;
    let mut renderer = shell.renderer.borrow_mut();
    renderer.set_backend(backend_settings(scope, request, shell.locale.name())?);
    renderer.add_body_content(&format!("<body>{}", value_string(&content)));
    let html = renderer
        .render(&resource_request(request))
        .map_err(page_renderer_error)?;
    if let Some(nonce) = renderer.nonce() {
        *scope.nonce.borrow_mut() = nonce.clone();
    }
    Ok(Response::html(&html, 200, &[]))
}

/// Whether the user has bookmarks (`BookmarkRepository::findByUser()`).
fn bookmarks_of_user(scope: &Scope<'_>) -> Result<bool, Error> {
    let uid = scope
        .user
        .borrow()
        .as_ref()
        .and_then(typo3_authentication::BackendUser::user_id)
        .unwrap_or(0);
    let rows = scope
        .instance
        .connection
        .fetch_all(
            "SELECT \"uid\" FROM \"sys_be_shortcuts\" WHERE ((\"userid\" = :uid) AND (\"sc_group\" >= 0)) OR (\"sc_group\" < 0)",
            &[(":uid".into(), typo3_database::Value::Int(uid))],
        )
        .map_err(typo3_authentication::database::database_error)?;
    Ok(!rows.is_empty())
}

/// The listeners of `AfterBackendPageRenderEvent` of the active packages.
fn after_backend_page_render(shell: &Shell<'_, '_>) -> Result<(), Error> {
    let mut renderer = shell.renderer.borrow_mut();
    for (module, export, provider) in [
        (
            "@typo3/backend/live-search/result-types/default-result-type.js",
            "registerType",
            "TYPO3\\CMS\\Backend\\Search\\LiveSearch\\DatabaseRecordProvider",
        ),
        (
            "@typo3/backend/live-search/result-types/page-result-type.js",
            "registerRenderer",
            "TYPO3\\CMS\\Backend\\Search\\LiveSearch\\PageRecordProvider",
        ),
        (
            "@typo3/backend/live-search/result-types/backend-module-result-type.js",
            "registerType",
            "TYPO3\\CMS\\Backend\\Search\\LiveSearch\\BackendModuleProvider",
        ),
    ] {
        let mut instruction = JavaScriptModuleInstruction::create(module, Some(export));
        instruction.invoke(None, vec![Value::from(provider)]);
        renderer
            .add_java_script_module_instruction(instruction)
            .map_err(page_renderer_error)?;
    }
    if shell.scope.instance.packages.is_active("filelist") {
        renderer.add_inline_language_label_file(
            "EXT:filelist/Resources/Private/Language/locallang.xlf",
            "",
            "",
        );
        let labels: Array = [
            ("file_info_filename", shell.sl("LLL:EXT:filelist/Resources/Private/Language/locallang_mod_file_list.xlf:c_name")?),
            ("file_info_filesize", shell.sl("LLL:EXT:filelist/Resources/Private/Language/locallang_mod_file_list.xlf:c_size")?),
            ("file_info_creation_date", shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.crdate")?),
        ]
        .into_iter()
        .collect();
        renderer.add_inline_language_label_array(&labels);
    }
    if shell.scope.instance.packages.is_active("redirects") {
        renderer
            .load_java_script_module("@typo3/redirects/event-handler.js")
            .map_err(page_renderer_error)?;
    }
    for package in ["opendocs", "workspaces"] {
        if shell.scope.instance.packages.is_active(package) {
            return Err(Error::unsupported(format!(
                "the backend page render listener of EXT:{package}"
            )));
        }
    }
    Ok(())
}

/// `BackendController::getModuleMenu()`.
pub(crate) fn module_menu_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let menu = module_menu_html(&shell)?;
    let body: Array = [("menu", menu.map_or(Value::Null, Value::from))]
        .into_iter()
        .collect();
    Ok(crate::tree::json_response(&Value::Array(body)))
}

/// `BackendController::getTopbar()`.
pub(crate) fn topbar_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let sidebar = sidebar(&shell)?;
    let variables = topbar_variables(&shell, &sidebar)?;
    let view = shell.view()?;
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let topbar = view.render(Some("Backend/Topbar")).map_err(fluid_error)?;
    let body: Array = [("topbar", Value::from(value_string(&topbar)))]
        .into_iter()
        .collect();
    Ok(crate::tree::json_response(&Value::Array(body)))
}

/// `SystemInformationController::renderMenuAction()`.
pub(crate) fn system_information_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let html = if shell.is_admin() {
        system_information_drop_down(&shell)?.0
    } else {
        String::new()
    };
    Ok(Response::html(&html, 200, &[]))
}
