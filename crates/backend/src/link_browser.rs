//! The link browser: `LinkBrowserController` (`wizard_link`, `link_browser_encodetypolink`) for
//! link fields and `BrowseLinksController` of `rte_ckeditor` (`rteckeditor_wizard_browse_links`)
//! on top of `AbstractLinkBrowserController`, with the link handlers for pages, URLs, email
//! addresses, telephone numbers and records of EXT:backend and for files and folders of
//! EXT:filelist.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_authentication::Permission;
use typo3_backend_utility::php::trim_explode;
use typo3_backend_utility::record;
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_frontend::Response;
use typo3_html::link_service::{LinkService, UNKNOWN_LINK_HANDLER_EXCEPTION};
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::element_browser::{self, Browser, RecordListOptions, ResourceBrowser};
use crate::event::ModifyAllowedItemsEvent;
use crate::fal::{BackendFal, fal_error};
use crate::file_list::Resource;
use crate::form_engine::render::rich_text::{html_error, richtext_configuration};
use crate::page::page_renderer_error;
use crate::php::{htmlspecialchars, key_string, to_int, to_string};
use crate::shell::{Shell, json};
use crate::view::fluid_error;

const BROWSE_LINKS: &str = "LLL:EXT:backend/Resources/Private/Language/locallang_browse_links.xlf:";

/// The classes of the link handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Page,
    Url,
    Mail,
    Telephone,
    Record,
    File,
    Folder,
}

impl Kind {
    fn from_class(class: &str) -> Option<Self> {
        Some(match class.trim_start_matches('\\') {
            "TYPO3\\CMS\\Backend\\LinkHandler\\PageLinkHandler" => Self::Page,
            "TYPO3\\CMS\\Backend\\LinkHandler\\UrlLinkHandler" => Self::Url,
            "TYPO3\\CMS\\Backend\\LinkHandler\\MailLinkHandler" => Self::Mail,
            "TYPO3\\CMS\\Backend\\LinkHandler\\TelephoneLinkHandler" => Self::Telephone,
            "TYPO3\\CMS\\Backend\\LinkHandler\\RecordLinkHandler" => Self::Record,
            "TYPO3\\CMS\\Filelist\\LinkHandler\\FileLinkHandler" => Self::File,
            "TYPO3\\CMS\\Filelist\\LinkHandler\\FolderLinkHandler" => Self::Folder,
            _ => return None,
        })
    }

    /// `getLinkAttributes()`.
    fn link_attributes(self) -> &'static [&'static str] {
        match self {
            Self::Page | Self::Record => &["target", "title", "class", "params", "rel"],
            Self::Url => &["target", "title", "class", "rel"],
            Self::Mail => &["title", "class", "subject", "body", "cc", "bcc"],
            Self::Telephone => &["title", "class", "params"],
            Self::File | Self::Folder => &["target", "title", "class", "params", "rel", "download"],
        }
    }
}

struct Handler {
    identifier: String,
    kind: Kind,
    label: String,
    configuration: Array,
    display_before: Vec<String>,
    display_after: Vec<String>,
    scan_before: Vec<String>,
    scan_after: Vec<String>,
    add_params: Value,
    /// `$linkParts` of the handler responsible for the current link.
    link_parts: Array,
}

/// What `BrowseLinksController` adds.
#[derive(Default)]
struct RichText {
    editor_id: String,
    contents_language: String,
    /// `$thisConfig`: the configuration of the RTE preset.
    configuration: Array,
    /// `$buttonConfig`.
    button: Array,
    /// The options of the class selector of the displayed handler.
    class_options: Option<String>,
    default_link_target: String,
}

struct LinkBrowser<'s, 'h, 'a> {
    shell: &'h Shell<'s, 'a>,
    fal: &'h BackendFal<'h>,
    link_service: LinkService,
    rich_text: Option<RichText>,
    parameters: Array,
    handlers: Vec<Handler>,
    current_link_parts: Array,
    current: Option<usize>,
    displayed: Option<usize>,
    displayed_id: String,
    attribute_values: Array,
}

fn string_at(array: &Array, keys: &[&str]) -> String {
    array.at(keys).map(to_string).unwrap_or_default()
}

fn set_at(array: &Array, keys: &[&str]) -> bool {
    array.at(keys).is_some_and(|value| !value.is_null())
}

fn filled(array: &Array, keys: &[&str]) -> bool {
    array.at(keys).is_some_and(Value::to_bool)
}

fn array_at(array: &Array, keys: &[&str]) -> Array {
    match array.at(keys) {
        Some(Value::Array(array)) => array.clone(),
        _ => Array::new(),
    }
}

fn query_array(request: &BackendRequest, name: &str) -> Result<Array, Error> {
    match request.query.get(&Key::from(name)) {
        None | Some(Value::Null) => Ok(Array::new()),
        Some(Value::Array(array)) => Ok(array.clone()),
        Some(_) => Err(Error::exception(
            "TypeError",
            0,
            format!("The parameter {name} of the link browser is no array"),
        )),
    }
}

/// A list of allowed items (`array_intersect()`) or, where only the older option is set, of
/// removed ones (`array_diff()`).
fn restrict(items: &mut Vec<String>, options: &Array, allowed: &str, removed: &str) {
    if set_at(options, &[allowed]) {
        let list = trim_explode(",", &string_at(options, &[allowed]), true);
        items.retain(|item| list.contains(item));
    } else if set_at(options, &[removed]) {
        let list = trim_explode(",", &string_at(options, &[removed]), true);
        items.retain(|item| !list.contains(item));
    }
}

/// `DependencyOrderingService::orderByDependencies()` of handlers: their order.
fn order<'i>(
    items: impl Iterator<Item = (&'i str, &'i [String], &'i [String])>,
) -> Result<Vec<String>, Error> {
    let list = |identifiers: &[String]| -> Value {
        Value::Array(
            identifiers
                .iter()
                .map(|identifier| Value::from(identifier.as_str()))
                .collect(),
        )
    };
    let dependencies: Array = items
        .map(|(identifier, before, after)| {
            let relations: Array = [("before", list(before)), ("after", list(after))]
                .into_iter()
                .collect();
            (identifier, Value::Array(relations))
        })
        .collect();
    Ok(
        typo3_page_renderer::ordering::order_by_dependencies(&dependencies)
            .map_err(page_renderer_error)?
            .iter()
            .filter(|key| dependencies.contains_key(key))
            .map(key_string)
            .collect(),
    )
}

/// `LinkBrowserController::encodeTypoLink()`.
pub(crate) fn encode_typo_link(request: &BackendRequest) -> Result<Response, Error> {
    let mut parts: IndexMap<String, String> = request
        .query
        .iter()
        .map(|(key, value)| (key_string(key), to_string(value)))
        .collect();
    if let Some(parameters) = parts.shift_remove("params") {
        parts.insert("additionalParams".into(), parameters);
    }
    let link = typo3_fluid_typo3::link::encode_typolink(&parts);
    let body: Array = [("typoLink", Value::from(link))].into_iter().collect();
    Ok(crate::tree::json_response(&Value::Array(body)))
}

/// `LinkBrowserController::mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    handle(scope, request, false)
}

/// `BrowseLinksController::mainAction()`.
pub(crate) fn browse_links_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    handle(scope, request, true)
}

/// `AbstractLinkBrowserController::mainAction()`.
fn handle(
    scope: &Scope<'_>,
    request: &BackendRequest,
    is_rich_text: bool,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    {
        let mut renderer = shell.renderer.borrow_mut();
        crate::page::set_up_basic_page_renderer(
            scope,
            request,
            &mut renderer,
            shell.locale.name(),
        )?;
        for file in ["locallang_misc.xlf", "locallang_core.xlf"] {
            renderer.add_inline_language_label_file(
                &format!("EXT:core/Resources/Private/Language/{file}"),
                "",
                "",
            );
        }
    }
    let fal = crate::fal::fal(&shell)?;
    let mut browser = LinkBrowser {
        shell: &shell,
        fal: &fal,
        link_service: crate::data_handler::rte_environment(&shell)?.link_service,
        rich_text: None,
        parameters: query_array(request, "P")?,
        handlers: Vec::new(),
        current_link_parts: Array::new(),
        current: None,
        displayed: None,
        displayed_id: request
            .query
            .get(&Key::from("act"))
            .map(to_string)
            .unwrap_or_default(),
        attribute_values: query_array(request, "linkAttributes")?,
    };
    if is_rich_text {
        browser.init_rich_text()?;
    }
    browser.load_link_handlers()?;
    browser.init_current_url()?;
    browser.render()
}

