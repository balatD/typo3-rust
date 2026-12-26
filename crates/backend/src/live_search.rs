//! The search of the toolbar: `LiveSearchController`, `SearchRepository`, `QueryParser` and the
//! providers for pages, records, files and modules.

use std::cell::OnceCell;
use std::rc::Rc;

use typo3_authentication::Permission;
use typo3_authentication::database::database_error;
use typo3_backend_utility::TcaSchema;
use typo3_backend_utility::php::can_be_interpreted_as_integer;
use typo3_backend_utility::record::{
    crop_to_title_length, get_record, get_record_path, get_record_title, read_page_access,
    strip_logical_operator_prefix,
};
use typo3_database::{Order, QueryBuilder};
use typo3_fluid_typo3::icon::{Icon, IconSize};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_resource::index::file_index_repository::escape_like_wildcards;
use typo3_resource::search::{FileSearchDemand, count_accessible_files, query_rows};
use typo3_routing::PageRouter;

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::event::{
    BeforeLiveSearchFormIsBuiltEvent, BeforeSearchInDatabaseRecordProviderEvent,
    ModifyConstraintsForLiveSearchEvent, ModifyQueryForLiveSearchEvent,
    ModifyResultItemInLiveSearchEvent, ResultItem, ResultItemAction, SearchDemand,
};
use crate::fal::{BackendFal, fal_error};
use crate::module::Module;
use crate::page_context::BackendSite;
use crate::php::{to_int, to_string};
use crate::shell::Shell;
use crate::view::{fluid_error, value_string};

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.";
const BACKEND: &str = "LLL:EXT:backend/Resources/Private/Language/locallang.xlf:";
const FILES: &str = "filelist.messages:live_search.file_provider.";
const ITEMS_PER_PAGE: i64 = 20;
const LINKS: i64 = 15;
/// `RECURSIVE_PAGE_LEVEL`.
const DEPTH: i64 = 99;

fn array(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Array {
    entries
        .into_iter()
        .map(|(name, value)| (Key::from(name), value))
        .collect()
}

fn int(row: &Array, name: &str) -> i64 {
    row.at(&[name]).map_or(0, to_int)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Provider {
    Pages,
    Records,
    Files,
    Modules,
}

impl Provider {
    fn class(self) -> &'static str {
        match self {
            Self::Pages => "TYPO3\\CMS\\Backend\\Search\\LiveSearch\\PageRecordProvider",
            Self::Records => "TYPO3\\CMS\\Backend\\Search\\LiveSearch\\DatabaseRecordProvider",
            Self::Files => "TYPO3\\CMS\\Filelist\\Search\\LiveSearch\\FileProvider",
            Self::Modules => "TYPO3\\CMS\\Backend\\Search\\LiveSearch\\BackendModuleProvider",
        }
    }

    /// `getFilterLabel()`.
    fn label(self) -> String {
        match self {
            Self::Pages => format!("{BACKEND}liveSearch.pageRecordProvider.filterLabel"),
            Self::Records => format!("{BACKEND}liveSearch.databaseRecordProvider.filterLabel"),
            Self::Files => format!("{FILES}filter_label"),
            Self::Modules => format!("{BACKEND}liveSearch.backendModuleProvider.filterLabel"),
        }
    }
}

/// `SearchProviderRegistry::getProviders()`.
fn providers(scope: &Scope<'_>) -> Result<Vec<Provider>, Error> {
    if scope.instance.packages.is_active("workspaces") {
        return Err(Error::unsupported(
            "the live search provider of EXT:workspaces",
        ));
    }
    let mut providers = vec![Provider::Pages, Provider::Records];
    if scope.instance.packages.is_active("filelist") {
        providers.push(Provider::Files);
    }
    providers.push(Provider::Modules);
    Ok(providers)
}

/// `SearchDemand::fromRequest()`.
fn demand_of(request: &BackendRequest) -> Result<SearchDemand, Error> {
    let parameter = |name: &str| {
        let of = |parameters: &Array| {
            let value = parameters.at(&[name]);
            value.filter(|value| !value.is_null()).cloned()
        };
        let body = request.body.as_ref();
        body.and_then(of).or_else(|| of(&request.query))
    };
    let mistyped = |name: &str, expected: &str| {
        let message = format!("SearchDemand::{name}(): Return value must be of type {expected}");
        Error::exception("TypeError", 0, message)
    };
    Ok(SearchDemand {
        query: match parameter("query") {
            Some(Value::Array(_)) => return Err(mistyped("getQuery", "string, array returned")),
            query => query.as_ref().map(to_string).unwrap_or_default(),
        },
        page_id: parameter("pageId").as_ref().map_or(0, to_int),
        limit: parameter("limit").as_ref().map_or(ITEMS_PER_PAGE, to_int),
        offset: parameter("offset").as_ref().map_or(0, to_int),
        search_providers: match parameter("searchProviders") {
            None => Vec::new(),
            Some(Value::Array(providers)) => providers.values().map(to_string).collect(),
            Some(_) => return Err(mistyped("getSearchProviders", "array, string returned")),
        },
    })
}

/// `LiveSearchController::searchAction()`.
pub(crate) fn search_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let demand = demand_of(request)?;
    if demand.query.is_empty() {
        return Ok(Response::new(400));
    }
    if demand.limit == 0 {
        return Err(Error::exception(
            "DivisionByZeroError",
            0,
            "Division by zero",
        ));
    }
    let shell = Shell::new(scope, request)?;
    let (items, total) = Search::new(&shell).find(&demand)?;
    let found = items.len() as i64;
    let (offset, limit) = (demand.offset, demand.limit);
    if found > 0 && offset < 0 {
        return Err(Error::exception(
            "ValueError",
            0,
            "array_fill(): Argument #2 ($count) must be greater than or equal to 0",
        ));
    }
    let mut page = ((offset + limit) as f64 / limit as f64).floor() as i64;
    if (total as f64 / limit as f64).ceil() < page as f64 {
        page = 1;
    }
    if page < 1 {
        return Err(Error::exception(
            "InvalidArgumentException",
            1573047338,
            "Argument $currentPageNumber must be greater than 0",
        ));
    }
    // The paginator gets all results, with null for those that were not read
    let count = match found {
        0 => 0,
        _ => total.max(offset + found),
    };
    let pages = ((count + ITEMS_PER_PAGE - 1) / ITEMS_PER_PAGE).max(1);
    let page = page.min(pages);
    let first = (page - 1) * ITEMS_PER_PAGE;
    let results: Array = (first..(first + ITEMS_PER_PAGE).min(count))
        .map(|index| {
            let item = usize::try_from(index - offset).ok();
            item.and_then(|index| items.get(index))
                .map_or(Value::Null, to_json)
        })
        .collect();
    let body = array([
        ("pagination", Value::Array(pagination(page, pages))),
        ("results", Value::Array(results)),
    ]);
    Ok(crate::tree::json_response(&Value::Array(body)))
}

