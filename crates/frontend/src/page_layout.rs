//! `PageLayoutResolver` with the backend layout data providers (`default` with the records
//! of `backend_layout`), `ContentAreaResolver` and `RecordCollector`, and the objects PAGEVIEW
//! hands to Fluid: `PageInformation`, `ContentAreaCollection` and `ContentArea`.

use std::rc::Rc;

use typo3_page::{Field, Record};
use typo3_php::{Array, Error as PhpError, Key, Object, Value};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::Error;
use crate::bridge::{php_array, record_to_array};
use crate::renderer::conf_array;
use crate::services::Services;
use crate::{ContentObjectRenderer, Request};

fn field(record: &Record, name: &str) -> String {
    record.get(name).map(Field::as_string).unwrap_or_default()
}

/// `PageLayoutResolver::getLayoutIdentifierForPage()`. `root_line` runs from the page up.
pub(crate) fn layout_identifier(page: &Record, root_line: &[Record]) -> String {
    let mut selected = field(page, "backend_layout");
    if selected == "-1" {
        return "none".to_string();
    }
    if selected.is_empty() || selected == "0" {
        for root_line_page in root_line.iter().skip(1) {
            selected = field(root_line_page, "backend_layout_next_level");
            if selected == "-1" {
                selected = "none".to_string();
                break;
            }
            if !selected.is_empty() && selected != "0" {
                break;
            }
        }
    }
    if selected == "0" || selected.is_empty() {
        selected = "default".to_string();
    }
    selected
}

/// `getLayoutIdentifierForPageWithoutPrefix()`.
pub(crate) fn layout_identifier_without_prefix(page: &Record, root_line: &[Record]) -> String {
    let selected = layout_identifier(page, root_line);
    match selected.split_once("__") {
        Some((_, name)) => name.to_string(),
        None => selected,
    }
}

const DEFAULT_COLUMNS_LAYOUT: &str = "
		backend_layout {
			colCount = 1
			rowCount = 1
			rows {
				1 {
					columns {
						1 {
							name = LLL:EXT:frontend/Resources/Private/Language/locallang_ttc.xlf:colPos.I.1
							colPos = 0
							identifier = main
						}
					}
				}
			}
		}
		";

/// A backend layout: identifier and the parsed configuration (`getStructure()['__config']`).
struct BackendLayout {
    identifier: String,
    title: String,
    config: Array,
}

/// `TypoScriptStringFactory::parseFromStringWithIncludes()` as array.
fn parse_configuration(source: &str) -> Result<Array, Error> {
    if source.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("@import")
            || line.starts_with("<INCLUDE_TYPOSCRIPT")
            || line.starts_with('[')
    }) {
        return Err(Error::unsupported(
            "includes and conditions in backend layouts",
        ));
    }
    let ast = typo3_typoscript::parse(source, &std::collections::HashMap::new())
        .map_err(|error| Error::exception(error.code, error.message))?;
    Ok(crate::bridge::typoscript_to_php(&ast.to_array()))
}

/// `DataProviderCollection::getBackendLayout()` with the core's providers.
fn backend_layout(
    services: &Services,
    combined: &str,
) -> Result<Option<BackendLayout>, Error> {
    let (provider, identifier) = match combined.split_once("__") {
        Some((provider, identifier)) => (provider, identifier),
        None => ("default", combined),
    };
    match provider {
        "default" => {
            if identifier == "default" {
                return Ok(Some(BackendLayout {
                    identifier: "default".into(),
                    title: "LLL:EXT:frontend/Resources/Private/Language/locallang_tca.xlf:pages.backend_layout.default".into(),
                    config: parse_configuration(DEFAULT_COLUMNS_LAYOUT)?,
                }));
            }
            let uid = crate::php::string_to_int(identifier);
            let pages = services.page_repository();
            // BackendUtility::getRecordWSOL(): deleted records excluded, workspace overlay.
            let record = backend_utility_record_wsol(services, &pages, "backend_layout", uid)?;
            let Some(record) = record else {
                return Ok(None);
            };
            Ok(Some(BackendLayout {
                identifier: field(&record, "uid"),
                title: field(&record, "title"),
                config: parse_configuration(&field(&record, "config"))?,
            }))
        }
        "pagets" => page_ts_layout(services, identifier),
        _ => Ok(None),
    }
}

