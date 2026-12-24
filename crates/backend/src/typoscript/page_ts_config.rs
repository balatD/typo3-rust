//! `PageTsConfigRecordsOverviewController`, `PageTsConfigActiveController` and
//! `PageTsConfigIncludesController`: the module `pagetsconfig`.

use indexmap::IndexMap;
use typo3_authentication::Permission;
use typo3_authentication::user::be_root_line;
use typo3_backend_utility::php::{fixed_lgd_cs, get, get_int, get_string, htmlspecialchars};
use typo3_backend_utility::record::{get_record_wsol, read_page_access};
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::{Array, Value};
use typo3_typoscript::include_tree::{IncludeKind, IncludeTree, ROOT_INCLUDE, TreeType, Visitors};
use typo3_typoscript::{Ast, xxh3};

use super::{Module, enabled, exception, typoscript_error, view};
use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::page_context::BackendSite;
use crate::php::to_int;
use crate::shell::Shell;
use crate::template::ModuleTemplate;
use crate::view::fluid_error;

const OVERVIEW: &str = "pagetsconfig_pages";

/// A page of the tree and the lines of its TSconfig, if it has any.
#[derive(Default)]
struct Page {
    title: String,
    sorting: i64,
    lines: Option<usize>,
    pages: IndexMap<i64, Page>,
}

pub(crate) fn records_overview(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let module = Module::new(&shell);
    let utility = shell.utility();
    let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
    let page_uid = module.page_uid;
    let page = read_page_access(&utility, page_uid, &clause)?.unwrap_or_default();
    let title = if page_uid == 0 {
        String::new()
    } else {
        get_string(&page, "title")
    };
    let mut view = module.view(&page, &title, true)?;
    let mut variables = Array::new();
    let has_access = (page_uid != 0 && !page.is_empty()) || (page_uid == 0 && shell.is_admin());
    if has_access {
        variables.insert("id", page_uid);
        let title = scope.backend.modules.module(&module.identifier);
        let title = title.map(|module| module.title.clone()).unwrap_or_default();
        view.set_shortcut_context(
            &module.identifier,
            &shell.sl(&title)?,
            &[("id", page_uid)].into_iter().collect(),
        )?;
    }
    variables.insert("accessContent", has_access);
    let mut lines = Array::new();
    add_lines(&module, &pages_with_ts_config(scope)?, 0, &mut lines)?;
    if !lines.is_empty() {
        variables.insert("overviewOfPagesUsingTSConfig", lines);
    }
    view.render_response(Some("PageTsConfig/RecordsOverview"), None, variables)
}

/// `getOverviewOfPagesUsingTSConfig()`.
fn pages_with_ts_config(scope: &Scope<'_>) -> Result<IndexMap<i64, Page>, Error> {
    use typo3_database::{Restriction, Restrictions};
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    restrictions.add(Restriction::Workspace {
        workspace_id: 0,
        include_all_versioned_records: false,
    });
    let mut query = scope.database.query_builder(restrictions);
    let empty = query.create_named_parameter("");
    let default_language = query.create_named_parameter(0);
    let has_ts_config = query.expr().neq("TSconfig", &empty);
    let is_default = query.expr().eq("sys_language_uid", &default_language);
    query
        .select(&["uid", "TSconfig"])
        .from("pages", None)
        .and_where(has_ts_config)
        .and_where(is_default);
    let rows = query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?;
    let mut tree = IndexMap::new();
    for row in &rows {
        let row = typo3_authentication::row_to_array(row);
        let mut root_line = be_root_line(&scope.auth(), get_int(&row, "uid"), "1=1", &["sorting"])?;
        root_line.retain(|page| get_int(page, "uid") != 0);
        root_line.reverse();
        let lines = get_string(&row, "TSconfig").split("\r\n").count();
        add_page(&mut tree, &root_line, lines);
    }
    Ok(tree)
}

/// `setInPageArray()`.
fn add_page(pages: &mut IndexMap<i64, Page>, root_line: &[Array], lines: usize) {
    let Some((first, rest)) = root_line.split_first() else {
        return;
    };
    let page = pages.entry(get_int(first, "uid")).or_insert_with(|| Page {
        title: htmlspecialchars(&get_string(first, "title")),
        sorting: get_int(first, "sorting"),
        ..Default::default()
    });
    if rest.is_empty() {
        page.lines = Some(lines);
    } else {
        add_page(&mut page.pages, rest, lines);
    }
    pages.sort_by(|_, a, _, b| a.sorting.cmp(&b.sorting));
}