/// `SlidingWindowPagination` with 15 links.
fn pagination(page: i64, pages: i64) -> Array {
    let links = LINKS.min(pages);
    let delta = links / 2;
    let mut start = page - delta;
    let mut end = page + delta - i64::from(links % 2 == 0);
    if start < 1 {
        end -= start - 1;
    }
    if end > pages {
        start -= end - pages;
    }
    let (start, end) = (start.max(1), end.min(pages));
    let number = |exists: bool, page: i64| match exists {
        true => Value::Int(page),
        false => Value::Null,
    };
    array([
        ("itemsPerPage", Value::Int(ITEMS_PER_PAGE)),
        ("currentPage", Value::Int(page)),
        ("firstPage", Value::Int(1)),
        ("lastPage", Value::Int(pages)),
        (
            "allPageNumbers",
            Value::Array((start..=end).map(Value::Int).collect()),
        ),
        ("previousPageNumber", number(page > 1, page - 1)),
        ("nextPageNumber", number(page < pages, page + 1)),
        ("hasMorePages", Value::Bool(end + 1 < pages)),
        ("hasLessPages", Value::Bool(start > 2)),
    ])
}

/// `ResultItem::jsonSerialize()`.
fn to_json(item: &ResultItem) -> Value {
    let icon = |icon: &Option<(String, Option<String>)>| {
        let (identifier, overlay) = match icon {
            Some((identifier, overlay)) => (Some(identifier), overlay.as_ref()),
            None => (None, None),
        };
        let text = |text: Option<&String>| text.map_or(Value::Null, |text| Value::from(&**text));
        Value::Array(array([
            ("identifier", text(identifier)),
            ("overlay", text(overlay)),
        ]))
    };
    let action = |action: &ResultItemAction| {
        Value::Array(array([
            ("identifier", Value::from(action.identifier.as_str())),
            ("label", Value::from(action.label.as_str())),
            ("icon", icon(&action.icon)),
            ("url", Value::from(action.url.as_str())),
        ]))
    };
    let default_action = item.default_action.as_ref().or(item.actions.first());
    Value::Array(array([
        ("provider", Value::from(item.provider.as_str())),
        ("itemTitle", Value::from(item.item_title.as_str())),
        ("typeLabel", Value::from(item.type_label.as_str())),
        ("icon", icon(&item.icon)),
        (
            "thumbnailUrl",
            item.thumbnail_url
                .as_deref()
                .map_or(Value::Null, Value::from),
        ),
        ("properties", Value::Array(item.properties.clone())),
        (
            "actions",
            Value::Array(item.actions.iter().map(action).collect()),
        ),
        ("defaultAction", default_action.map_or(Value::Null, action)),
        (
            "language",
            item.language.clone().map_or(Value::Null, Value::Array),
        ),
        ("extraData", Value::Array(item.extra_data.clone())),
    ]))
}

/// `LiveSearchController::formAction()`.
pub(crate) fn form_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut hints: Vec<String> = [
        "liveSearch_helpDescriptionPages",
        "liveSearch_helpDescriptionContent",
        "liveSearch_help.shortcutOpen",
    ]
    .iter()
    .map(|name| format!("LLL:EXT:core/Resources/Private/Language/locallang_misc.xlf:{name}"))
    .collect();
    let mut demand = demand_of(request)?;
    let mut variables = Array::new();
    let event = scope
        .instance
        .events
        .dispatch(|| BeforeLiveSearchFormIsBuiltEvent {
            hints: hints.clone(),
            request: request.server.clone(),
            search_demand: demand.clone(),
            additional_view_data: Array::new(),
        })?;
    if let Some(event) = event {
        hints = event.hints;
        demand = event.search_demand;
        variables = event.additional_view_data;
    }
    let random = crate::php::random_bytes(1)[0] as usize;
    let hint = hints.get(random % hints.len().max(1)).ok_or_else(|| {
        let message = "array_rand(): Argument #1 ($array) must not be empty";
        Error::exception("ValueError", 0, message)
    })?;
    let mut active = 0;
    let mut options = Array::new();
    for provider in providers(scope)? {
        let is_active = demand
            .search_providers
            .iter()
            .any(|class| class == provider.class());
        active += i64::from(is_active);
        let label = Value::from(shell.sl(&provider.label())?);
        let option = array([
            ("instance", Value::Array(array([("filterLabel", label)]))),
            ("isActive", Value::Bool(is_active)),
        ]);
        options.insert(provider.class(), option);
    }
    let own = [
        (
            "searchDemand",
            Value::Array(array([
                ("query", Value::from(demand.query)),
                ("offset", Value::Int(demand.offset)),
                ("pageId", Value::Int(demand.page_id)),
            ])),
        ),
        ("hint", Value::from(shell.sl(hint)?)),
        ("searchProviders", Value::Array(options)),
        ("activeOptions", Value::Int(active)),
    ];
    for (name, value) in own {
        variables.insert(name, value);
    }
    let view = shell.view()?;
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let html = view.render(Some("LiveSearch/Form")).map_err(fluid_error)?;
    let mut response = Response::new(200);
    response.body = value_string(&html);
    Ok(response)
}

