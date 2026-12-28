//! `Backend\Template\ModuleTemplate` as actions of backend modules use it.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_fluid_typo3::messaging::FlashMessage;
use typo3_authentication::GroupData;
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::{Array, Value};

use super::{ActionContext, Request, Response};
use crate::{Error, Extbase, Result};

/// `ModuleTemplateFactory::create($request)` with what the action sets.
#[derive(Clone)]
pub struct ModuleView {
    /// The template below the `Templates` directories, e.g. "Blog/List".
    pub template: String,
    pub variables: Array,
    /// `setTitle()` with its context.
    pub title: String,
    pub title_context: String,
    /// `setFlashMessageQueue($this->getFlashMessageQueue())`: the module shows the flash
    /// messages of the controller.
    pub shows_flash_messages: bool,
    /// `setLayout(ModuleLayout::NORMAL)` instead of the wide layout.
    pub normal_layout: bool,
    /// `makeDocHeaderModuleMenu()`: the modules next to this one.
    pub shows_module_menu: bool,
    /// `addFlashMessage()`.
    pub flash_messages: Vec<FlashMessage>,
    /// The template has links to pages, records and files of the frontend (`f:link.typolink` and
    /// `f:uri.typolink`).
    pub has_content_links: bool,
    /// `PageRenderer::loadJavaScriptModule()`.
    pub java_script_modules: Vec<String>,
    /// `JavaScriptRenderer::addJavaScriptModuleInstruction()`, after the modules.
    pub java_script_instructions: Vec<JavaScriptModuleInstruction>,
    /// `setModuleClass()`.
    pub module_class: String,
    /// `PageRenderer::addCssFile()`.
    pub css_files: Vec<String>,
    /// `PageRenderer::addInlineSettingArray()` without a namespace.
    pub inline_settings: Array,
    /// `DocHeaderComponent::addBreadcrumbSuffixNode()`: identifier, label and icon.
    pub breadcrumb_suffix: Option<[String; 3]>,
    pub buttons: Vec<ModuleButton>,
    /// Buttons for the JavaScript of the module, after the links.
    pub commands: Vec<ModuleCommand>,
    /// The menu of the document header.
    pub menu: Option<ModuleMenu>,
    pub shortcut: Option<ModuleShortcut>,
    /// The Extbase request; the targets of routes have none.
    pub(super) request: Option<Rc<Request>>,
}

/// A `LinkButton` with its label on the left of the button bar.
#[derive(Debug, Clone)]
pub struct ModuleButton {
    pub icon: String,
    pub title: String,
    pub href: String,
    pub group: i64,
}

/// A button that JavaScript handles, on the left of the button bar.
#[derive(Debug, Clone)]
pub struct ModuleCommand {
    pub kind: ModuleCommandKind,
    pub icon: String,
    pub label: String,
    pub classes: String,
    pub attributes: Vec<(String, String)>,
    pub shows_label: bool,
    pub group: i64,
}

#[derive(Debug, Clone)]
pub enum ModuleCommandKind {
    /// A `GenericButton` with the tag "button".
    Button,
    /// An `InputButton`.
    Input { name: String, value: String },
    /// A `LinkButton`.
    Link { href: String },
    /// A `GenericButton` with the tag of a custom element, on the left or right.
    Element { tag: String, is_right: bool },
}

/// The direction of `RteHtmlParser`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RichTextTarget {
    Persistence,
    Editor,
}

/// What `DataHandler` did.
#[derive(Debug, Clone, Default)]
pub struct RecordChanges {
    /// `$substNEWwithIDs`.
    pub new_ids: Array,
    /// `$errorLog`.
    pub errors: Vec<String>,
}

/// A `Menu` of the `MenuRegistry`.
#[derive(Debug, Clone, Default)]
pub struct ModuleMenu {
    pub label: String,
    /// Title, address and whether the item is active.
    pub items: Vec<(String, String, bool)>,
}

/// `DocHeaderComponent::setShortcutContext()`.
#[derive(Debug, Clone)]
pub struct ModuleShortcut {
    pub route: String,
    pub display_name: String,
    pub arguments: Array,
}

/// What a backend module needs of the running backend request, besides the services that outlive
/// it ([`HostServices`](crate::HostServices)).
pub trait ModuleHost {
    /// Renders a module view in the layout of the backend modules.
    fn render(&self, extbase: &Rc<Extbase>, view: &ModuleView) -> Result<Vec<u8>>;

    /// `BackendUtility::getPagesTSconfig()`.
    fn page_ts_config(&self, page: i64) -> Result<Array>;

    /// `BackendUtility` with `$GLOBALS['BE_USER']` and `$GLOBALS['LANG']`.
    fn utility(&self) -> typo3_backend_utility::Context<'_>;