/// `PageTsBackendLayoutDataProvider::getBackendLayout()`.
fn page_ts_layout(services: &Services, identifier: &str) -> Result<Option<BackendLayout>, Error> {
    if !services.page.mount_point.is_empty() {
        return Err(Error::unsupported(
            "backend layouts of page TSconfig below mount points",
        ));
    }
    let page_ts_config = services.page_ts_config()?;
    let data = conf_array(&page_ts_config, "mod.")
        .and_then(|module| conf_array(module, "web_layout."))
        .and_then(|web_layout| conf_array(web_layout, "BackendLayouts."))
        .and_then(|layouts| conf_array(layouts, &format!("{identifier}.")));
    let Some((data, config)) = data.and_then(|data| Some((data, conf_array(data, "config.")?)))
    else {
        return Ok(None);
    };
    if conf_array(config, "backend_layout.").is_none() {
        return Ok(None);
    }
    let mut source = String::new();
    flatten(config, "", &mut source);
    Ok(Some(BackendLayout {
        identifier: identifier.to_string(),
        title: match data.get("title") {
            Some(ArrayValue::Value(title)) => title.clone(),
            _ => identifier.to_string(),
        },
        config: parse_configuration(&source)?,
    }))
}

/// `ArrayUtility::flatten()` as lines of TypoScript.
fn flatten(array: &TypoScriptArray, prefix: &str, out: &mut String) {
    for (key, value) in array {
        let key = key.trim_end_matches('.');
        match value {
            ArrayValue::Array(nested) => flatten(nested, &format!("{prefix}{key}."), out),
            ArrayValue::Value(value) => out.push_str(&format!("{prefix}{key} = {value}\r\n")),
        }
    }
}

/// `BackendUtility::getRecordWSOL()` without workspaces.
fn backend_utility_record_wsol(
    services: &Services,
    _pages: &typo3_page::PageRepository<'_>,
    table: &str,
    uid: i64,
) -> Result<Option<Record>, Error> {
    if services.context.workspace.id != 0 {
        return Err(Error::unsupported("backend layouts in workspaces"));
    }
    if uid <= 0 || !services.tca.has(table) {
        return Ok(None);
    }
    let connection = &services.connection;
    let mut sql = format!(
        "SELECT * FROM {} WHERE {} = {uid}",
        connection.quote_identifier(table),
        connection.quote_identifier("uid")
    );
    if let Some(deleted) = services.tca.soft_delete_field(table) {
        sql.push_str(&format!(
            " AND {} = 0",
            connection.quote_identifier(&format!("{table}.{deleted}"))
        ));
    }
    Ok(connection
        .fetch_all(&sql, &[])
        .map_err(crate::services::database_error)?
        .into_iter()
        .next()
        .map(typo3_page::from_row))
}