struct Search<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    utility: typo3_backend_utility::Context<'h>,
    /// `getPagePermsClause(PAGE_SHOW)`.
    perms_clause: String,
    page_ids: OnceCell<Vec<i64>>,
}

impl<'h, 's, 'a> Search<'h, 's, 'a> {
    fn new(shell: &'h Shell<'s, 'a>) -> Self {
        let utility = shell.utility();
        Self {
            shell,
            perms_clause: utility.page_perms_clause(Permission::PAGE_SHOW),
            utility,
            page_ids: OnceCell::new(),
        }
    }

    /// `SearchRepository::find()`: the results from the offset on, and how many there are.
    fn find(&self, demand: &SearchDemand) -> Result<(Vec<ResultItem>, i64), Error> {
        let events = &self.shell.scope.instance.events;
        let mut items = Vec::new();
        let mut total = 0;
        let mut current = demand.clone();
        for provider in providers(self.shell.scope)? {
            let wanted = &demand.search_providers;
            if !wanted.is_empty() && !wanted.iter().any(|class| class == provider.class()) {
                continue;
            }
            let count = self.count_of(provider, &current)?;
            total += count;
            if count < current.offset {
                current.offset -= count;
                continue;
            }
            if current.limit < 1 {
                continue;
            }
            let found = self.items_of(provider, &current)?;
            if found.is_empty() {
                continue;
            }
            current.limit -= found.len() as i64;
            // the next providers start with their first result
            current.offset = 0;
            for item in found {
                let event = events.dispatch(|| ModifyResultItemInLiveSearchEvent {
                    result_item: item.clone(),
                })?;
                let mut item = event.map_or(item, |event| event.result_item);
                self.add_switch_user_action(&mut item)?;
                items.push(item);
            }
        }
        Ok((items, total))
    }

    /// `AddLiveSearchResultActionsListener`.
    fn add_switch_user_action(&self, item: &mut ResultItem) -> Result<(), Error> {
        let extra = &item.extra_data;
        if item.provider != Provider::Records.class()
            || extra.at(&["table"]).and_then(Value::as_str) != Some("be_users")
        {
            return Ok(());
        }
        let now = self.shell.scope.globals.exec_time;
        let row = |name: &str| {
            let value = item.internal_data.at(&["row", name]);
            value.map_or(0, to_int)
        };
        let (start, end) = (row("starttime"), row("endtime"));
        let is_active = row("disable") == 0 && start == 0 && (end == 0 || end > now);
        let user = self.shell.scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        if is_active
            && user.is_admin()
            && user.original_user_id_when_in_switch_user_mode().is_none()
            && user.user_id().unwrap_or(0) != int(extra, "uid")
        {
            let label = "LLL:EXT:beuser/Resources/Private/Language/locallang.xlf:switchBackMode";
            item.actions.push(ResultItemAction {
                identifier: "switch_backend_user".into(),
                label: self.sl(label)?,
                icon: Some(self.icon("actions-system-backend-user-switch")?),
                url: "#".into(),
            });
        }
        Ok(())
    }