impl LinkBrowser<'_, '_, '_> {
    fn sl(&self, label: &str) -> Result<String, Error> {
        self.shell.sl(label)
    }

    /// A label of `locallang_browse_links.xlf`, escaped.
    fn label(&self, name: &str) -> Result<String, Error> {
        Ok(htmlspecialchars(
            &self.sl(&format!("{BROWSE_LINKS}{name}"))?,
        ))
    }

    fn load_module(&self, module: &str) -> Result<(), Error> {
        self.shell
            .renderer
            .borrow_mut()
            .load_java_script_module(module)
            .map_err(page_renderer_error)
    }

    fn page_ts_config(&self, page_id: i64) -> Result<Rc<Array>, Error> {
        typo3_backend_utility::tsconfig::pages_ts_config(&self.shell.utility(), page_id)
    }

    /// `initVariables()` of `BrowseLinksController`.
    fn init_rich_text(&mut self) -> Result<(), Error> {
        let query = |name: &str| {
            self.shell
                .request
                .query
                .get(&Key::from(name))
                .map(to_string)
                .unwrap_or_default()
        };
        let name = self
            .parameters
            .at(&["richtextConfigurationName"])
            .filter(|name| name.to_bool())
            .cloned()
            .unwrap_or(Value::Null);
        let field: Array = [
            ("enableRichtext", Value::Bool(true)),
            ("richtextConfiguration", name),
        ]
        .into_iter()
        .collect();
        let configuration = richtext_configuration(
            self.shell,
            &string_at(&self.parameters, &["table"]),
            &string_at(&self.parameters, &["fieldName"]),
            self.parameters.at(&["pid"]).map_or(0, to_int),
            &string_at(&self.parameters, &["recordType"]),
            &field,
        )?;
        self.current_link_parts = array_at(&self.parameters, &["curUrl"]);
        self.rich_text = Some(RichText {
            editor_id: query("editorId"),
            contents_language: query("contentsLanguage"),
            button: array_at(&configuration, &["buttons", "link"]),
            configuration,
            ..Default::default()
        });
        Ok(())
    }

    /// `getCurrentPageId()`.
    fn current_page_id(&self) -> Result<i64, Error> {
        let pid = self
            .parameters
            .at(&["pid"])
            .filter(|pid| !pid.is_null())
            .map(to_int);
        if self.rich_text.is_some() {
            return Ok(pid.unwrap_or(0));
        }
        let utility = self.shell.utility();
        let page_id = match pid {
            Some(pid) => pid,
            None => {
                let item_name = string_at(&self.parameters, &["itemName"]);
                let record = item_name
                    .split_once("data[")
                    .and_then(|(_, rest)| rest.split_once("]["))
                    .and_then(|(table, rest)| Some((table, rest.split_once(']')?.0)))
                    .map(|(table, uid)| {
                        record::get_record(&utility, table, &Value::from(uid), "*", "", true)
                    })
                    .transpose()?
                    .flatten();
                record
                    .and_then(|record| record.get(&Key::from("pid")).map(to_int))
                    .unwrap_or(0)
            }
        };
        // getRealPageId()
        let table = string_at(&self.parameters, &["table"]);
        if table == "pages" {
            return Ok(self.parameters.at(&["uid"]).map_or(0, to_int));
        }
        if page_id >= 0 {
            return Ok(page_id);
        }
        let reference =
            record::get_record(&utility, &table, &Value::Int(-page_id), "pid", "", true)?;
        Ok(reference
            .and_then(|record| record.get(&Key::from("pid")).map(to_int))
            .filter(|pid| *pid >= 0)
            .unwrap_or(0))
    }

    /// `getConfiguration()`.
    fn configuration(&self) -> Result<Array, Error> {
        match &self.rich_text {
            Some(rich_text) => Ok(rich_text.button.clone()),
            None => Ok(array_at(
                &*self.page_ts_config(self.current_page_id()?)?,
                &["TCEMAIN.", "linkHandler.", "page.", "configuration."],
            )),
        }
    }

    /// `getUrlParameters()`.
    fn url_parameters(&self, act: Option<&str>) -> Array {
        let mut parameters = Array::new();
        parameters.insert("act", act.unwrap_or(&self.displayed_id));
        parameters.insert("P", self.parameters.clone());
        if let Some(rich_text) = &self.rich_text {
            parameters.insert("editorId", rich_text.editor_id.as_str());
            parameters.insert("contentsLanguage", rich_text.contents_language.as_str());
        }
        parameters
    }

    /// `loadLinkHandlers()`.
    fn load_link_handlers(&mut self) -> Result<(), Error> {
        let ts_config = self.page_ts_config(self.current_page_id()?)?;
        let configurations = array_at(&ts_config, &["TCEMAIN.", "linkHandler."]);
        if configurations.is_empty() {
            return Err(Error::exception(
                "UnexpectedValueException",
                1442787911,
                "No link handlers are configured. Check page TSconfig TCEMAIN.linkHandler.",
            ));
        }
        for (key, configuration) in configurations.iter() {
            let identifier = key_string(key).trim_end_matches('.').to_string();
            if identifier == "properties" {
                continue;
            }
            let configuration = match configuration {
                Value::Array(configuration) => configuration.clone(),
                _ => Array::new(),
            };
            let class = string_at(&configuration, &["handler"]);
            if class.is_empty() || class == "0" {
                return Err(Error::exception(
                    "UnexpectedValueException",
                    1494579849,
                    format!(
                        "Missing handler for link handler \"{identifier}\", check page TSconfig TCEMAIN.linkHandler.{identifier}.handler"
                    ),
                ));
            }
            let kind = Kind::from_class(&class)
                .ok_or_else(|| Error::unsupported(format!("link handler {class}")))?;
            let handler_configuration = array_at(&configuration, &["configuration."]);
            if kind == Kind::Record && !filled(&handler_configuration, &["table"]) {
                return Err(Error::exception(
                    "LogicException",
                    1657960610,
                    format!(
                        "Page TSconfig TCEMAIN.linkHandler.{identifier}.configuration.table is mandatory and must be set to a table name."
                    ),
                ));
            }
            let mut label = String::new();
            if filled(&configuration, &["label"]) {
                label = self.sl(&string_at(&configuration, &["label"]))?;
            }
            if label.is_empty() || label == "0" {
                label = self.sl(
                    "LLL:EXT:backend/Resources/Private/Language/locallang.xlf:error.linkHandlerTitleMissing",
                )?;
            }
            let list = |name: &str| {
                if set_at(&configuration, &[name]) {
                    trim_explode(",", &string_at(&configuration, &[name]), false)
                } else {
                    Vec::new()
                }
            };
            self.handlers.push(Handler {
                display_before: list("displayBefore"),
                display_after: list("displayAfter"),
                scan_before: list("scanBefore"),
                scan_after: list("scanAfter"),
                add_params: configuration
                    .get(&Key::from("addParams"))
                    .cloned()
                    .unwrap_or_else(|| Value::from("")),
                identifier,
                kind,
                label,
                configuration: handler_configuration,
                link_parts: Array::new(),
            });
        }
        Ok(())
    }

    /// `initCurrentUrl()`: the parts of the current link and the handler responsible for it.
    fn init_current_url(&mut self) -> Result<(), Error> {
        if self.rich_text.is_none() {
            let current = string_at(&self.parameters, &["currentValue"]);
            let mut parts: Array = typo3_fluid_typo3::link::decode_typolink(&current)
                .into_iter()
                .map(|(name, value)| (name, Value::from(value)))
                .collect();
            let parameters = parts.remove(&Key::from("additionalParams"));
            parts.insert("params", parameters.unwrap_or(Value::Null));
            self.current_link_parts = parts;
        }
        if self.current_link_parts.is_empty() {
            return Ok(());
        }
        if filled(&self.current_link_parts, &["url"]) {
            let url = string_at(&self.current_link_parts, &["url"]);
            match self.link_service.resolve(url.as_bytes()) {
                Ok(mut data) => {
                    let kind = data.remove(&Key::from("type")).unwrap_or(Value::Null);
                    if self.rich_text.is_some() && filled(&data, &["parameters"]) {
                        let parameters = format!("&{}", string_at(&data, &["parameters"]));
                        self.current_link_parts.insert("params", parameters);
                    }
                    self.current_link_parts.insert("type", kind);
                    self.current_link_parts.insert("url", data);
                }
                Err(typo3_html::Error::Exception { class, message, .. })
                    if class == UNKNOWN_LINK_HANDLER_EXCEPTION =>
                {
                    self.shell.flash_messages.enqueue(
                        crate::data_handler::FLASH_MESSAGES,
                        FlashMessage {
                            message,
                            title: String::new(),
                            severity: Severity::Error,
                            store_in_session: false,
                        },
                    );
                }
                Err(error) => return Err(html_error(error)),
            }
        }
        let scan = order(self.handlers.iter().map(|handler| {
            (
                handler.identifier.as_str(),
                handler.scan_before.as_slice(),
                handler.scan_after.as_slice(),
            )
        }))?;
        for identifier in scan {
            let index = self
                .handlers
                .iter()
                .position(|handler| handler.identifier == identifier)
                .expect("handler");
            if let Some(parts) = self.link_parts_of(&self.handlers[index])? {
                self.handlers[index].link_parts = parts;
                self.current = Some(index);
                break;
            }
        }
        if self.current.is_none() {
            self.current_link_parts = Array::new();
        }
        for (name, part) in self.current_link_parts.iter() {
            if *name != Key::from("url") {
                self.attribute_values.insert(name.clone(), part.clone());
            }
        }
        Ok(())
    }

    /// `canHandleLink()`: the link parts the handler keeps when it is responsible.
    fn link_parts_of(&self, handler: &Handler) -> Result<Option<Array>, Error> {
        let mut parts = self.current_link_parts.clone();
        let Some(Value::Array(url)) = parts.get(&Key::from("url")) else {
            return Ok(None);
        };
        let mut url = url.clone();
        let utility = self.shell.utility();
        match handler.kind {
            Kind::Page => {
                if url.at(&["pageuid"]).map(to_string).as_deref() == Some("current") {
                    let page_id = self.parameters.at(&["pid"]).map_or(0, to_int);
                    if page_id > 0 {
                        url.insert("pageuid", page_id);
                    }
                }
                let page_id = url.at(&["pageuid"]).map_or(0, to_int);
                if page_id <= 0
                    || record::get_record_wsol(&utility, "pages", page_id, "*")?.is_none()
                {
                    return Ok(None);
                }
                parts.insert("url", url);
            }
            Kind::Url => {
                if !set_at(&url, &["url"]) {
                    return Ok(None);
                }
                parts.insert("url", url.at(&["url"]).cloned().expect("url"));
            }
            Kind::Mail if !set_at(&url, &["email"]) => return Ok(None),
            Kind::Telephone if !set_at(&url, &["telephone"]) => return Ok(None),
            Kind::File if !set_at(&url, &["file"]) => return Ok(None),
            Kind::Folder if !set_at(&url, &["folder"]) => return Ok(None),
            Kind::Mail | Kind::Telephone | Kind::File | Kind::Folder => {}
            Kind::Record => {
                if !set_at(&url, &["identifier"])
                    || string_at(&url, &["identifier"]) != handler.identifier
                {
                    return Ok(None);
                }
                let table = string_at(&handler.configuration, &["table"]);
                let uid = url.at(&["uid"]).cloned().unwrap_or(Value::Null);
                match record::get_record(&utility, &table, &uid, "*", "", true)? {
                    None => {
                        let title = self.sl(&format!("{BROWSE_LINKS}recordNotFound"))?;
                        parts.insert("title", title);
                    }
                    Some(record) => {
                        parts.insert("pid", record.get(&Key::from("pid")).map_or(0, to_int));
                        if !filled(&parts, &["title"]) {
                            let title =
                                record::get_record_title(&utility, &table, &record, false, true)?;
                            parts.insert("title", title);
                        }
                    }
                }
                let schema = utility.schema(&table).ok_or_else(|| {
                    Error::exception(
                        "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
                        1661540376,
                        format!("No TCA schema exists for the name \"{table}\"."),
                    )
                })?;
                parts.insert("tableName", self.sl(&schema.title())?);
                url.insert(
                    "type",
                    parts
                        .get(&Key::from("type"))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                parts.insert("url", url);
            }
        }
        Ok(Some(parts))
    }

    /// The file or folder of the current link as the resource handlers get it from FAL.
    fn linked_resource(&self, handler: &Handler) -> Result<Option<Resource>, Error> {
        let fal = &self.fal.fal;
        match handler.kind {
            Kind::File => {
                let file = array_at(&handler.link_parts, &["url", "file"]);
                if file.is_empty() {
                    return Ok(None);
                }
                let uid = file.at(&["uid"]).map_or(0, to_int);
                if uid <= 0 {
                    return Err(Error::unsupported("links to files that are not indexed"));
                }
                Ok(Some(Resource::File(
                    typo3_resource::factory::get_file_object(fal, uid, None).map_err(fal_error)?,
                )))
            }
            Kind::Folder => {
                let folder = array_at(&handler.link_parts, &["url", "folder"]);
                if folder.is_empty() {
                    return Ok(None);
                }
                let identifier = format!(
                    "{}:{}",
                    string_at(&folder, &["storage"]),
                    string_at(&folder, &["identifier"])
                );
                Ok(Some(Resource::Folder(
                    typo3_resource::factory::get_folder_object_from_combined_identifier(
                        fal,
                        &identifier,
                    )
                    .map_err(fal_error)?,
                )))
            }
            _ => Ok(None),
        }
    }

    /// The linked resource when the user may see it: readable and not in the fallback storage.
    fn readable_resource(&self, handler: &Handler) -> Result<Option<Resource>, Error> {
        let Some(resource) = self.linked_resource(handler)? else {
            return Ok(None);
        };
        let readable = resource.check_action_permission(&self.fal.fal, "read")?
            && resource.storage().uid() != 0;
        Ok(readable.then_some(resource))
    }

    /// `formatCurrentUrl()`.
    fn format_current_url(&self, handler: &Handler) -> Result<String, Error> {
        let parts = &handler.link_parts;
        Ok(match handler.kind {
            Kind::Page => {
                let utility = self.shell.utility();
                let page_id = parts.at(&["url", "pageuid"]).map_or(0, to_int);
                let mut info = format!("ID: {page_id}");
                if filled(parts, &["url", "fragment"]) {
                    info.push_str(&format!(", #{}", string_at(parts, &["url", "fragment"])));
                }
                let label = self.sl(&format!("{BROWSE_LINKS}page"))?;
                let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
                match record::read_page_access(&utility, page_id, &clause)? {
                    None => format!("{label} {info}"),
                    Some(page) => {
                        let title = string_at(&page, &["title"]);
                        let title = if title.is_empty() || title == "0" {
                            String::new()
                        } else {
                            format!(" '{}'", record::crop_to_title_length(&utility, &title, 0))
                        };
                        format!("{label}{title} ({info})")
                    }
                }
            }
            Kind::Url => string_at(parts, &["url"]),
            Kind::Mail => string_at(parts, &["url", "email"]),
            Kind::Telephone => string_at(parts, &["url", "telephone"]),
            Kind::Record => format!(
                "{}: {} [uid: {}]",
                string_at(parts, &["tableName"]),
                string_at(parts, &["title"]),
                parts.at(&["url", "uid"]).map_or(0, to_int)
            ),
            Kind::File | Kind::Folder => match self.readable_resource(handler)? {
                Some(Resource::File(file)) => file.name(),
                Some(Resource::Folder(folder)) => folder.name().to_string(),
                None => String::new(),
            },
        })
    }

    /// `buildMenuArray()`: the tabs; determines the displayed handler.
    fn build_menu(&mut self) -> Result<Array, Error> {
        let allowed = self.allowed_items()?;
        if !allowed.contains(&self.displayed_id) {
            self.displayed_id = String::new();
        }
        let mut items: Vec<(usize, bool, String)> = Vec::new();
        for (index, handler) in self.handlers.iter().enumerate() {
            if !allowed.contains(&handler.identifier) {
                continue;
            }
            let is_active = self.displayed_id == handler.identifier
                || (self.displayed_id.is_empty() && self.current == Some(index));
            if is_active {
                self.displayed = Some(index);
                self.displayed_id = handler.identifier.clone();
            }
            let url = self.shell.uri(
                &element_browser::request_route(self.shell),
                &self.url_parameters(Some(&handler.identifier)),
            )?;
            items.push((index, is_active, url));
        }
        let ordered = order(items.iter().map(|(index, ..)| {
            let handler = &self.handlers[*index];
            (
                handler.identifier.as_str(),
                handler.display_before.as_slice(),
                handler.display_after.as_slice(),
            )
        }))?;
        if self.displayed.is_none() {
            self.current_link_parts = Array::new();
            self.current = None;
            self.displayed_id = ordered.first().cloned().unwrap_or_default();
            let displayed = self
                .handlers
                .iter()
                .position(|handler| handler.identifier == self.displayed_id)
                .ok_or_else(|| Error::engine("a link browser without allowed link handlers"))?;
            self.displayed = Some(displayed);
        }
        let mut menu = Array::new();
        for identifier in ordered {
            let (index, is_active, url) = items
                .iter()
                .find(|(index, ..)| self.handlers[*index].identifier == identifier)
                .expect("menu item");
            let handler = &self.handlers[*index];
            let item: Array = [
                (
                    "isActive",
                    Value::Bool(*is_active || self.displayed == Some(*index)),
                ),
                ("label", Value::from(handler.label.as_str())),
                ("url", Value::from(url.as_str())),
                ("addParams", handler.add_params.clone()),
            ]
            .into_iter()
            .collect();
            menu.insert(identifier.as_str(), item);
        }
        Ok(menu)
    }

    /// `getAllowedItems()`.
    fn allowed_items(&self) -> Result<Vec<String>, Error> {
        let mut items: Vec<String> = self
            .handlers
            .iter()
            .map(|handler| handler.identifier.clone())
            .collect();
        let events = &self.shell.scope.instance.events;
        let event = events.dispatch(|| ModifyAllowedItemsEvent {
            allowed_items: items.clone(),
            current_link_parts: self.current_link_parts.clone(),
        })?;
        if let Some(event) = event {
            items = event.allowed_items;
        }
        let options = array_at(&self.parameters, &["params"]);
        restrict(&mut items, &options, "allowedTypes", "blindLinkOptions");
        if let Some(rich_text) = &self.rich_text {
            restrict(
                &mut items,
                &rich_text.configuration,
                "allowedTypes",
                "blindLinkOptions",
            );
            let removed = string_at(&rich_text.button, &["options", "removeItems"]);
            let removed = trim_explode(",", &removed, true);
            items.retain(|item| !removed.contains(item));
        }
        Ok(items)
    }

    /// `initLinkAttributeDefaults()`.
    fn init_link_attribute_defaults(&mut self) -> Result<(), Error> {
        if !self.current_link_parts.is_empty() {
            return Ok(());
        }
        let page_id = self.parameters.at(&["pid"]).map_or(0, to_int);
        let ts_config = self.page_ts_config(page_id)?;
        let handlers = array_at(&ts_config, &["TCEMAIN.", "linkHandler."]);
        for (attribute, property) in [("target", "target."), ("class", "cssClass.")] {
            let default = [format!("{}.", self.displayed_id), "properties.".to_string()]
                .iter()
                .find_map(|section| {
                    handlers
                        .at(&[section, property, "default"])
                        .filter(|value| !value.is_null())
                        .cloned()
                });
            if let Some(default) = default.filter(Value::to_bool)
                && !filled(&self.attribute_values, &[attribute])
            {
                self.attribute_values.insert(attribute, default);
            }
        }
        Ok(())
    }

    fn attribute(&self, name: &str) -> String {
        htmlspecialchars(&string_at(&self.attribute_values, &[name]))
    }

    /// `getLinkAttributeFieldDefinitions()` and `modifyLinkAttributes()` of the page handler.
    fn attribute_definition(&self, attribute: &str) -> Result<String, Error> {
        if let Some(rich_text) = &self.rich_text {
            match attribute {
                "class" => return self.rich_text_class_field(rich_text),
                "target" => return self.rich_text_target_field(rich_text),
                "rel" => return self.rich_text_rel_field(rich_text),
                "params" if !filled(&rich_text.button, &["queryParametersSelector", "enabled"]) => {
                    return Ok(String::new());
                }
                _ => {}
            }
        }
        Ok(match attribute {
            "target" => format!(
                "
            <!-- Selecting target for link: -->
            <div class=\"element-browser-form-group\">
                <label for=\"ltarget\" class=\"form-label\">
                    {}
                </label>
                <typo3-backend-combobox>
                     <input id=\"ltarget\" type=\"text\" name=\"ltarget\" class=\"form-control\" value=\"{}\" />
                    <typo3-backend-combobox-choice value=\"_top\" icon=\"actions-window\">{}</typo3-backend-combobox-choice>
                    <typo3-backend-combobox-choice value=\"_blank\" icon=\"actions-window-open\">{}</typo3-backend-combobox-choice>
                </typo3-backend-combobox>
            </div>",
                self.label("target")?,
                self.attribute("target"),
                self.sl(&format!("{BROWSE_LINKS}top"))?,
                self.sl(&format!("{BROWSE_LINKS}newWindow"))?
            ),
            "title" => format!(
                "
            <!-- Selecting title for link: -->
            <div class=\"element-browser-form-group\">
                <label for=\"ltitle\" class=\"form-label\">{}</label>
                <input id=\"ltitle\" type=\"text\" name=\"ltitle\" class=\"form-control\"
                    value=\"{}\" />
            </div>",
                self.label("title")?,
                self.attribute("title")
            ),
            "class" => format!(
                "
            <!-- Selecting class for link: -->
            <div class=\"element-browser-form-group\">
                <label for=\"lclass\" class=\"form-label\">
                    {}
                </label>
                <input id=\"lclass\" type=\"text\" name=\"lclass\" class=\"form-control\"
                    value=\"{}\" />
            </div>",
                self.label("class")?,
                self.attribute("class")
            ),
            "params" => format!(
                "
            <!-- Selecting params for link: -->
            <div class=\"element-browser-form-group\">
                <label for=\"lparams\" class=\"form-label\">{}</label>
                <input id=\"lparams\" type=\"text\" name=\"lparams\" class=\"form-control\"
                    value=\"{}\" />
            </div>",
                self.label("params")?,
                self.attribute("params")
            ),
            "rel" => format!(
                "
            <!-- Selecting rel for link: -->
            <div class=\"element-browser-form-group\">
                <label for=\"lrel\" class=\"form-label\">{}</label>
                <input id=\"lrel\" type=\"text\" name=\"lrel\" class=\"form-control\"
                    value=\"{}\" />
            </div>",
                self.label("linkRelationship")?,
                self.attribute("rel")
            ),
            "download" => format!(
                "
            <!-- Selecting download for link: -->
            <div class=\"element-browser-form-group\">
                <typo3-backend-link-browser-download
                    value=\"{}\"
                    label-download=\"{}\"
                    label-filename=\"{}\"
                ></typo3-backend-link-browser-download>
            </div>",
                self.attribute("download"),
                self.label("download")?,
                self.label("download.customFilename")?
            ),
            "pageIdSelector" => format!(
                "
				<form><div class=\"row mt-3\">
					<label class=\"col-3 col-form-label\">
						{}
						</label>
					<div class=\"col-2\">
						<input type=\"number\" size=\"6\" name=\"luid\" id=\"luid\" class=\"form-control\" />
					</div>
					<div class=\"col-7\">
						<input class=\"btn btn-default t3js-pageLink\" type=\"submit\" value=\"{}\" />
					</div>
				</div></form>",
                self.label("page_id")?,
                self.label("setLink")?
            ),
            _ => String::new(),
        })
    }

    /// `getClassField()`.
    fn rich_text_class_field(&self, rich_text: &RichText) -> Result<String, Error> {
        let Some(options) = &rich_text.class_options else {
            return Ok(String::new());
        };
        Ok(format!(
            "
            <div class=\"element-browser-form-group\">
                <label for=\"lclass\" class=\"form-label\">
                    {}
                </label>
                <select id=\"lclass\" name=\"lclass\" class=\"t3js-class-selector form-select\">
                    {options}
                </select>
            </div>
        ",
            self.label("class")?
        ))
    }

    /// `getTargetField()`.
    fn rich_text_target_field(&self, rich_text: &RichText) -> Result<String, Error> {
        if filled(&rich_text.button, &["targetSelector", "disabled"]) {
            return Ok(String::new());
        }
        let mut target = string_at(&self.attribute_values, &["target"]);
        if target.is_empty() && self.current_link_parts.is_empty() {
            target = rich_text.default_link_target.clone();
        }
        Ok(format!(
            "
            <div class=\"element-browser-form-group\">
                <label for=\"ltarget\" class=\"form-label\">
                    {}
                </label>
                <typo3-backend-combobox>
                    <input id=\"ltarget\" type=\"text\" name=\"ltarget\" class=\"form-control\" value=\"{}\" />
                    <typo3-backend-combobox-choice value=\"_top\" icon=\"actions-window\">{}</typo3-backend-combobox-choice>
                    <typo3-backend-combobox-choice value=\"_blank\" icon=\"actions-window-open\">{}</typo3-backend-combobox-choice>
                </typo3-backend-combobox>
            </div>",
            self.label("target")?,
            htmlspecialchars(&target),
            self.sl(&format!("{BROWSE_LINKS}top"))?,
            self.sl(&format!("{BROWSE_LINKS}newWindow"))?
        ))
    }

    /// `getRelField()`.
    fn rich_text_rel_field(&self, rich_text: &RichText) -> Result<String, Error> {
        if !filled(&rich_text.button, &["relAttribute", "enabled"]) {
            return Ok(String::new());
        }
        let current = if self.displayed == self.current && !self.current_link_parts.is_empty() {
            self.attribute("rel")
        } else {
            String::new()
        };
        Ok(format!(
            "
            <div class=\"element-browser-form-group\">
                <label for=\"lrel\" class=\"form-label\">{}</label>
                <input type=\"text\" name=\"lrel\" class=\"form-control\" value=\"{current}\" />
            </div>
            ",
            self.label("linkRelationship")?
        ))
    }

    /// `BrowseLinksController::renderLinkAttributeFields()`: the options of the class selector
    /// and the default target.
    fn prepare_class_options(
        &self,
        rich_text: &RichText,
    ) -> Result<(Option<String>, String), Error> {
        let configuration = &rich_text.configuration;
        let button = &rich_text.button;
        let displayed = self.displayed_id.as_str();
        let mut options: Option<String> = None;
        let mut class_default: Option<String> = None;
        let mut target_default = String::new();
        if filled(button, &["properties", "class", "allowedClasses"]) {
            let allowed: Vec<String> = match button.at(&["properties", "class", "allowedClasses"]) {
                Some(Value::Array(classes)) => classes.values().map(to_string).collect(),
                classes => trim_explode(",", &classes.map(to_string).unwrap_or_default(), true),
            };
            // the classes of `classesAnchor`: all, and those of the displayed handler
            let mut all: Vec<String> = Vec::new();
            let mut of_displayed: Vec<String> = Vec::new();
            for anchor in array_at(configuration, &["classesAnchor"]).values() {
                let Value::Array(anchor) = anchor else {
                    continue;
                };
                let class = string_at(anchor, &["class"]);
                if !set_at(anchor, &["class"]) || !allowed.contains(&class) {
                    continue;
                }
                all.push(class.clone());
                if string_at(anchor, &["type"]) != displayed {
                    continue;
                }
                of_displayed.push(class.clone());
                if string_at(button, &[displayed, "properties", "class", "default"]) == class {
                    if set_at(anchor, &["target"]) {
                        target_default = string_at(anchor, &["target"]).trim().to_string();
                    }
                    class_default = Some(class);
                }
            }
            let link_class = string_at(&self.attribute_values, &["class"]);
            if !link_class.is_empty()
                && (!allowed.contains(&link_class)
                    || (!of_displayed.is_empty()
                        && all.contains(&link_class)
                        && !of_displayed.contains(&link_class)))
            {
                let label = crate::form_engine::sprintf(
                    &format!(
                        "[ {} ]",
                        self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.noMatchingValue")?
                    ),
                    &[Value::from(link_class.as_str())],
                );
                options.get_or_insert_default().push_str(&format!(
                    "<option selected=\"selected\" value=\"{}\">{}</option>",
                    htmlspecialchars(&link_class),
                    htmlspecialchars(&label)
                ));
            }
            for class in &allowed {
                if all.contains(class) && !of_displayed.contains(class) {
                    continue;
                }
                let selected = if link_class == *class || class_default.as_ref() == Some(class) {
                    "selected=\"selected\""
                } else {
                    ""
                };
                let label = if filled(configuration, &["classes", class, "name"]) {
                    self.sl(string_at(configuration, &["classes", class, "name"]).trim())?
                        .replace("\\'", "'")
                        .replace('"', "\\\"")
                } else {
                    class.clone()
                };
                let style = if filled(configuration, &["classes", class, "value"]) {
                    format!(
                        " style=\"{}\"",
                        htmlspecialchars(&string_at(configuration, &["classes", class, "value"]))
                    )
                } else {
                    String::new()
                };
                options.get_or_insert_default().push_str(&format!(
                    "<option {selected} value=\"{}\"{style}>{}</option>",
                    htmlspecialchars(class),
                    htmlspecialchars(&label)
                ));
            }
            if let Some(options) = &mut options
                && !filled(button, &["properties", "class", "required"])
                && !filled(button, &[displayed, "properties", "class", "required"])
            {
                let selected =
                    if (link_class.is_empty() || link_class == "0") && class_default.is_none() {
                        "selected=\"selected\""
                    } else {
                        ""
                    };
                options.insert_str(0, &format!("<option {selected} value=\"\"></option>"));
            }
        }
        if class_default.is_none() || target_default.is_empty() || target_default == "0" {
            target_default = [
                vec![displayed, "properties", "target", "default"],
                vec!["properties", "target", "default"],
            ]
            .iter()
            .find(|keys| set_at(button, keys))
            .map(|keys| string_at(button, keys))
            .unwrap_or_default();
        }
        Ok((options, target_default))
    }

    /// `renderLinkAttributeFields()`: the names of the attributes.
    fn render_link_attribute_fields(&self, variables: &mut Array) -> Result<Vec<String>, Error> {
        let displayed = &self.handlers[self.displayed.expect("displayed link handler")];
        let mut fields: Vec<String> = displayed
            .kind
            .link_attributes()
            .iter()
            .map(|attribute| attribute.to_string())
            .collect();
        if displayed.kind == Kind::Page {
            let configuration = self.configuration()?;
            if filled(&configuration, &["pageIdSelector", "enabled"])
                || filled(&configuration, &["pageIdSelector.", "enabled"])
            {
                fields.push("pageIdSelector".into());
            }
        }
        let options = array_at(&self.parameters, &["params"]);
        restrict(&mut fields, &options, "allowedOptions", "blindLinkFields");
        if let Some(rich_text) = &self.rich_text {
            restrict(
                &mut fields,
                &rich_text.configuration,
                "allowedOptions",
                "blindLinkFields",
            );
        }
        let mut markup = String::new();
        for attribute in &fields {
            markup.push_str(&self.attribute_definition(attribute)?);
        }
        variables.insert("linkAttributes", markup);
        variables.insert(
            "allowedLinkAttributes",
            fields
                .iter()
                .map(|field| (field.as_str(), Value::from(field.as_str())))
                .collect::<Array>(),
        );
        let is_update_supported = match displayed.kind {
            Kind::Page | Kind::Record => true,
            Kind::Url | Kind::Mail | Kind::Telephone => false,
            Kind::File | Kind::Folder => {
                self.displayed == self.current && self.readable_resource(displayed)?.is_some()
            }
        };
        if !self.current_link_parts.is_empty()
            && self.displayed == self.current
            && is_update_supported
        {
            variables.insert("showUpdateParametersButton", true);
        }
        Ok(fields)
    }

    /// The part of `mainAction()` from the menu on.
    fn render(mut self) -> Result<Response, Error> {
        let shell = self.shell;
        let mut variables = Array::new();
        variables.insert("menuItems", self.build_menu()?);
        self.init_link_attribute_defaults()?;
        if let Some(mut rich_text) = self.rich_text.take() {
            (rich_text.class_options, rich_text.default_link_target) =
                self.prepare_class_options(&rich_text)?;
            self.rich_text = Some(rich_text);
        }
        let displayed = self.displayed.expect("displayed link handler");
        let kind = self.handlers[displayed].kind;
        let packages: &[String] = match kind {
            Kind::File | Kind::Folder => &[
                "typo3/cms-backend".to_string(),
                "typo3/cms-filelist".to_string(),
            ],
            _ => &["typo3/cms-backend".to_string()],
        };
        let view = crate::view::create_backend_view_keeping_icons(
            shell,
            shell.renderer.clone(),
            packages,
        )?;
        let resources = match kind {
            Kind::File | Kind::Folder => {
                Some(self.init_resource_browser(&self.handlers[displayed])?)
            }
            _ => None,
        };
        let attribute_fields = self.render_link_attribute_fields(&mut variables)?;
        if let Some(current) = self.current.filter(|_| !self.current_link_parts.is_empty()) {
            if self.rich_text.is_some() {
                variables.insert("removeCurrentLink", true);
            }
            variables.insert(
                "currentLink",
                self.format_current_url(&self.handlers[current])?,
            );
        }
        variables.insert(
            "initialNavigationWidth",
            element_browser::navigation_width(shell),
        );
        let content_only = shell
            .request
            .query
            .get(&Key::from("contentOnly"))
            .is_some_and(Value::to_bool);
        variables.insert("contentOnly", content_only);
        let handler = &self.handlers[displayed];
        let template = match kind {
            Kind::Page => self.render_page(handler, &mut variables)?,
            Kind::Url => {
                self.load_module("@typo3/backend/url-link-handler.js")?;
                variables.insert("url", string_at(&handler.link_parts, &["url"]));
                "LinkBrowser/Url"
            }
            Kind::Mail => {
                self.load_module("@typo3/backend/mail-link-handler.js")?;
                for (name, value) in array_at(&handler.link_parts, &["url"]).iter() {
                    let value = typo3_php::url::rawurldecode(to_string(value).as_bytes());
                    variables.insert(name.clone(), Value::String(value));
                }
                "LinkBrowser/Mail"
            }
            Kind::Telephone => {
                self.load_module("@typo3/backend/telephone-link-handler.js")?;
                variables.insert(
                    "telephone",
                    string_at(&handler.link_parts, &["url", "telephone"]),
                );
                "LinkBrowser/Telephone"
            }
            Kind::Record => self.render_records(handler, &mut variables)?,
            Kind::File | Kind::Folder => {
                crate::view_helpers::icon_for_resource::register(
                    view.rendering_context().view_helper_resolver().registry(),
                );
                let resources = resources.expect("resource browser");
                self.render_resources(handler, &resources, &mut variables)?
            }
        };
        let content =
            element_browser::render_template(shell, &view, template, &variables, !content_only)?;
        let instruction = match &self.rich_text {
            Some(rich_text) => {
                let mut instruction = JavaScriptModuleInstruction::create(
                    "@typo3/rte-ckeditor/rte-link-browser.js",
                    None,
                );
                instruction.invoke(
                    Some("initialize"),
                    vec![Value::from(rich_text.editor_id.as_str())],
                );
                instruction
            }
            None => {
                let mut instruction = JavaScriptModuleInstruction::create(
                    "@typo3/backend/form-engine-link-browser-adapter.js",
                    None,
                );
                // initDocumentTemplate() resets functions without a valid hash
                let functions = self.field_change_functions();
                self.parameters.insert("fieldChangeFunc", functions.clone());
                instruction.invoke(Some("setOnFieldChangeItems"), vec![functions]);
                instruction
            }
        };
        {
            let mut renderer = shell.renderer.borrow_mut();
            renderer
                .add_java_script_module_instruction(instruction)
                .map_err(page_renderer_error)?;
            renderer.set_title(&shell.sl(&format!("{BROWSE_LINKS}linkBrowser"))?);
        }
        let handler = &self.handlers[displayed];
        element_browser::respond(
            shell,
            &self.body_attributes(handler, &attribute_fields)?,
            &content,
            content_only,
        )
    }

    /// The field change functions of the parameters when their hash is valid
    /// (`areFieldChangeFunctionsValid()`), else none.
    fn field_change_functions(&self) -> Value {
        let (Some(Value::Array(functions)), Some(hash)) = (
            self.parameters.at(&["fieldChangeFunc"]),
            self.parameters
                .at(&["fieldChangeFuncHash"])
                .filter(|hash| !hash.is_null()),
        ) else {
            return Value::Array(Array::new());
        };
        let hash = to_string(hash);
        let is_valid = |functions: &Array| {
            let serialized = typo3_php::serialize::serialize(&Value::Array(functions.clone()));
            self.shell.scope.backend.hash.hmac(
                &String::from_utf8_lossy(&serialized),
                "backend-link-browser",
                typo3_authentication::security::HashAlgo::Sha1,
            ) == hash
        };
        // JavaScript renames the elements of flex form sections in the functions
        let item_name = string_at(&self.parameters, &["itemName"]);
        let is_valid_section = || {
            typo3_php::pcre::preg_match(
                br"#\[el\]\[(([^]-]+-[^]-]+-)(idx\d+-)([^]]+))\]#i",
                item_name.as_bytes(),
            )
            .ok()
            .flatten()
            .is_some_and(|matches| {
                let group = |index: usize| {
                    matches
                        .get(index)
                        .map(|group| String::from_utf8_lossy(group).into_owned())
                        .unwrap_or_default()
                };
                is_valid(&replace_recursively(
                    &group(1),
                    &format!("{}{}", group(2), group(4)),
                    functions,
                ))
            })
        };
        if is_valid(functions) || is_valid_section() {
            Value::Array(functions.clone())
        } else {
            Value::Array(Array::new())
        }
    }

    /// `getBodyTagAttributes()`.
    fn body_attributes(&self, handler: &Handler, fields: &[String]) -> Result<String, Error> {
        let mut attributes: Vec<(&str, String)> = Vec::new();
        let parts = &handler.link_parts;
        let link = |parameters: Array| -> Result<String, Error> {
            let link = self
                .link_service
                .as_string(&parameters)
                .map_err(html_error)?;
            Ok(String::from_utf8_lossy(&link).into_owned())
        };
        let current_link = "data-linkbrowser-current-link";
        match handler.kind {
            Kind::Page if filled(parts, &["url", "pageuid"]) => {
                attributes.push((
                    current_link,
                    link(page_link(
                        parts.at(&["url", "pageuid"]).map_or(0, to_int),
                        &string_at(parts, &["url", "fragment"]),
                    ))?,
                ));
            }
            Kind::Record => {
                attributes.push((
                    "data-linkbrowser-identifier",
                    format!("t3://record?identifier={}&uid=", handler.identifier),
                ));
                if !parts.is_empty() {
                    let mut url = array_at(parts, &["url"]);
                    url.remove(&Key::from("parameters"));
                    attributes.push((current_link, link(url)?));
                }
            }
            Kind::File | Kind::Folder if self.readable_resource(handler)?.is_some() => {
                let mut url = array_at(parts, &["url"]);
                url.remove(&Key::from("fragment"));
                url.insert(
                    "type",
                    if handler.kind == Kind::File {
                        "file"
                    } else {
                        "folder"
                    },
                );
                attributes.push((current_link, link(url)?));
            }
            _ => {}
        }
        let fields: Array = fields
            .iter()
            .map(|field| Value::from(field.as_str()))
            .collect();
        attributes.push((
            "data-linkbrowser-parameters",
            json(&Value::Array(self.parameters.clone()), 0),
        ));
        attributes.push((
            "data-linkbrowser-attribute-fields",
            json(&Value::Array(fields), 0),
        ));
        if let Some(rich_text) = &self.rich_text {
            attributes.push((
                "data-site-url",
                self.shell.request.normalized_params.site_url.clone(),
            ));
            attributes.push((
                "data-default-link-target",
                rich_text.default_link_target.clone(),
            ));
        }
        Ok(attributes
            .iter()
            .map(|(name, value)| format!("{name}=\"{}\"", htmlspecialchars(value)))
            .collect::<Vec<_>>()
            .join(" "))
    }

    /// `PageLinkHandler::render()`: the page tree and the content elements of a page.
    fn render_page(&self, handler: &Handler, variables: &mut Array) -> Result<&'static str, Error> {
        self.load_module("@typo3/backend/page-link-handler.js")?;
        self.load_module("@typo3/backend/tree/page-browser.js")?;
        element_browser::initialize_web_mounts(self.shell)?;
        let url = array_at(&handler.link_parts, &["url"]);
        let linked_page = url.at(&["pageuid"]).map_or(0, to_int);
        let mut page_id = self
            .shell
            .request
            .query
            .get(&Key::from("expandPage"))
            .map_or(0, to_int);
        if page_id == 0 && set_at(&url, &["fragment"]) {
            page_id = linked_page;
        }
        variables.insert("treeActions", link_action());
        variables.insert(
            "expandedPage",
            if page_id != 0 { page_id } else { linked_page },
        );
        if page_id == 0 || !element_browser::is_in_web_mount(self.shell, page_id)? {
            return Ok("LinkBrowser/Page");
        }
        let utility = self.shell.utility();
        let icons = &self.shell.scope.backend.icon_factory;
        let record_icon = |table: &str, record: &Array| {
            icons
                .get_icon_for_record(table, record, IconSize::Small)
                .and_then(|icon| icon.render(None))
                .map_err(fluid_error)
        };
        let Some(page) = record::get_record_wsol(&utility, "pages", page_id, "*")? else {
            return Err(Error::unsupported("missing pages in the link browser"));
        };
        variables.insert("expandActivePage", true);
        variables.insert(
            "activePageTitle",
            record::get_record_title(&utility, "pages", &page, true, true)?,
        );
        variables.insert("activePageIcon", record_icon("pages", &page)?);
        let link = |fragment: &str| -> Result<Value, Error> {
            self.link_service
                .as_string(&page_link(page_id, fragment))
                .map(Value::String)
                .map_err(html_error)
        };
        if self.is_page_viewable(page_id, page.at(&["doktype"]).map_or(0, to_int))? {
            variables.insert("activePageLink", link("")?);
        }
        let linked_element = url.at(&["fragment"]).map_or(0, to_int);
        let language = page.at(&["sys_language_uid"]).map_or(0, to_int);
        let mut elements = Array::new();
        for element in self.content_elements(page_id, language)? {
            let uid = element.at(&["uid"]).map_or(0, to_int);
            let item: Array = [
                ("url", link(&uid.to_string())?),
                ("isSelected", Value::Bool(linked_element == uid)),
                ("icon", Value::from(record_icon("tt_content", &element)?)),
                (
                    "title",
                    Value::from(record::get_record_title(
                        &utility,
                        "tt_content",
                        &element,
                        true,
                        true,
                    )?),
                ),
            ]
            .into_iter()
            .collect();
            elements.push(Value::Array(item));
        }
        variables.insert("contentElements", elements);
        Ok("LinkBrowser/Page")
    }

    /// The content elements of a page in its language and for all languages.
    fn content_elements(&self, page_id: i64, language: i64) -> Result<Vec<Array>, Error> {
        let mut restrictions = typo3_database::Restrictions::default();
        restrictions.add(typo3_database::Restriction::Deleted);
        let scope = self.shell.scope;
        let mut query = scope.database.query_builder(restrictions);
        let page = query.create_named_parameter(page_id);
        let languages = query.create_named_parameter_array(vec![language, -1]);
        let on_page = query.expr().eq("pid", &page);
        let in_language = query.expr().in_list("sys_language_uid", &languages);
        query
            .select(&["*"])
            .from("tt_content", None)
            .and_where(on_page)
            .and_where(in_language)
            .order_by("colPos", typo3_database::Order::Asc)
            .order_by("sorting", typo3_database::Order::Asc);
        Ok(query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect())
    }

    /// `PageDoktypeRegistry::isPageViewable()`.
    fn is_page_viewable(&self, page_id: i64, doktype: i64) -> Result<bool, Error> {
        let ts_config = self.page_ts_config(page_id)?;
        let excluded = ["TCEMAIN.", "preview.", "disableButtonForDokType"];
        if set_at(&ts_config, &excluded) {
            let excluded =
                typo3_backend_utility::php::int_explode(&string_at(&ts_config, &excluded), true);
            return Ok(!excluded.contains(&doktype));
        }
        Ok(crate::context_menu::is_page_type_viewable(
            self.shell.scope,
            doktype,
        ))
    }

    /// `RecordLinkHandler::render()`.
    fn render_records(
        &self,
        handler: &Handler,
        variables: &mut Array,
    ) -> Result<&'static str, Error> {
        for module in [
            "record-link-handler.js",
            "recordlist.js",
            "record-search.js",
            "column-selector-button.js",
            "tree/page-browser.js",
        ] {
            self.load_module(&format!("@typo3/backend/{module}"))?;
        }
        element_browser::initialize_web_mounts(self.shell)?;
        let page_id = self
            .shell
            .request
            .query
            .get(&Key::from("expandPage"))
            .or_else(|| handler.configuration.get(&Key::from("storagePid")))
            .or_else(|| handler.link_parts.get(&Key::from("pid")))
            .map_or(0, to_int);
        let mut url_parameters = self.url_parameters(None);
        url_parameters.insert("expandPage", page_id);
        url_parameters.insert("mode", "db");
        let table = string_at(&handler.configuration, &["table"]);
        let markup = element_browser::record_list(
            self.shell,
            &RecordListOptions {
                page_id,
                tables: vec![table],
                url_parameters,
                relating_field: None,
                current_link: self.linked_record()?,
            },
        )?;
        let mount_points = string_at(&handler.configuration, &["pageTreeMountPoints"]);
        let mount_points: Array = typo3_backend_utility::php::int_explode(&mount_points, true)
            .into_iter()
            .map(Value::Int)
            .collect();
        variables.insert(
            "treeEnabled",
            !filled(&handler.configuration, &["hidePageTree"]),
        );
        variables.insert("pageTreeMountPoints", mount_points);
        variables.insert("recordList", markup.join("\n"));
        variables.insert("treeActions", link_action());
        Ok("LinkBrowser/Record")
    }

    /// `DatabaseRecordList::generateList()`: the record of `P[currentValue]`.
    fn linked_record(&self) -> Result<Option<i64>, Error> {
        let current = string_at(&self.parameters, &["currentValue"]);
        let current = current.trim();
        if current.is_empty() || current == "0" {
            return Ok(None);
        }
        match self.link_service.resolve(current.as_bytes()) {
            Ok(link) => Ok((string_at(&link, &["type"]) == "record"
                && set_at(&link, &["identifier"]))
            .then(|| link.at(&["uid"]).map_or(0, to_int))),
            Err(typo3_html::Error::Exception { class, .. })
                if class == UNKNOWN_LINK_HANDLER_EXCEPTION =>
            {
                Ok(None)
            }
            Err(error) => Err(html_error(error)),
        }
    }

    /// `initializeVariables()` of the resource handlers.
    fn init_resource_browser(&self, handler: &Handler) -> Result<LinkedResources<'_>, Error> {
        let is_file = handler.kind == Kind::File;
        self.load_module("@typo3/backend/tree/file-storage-browser.js")?;
        self.load_module("@typo3/filelist/file-list-actions.js")?;
        let mut browser = element_browser::init_variables(
            self.shell,
            self.fal,
            if is_file {
                Browser::File
            } else {
                Browser::Folder
            },
        )?;
        browser.link_parameters = Some(self.url_parameters(None));
        let linked = self.linked_resource(handler)?;
        if browser.expand_folder.is_none() {
            let fal = &self.fal.fal;
            browser.expand_folder = match &linked {
                Some(Resource::File(file)) => Some(file.parent_folder(fal)),
                Some(Resource::Folder(folder)) => Some(folder.parent_folder(fal)),
                None => None,
            }
            .transpose()
            .map_err(fal_error)?
            .map(|folder| folder.combined_identifier())
            .or_else(|| self.last_folder());
        }
        let selected = match browser.expand_folder.as_deref() {
            None | Some("" | "0") => None,
            Some(identifier) => {
                match typo3_resource::factory::get_folder_object_from_combined_identifier(
                    &self.fal.fal,
                    identifier,
                ) {
                    Ok(folder) => Some(folder),
                    Err(error)
                        if error.is(typo3_resource::class::FOLDER_DOES_NOT_EXIST)
                            || error.is(
                                typo3_resource::class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS,
                            ) =>
                    {
                        None
                    }
                    Err(error) => return Err(fal_error(error)),
                }
            }
        };
        let selected = match selected {
            Some(folder)
                if folder
                    .check_action_permission(&self.fal.fal, "read")
                    .map_err(fal_error)?
                    && folder.storage().uid() != 0 =>
            {
                Some(folder)
            }
            _ => None,
        };
        if is_file {
            self.load_module("@typo3/filelist/linkbrowser-file-handler.js")?;
            let mut extensions: Vec<String> = Vec::new();
            for option in ["allowedExtensions", "allowedFileExtensions"] {
                let list = string_at(&self.parameters, &["params", option]);
                for extension in trim_explode(",", &list, true) {
                    let extension = extension.to_lowercase();
                    if !extensions.contains(&extension) {
                        extensions.push(extension);
                    }
                }
            }
            browser.allowed = (!extensions.is_empty()).then_some(extensions);
        } else {
            self.load_module("@typo3/filelist/linkbrowser-folder-handler.js")?;
        }
        Ok(LinkedResources {
            browser,
            linked,
            selected,
        })
    }

    /// The folder the user browsed last in this session.
    fn last_folder(&self) -> Option<String> {
        let scope = self.shell.scope;
        let user = scope.user.borrow();
        let data = user
            .as_ref()?
            .module_data(&scope.auth(), "browse_links.php", "ses");
        match data {
            Some(Value::Array(data)) => data
                .get(&Key::from("expandFolder"))
                .filter(|folder| !folder.is_null())
                .map(to_string),
            _ => None,
        }
    }

    /// `render()` of the file and the folder link handler.
    fn render_resources(
        &self,
        handler: &Handler,
        resources: &LinkedResources<'_>,
        variables: &mut Array,
    ) -> Result<&'static str, Error> {
        let is_file = handler.kind == Kind::File;
        let browser = &resources.browser;
        let mut content = String::new();
        if let Some(folder) = &resources.selected {
            if is_file {
                self.store_folder(&folder.combined_identifier())?;
            }
            let mut list = browser.file_list(folder)?;
            let mut markup = Vec::new();
            if is_file {
                let selects_columns = crate::php::path(
                    &self.shell.ts_config()?,
                    &["options.", "file_list.", "displayColumnSelector"],
                )
                .is_none_or(Value::to_bool);
                if selects_columns {
                    list.set_selected_columns();
                }
                markup.push("<div class=\"mb-4\">".to_string());
                markup.push(element_browser::search_box(
                    self.shell,
                    &list.module_uri(browser.url_parameters(&[]))?,
                    &browser.search_word,
                )?);
                markup.push("</div>".into());
            }
            markup.extend(browser.header_bar(&list, false)?);
            list.set_matchers(browser.matchers().0, None);
            if let Some(linked) = &resources.linked {
                let is_linked_file = matches!(linked, Resource::File(_));
                let storage = linked.storage().uid();
                let identifier = linked.identifier();
                list.set_selected_matcher(Rc::new(move |_, resource| {
                    Ok(matches!(resource, Resource::File(_)) == is_linked_file
                        && resource.storage().uid() == storage
                        && resource.identifier() == identifier)
                }));
            }
            let search = Some(&browser.search_word).filter(|word| !word.is_empty());
            markup.push(list.render_browser(search.cloned())?);
            if is_file {
                markup.push(browser.upload_form(folder)?);
                markup.push(browser.online_media_form(folder, true)?);
            }
            markup.push(browser.create_folder_form(folder)?);
            content = markup.join("\n");
            variables.insert("selectedFolder", browser.folder_variable(folder)?);
            if !is_file {
                variables.insert(
                    "selectedFolderLink",
                    folder_link(&self.link_service, folder)?,
                );
            }
        }
        variables.insert("content", content);
        variables.insert("treeActions", link_action());
        Ok(if is_file {
            "LinkHandler/File"
        } else {
            "LinkHandler/Folder"
        })
    }

    fn store_folder(&self, identifier: &str) -> Result<(), Error> {
        let scope = self.shell.scope;
        let ctx = scope.auth();
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        let mut data = match user.module_data(&ctx, "browse_links.php", "ses") {
            Some(Value::Array(data)) => data,
            _ => Array::new(),
        };
        data.insert("expandFolder", identifier);
        user.push_module_data(&ctx, "browse_links.php", Value::Array(data), false)
    }
}