/// A content area of a backend layout column, before its records are fetched.
#[derive(Clone)]
struct AreaDefinition {
    identifier: String,
    name: String,
    col_pos: i64,
    slide_mode: SlideMode,
    allowed: Vec<String>,
    disallowed: Vec<String>,
    configuration: Array,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SlideMode {
    None,
    Slide,
    Collect,
    CollectReverse,
}

impl SlideMode {
    fn from(value: Option<&Value>) -> Self {
        match value.map(crate::bridge::php_string).as_deref() {
            Some("slide") => SlideMode::Slide,
            Some("collect") => SlideMode::Collect,
            Some("collectReverse") => SlideMode::CollectReverse,
            _ => SlideMode::None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            SlideMode::None => "None",
            SlideMode::Slide => "Slide",
            SlideMode::Collect => "Collect",
            SlideMode::CollectReverse => "CollectReverse",
        }
    }
}

/// `ContentAreaResolver::collectContentAreasRecursive()`.
fn collect_content_areas(
    structure: &Array,
    layout: &BackendLayout,
    areas: &mut Vec<AreaDefinition>,
) {
    if let Some(col_pos) = structure.get(&Key::from("colPos")) {
        let string = |name: &str| {
            structure
                .get(&Key::from(name))
                .map(crate::bridge::php_string)
                .unwrap_or_default()
        };
        let list = |name: &str| -> Vec<String> {
            typo3_core::php::trim_explode(",", &string(name), true)
                .into_iter()
                .map(str::to_string)
                .collect()
        };
        let col_pos = crate::bridge::php_int(col_pos);
        let mut identifier = string("identifier");
        if identifier.is_empty() {
            identifier =
                crate::php::hash::hash("md5", format!("{}{col_pos}", layout.identifier).as_bytes())
                    .unwrap_or_default();
        }
        let definition = AreaDefinition {
            identifier: identifier.clone(),
            name: string("name"),
            col_pos,
            slide_mode: SlideMode::from(structure.get(&Key::from("slideMode"))),
            allowed: list("allowedContentTypes"),
            disallowed: list("disallowedContentTypes"),
            configuration: structure.clone(),
        };
        match areas.iter_mut().find(|area| area.identifier == identifier) {
            Some(existing) => *existing = definition,
            None => areas.push(definition),
        }
        return;
    }
    for value in structure.values() {
        if let Value::Array(nested) = value {
            collect_content_areas(nested, layout, areas);
        }
    }
}

/// The content areas of the current page's layout (`PageLayoutResolver::getLayoutForPage()`
/// with `ContentAreaResolver`); `None` without a page layout.
fn layout_areas(services: &Services) -> Result<Option<Vec<AreaDefinition>>, Error> {
    let identifier = layout_identifier(&services.page.page_record, &services.page.root_line);
    let Some(layout) = backend_layout(services, &identifier)? else {
        return Ok(None);
    };
    let _ = &layout.title;
    let mut areas = Vec::new();
    collect_content_areas(&layout.config, &layout, &mut areas);
    Ok(Some(areas))
}

/// `PageInformation::getPageLayout()?->getContentAreas()->withRequest($request)` of the
/// current page; `None` without a page layout.
pub(crate) fn content_areas(
    services: &Rc<Services>,
) -> Result<Option<ContentAreaCollection>, Error> {
    Ok(layout_areas(services)?.map(|areas| ContentAreaCollection {
        areas: areas.into_iter().map(AreaEntry::Closure).collect(),
        services: services.clone(),
    }))
}

/// `PageContentFetchingProcessor`: the areas with their records fetched now
/// (`getGroupedRecords()` and `withUpdatedRecords()`).
pub(crate) fn fetched_content_areas(
    renderer: &mut ContentObjectRenderer<'_>,
) -> Result<ContentAreaCollection, Error> {
    let services = renderer.services()?;
    let mut areas = Vec::new();
    for definition in layout_areas(&services)?.unwrap_or_default() {
        let mut child = ContentObjectRenderer::new(&mut *renderer.request);
        let records = collect_records(&mut child, &definition)?;
        areas.push(AreaEntry::Resolved(Rc::new(ContentAreaObject {
            definition,
            records,
        })));
    }
    Ok(ContentAreaCollection { areas, services })
}

/// An area of a collection: a closure fetching the records when read, or fetched records.
enum AreaEntry {
    Closure(AreaDefinition),
    Resolved(Rc<ContentAreaObject>),
}

impl AreaEntry {
    fn identifier(&self) -> &str {
        match self {
            AreaEntry::Closure(definition) => &definition.identifier,
            AreaEntry::Resolved(area) => &area.definition.identifier,
        }
    }
}

/// `ContentAreaCollection`.
pub(crate) struct ContentAreaCollection {
    areas: Vec<AreaEntry>,
    services: Rc<Services>,
}

impl ContentAreaCollection {
    fn instantiate(&self, entry: &AreaEntry) -> Result<Rc<ContentAreaObject>, PhpError> {
        match entry {
            AreaEntry::Resolved(area) => Ok(area.clone()),
            AreaEntry::Closure(definition) => {
                let records = self
                    .services
                    .fluid_bridge_records(definition)
                    .map_err(to_php_error)?;
                Ok(Rc::new(ContentAreaObject {
                    definition: definition.clone(),
                    records,
                }))
            }
        }
    }
}

fn to_php_error(error: Error) -> PhpError {
    match error {
        Error::Unsupported(what) => PhpError::new(typo3_fluid_typo3::UNSUPPORTED, what),
        other => PhpError::new("Exception", other.to_string()),
    }
}

impl Services {
    /// The `ContentAreaClosure` of `ContentAreaResolver`: `RecordCollector::collect()` with a
    /// fresh content object renderer of the current view's request.
    fn fluid_bridge_records(&self, definition: &AreaDefinition) -> Result<Vec<Value>, Error> {
        let fluid = self
            .fluid
            .get()
            .cloned()
            .ok_or_else(|| Error::unsupported("content areas outside of a frontend view"))?;
        fluid.with_current_request(|request| {
            let mut renderer = ContentObjectRenderer::new(request);
            collect_records(&mut renderer, definition)
        })
    }
}

/// `RecordCollector::collect()` for `tt_content` of a column.
fn collect_records(
    renderer: &mut ContentObjectRenderer<'_>,
    definition: &AreaDefinition,
) -> Result<Vec<Value>, Error> {
    let services = renderer.services()?;
    let mut select = typo3_typoscript::TypoScriptArray::new();
    select.insert(
        "where".into(),
        typo3_typoscript::ArrayValue::Value(format!("{{#colPos}}={}", definition.col_pos)),
    );
    select.insert(
        "orderBy".into(),
        typo3_typoscript::ArrayValue::Value("sorting".into()),
    );
    let (slide, collect, reverse) = match definition.slide_mode {
        SlideMode::None => (false, false, false),
        SlideMode::Slide => (true, false, false),
        SlideMode::Collect => (true, true, false),
        SlideMode::CollectReverse => (true, true, true),
    };
    let files = services.fal(renderer.request()).ok();
    let mut total: Vec<Rc<crate::record::RecordObject>> = Vec::new();
    loop {
        let rows = renderer.get_records("tt_content", &select)?;
        let mut on_pid = Vec::new();
        for row in rows {
            on_pid.push(crate::record::create_resolved_record(
                &services,
                "tt_content",
                php_array(&row),
                files.clone(),
            )?);
        }
        let empty = on_pid.is_empty();
        if reverse {
            total.extend(on_pid);
        } else {
            on_pid.extend(total);
            total = on_pid;
        }
        let mut again = false;
        if slide {
            let pids = renderer.get_slide_pids(
                &crate::renderer::conf_string(&select, "pidInList"),
                crate::renderer::conf_array(&select, "pidInList.")
                    .cloned()
                    .unwrap_or_default(),
            )?;
            select.shift_remove("pidInList.");
            select.insert(
                "pidInList".into(),
                typo3_typoscript::ArrayValue::Value(pids.clone()),
            );
            again = !pids.is_empty();
        }
        if !(again && slide && (empty || collect)) {
            break;
        }
    }
    for record in &total {
        if let Some(updated) = services
            .tca
            .ctrl("tt_content")
            .and_then(|ctrl| ctrl.get("tstamp"))
            .and_then(|f| f.as_str())
        {
            let timestamp = record
                .raw()
                .to_array(false)
                .get(&Key::from(updated))
                .map_or(0, crate::bridge::php_int);
            renderer.last_changed(&crate::Value::Int(timestamp));
        }
    }
    Ok(total
        .into_iter()
        .map(|record| Value::Object(record as Rc<dyn Object>))
        .collect())
}

impl Object for ContentAreaCollection {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Core\\Page\\ContentAreaCollection"
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class_name())
            || class.eq_ignore_ascii_case("Psr\\Container\\ContainerInterface")
            || class.eq_ignore_ascii_case("IteratorAggregate")
            || class.eq_ignore_ascii_case("Traversable")
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(name.to_ascii_lowercase().as_str(), "has" | "get")
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, PhpError> {
        let id = arguments
            .first()
            .map(crate::bridge::php_string)
            .unwrap_or_default();
        let entry = self.areas.iter().find(|area| area.identifier() == id);
        match name.to_ascii_lowercase().as_str() {
            "has" => Ok(Value::Bool(entry.is_some())),
            _ => match entry {
                Some(entry) => Ok(Value::Object(self.instantiate(entry)?)),
                None => Err(PhpError::new(
                    "TYPO3\\CMS\\Core\\Page\\ContentAreaNotFoundException",
                    format!("No content area found for identifier: {id}"),
                )),
            },
        }
    }