/// `getList()`.
fn add_lines(
    module: &Module<'_, '_, '_>,
    pages: &IndexMap<i64, Page>,
    depth: i64,
    lines: &mut Array,
) -> Result<(), Error> {
    let shell = module.shell;
    for (&uid, page) in pages {
        let link = match page.lines {
            Some(_) => {
                let parameters = [("id", uid)].into_iter().collect();
                shell.uri(&module.identifier, &parameters)?
            }
            None => String::new(),
        };
        let row = get_record_wsol(&shell.utility(), "pages", uid, "*")?.unwrap_or_default();
        let icon = shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record("pages", &row, IconSize::Small)
            .and_then(|icon| icon.render(None))
            .map_err(fluid_error)?;
        let line: Array = [
            ("padding", Value::Int(depth * 20)),
            ("title", Value::Int(uid)),
            ("link", Value::from(link)),
            ("icon", Value::from(icon)),
            ("pageTitle", Value::from(fixed_lgd_cs(&page.title, 30))),
            (
                "lines",
                page.lines
                    .map_or_else(|| Value::from(""), |lines| Value::Int(lines as i64)),
            ),
        ]
        .into_iter()
        .collect();
        lines.push(line);
        add_lines(module, &page.pages, depth + 1, lines)?;
    }
    Ok(())
}

/// The settings of the site as constants, `None` without settings.
fn site_settings(module: &Module<'_, '_, '_>) -> Result<Option<(String, String)>, Error> {
    let BackendSite::Site(site) = module.site()? else {
        return Ok(None);
    };
    let settings = site.settings.all_flat();
    if settings.is_empty() {
        return Ok(None);
    }
    let source = settings
        .iter()
        .map(|(name, value)| format!("{} = {}\n", name.to_php_string(), value.to_php_string()))
        .collect();
    let name = format!("Site constants settings of site \"{}\"", site.identifier);
    Ok(Some((name, source)))
}

fn site_settings_tree(module: &Module<'_, '_, '_>) -> Result<IncludeTree, Error> {
    let settings = site_settings(module)?;
    let (name, source) = settings.as_ref().map_or(("", None), |(name, source)| {
        (name.as_str(), Some(source.as_str()))
    });
    IncludeTree::of_source(IncludeKind::Site, name, source).map_err(typoscript_error)
}

/// The page TSconfig of a page with the overrides of the user TSconfig.
fn page_tree(module: &Module<'_, '_, '_>, page_uid: i64) -> Result<IncludeTree, Error> {
    let shell = module.shell;
    let mut root_line = be_root_line(&shell.scope.auth(), page_uid, "", &[])?;
    root_line.reverse();
    let overrides = typo3_backend_utility::tsconfig::page_overrides(&shell.utility())?;
    if overrides.lines().any(|line| line.contains(" = < ")) {
        return Err(Error::unsupported(
            "references in the page settings of user TSconfig",
        ));
    }
    typo3_frontend::backend_page_ts_config_tree(shell.scope.instance, &root_line, &overrides)
        .map_err(crate::extbase::frontend_error)
}

const PAGE_TREE: &str = "pageTsConfig-pageTsConfigTree";

/// The view of a page of the modules "active" and "includes".
fn page_view<'h, 's, 'a>(
    module: &Module<'h, 's, 'a>,
    page: &Array,
    page_uid: i64,
) -> Result<(ModuleTemplate<'h, 's, 'a>, Array), Error> {
    let shell = module.shell;
    let title = match get(page, "title") {
        Some(title) => crate::php::to_string(title),
        None => crate::page::sitename(shell.scope),
    };
    let mut view = module.view(page, &title, true)?;
    let label = shell
        .language()
        .translate(
            "title",
            &format!("backend.modules.{}", module.identifier),
            &Array::new(),
            None,
        )
        .map_err(crate::controller::localization_error)?
        .unwrap_or_default();
    module.set_shortcut(&mut view, page, page_uid, &label)?;
    let variables = [
        ("pageUid", Value::Int(page_uid)),
        ("pageTitle", Value::from(title)),
    ];
    Ok((view, variables.into_iter().collect()))
}