    /// The `moduleData` attribute, shared by all actions of the request.
    fn module_data(&self) -> &RefCell<Array>;

    /// `ModuleProvider::getModule()` as templates read it, `None` for unregistered modules.
    fn module(&self, identifier: &str) -> Option<Value>;

    /// `PasswordReset::initiateReset()`.
    ///
    /// The link in the mail leads to the backend at this address, by default that of the request.
    fn initiate_password_reset(&self, email: &str, backend_url: Option<&str>) -> Result<()>;

    /// `UriBuilder::buildUriFromRoute()`.
    fn uri(&self, route: &str, parameters: &Array) -> Result<String>;

    /// `GeneralUtility::sanitizeLocalUrl()`: the URL if it stays on this installation, else an empty one.
    fn local_url(&self, url: &str) -> String;

    /// `DataHandler::process_datamap()` or `process_cmdmap()`, whichever map has entries.
    fn change_records(&self, data_map: Array, command_map: Array) -> Result<RecordChanges> {
        self.change_records_with(data_map, command_map, true)
    }

    /// [`ModuleHost::change_records`], also without entries in the log and the history
    /// (`$dataHandler->enableLogging = false`).
    fn change_records_with(
        &self,
        data_map: Array,
        command_map: Array,
        enable_logging: bool,
    ) -> Result<RecordChanges>;

    /// `RecordHistoryRollback::performRollback('ALL')` of what happened to a record since an entry of
    /// `sys_history`, with other permissions than the user has. Whose entry it is, is up to the caller.
    fn roll_back_history(&self, entry: i64, permissions: &GroupData) -> Result<()>;

    /// `IconFactory::getIconForRecord()` in the small size, rendered.
    fn record_icon(&self, table: &str, record: &Array) -> Result<String>;

    /// `Richtext::getConfiguration()` of a preset, for a field no table has.
    fn rich_text_configuration(&self, preset: &str) -> Result<Array>;

    /// The options of CKEditor for a preset, empty without EXT:rte_ckeditor.
    fn rich_text_editor_options(&self, preset: &str) -> Result<Array>;

    /// The preview of a content element in the page module. Its links return to the URI, by default that of
    /// the request.
    fn content_element_preview(&self, uid: i64, request_uri: Option<String>) -> Result<String>;

    /// `RteHtmlParser` with the processing options of a preset.
    fn transform_rich_text(
        &self,
        html: &str,
        processing: &Array,
        target: RichTextTarget,
    ) -> Result<String>;

    /// `BackendUtility::setUpdateSignal()` without parameters.
    fn set_update_signal(&self, signal: &str) -> Result<()>;

    /// `$backendUser->pushModuleData()` with the [`ModuleHost::module_data`] of a module.
    fn push_module_data(&self, module: &str) -> Result<()> {
        let utility = self.utility();
        let data = self.module_data().borrow().clone();
        if let Some(user) = utility.user.borrow_mut().as_mut() {
            user.push_module_data(&utility.auth, module, data.into(), false)?;
        }
        Ok(())
    }
}

impl ModuleView {
    pub(super) fn new(template: &str, request: Option<Rc<Request>>) -> Self {
        Self {
            template: template.to_owned(),
            variables: Array::new(),
            title: String::new(),
            title_context: String::new(),
            shows_flash_messages: false,
            normal_layout: false,
            shows_module_menu: false,
            flash_messages: Vec::new(),
            has_content_links: false,
            java_script_modules: Vec::new(),
            java_script_instructions: Vec::new(),
            module_class: String::new(),
            css_files: Vec::new(),
            inline_settings: Array::new(),
            breadcrumb_suffix: None,
            buttons: Vec::new(),
            commands: Vec::new(),
            menu: None,
            shortcut: None,
            request,
        }
    }

    pub fn request(&self) -> Option<&Rc<Request>> {
        self.request.as_ref()
    }
}

impl<'h> ActionContext<'h> {
    /// The backend request of a module; plugins have none.
    pub fn module_host(&self) -> Result<&'h dyn ModuleHost> {
        self.module_host
            .ok_or_else(|| Error::unsupported("a backend module in the frontend"))
    }

    /// `$backendUser->pushModuleData()` with the module data as it is now.
    pub fn push_module_data(&self) -> Result<()> {
        self.module_host()?
            .push_module_data(&self.request.plugin_name)
    }

    /// A module template for [`ActionContext::module_response`].
    pub fn module_view(&self, template: &str) -> ModuleView {
        ModuleView::new(template, Some(self.request.clone()))
    }

    /// `$moduleTemplate->renderResponse()`: rendered as soon as the action has returned.
    pub fn module_response(&self, view: ModuleView) -> Response {
        Response::of_module(view)
    }
}