/// The state of `AbstractResourceLinkHandler`.
struct LinkedResources<'h> {
    browser: ResourceBrowser<'h, 'h, 'h>,
    linked: Option<Resource>,
    selected: Option<typo3_resource::Folder>,
}

/// `{treeActions}`: `['link']`.
fn link_action() -> Array {
    [(Key::Int(0), Value::from("link"))].into_iter().collect()
}

fn page_link(page_id: i64, fragment: &str) -> Array {
    [
        ("type", Value::from("page")),
        ("pageuid", Value::Int(page_id)),
        ("fragment", Value::from(fragment)),
    ]
    .into_iter()
    .collect()
}

fn folder_link(
    link_service: &LinkService,
    folder: &typo3_resource::Folder,
) -> Result<Value, Error> {
    let resource: Array = [
        ("class", Value::from("Folder")),
        ("storage", Value::Int(folder.storage().uid())),
        ("identifier", Value::from(folder.identifier())),
    ]
    .into_iter()
    .collect();
    let parameters: Array = [
        ("type", Value::from("folder")),
        ("folder", Value::Array(resource)),
    ]
    .into_iter()
    .collect();
    link_service
        .as_string(&parameters)
        .map(Value::String)
        .map_err(html_error)
}

/// `strReplaceRecursively()`.
fn replace_recursively(search: &str, replace: &str, array: &Array) -> Array {
    array
        .iter()
        .map(|(key, value)| {
            let value = match value {
                Value::Array(inner) => Value::Array(replace_recursively(search, replace, inner)),
                other => Value::from(to_string(other).replace(search, replace)),
            };
            (key.clone(), value)
        })
        .collect()
}