/// `PageTsConfigActiveController::handleRequest()`.
pub(crate) fn active(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut module = Module::new(&shell);
    // the body wins, unlike in the validation of the module and the lookup of the site
    let page_uid = module.body("id").map_or(module.page_uid, to_int);
    module.page_uid = page_uid;
    let Some(page) = module.page_record(page_uid)? else {
        return module.redirect_without_page(OVERVIEW);
    };
    let setting =
        |module: &Module<'_, '_, '_>, name: &str| module.data(name).cloned().unwrap_or(Value::Null);
    let sort = setting(&module, "sortAlphabetically").to_bool();
    let ast_value = |mut ast: Ast, identifier: &str| {
        let identifiers = ast.identifiers(identifier);
        if sort {
            ast.sort_children();
        }
        view::node(&ast, &identifiers, ast.root())
    };

    let mut settings = None;
    let mut flat_settings = IndexMap::new();
    if let Some((_, source)) = site_settings(&module)? {
        let ast = typo3_typoscript::parse_lossless(&source).map_err(typoscript_error)?;
        flat_settings = ast.flatten();
        settings = Some(ast_value(ast, "pageTsConfig-siteSettingsAst"));
    }

    let mut tree = page_tree(&module, page_uid)?;
    let mut visitors = Visitors {
        substitute_constants: Some(&flat_settings),
        ..Default::default()
    };
    tree.traverse(false, &mut visitors)
        .map_err(typoscript_error)?;
    let conditions = module.toggled_conditions(&tree, "pageTsConfigConditions", xxh3, true)?;
    let enabled_conditions = enabled(&conditions);
    let mut visitors = Visitors {
        enabled_conditions: Some(&enabled_conditions),
        ast: Some(Ast::default()),
        ast_constants: flat_settings
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        ..Default::default()
    };
    tree.traverse(true, &mut visitors)
        .map_err(typoscript_error)?;
    let ast = visitors.ast.take().unwrap_or_default();

    let (conditions, active_count) = view::conditions(&conditions);
    let (view, mut variables) = page_view(&module, &page, page_uid)?;
    for name in [
        "displayConstantSubstitutions",
        "displayComments",
        "sortAlphabetically",
    ] {
        variables.insert(name, setting(&module, name));
    }
    variables.insert("siteSettingsAst", settings);
    variables.insert("pageTsConfigAst", ast_value(ast, "pageTsConfig"));
    variables.insert("pageTsConfigConditions", conditions);
    variables.insert("pageTsConfigConditionsActiveCount", active_count);
    view.render_response(Some("PageTsConfig/Active"), None, variables)
}

/// `PageTsConfigIncludesController::indexAction()`.
pub(crate) fn includes(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let module = Module::new(&shell);
    let Some(page) = module.page_record(module.page_uid)? else {
        return module.redirect_without_page(OVERVIEW);
    };
    let settings = site_settings_tree(&module)?;
    let setting_identifiers = settings.identifiers(SETTINGS_TREE);
    let tree = page_tree(&module, module.page_uid)?;
    let identifiers = tree.identifiers(PAGE_TREE);
    let errors = tree.syntax_errors();
    let (view, mut variables) = page_view(&module, &page, module.page_uid)?;
    variables.insert(
        "siteSettingsTree",
        view::include(&settings, &setting_identifiers, ROOT_INCLUDE),
    );
    variables.insert(
        "pageTsConfigTree",
        view::include(&tree, &identifiers, ROOT_INCLUDE),
    );
    variables.insert("syntaxErrors", view::errors(&tree, &identifiers, &errors));
    variables.insert("syntaxErrorCount", errors.len() as i64);
    view.render_response(Some("PageTsConfig/Includes"), None, variables)
}

const SETTINGS_TREE: &str = "pageTsConfig-siteSettingsTree";

/// The tree a source is asked from, its identifiers and that of the include.
fn source_tree(
    module: &Module<'_, '_, '_>,
) -> Result<Option<(IncludeTree, Vec<String>, String)>, Error> {
    let Some((tree_type, identifier)) = super::source_parameters(module) else {
        return Ok(None);
    };
    let (tree, name) = if tree_type == TreeType::Constants {
        (site_settings_tree(module)?, SETTINGS_TREE)
    } else {
        (page_tree(module, module.page_uid)?, PAGE_TREE)
    };

    if tree_type == TreeType::Constants && tree.nodes[ROOT_INCLUDE].children.is_empty() {
        return Err(exception(
            "RuntimeException",
            1673634853,
            "Identifier has not been initialized. This happens when getIdentifier() is called on trees retrieved from cache. The identifier is not supposed to be used in this context.",
        ));
    }
    let identifiers = tree.identifiers(name);
    Ok(Some((tree, identifiers, identifier)))
}

/// `PageTsConfigIncludesController::sourceAction()`.
pub(crate) fn source(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    Ok(match source_tree(&Module::new(&shell))? {
        Some((tree, identifiers, identifier)) => {
            super::source_response(&tree, &identifiers, &identifier)
        }
        None => Response::new(400),
    })
}

/// `PageTsConfigIncludesController::sourceWithIncludesAction()`.
pub(crate) fn source_with_includes(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    Ok(match source_tree(&Module::new(&shell))? {
        Some((tree, identifiers, identifier)) => {
            super::source_with_includes_response(&tree, &identifiers, &identifier)
        }
        None => Response::new(400),
    })
}