    /// `AddLiveSearchFrontendUriResolverListener` with
    /// `SiteUrlResolver::resolvePageUidAndLanguageBySiteUrl()`.
    fn page_of_url(&self, url: &str) -> Result<Option<(i64, i64)>, Error> {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Ok(None);
        }
        let failure =
            |error: typo3_routing::Error| Error::exception(error.class, error.code, error.message);
        let request = typo3_routing::Request {
            query_params: Default::default(),
            ..typo3_routing::Request::get(url).map_err(failure)?
        };
        let context = crate::extbase::context(self.shell.scope);
        let environment = crate::form_slug_ajax::routing_environment(self.shell.scope, &context);
        let route = typo3_routing::SiteMatcher::new(environment)
            .match_request(&request)
            .map_err(failure)?;
        let (Some(site), Some(language)) = (route.site, &route.language) else {
            return Ok(None);
        };
        if crate::form_slug_ajax::limits_to_pages_by_expression(site) {
            return Err(Error::unsupported(
                "searching by URL with expressions in limitToPages",
            ));
        }
        let page = PageRouter::new(environment, site, context.clone())
            .map_err(failure)?
            .match_request(&request, &route);
        match page {
            Ok(page) if !page.are_dirty() => Ok(Some((page.page_id(), language.language_id))),
            Ok(_) => Ok(None),
            Err(error) if error.class.ends_with("\\RouteNotFoundException") => Ok(None),
            Err(error) => Err(failure(error)),
        }
    }

    fn count_of(&self, provider: Provider, demand: &SearchDemand) -> Result<i64, Error> {
        match provider {
            Provider::Pages => {
                let demand = self.page_demand(demand);
                self.count(self.pages_query(&demand)?)
            }
            Provider::Records => {
                let (demand, tables, page_ids) = self.record_demand(demand)?;
                let mut count = 0;
                for table in tables {
                    let query = self.records_query(&demand, &table, &page_ids)?;
                    count += self.count(query)?;
                }
                Ok(count)
            }
            Provider::Files => {
                let fal = crate::fal::fal(self.shell)?;
                count_accessible_files(&fal.fal, &file_demand(demand)).map_err(fal_error)
            }
            Provider::Modules => Ok(self.modules(demand)?.len() as i64),
        }
    }

    fn items_of(
        &self,
        provider: Provider,
        demand: &SearchDemand,
    ) -> Result<Vec<ResultItem>, Error> {
        match provider {
            Provider::Pages => {
                let query = self.pages_query(&self.page_demand(demand))?;
                let rows = self.rows(query, demand.limit, demand.offset)?;
                rows.iter().map(|row| self.page_item(row)).collect()
            }
            Provider::Records => self.record_items(demand),
            Provider::Files => self.file_items(demand),
            Provider::Modules => self.module_items(demand),
        }
    }

    fn sl(&self, label: &str) -> Result<String, Error> {
        self.shell.sl(label)
    }

    fn may(&self, right: &str, table: &str) -> bool {
        let user = self.shell.scope.user.borrow();
        user.as_ref().is_some_and(|user| user.check(right, table))
    }

    /// `QueryParser`: the text and the table of a command like `#content:text` or `#12`.
    fn command(&self, query: &str) -> Option<(String, String)> {
        let command = query.strip_prefix('#')?;
        let digits = command.strip_suffix('\n').unwrap_or(command);
        let is_page_jump = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
        let commands = self.shell.scope.sys(&["livesearch"]);
        let table_of = |key: &str| {
            let table = commands.and_then(|commands| match commands {
                Value::Array(commands) => commands.at(&[key]),
                _ => None,
            });
            table.map(to_string).unwrap_or_default()
        };
        if let Some((key, _)) = command.split_once(':')
            && !key.is_empty()
        {
            let table = table_of(key);
            if !table.is_empty() && table != "0" {
                return Some((query.replace(&format!("#{key}:"), ""), table));
            }
        }
        // "#12" is no command itself, so it belongs to no table
        is_page_jump.then(|| (to_int(&Value::from(digits)).to_string(), table_of(command)))
    }

    /// `PageRecordProvider::parseCommand()`.
    fn page_demand(&self, demand: &SearchDemand) -> SearchDemand {
        match self.command(&demand.query) {
            Some((query, table)) if table == "pages" => SearchDemand {
                query,
                ..demand.clone()
            },
            _ => demand.clone(),
        }
    }

    /// The pages in the mounts of the user that they may see, and the mounts themselves.
    fn page_ids(&self) -> Result<&[i64], Error> {
        if let Some(ids) = self.page_ids.get() {
            return Ok(ids);
        }
        let mut ids = {
            let user = self.shell.scope.user.borrow();
            user.as_ref()
                .map(|user| user.webmounts())
                .unwrap_or_default()
        };
        let pages =
            crate::record_list::list::flattened_pages(self.shell, &ids, DEPTH, &self.perms_clause)?;
        for page in pages {
            if !ids.contains(&page) {
                ids.push(page);
            }
        }
        Ok(self.page_ids.get_or_init(|| ids))
    }

    /// The searched demand, tables and pages (`BeforeSearchInDatabaseRecordProviderEvent`,
    /// `getAccessibleTables()`, `parseCommand()`). The pages count for editors only.
    fn record_demand(
        &self,
        demand: &SearchDemand,
    ) -> Result<(SearchDemand, Vec<String>, Vec<i64>), Error> {
        let mut demand = demand.clone();
        let mut page_ids = match self.shell.is_admin() {
            true => Vec::new(),
            false => self.page_ids()?.to_vec(),
        };
        let mut ignored = Vec::new();
        let events = &self.shell.scope.instance.events;
        let event = events.dispatch(|| BeforeSearchInDatabaseRecordProviderEvent {
            search_page_ids: page_ids.clone(),
            search_demand: demand.clone(),
            ignored_tables: Vec::new(),
        })?;
        if let Some(event) = event {
            demand = event.search_demand;
            page_ids = event.search_page_ids;
            ignored = event.ignored_tables;
        }
        // ExcludePagesFromSearchFieldsLookup: the pages have a provider of their own
        ignored.push("pages".into());
        let mut tables: Vec<String> = Vec::new();
        for schema in self.utility.schemas() {
            let table = schema.name();
            if !schema.is_hidden_in_ui()
                && (self.may("tables_select", table) || self.may("tables_modify", table))
                && !ignored.iter().any(|ignored| ignored == table)
            {
                tables.push(table.to_string());
            }
        }
        if let Some((query, table)) = self.command(&demand.query) {
            demand.query = query;
            if tables.contains(&table) {
                tables = vec![table];
            }
        }
        Ok((demand, tables, page_ids))
    }

    /// `PageRecordProvider::getQueryBuilderForTable()`, `None` if nothing can be found.
    fn pages_query(&self, demand: &SearchDemand) -> Result<Option<QueryBuilder<'h>>, Error> {
        let Some(mut query) = self.query(demand, "pages")? else {
            return Ok(None);
        };
        query.and_where(strip_logical_operator_prefix(&self.perms_clause));
        if !self.shell.is_admin() && !self.restrict(&mut query, self.page_ids()?) {
            return Ok(None);
        }
        self.finish(query, "pages").map(Some)
    }

    /// `DatabaseRecordProvider::getQueryBuilderForTable()`.
    fn records_query(
        &self,
        demand: &SearchDemand,
        table: &str,
        page_ids: &[i64],
    ) -> Result<Option<QueryBuilder<'h>>, Error> {
        let Some(mut query) = self.query(demand, table)? else {
            return Ok(None);
        };
        if !self.shell.is_admin() && !self.restrict(&mut query, page_ids) {
            return Ok(None);
        }
        self.finish(query, table).map(Some)
    }

    /// Only records on these pages; false without any page.
    fn restrict(&self, query: &mut QueryBuilder<'h>, page_ids: &[i64]) -> bool {
        let page_ids: Vec<String> = page_ids.iter().map(i64::to_string).collect();
        let condition = query.expr().in_list("pid", &page_ids);
        query.and_where(condition);
        !page_ids.is_empty()
    }

    /// `ModifyQueryForLiveSearchEvent`.
    fn finish(&self, mut query: QueryBuilder<'h>, table: &str) -> Result<QueryBuilder<'h>, Error> {
        let events = &self.shell.scope.instance.events;
        let event = events.dispatch(|| ModifyQueryForLiveSearchEvent {
            table_name: table.to_string(),
            conditions: Vec::new(),
        })?;
        for condition in event.map_or_else(Vec::new, |event| event.conditions) {
            query.and_where(format!("({condition})"));
        }
        Ok(query)
    }

    /// The records that match the text, without looking at permissions.
    fn query(&self, demand: &SearchDemand, table: &str) -> Result<Option<QueryBuilder<'h>>, Error> {
        let schema = self.utility.schema(table).expect("a known table");
        let database = &self.shell.scope.database;
        let restrictions = crate::record_list::translation::live_restrictions(self.shell);
        let mut query = database.query_builder(restrictions);
        let constraints = self.constraints(&demand.query, &schema, &mut query);
        let events = &self.shell.scope.instance.events;
        let event = events.dispatch(|| ModifyConstraintsForLiveSearchEvent {
            constraints: constraints.clone(),
            table_name: table.to_string(),
            search_demand: demand.clone(),
        })?;
        let mut constraints = event.map_or(constraints, |event| event.constraints);
        if table == "pages"
            && let Some((page, language)) = self.page_of_url(&demand.query)?
        {
            constraints.push(format!(
                "uid = {page} OR (sys_language_uid = {language} AND l10n_parent = {page})"
            ));
        }
        if constraints.is_empty() {
            return Ok(None);
        }
        let condition = query.expr().or(constraints);
        query.from(table, None).and_where(condition);
        Ok(Some(query))
    }

    /// `buildConstraintsForTable()`.
    fn constraints(
        &self,
        text: &str,
        schema: &Rc<TcaSchema>,
        query: &mut QueryBuilder<'h>,
    ) -> Vec<String> {
        let connection = &self.shell.scope.instance.connection;
        let (type_field, types) = crate::record_list::list::types_of_fields(schema);
        let mut constraints = Vec::new();
        let value = Value::from(text);
        let number = can_be_interpreted_as_integer(&value).then(|| to_int(&value));
        if let Some(number) = number {
            for field in ["uid", "pid"] {
                let number = query.create_named_parameter(number);
                constraints.push(query.expr().eq(field, &number));
            }
        }
        let like = format!("%{}%", escape_like_wildcards(text));
        let lower = typo3_php::string::mb_strtolower(like.as_bytes());
        let lower = String::from_utf8_lossy(&lower).into_owned();
        for field in schema.fields() {
            if !crate::record_list::list::is_searchable(field) {
                continue;
            }
            let name = field.name.as_str();
            let constraint = match number {
                Some(number) if field.is_type("number") || field.is_type("datetime") => {
                    let number = query.create_named_parameter(number);
                    query.expr().eq(name, &number)
                }
                Some(_) => {
                    let like = query.create_named_parameter(like.as_str());
                    query.expr().like(name, &like)
                }
                None => {
                    let like = query.create_named_parameter(lower.as_str());
                    // PostgreSQL has no LOWER() for columns that are no text
                    let field = match connection.platform() {
                        typo3_database::Platform::PostgreSql => {
                            connection.expr().cast_field_to_text_type(name)
                        }
                        _ => connection.quote_identifier(name),
                    };
                    format!("LOWER({field}) LIKE {like}")
                }
            };
            // a field counts only in the types that show it
            constraints.push(match types.get(name) {
                Some(types) if !type_field.is_empty() && !types.is_empty() => {
                    let types: Vec<String> = types.iter().map(|t| connection.quote(t)).collect();
                    let expr = query.expr();
                    expr.and(vec![constraint, expr.in_list(&type_field, &types)])
                }
                _ => constraint,
            });
        }
        constraints
    }

    fn count(&self, query: Option<QueryBuilder<'h>>) -> Result<i64, Error> {
        let Some(mut query) = query else {
            return Ok(0);
        };
        query.count("*");
        let count = query.fetch_one_value().map_err(database_error)?;
        Ok(count.map_or(0, |count| count.as_int()))
    }

    fn rows(
        &self,
        query: Option<QueryBuilder<'h>>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<Array>, Error> {
        let Some(mut query) = query else {
            return Ok(Vec::new());
        };
        check_offset(offset)?;
        query
            .select_literal(vec!["*".into()])
            .order_by("uid", Order::Desc)
            .set_max_results(limit.max(0) as u64)
            .set_first_result(offset.max(0) as u64);
        let rows = query.fetch_all().map_err(database_error)?;
        Ok(rows
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect())
    }

    /// `DatabaseRecordProvider::find()`.
    fn record_items(&self, demand: &SearchDemand) -> Result<Vec<ResultItem>, Error> {
        let (mut limit, mut offset) = (demand.limit, demand.offset);
        let (demand, tables, page_ids) = self.record_demand(demand)?;
        let mut items = Vec::new();
        for table in tables {
            if limit < 1 {
                break;
            }
            if offset > 0 {
                let query = self.records_query(&demand, &table, &page_ids)?;
                let count = self.count(query)?;
                if count <= offset {
                    offset -= count;
                    continue;
                }
            }
            let query = self.records_query(&demand, &table, &page_ids)?;
            let rows = self.rows(query, limit, offset)?;
            if !rows.is_empty() {
                limit -= rows.len() as i64;
                offset = 0;
            }
            for row in &rows {
                items.push(self.record_item(&table, row)?);
            }
        }
        Ok(items)
    }

    fn page_item(&self, row: &Array) -> Result<ResultItem, Error> {
        let (uid, pid) = (int(row, "uid"), int(row, "pid"));
        let language = int(row, "sys_language_uid");
        let mut actions = Vec::new();
        if self.may_edit("pages", row, uid)? {
            let layout = self
                .shell
                .uri("web_layout", &array([("id", Value::Int(uid))]))?;
            actions.push(self.edit_action("pages", uid, &layout, "web_layout")?);
        }
        if self.may_see_page(uid)? {
            let page = match language {
                0 => uid,
                _ => int(row, "l10n_parent"),
            };
            let parameters = array([
                ("id", Value::Int(page)),
                (
                    "languages",
                    Value::Array([Value::Int(language)].into_iter().collect()),
                ),
            ]);
            let layout = self.shell.uri("web_layout", &parameters)?;
            actions.push(self.action("layout", layout)?);
            let list = self.shell.uri("records", &parameters)?;
            actions.push(self.action("list", format!("{list}#t3-table-pages"))?);
            let preview = match crate::record_list::previewable_page(self.shell, row)? {
                Some((page, language)) => {
                    crate::preview::page_uri(self.shell.scope, page, language)?
                }
                None => String::new(),
            };
            if !preview.is_empty() {
                actions.push(self.action("preview", preview)?);
            }
        }
        let source = int(row, "l10n_source");
        let site_page = if source > 0 { source } else { uid };
        let schema = self.utility.schema("pages").expect("pages");
        Ok(ResultItem {
            item_title: get_record_title(&self.utility, "pages", row, false, true)?,
            type_label: self.sl(&schema.title())?,
            icon: Some(self.record_icon("pages", row)?),
            default_action: self.default_action("pages", &actions)?,
            actions,
            language: self.language(site_page, language)?,
            extra_data: array([
                ("breadcrumb", Value::from(self.path(pid)?)),
                ("inWorkspace", Value::Bool(false)),
            ]),
            internal_data: array([("row", Value::Array(row.clone()))]),
            ..ResultItem::new(Provider::Pages.class())
        })
    }

    fn record_item(&self, table: &str, row: &Array) -> Result<ResultItem, Error> {
        let (uid, pid) = (int(row, "uid"), int(row, "pid"));
        let schema = self.utility.schema(table).expect("a known table");
        let mut actions = Vec::new();
        let list = self
            .shell
            .uri("records", &array([("id", Value::Int(pid))]))?;
        if self.may_edit(table, row, pid)? {
            actions.push(self.edit_action(table, uid, &list, "records")?);
        }
        if self.may_see_page(pid)? {
            if table == "tt_content" {
                let language = row
                    .at(&["sys_language_uid"])
                    .cloned()
                    .unwrap_or(Value::Null);
                let parameters = array([
                    ("id", Value::Int(pid)),
                    ("languages", Value::Array([language].into_iter().collect())),
                ]);
                let layout = self.shell.uri("web_layout", &parameters)?;
                let layout = format!("{layout}#element-{table}-{uid}");
                actions.push(self.action("layout", layout)?);
            }
            actions.push(self.action("list", format!("{list}#t3-table-{table}"))?);
            let preview = crate::record_list::record_preview_uri(self.shell, table, row, pid)?;
            if let Some(preview) = preview.filter(|preview| !preview.is_empty()) {
                actions.push(self.action("preview", preview)?);
            }
        }
        let mut extra_data = array([
            ("table", Value::from(table)),
            ("uid", Value::Int(uid)),
            ("inWorkspace", Value::Bool(false)),
        ]);
        if schema.can_exist_on_pages() {
            extra_data.insert("breadcrumb", self.path(pid)?);
        }
        let language = match schema.language_field() {
            Some(field) if schema.is_language_aware() => self.language(pid, int(row, &field))?,
            _ => None,
        };
        let title = get_record_title(&self.utility, table, row, false, true)?;
        let type_label = match self.sl(&schema.title())? {
            empty if empty.is_empty() || empty == "0" => table.to_string(),
            label => label,
        };
        Ok(ResultItem {
            item_title: crop_to_title_length(&self.utility, &title, 0),
            type_label,
            icon: Some(self.record_icon(table, row)?),
            default_action: self.default_action(table, &actions)?,
            actions,
            language,
            extra_data,
            internal_data: array([("row", Value::Array(row.clone()))]),
            ..ResultItem::new(Provider::Records.class())
        })
    }

    fn path(&self, pid: i64) -> Result<String, Error> {
        let clause = format!("AND {}", strip_logical_operator_prefix(&self.perms_clause));
        get_record_path(&self.utility, pid, &clause, 0)
    }

    /// `calcPerms()`, which fails without a page.
    fn permissions(&self, page: Option<Array>) -> Result<i64, Error> {
        let page = page.unwrap_or_default();
        let user = self.shell.scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        user.calc_perms(&self.shell.scope.auth(), &page)
    }

    /// `getEditActionLink()`: whether there is one, by the permissions of a page.
    fn may_edit(&self, table: &str, row: &Array, page: i64) -> Result<bool, Error> {
        let schema = self.utility.schema(table).expect("a known table");
        if schema.is_read_only() {
            return Ok(false);
        }
        if self.shell.is_admin() {
            return Ok(true);
        }
        let page = read_page_access(&self.utility, page, &self.perms_clause)?;
        let permissions = self.permissions(page)?;
        Ok(permissions & Permission::CONTENT_EDIT != 0
            && !schema.is_admin_only()
            && self.may("tables_modify", table)
            && typo3_backend_utility::access::check_record_edit_access(
                &self.utility,
                table,
                row,
                false,
                false,
            )?
            .is_allowed)
    }

    /// `hasPagesAccess()`.
    fn may_see_page(&self, page: i64) -> Result<bool, Error> {
        if self.shell.is_admin() {
            return Ok(true);
        }
        let page = get_record(&self.utility, "pages", &Value::Int(page), "*", "", true)?;
        let schema = self.utility.schema("pages").expect("pages");
        Ok(self.permissions(page)? & Permission::PAGE_SHOW != 0
            && !schema.is_admin_only()
            && self.may("tables_select", "pages"))
    }

    fn edit_action(
        &self,
        table: &str,
        uid: i64,
        return_url: &str,
        module: &str,
    ) -> Result<ResultItemAction, Error> {
        let mut parameters = Array::new();
        parameters.insert(format!("edit[{table}][{uid}]").as_str(), "edit");
        parameters.insert("returnUrl", return_url);
        parameters.insert("module", module);
        self.action("edit", self.shell.uri("record_edit", &parameters)?)
    }

    fn action(&self, identifier: &str, url: String) -> Result<ResultItemAction, Error> {
        let (label, icon) = match identifier {
            "edit" => ("edit", "actions-open"),
            "layout" => ("view.layout", "actions-viewmode-layout"),
            "list" => ("showList", "actions-list"),
            _ => ("showPage", "actions-file-view"),
        };
        Ok(ResultItemAction {
            identifier: identifier.to_string(),
            label: self.sl(&format!("{CORE}{label}"))?,
            icon: Some(self.icon(icon)?),
            url,
        })
    }

    /// `DatabaseRecordActionType::fromUserForTable()`.
    fn default_action(
        &self,
        table: &str,
        actions: &[ResultItemAction],
    ) -> Result<Option<ResultItemAction>, Error> {
        let ts_config = self.shell.ts_config()?;
        let path = ["options.", "liveSearch.", "actions."];
        let table_key = format!("{table}.");
        let configured = ts_config
            .at(&[&path[..], &[&table_key, "default"]].concat())
            .or_else(|| ts_config.at(&[&path[..], &["default"]].concat()))
            .map(to_string)
            .filter(|name| ["edit", "list", "layout", "preview"].contains(&name.as_str()));
        let default = if table == "pages" { "layout" } else { "edit" };
        let wanted = configured.as_deref().unwrap_or(default);
        let action = actions.iter().find(|action| action.identifier == wanted);
        Ok(action.cloned())
    }

    fn identifiers(icon: &Icon) -> (String, Option<String>) {
        let overlay = icon.overlay_icon();
        let overlay = overlay.map(|overlay| overlay.identifier().to_string());
        (icon.identifier().to_string(), overlay)
    }

    fn icon(&self, identifier: &str) -> Result<(String, Option<String>), Error> {
        let icons = &self.shell.scope.backend.icon_factory;
        let icon = icons.get_icon(identifier, IconSize::Small, None, None);
        Ok(Self::identifiers(&*icon.map_err(fluid_error)?))
    }

    fn record_icon(&self, table: &str, row: &Array) -> Result<(String, Option<String>), Error> {
        let icons = &self.shell.scope.backend.icon_factory;
        let icon = icons.get_icon_for_record(table, row, IconSize::Small);
        Ok(Self::identifiers(&*icon.map_err(fluid_error)?))
    }

    /// `resolveLanguage()`: `None` for a page without a site.
    fn language(&self, page: i64, language: i64) -> Result<Option<Array>, Error> {
        let site = crate::page_context::site_of_page(self.shell.scope, page)?;
        let BackendSite::Site(site) = site else {
            return Ok(None);
        };
        Ok(site.languages.get(&language).map(|language| {
            array([
                ("id", Value::Int(language.language_id)),
                ("title", Value::from(language.title.as_str())),
                (
                    "iconIdentifier",
                    Value::from(language.flag_identifier.as_str()),
                ),
            ])
        }))
    }

    /// `FileProvider::find()`. The query only finds files in the file mounts of the user.
    fn file_items(&self, demand: &SearchDemand) -> Result<Vec<ResultItem>, Error> {
        check_offset(demand.offset)?;
        let fal = crate::fal::fal(self.shell)?;
        let files = file_demand(demand)
            .with_start_result(demand.offset)
            .with_max_results(demand.limit);
        let mut items = Vec::new();
        for row in query_rows(&fal.fal, &files).map_err(fal_error)? {
            let file =
                typo3_resource::factory::get_file_object(&fal.fal, int(&row, "uid"), Some(row));
            let Ok(file) = file else {
                continue;
            };
            // the folder may be gone, or not accessible
            let Ok(folder) = file.parent_folder(&fal.fal) else {
                continue;
            };
            items.push(self.file_item(&fal, demand, &file, &folder)?);
        }
        Ok(items)
    }

    fn file_item(
        &self,
        fal: &BackendFal<'_>,
        demand: &SearchDemand,
        file: &Rc<typo3_resource::File>,
        folder: &typo3_resource::Folder,
    ) -> Result<ResultItem, Error> {
        let mut actions = Vec::new();
        let may_edit = file.check_action_permission(&fal.fal, "editMeta");
        if file.uid() > 0 && may_edit.map_err(fal_error)? {
            let metadata = file.metadata(&fal.fal).map_err(fal_error)?;
            let uid = int(&metadata, "uid");
            if uid != 0 {
                let mut parameters = Array::new();
                parameters.set_at(&["edit", "sys_file_metadata", &uid.to_string()], "edit");
                parameters.insert("module", "media_management");
                actions.push(ResultItemAction {
                    identifier: "edit".into(),
                    label: self.sl("core.core:cm.editMetadata")?,
                    icon: Some(self.icon("actions-open")?),
                    url: self.shell.uri("record_edit", &parameters)?,
                });
            }
        }
        let list = array([
            ("id", Value::from(folder.combined_identifier())),
            ("searchTerm", Value::from(demand.query.as_str())),
        ]);
        actions.push(ResultItemAction {
            identifier: "show".into(),
            label: self.sl(&format!("{FILES}show_in_list"))?,
            icon: Some(self.icon("actions-list")?),
            url: self.shell.uri("media_management", &list)?,
        });
        let path = folder.readable_path(&fal.fal, None).map_err(fal_error)?;
        let location = format!("{}{path}", folder.storage().name());
        let size = file.size(&fal.fal).map_err(fal_error)?;
        let units = self.sl("core.common:byteSizeUnits")?;
        let mut properties = Array::new();
        let label = self.sl(&format!("{FILES}property.location"))?;
        properties.insert(label.as_str(), location.as_str());
        let label = self.sl(&format!("{FILES}property.size"))?;
        properties.insert(label.as_str(), crate::file_list::format_size(size, &units));
        let modified = file.modification_time(&fal.fal).map_err(fal_error)?;
        if modified > 0 {
            let label = self.sl(&format!("{FILES}property.modified"))?;
            let modified = typo3_backend_utility::date::datetime(&self.utility, modified);
            properties.insert(label.as_str(), modified);
        }
        let icon = crate::fal::file_icon_identifiers(self.shell, &fal.fal, file)?;
        let icon = crate::fal::icon(self.shell, &icon, IconSize::Small)?;
        Ok(ResultItem {
            item_title: file.name(),
            type_label: self.sl(&format!("{FILES}type_label"))?,
            icon: Some(Self::identifiers(&icon)),
            thumbnail_url: self.thumbnail(fal, file)?,
            default_action: actions.first().cloned(),
            actions,
            properties,
            extra_data: array([("breadcrumb", Value::from(location))]),
            ..ResultItem::new(Provider::Files.class())
        })
    }

    /// `buildThumbnailUrl()`: a file that cannot be scaled has none.
    fn thumbnail(
        &self,
        fal: &BackendFal<'_>,
        file: &Rc<typo3_resource::File>,
    ) -> Result<Option<String>, Error> {
        let is_visual = file.is_image(&fal.fal).map_err(fal_error)?
            || file.is_media_file(&fal.fal).map_err(fal_error)?;
        if !is_visual {
            return Ok(None);
        }
        let configuration = array([
            ("maxWidth", Value::Int(166)),
            ("maxHeight", Value::Int(115)),
        ]);
        let context = typo3_resource::processing::CONTEXT_IMAGE_CROP_SCALE_MASK;
        let Ok(processed) = file.process(&fal.fal, context, &configuration) else {
            return Ok(None);
        };
        let url = processed.public_url(&fal.fal).map_err(fal_error)?;
        Ok(url.filter(|url| !url.is_empty()))
    }

    /// `BackendModuleProvider::getFilteredModules()`: the modules the user may open with their
    /// title, from the offset on.
    fn modules(&self, demand: &SearchDemand) -> Result<Vec<(&'h Module, String)>, Error> {
        let lower = |text: &str| typo3_php::string::mb_strtolower(text.as_bytes());
        let wanted = lower(&demand.query);
        let user = self.shell.scope.user.borrow();
        let user = self
            .shell
            .module_user(user.as_ref().expect("backend user"))?;
        let mut found = Vec::new();
        for module in self.shell.modules().flat_modules(&user) {
            let title = self.sl(&module.title)?;
            if lower(&title)
                .windows(wanted.len())
                .any(|part| part == wanted)
            {
                found.push((module, title));
            }
        }
        // array_slice() counts a negative offset from the end
        let start = match demand.offset {
            offset if offset < 0 => (found.len() as i64 + offset).max(0),
            offset => offset,
        };
        let found = found.into_iter().skip(start as usize);
        Ok(found.take(demand.limit.max(0) as usize).collect())
    }

    /// `BackendModuleProvider::find()`.
    fn module_items(&self, demand: &SearchDemand) -> Result<Vec<ResultItem>, Error> {
        let backend = self.shell.scope.backend;
        let mut items = Vec::new();
        for (module, title) in self.modules(demand)? {
            let identifier = module.identifier.as_str();
            if backend.router.route(identifier).is_none() {
                continue;
            }
            let action = ResultItemAction {
                identifier: "open_module".into(),
                label: self.sl(&format!(
                    "{BACKEND}resultItem.backendModuleProvider.openModule"
                ))?,
                icon: None,
                url: self.shell.uri(identifier, &Array::new())?,
            };
            let icon = backend.modules.icon_identifier(identifier);
            let type_label = format!("{BACKEND}liveSearch.backendModuleProvider.typeLabel");
            items.push(ResultItem {
                item_title: title,
                type_label: self.sl(&type_label)?,
                icon: Some(self.icon(&icon)?),
                actions: vec![action],
                extra_data: array([("moduleIdentifier", Value::from(identifier))]),
                ..ResultItem::new(Provider::Modules.class())
            });
        }
        Ok(items)
    }
}

/// `AbstractPlatform::modifyLimitQuery()`.
fn check_offset(offset: i64) -> Result<(), Error> {
    if offset < 0 {
        return Err(Error::exception(
            "Doctrine\\DBAL\\Exception\\InvalidArgumentException",
            0,
            format!("Offset must be a positive integer or zero, {offset} given."),
        ));
    }
    Ok(())
}

fn file_demand(demand: &SearchDemand) -> FileSearchDemand {
    FileSearchDemand::for_search_term(&demand.query).with_recursive()
}