    fn iterate(&self) -> Option<Vec<(Value, Value)>> {
        let mut items = Vec::new();
        for entry in &self.areas {
            let area = self.instantiate(entry).ok()?;
            items.push((Value::from(entry.identifier()), Value::Object(area)));
        }
        Some(items)
    }
}

/// `ContentArea`.
pub(crate) struct ContentAreaObject {
    definition: AreaDefinition,
    records: Vec<Value>,
}

impl ContentAreaObject {
    fn records(&self) -> Array {
        self.records.iter().cloned().collect()
    }
}

impl Object for ContentAreaObject {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Core\\Page\\ContentArea"
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class_name())
            || class.eq_ignore_ascii_case("IteratorAggregate")
            || class.eq_ignore_ascii_case("Traversable")
            || class.eq_ignore_ascii_case("Countable")
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "getidentifier"
                | "getname"
                | "getcolpos"
                | "getallowedcontenttypes"
                | "getdisallowedcontenttypes"
                | "getconfiguration"
                | "getrecords"
                | "count"
        )
    }

    fn call_method(&self, name: &str, _arguments: Vec<Value>) -> Result<Value, PhpError> {
        let definition = &self.definition;
        let list = |items: &[String]| {
            Value::Array(items.iter().map(|i| Value::from(i.as_str())).collect())
        };
        Ok(match name.to_ascii_lowercase().as_str() {
            "getidentifier" => Value::from(definition.identifier.as_str()),
            "getname" => Value::from(definition.name.as_str()),
            "getcolpos" => Value::Int(definition.col_pos),
            "getallowedcontenttypes" => list(&definition.allowed),
            "getdisallowedcontenttypes" => list(&definition.disallowed),
            "getconfiguration" => Value::Array(definition.configuration.clone()),
            "getrecords" => Value::Array(self.records()),
            "count" => Value::Int(self.records.len() as i64),
            other => {
                return Err(PhpError::new(
                    typo3_fluid_typo3::UNSUPPORTED,
                    format!("ContentArea::{other}() ({})", definition.slide_mode.name()),
                ));
            }
        })
    }

    fn iterate(&self) -> Option<Vec<(Value, Value)>> {
        Some(
            self.records
                .iter()
                .enumerate()
                .map(|(index, record)| (Value::Int(index as i64), record.clone()))
                .collect(),
        )
    }

    fn count(&self) -> Option<i64> {
        Some(self.records.len() as i64)
    }
}

/// `PageInformation` as Fluid sees it.
pub(crate) struct PageInformationObject {
    id: i64,
    page_record: Array,
    mount_point: String,
    root_line: Array,
    local_root_line: Array,
    content_from_pid: i64,
}

impl PageInformationObject {
    pub(crate) fn new(request: &Request, services: &Services) -> Self {
        let local_root_line: Array = request
            .page
            .local_root_line
            .values()
            .map(crate::bridge::php_value)
            .collect();
        let root_line: Array = services
            .page
            .root_line
            .iter()
            .enumerate()
            .map(|(index, record)| {
                (
                    Key::Int((services.page.root_line.len() - 1 - index) as i64),
                    Value::Array(php_array(&record_to_array(record))),
                )
            })
            .collect();
        Self {
            id: request.page.id,
            page_record: php_array(&request.page.page_record),
            mount_point: services.page.mount_point.clone(),
            root_line,
            local_root_line,
            content_from_pid: request.page.content_from_pid,
        }
    }
}

impl Object for PageInformationObject {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Frontend\\Page\\PageInformation"
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "getid"
                | "getpagerecord"
                | "getmountpoint"
                | "getrootline"
                | "getlocalrootline"
                | "getcontentfrompid"
                | "getsystemplaterows"
                | "getoriginalshortcutpagerecord"
                | "getoriginalmountpointpagerecord"
                | "getpagelayout"
        )
    }

    fn call_method(&self, name: &str, _arguments: Vec<Value>) -> Result<Value, PhpError> {
        Ok(match name.to_ascii_lowercase().as_str() {
            "getid" => Value::Int(self.id),
            "getpagerecord" => Value::Array(self.page_record.clone()),
            "getmountpoint" => Value::from(self.mount_point.as_str()),
            "getrootline" => Value::Array(self.root_line.clone()),
            "getlocalrootline" => Value::Array(self.local_root_line.clone()),
            "getcontentfrompid" => Value::Int(self.content_from_pid),
            other => {
                return Err(PhpError::new(
                    typo3_fluid_typo3::UNSUPPORTED,
                    format!("PageInformation::{other}()"),
                ));
            }
        })
    }
}
