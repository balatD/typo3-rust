//! The Page module (`web_layout`): `PageLayoutController::mainAction()` with the view modes,
//! the document header buttons, the language selector, the info boxes of the page and the
//! number of hidden elements; the page layout itself is drawn by [`layout`].

pub(crate) mod backend_layout;
mod context;
mod grid;
mod layout;
mod preview;
mod record;
mod sanitizer;

use std::rc::Rc;

use typo3_authentication::Permission;
use typo3_backend_utility::php::{get, get_int, sprintf};
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::messaging::Severity;
use typo3_fluid_typo3::resource::FalProvider;
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::page_context::{BackendSite, PageContext};
use crate::php::{htmlspecialchars, to_int, to_string};
use crate::shell::Shell;
use crate::template::{
    Attributes, Breadcrumb, Button, DropDownButton, DropDownItem, DropDownKind, GenericButton,
    Menu, ModuleTemplate,
};

pub(crate) use layout::PageLayoutContext;

/// `PageViewMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageViewMode {
    LayoutView = 1,
    LanguageComparisonView = 2,
}

impl PageViewMode {
    fn try_from(value: i64) -> Option<Self> {
        match value {
            1 => Some(Self::LayoutView),
            2 => Some(Self::LanguageComparisonView),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::LayoutView => {
                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.view.layout"
            }
            Self::LanguageComparisonView => {
                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.view.language_comparison"
            }
        }
    }
}

/// `PageLayoutController` for one request.
pub(crate) struct Controller<'h, 's, 'a> {
    pub shell: &'h Shell<'s, 'a>,
    pub page_context: &'h PageContext,
    pub module_data: Array,
    /// The FAL of the request, created on first use.
    pub fal: std::cell::OnceCell<crate::fal::BackendFal<'h>>,
    /// Records and links of the Fluid previews, created on first use.
    pub content: std::cell::OnceCell<(typo3_frontend::BackendContent, Rc<dyn FalProvider>)>,
}

impl<'h> Controller<'h, '_, '_> {
    /// The FAL of the request.
    pub(crate) fn fal(&self) -> Result<&crate::fal::BackendFal<'h>, Error> {
        if let Some(fal) = self.fal.get() {
            return Ok(fal);
        }
        let fal = crate::fal::fal(self.shell)?;
        Ok(self.fal.get_or_init(|| fal))
    }

    /// The records and links of the Fluid previews with their FAL.
    pub(crate) fn content(
        &self,
    ) -> Result<&(typo3_frontend::BackendContent, Rc<dyn FalProvider>), Error> {
        if let Some(content) = self.content.get() {
            return Ok(content);
        }
        let scope = self.shell.scope;
        let site = match crate::page_context::site_of_page(scope, self.page_context.page_id)? {
            BackendSite::Site(site) => Some(*site),
            BackendSite::Null => None,
        };
        let files = crate::fal::view_files(self.shell)?;
        let content = typo3_frontend::BackendContent::new(
            scope.instance,
            crate::extbase::context(scope),
            &self.shell.request.normalized_params,
            site,
            files.clone(),
        )
        .map_err(crate::extbase::frontend_error)?;
        Ok(self.content.get_or_init(|| (content, files)))
    }
}

/// `PageLayoutController::mainAction()`.
pub(crate) fn main_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
    module_data: &Array,
) -> Result<Response, Error> {
    let Some(page_context) = request.page_context.clone() else {
        return Err(Error::exception(
            "RuntimeException",
            1731415237,
            "Required PageContext not available",
        ));
    };
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "web_layout")?;
    if !page_context.is_accessible() || page_context.page_id == 0 {
        let title = shell
            .language()
            .translate("title", "backend.modules.layout", &Array::new(), None)
            .map_err(crate::controller::localization_error)?
            .unwrap_or_default();
        view.set_title(&title, "");
        view.doc_header.automatic_reload_button = false;
        let variables: Array = [
            ("pageId", Value::Int(page_context.page_id)),
            ("siteName", Value::from(crate::page::sitename(scope))),
        ]
        .into_iter()
        .collect();
        return view.render_response(Some("PageLayout/PageModuleNoAccess"), None, variables);
    }
    let mut controller = Controller {
        shell: &shell,
        page_context: &page_context,
        module_data: module_data.clone(),
        fal: std::cell::OnceCell::new(),
        content: std::cell::OnceCell::new(),
    };
    let page_layout_context = controller.create_page_layout_context()?;
    controller.update_module_data()?;
    controller.create_view_mode_selection(&mut view)?;
    controller.add_buttons_to_button_bar(&mut view)?;
    controller.initialize_clipboard()?;
    let main_layout_html = layout::draw_content(&controller, &page_layout_context)?;
    let primary_language_id = page_context.primary_language_id();
    let page_localization_record = page_context
        .language_information
        .translation_record(primary_language_id)
        .cloned();
    shell.renderer.borrow_mut().add_inline_language_label_file(
        "EXT:backend/Resources/Private/Language/locallang_layout.xlf",
        "",
        "",
    );
    let records_access = {
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        shell
            .modules()
            .access_granted("records", &shell.module_user(user)?)
    };
    let mut orphaned = Vec::new();
    if records_access {
        orphaned =
            crate::page_context::orphaned_language_ids(&shell, &page_context.language_information)?;
    }
    if !orphaned.is_empty() {
        let information = &page_context.language_information;
        let mut message =
            crate::page_context::orphaned_language_message(&shell, information, &orphaned)?;
        if orphaned
            .iter()
            .any(|id| information.available_languages.contains_key(id))
        {
            message.push(' ');
            message.push_str(
                &shell.sl("backend.layout:orphanedLanguageWarning.createPageTranslation")?,
            );
        }
        message.push(' ');
        message
            .push_str(&shell.sl("backend.layout:orphanedLanguageWarning.reviewInRecordsModule")?);
        view.add_flash_message(
            &message,
            &shell.sl("backend.layout:orphanedLanguageWarningTitle")?,
            Severity::Warning,
            true,
        );
    }
    let title = shell
        .language()
        .translate("title", "backend.modules.layout", &Array::new(), None)
        .map_err(crate::controller::localization_error)?
        .unwrap_or_default();
    view.set_title(&title, &page_context.page_title(None));
    let page_record = page_context.page_record.clone().unwrap_or_default();
    view.doc_header.breadcrumb = Breadcrumb::Page(page_record.clone());
    let identity_record = page_localization_record
        .clone()
        .unwrap_or_else(|| page_record.clone());
    let variables: Array = [
        ("pageId", Value::Int(page_context.page_id)),
        (
            "localizedPageId",
            page_localization_record
                .as_ref()
                .and_then(|record| get(record, "uid").cloned())
                .unwrap_or(Value::Int(0)),
        ),
        (
            "recordIdentity",
            Value::from(crate::template::record_identity(
                &shell,
                "pages",
                &identity_record,
                false,
            )?),
        ),
        ("pageLayoutContext", page_layout_context.to_module_fluid()),
        (
            "infoBoxes",
            Value::Array(controller.messages_for_current_page()?),
        ),
        (
            "isPageEditable",
            Value::Bool(controller.is_page_editable(primary_language_id)?),
        ),
        (
            "localizedPageTitle",
            Value::from(page_context.page_title(Some(primary_language_id))),
        ),
        ("eventContentHtmlTop", Value::from("")),
        ("mainContentHtml", Value::from(main_layout_html)),
        ("eventContentHtmlBottom", Value::from("")),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("PageLayout/PageModule"), None, variables)
}

impl Controller<'_, '_, '_> {
    fn module_data_value(&self, name: &str) -> Option<&Value> {
        self.module_data
            .get(&Key::from(name))
            .filter(|value| !value.is_null())
    }

    /// `(bool)$this->moduleData->get('showHidden')`.
    pub fn show_hidden(&self) -> bool {
        self.module_data_value("showHidden")
            .is_some_and(Value::to_bool)
    }

    /// `updateModuleData()`.
    fn update_module_data(&mut self) -> Result<(), Error> {
        let view_mode = self.module_data_value("viewMode").map(to_int).unwrap_or(0);
        if PageViewMode::try_from(view_mode).is_none() {
            self.module_data
                .insert("viewMode", PageViewMode::LayoutView as i64);
        }
        let scope = self.shell.scope;
        let workspace = scope
            .user
            .borrow()
            .as_ref()
            .map_or(0, |user| user.workspace);
        if workspace > 0 {
            self.module_data.insert("showHidden", true);
        }
        self.module_data.insert(
            "languages",
            Value::Array(
                self.page_context
                    .selected_language_ids
                    .iter()
                    .map(|id| Value::Int(*id))
                    .collect(),
            ),
        );
        let ctx = scope.auth();
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("backend user");
        user.push_module_data(
            &ctx,
            "web_layout",
            Value::Array(self.module_data.clone()),
            false,
        )?;
        Ok(())
    }

    /// `determineAvailableViewModes()`.
    fn available_view_modes(&self) -> Result<Vec<(i64, String)>, Error> {
        let shell = self.shell;
        let mut modes = vec![(1, shell.sl(PageViewMode::LayoutView.label())?)];
        if !self
            .page_context
            .language_information
            .existing_translations
            .is_empty()
        {
            modes.push((2, shell.sl(PageViewMode::LanguageComparisonView.label())?));
        }
        let configuration = self.page_context.module_ts_config("web_layout");
        if let Some(Value::Array(menu)) = configuration.get(&Key::from("menu"))
            && let Some(Value::Array(functions)) = menu.get(&Key::from("functions"))
        {
            for (key, value) in functions.iter() {
                let key = match key {
                    Key::Int(i) => Some(*i),
                    Key::String(_) => None,
                };
                if !value.to_bool()
                    && let Some(key) = key
                {
                    modes.retain(|(mode, _)| *mode != key);
                }
            }
        }
        if modes.is_empty() {
            modes = vec![(1, shell.sl(PageViewMode::LayoutView.label())?)];
        }
        Ok(modes)
    }

    /// `getEffectiveViewMode()`.
    pub fn effective_view_mode(&self) -> Result<PageViewMode, Error> {
        let modes = self.available_view_modes()?;
        let stored = self.module_data_value("viewMode").map(to_int).unwrap_or(0);
        if !modes.iter().any(|(mode, _)| *mode == stored) {
            return Ok(PageViewMode::try_from(modes[0].0).unwrap_or(PageViewMode::LayoutView));
        }
        Ok(PageViewMode::try_from(stored).unwrap_or(PageViewMode::LayoutView))
    }

    /// `buildViewModeSwitchParams()`.
    fn view_mode_switch_parameters(&self, target: i64) -> Array {
        let context = self.page_context;
        let mut parameters: Array = [
            ("id", Value::Int(context.page_id)),
            ("viewMode", Value::Int(target)),
        ]
        .into_iter()
        .collect();
        if target == PageViewMode::LayoutView as i64 && context.has_multiple_languages_selected() {
            let non_default: Vec<i64> = context
                .selected_language_ids
                .iter()
                .copied()
                .filter(|id| *id > 0)
                .collect();
            let language = if non_default.len() == 1 {
                non_default[0]
            } else {
                0
            };
            parameters.insert(
                "languages",
                Value::Array([Value::Int(language)].into_iter().collect()),
            );
        }
        if target == PageViewMode::LanguageComparisonView as i64 {
            parameters.insert(
                "languages",
                Value::Array(
                    context
                        .selected_language_ids
                        .iter()
                        .map(|id| Value::Int(*id))
                        .collect(),
                ),
            );
        }
        parameters
    }

    /// `createViewModeSelection()`.
    fn create_view_mode_selection(
        &self,
        view: &mut ModuleTemplate<'_, '_, '_>,
    ) -> Result<(), Error> {
        let modes = self.available_view_modes()?;
        if modes.len() <= 1 {
            return Ok(());
        }
        let selected = self.effective_view_mode()? as i64;
        let mut menu = Menu {
            label: self
                .shell
                .sl("LLL:EXT:backend/Resources/Private/Language/locallang.xlf:pagelayout.moduleMenu.dropdown.label")?,
            items: Vec::new(),
        };
        for (mode, label) in modes {
            let href = self
                .shell
                .uri("web_layout", &self.view_mode_switch_parameters(mode))?;
            menu.items.push((label, href, mode == selected));
        }
        view.doc_header.menu = Some(menu);
        Ok(())
    }

    /// `addButtonsToButtonBar()`.
    fn add_buttons_to_button_bar(
        &self,
        view: &mut ModuleTemplate<'_, '_, '_>,
    ) -> Result<(), Error> {
        let shell = self.shell;
        let request = shell.request;
        let return_url = request
            .query
            .get(&Key::from("returnUrl"))
            .map(to_string)
            .unwrap_or_default();
        if !return_url.is_empty() {
            return Err(Error::unsupported("the close button of the page module"));
        }
        self.create_language_selector(view)?;
        if let Some(button) = self.make_view_button(view)? {
            view.doc_header.add_button(button, "left", 1);
        }
        if let Some(button) = self.make_edit_button(view)? {
            view.doc_header.add_button(button, "left", 3);
        }
        let uid = self
            .page_context
            .page_record
            .as_ref()
            .and_then(|page| get(page, "uid").map(to_string))
            .unwrap_or_else(|| "0".into());
        let clear_cache = GenericButton {
            tag: "button".into(),
            label: shell.sl("core.cache:page.label")?,
            classes: "t3js-clear-page-cache".into(),
            attributes: Attributes::from([("type", "button".to_string()), ("data-id", uid)]),
            ..Default::default()
        }
        .with_icon(view.icon("actions-system-cache-clear", IconSize::Small)?);
        view.doc_header
            .add_button(Button::Generic(clear_cache), "right", 1);
        let may_select = shell
            .scope
            .user
            .borrow()
            .as_ref()
            .is_some_and(|user| user.check("tables_select", "tt_content"));
        if may_select {
            let mut button = DropDownButton {
                label: shell
                    .sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.view")?,
                show_label_text: true,
                ..Default::default()
            }
            .with_icon(view.icon("actions-cog", IconSize::Medium)?);
            shell
                .renderer
                .borrow_mut()
                .load_java_script_module("@typo3/backend/layout-module/toggle-hidden-element.js")
                .map_err(crate::page::page_renderer_error)?;
            let mut toggle = DropDownItem::new(DropDownKind::Generic);
            toggle.tag = "typo3-backend-page-layout-toggle-hidden".into();
            toggle
                .attributes
                .set("count", self.number_of_hidden_elements()?.to_string());
            if self.show_hidden() {
                toggle.attributes.set("active", "active");
            }
            button.items.push(toggle);
            view.doc_header
                .add_button(Button::DropDown(button), "right", 0);
        }
        let short_description = shell
            .language()
            .translate(
                "short_description",
                "backend.modules.layout",
                &Array::new(),
                None,
            )
            .map_err(crate::controller::localization_error)?
            .unwrap_or_default();
        let context = self.page_context;
        let arguments: Array = [
            ("id", Value::Int(context.page_id)),
            ("showHidden", Value::Bool(self.show_hidden())),
            ("viewMode", Value::Int(self.effective_view_mode()? as i64)),
            (
                "languages",
                Value::Array(
                    context
                        .selected_language_ids
                        .iter()
                        .map(|id| Value::Int(*id))
                        .collect(),
                ),
            ),
        ]
        .into_iter()
        .collect();
        view.set_shortcut_context(
            "web_layout",
            &format!(
                "{short_description}: {} [{}]",
                context.page_title(None),
                context.page_id
            ),
            &arguments,
        )?;
        Ok(())
    }

    /// `initializeClipboard()`: the paste buttons of the first content element on the clipboard.
    fn initialize_clipboard(&self) -> Result<(), Error> {
        let shell = self.shell;
        let mut clipboard = crate::clipboard::Clipboard::initialize(shell)?;
        clipboard.lock_to_normal();
        clipboard.clean_current(shell)?;
        clipboard.end_clipboard(shell)?;
        let elements = clipboard.el_from_table("tt_content");
        let Some((reference, _)) = elements.first() else {
            return Ok(());
        };
        if !self.is_content_editable(self.page_context.primary_language_id())? {
            return Ok(());
        }
        let uid = to_int(&Value::from(reference.get(11..).unwrap_or_default()));
        let utility = shell.utility();
        let record =
            typo3_backend_utility::record::get_record_wsol(&utility, "tt_content", uid, "*")?
                .unwrap_or_default();
        let title = typo3_backend_utility::record::get_record_title(
            &utility,
            "tt_content",
            &record,
            false,
            true,
        )?;
        let copy_mode = clipboard
            .clip_data
            .get(&Key::from("normal"))
            .and_then(|normal| match normal {
                Value::Array(normal) => normal.get(&Key::from("mode")).cloned(),
                _ => None,
            })
            .unwrap_or_else(|| Value::from(""));
        let arguments: Array = [
            ("itemOnClipboardUid", Value::Int(uid)),
            ("itemOnClipboardTitle", Value::from(title)),
            (
                "itemOnClipboardCType",
                Value::from(typo3_backend_utility::php::get_string(&record, "CType")),
            ),
            ("copyMode", copy_mode),
        ]
        .into_iter()
        .collect();
        let mut instruction = typo3_page_renderer::JavaScriptModuleInstruction::create(
            "@typo3/backend/layout-module/paste.js",
            None,
        );
        instruction.instance(vec![Value::Array(arguments)]);
        shell
            .renderer
            .borrow_mut()
            .add_java_script_module_instruction(instruction)
            .map_err(crate::page::page_renderer_error)?;
        Ok(())
    }

    /// `makeViewButton()`.
    fn make_view_button(&self, view: &ModuleTemplate<'_, '_, '_>) -> Result<Option<Button>, Error> {
        let context = self.page_context;
        let page = context.page_record.clone().unwrap_or_default();
        if context.has_multiple_languages_selected()
            || get_int(&page, "t3ver_state") == 2
            || self.effective_view_mode()? != PageViewMode::LayoutView
        {
            return Ok(None);
        }
        let page_id = if get_int(&page, "l10n_parent") > 0 {
            get_int(&page, "l10n_parent")
        } else {
            get_int(&page, "uid")
        };
        if page_id == 0
            || get(&page, "doktype").is_none()
            || !self.is_previewable_doktype(page_id, get_int(&page, "doktype"))?
        {
            return Ok(None);
        }
        let attributes = match crate::preview::page_uri(
            self.shell.scope,
            page_id,
            context.primary_language_id(),
        )? {
            uri if uri.is_empty() => Vec::new(),
            uri => {
                self.shell
                    .renderer
                    .borrow_mut()
                    .load_java_script_module("@typo3/backend/action-dispatcher.js")
                    .map_err(crate::page::page_renderer_error)?;
                let arguments: Array = [
                    Value::from(uri),
                    Value::Null,
                    Value::from("newTYPO3frontendWindow"),
                ]
                .into_iter()
                .collect();
                vec![
                    (
                        "dispatch-action".to_string(),
                        "TYPO3.WindowManager.localOpen".to_string(),
                    ),
                    (
                        "dispatch-args".to_string(),
                        crate::shell::json(&Value::Array(arguments), 0),
                    ),
                ]
            }
        };
        Ok(Some(view.view_button(&attributes)?))
    }

    /// `PreviewUriBuilder::isPreviewableDoktype()` with `PageDoktypeRegistry::isPageViewable()`.
    pub(crate) fn is_previewable_doktype(&self, page_id: i64, doktype: i64) -> Result<bool, Error> {
        if page_id <= 0 || doktype <= 0 {
            return Ok(false);
        }
        let utility = self.shell.utility();
        let ts_config = typo3_backend_utility::tsconfig::pages_ts_config(&utility, page_id)?;
        if let Some(disabled) = crate::php::path(
            &ts_config,
            &["TCEMAIN.", "preview.", "disableButtonForDokType"],
        ) {
            let excluded = typo3_backend_utility::php::int_explode(&to_string(disabled), true);
            return Ok(!excluded.contains(&doktype));
        }
        Ok(crate::context_menu::is_page_type_viewable(
            self.shell.scope,
            doktype,
        ))
    }

    /// `makeEditButton()`.
    fn make_edit_button(&self, view: &ModuleTemplate<'_, '_, '_>) -> Result<Option<Button>, Error> {
        let context = self.page_context;
        let primary = context.primary_language_id();
        if !self.is_page_editable(primary)?
            || self.effective_view_mode()? != PageViewMode::LayoutView
        {
            return Ok(None);
        }
        let mut page_uid = Value::Int(context.page_id);
        if primary > 0
            && let Some(overlay) = context.language_information.translation_record(primary)
        {
            page_uid = get(overlay, "uid").cloned().unwrap_or(Value::Null);
        }
        let shell = self.shell;
        let mut pages = Array::new();
        pages.insert(Key::Int(to_int(&page_uid)), "edit");
        let parameters: Array = [
            (
                "edit",
                Value::Array([("pages", Value::Array(pages))].into_iter().collect()),
            ),
            ("module", Value::from("web_layout")),
            (
                "returnUrl",
                Value::from(shell.request.normalized_params.request_uri.as_str()),
            ),
        ]
        .into_iter()
        .collect();
        let button = GenericButton {
            tag: "typo3-backend-contextual-record-edit-trigger".into(),
            attributes: Attributes::from([
                ("url", shell.uri("record_edit_contextual", &parameters)?),
                ("edit-url", shell.uri("record_edit", &parameters)?),
                ("context", "pages".to_string()),
            ]),
            label: shell.sl("LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:editPageProperties")?,
            show_label_text: true,
            ..Default::default()
        }
        .with_icon(view.icon("actions-page-open", IconSize::Small)?);
        Ok(Some(Button::Generic(button)))
    }

    /// `createLanguageSelector()`.
    fn create_language_selector(&self, view: &mut ModuleTemplate<'_, '_, '_>) -> Result<(), Error> {
        let context = self.page_context;
        if context.language_information.available_languages.len() <= 1 {
            return Ok(());
        }
        let view_mode = self.effective_view_mode()?;
        let comparison = view_mode == PageViewMode::LanguageComparisonView;
        let shell = self.shell;
        let url = |languages: &[i64]| -> Result<String, Error> {
            let parameters: Array = [
                ("id", Value::Int(context.page_id)),
                ("viewMode", Value::Int(view_mode as i64)),
                (
                    "languages",
                    Value::Array(languages.iter().map(|id| Value::Int(*id)).collect()),
                ),
            ]
            .into_iter()
            .collect();
            shell.uri("web_layout", &parameters)
        };
        let selector = crate::template::language_selector(
            view,
            context,
            comparison,
            &url,
            comparison
                && !context
                    .language_information
                    .existing_translations
                    .is_empty(),
        )?;
        view.doc_header.language_selector = Some(selector);
        Ok(())
    }

    /// `getNumberOfHiddenElements()`.
    fn number_of_hidden_elements(&self) -> Result<i64, Error> {
        let context = self.page_context;
        let comparison = self.effective_view_mode()? == PageViewMode::LanguageComparisonView;
        let mut languages = vec![-1];
        for language in &context.selected_language_ids {
            languages.push(*language);
            if comparison && *language > 0 && !context.is_default_language_selected() {
                languages.push(0);
            }
        }
        let mut unique: Vec<String> = Vec::new();
        for language in languages {
            if !unique.contains(&language.to_string()) {
                unique.push(language.to_string());
            }
        }
        let access_time = self.shell.scope.globals.access_time();
        let workspace = self
            .shell
            .scope
            .user
            .borrow()
            .as_ref()
            .map_or(0, |user| user.workspace.max(0));
        let mut restrictions = typo3_database::Restrictions::default();
        restrictions.add(typo3_database::Restriction::Deleted);
        restrictions.add(typo3_database::Restriction::Workspace {
            workspace_id: workspace,
            include_all_versioned_records: false,
        });
        let mut query = self.shell.scope.database.query_builder(restrictions);
        let parameter = query.create_named_parameter(context.page_id);
        let pid = query.expr().eq("pid", &parameter);
        query.count("uid").from("tt_content", None).and_where(pid);
        let language = query.expr().in_list("sys_language_uid", &unique);
        query.and_where(language);
        let expression = query.expr();
        let hidden = expression.neq("hidden", 0);
        let start = expression.and(vec![
            expression.neq("starttime", 0),
            expression.gt("starttime", access_time),
        ]);
        let end = expression.and(vec![
            expression.neq("endtime", 0),
            expression.lte("endtime", access_time),
        ]);
        query.and_where(expression.or(vec![hidden, start, end]));
        Ok(query
            .fetch_one_value()
            .map_err(typo3_authentication::database::database_error)?
            .map(|value| value.as_int())
            .unwrap_or(0))
    }

    /// `isPageEditable()`.
    pub fn is_page_editable(&self, language_id: i64) -> Result<bool, Error> {
        let Some(page) = &self.page_context.page_record else {
            return Ok(false);
        };
        if page.is_empty() {
            return Ok(false);
        }
        let utility = self.shell.utility();
        let schema = utility.schema("pages").expect("pages schema");
        if schema.is_read_only() {
            return Ok(false);
        }
        let scope = self.shell.scope;
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        if user.is_admin() {
            return Ok(true);
        }
        if schema.is_admin_only() {
            return Ok(false);
        }
        if let Some(field) = schema.edit_lock_field()
            && get(page, &field).is_some_and(Value::to_bool)
        {
            return Ok(false);
        }
        Ok(
            user.does_user_have_access(&scope.auth(), page, Permission::PAGE_EDIT)?
                && user.check_language_access(language_id)
                && user.check("tables_modify", "pages"),
        )
    }

    /// `isContentEditable()`.
    pub fn is_content_editable(&self, language_id: i64) -> Result<bool, Error> {
        let scope = self.shell.scope;
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        if user.is_admin() {
            return Ok(true);
        }
        let page = self.page_context.page_record.clone().unwrap_or_default();
        if get(&page, "editlock").is_some_and(Value::to_bool) {
            return Ok(false);
        }
        Ok(
            user.does_user_have_access(&scope.auth(), &page, Permission::CONTENT_EDIT)?
                && user.check("tables_modify", "tt_content")
                && user.check_language_access(language_id),
        )
    }

    /// `generateMessagesForCurrentPage()`.
    fn messages_for_current_page(&self) -> Result<Array, Error> {
        let shell = self.shell;
        let context = self.page_context;
        let mut boxes = Array::new();
        let primary = context.primary_language_id();
        let mut page = context
            .language_information
            .existing_translations
            .get(&primary)
            .cloned()
            .unwrap_or_default();
        if primary == 0 || page.is_empty() {
            page = context.page_record.clone().unwrap_or_default();
        }
        let doktype = get_int(&page, "doktype");
        let layout = "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:";
        let info_box = |message: String, state: Severity, title: Option<String>| {
            let mut entry = Array::new();
            if let Some(title) = title {
                entry.insert("title", title);
            }
            entry.insert("message", message);
            entry.insert("state", Value::object(state));
            Value::Array(entry)
        };
        let records_access = {
            let user = shell.scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            shell
                .modules()
                .access_granted("records", &shell.module_user(user)?)
        };
        if doktype == 254 && records_access {
            let go = shell.sl(&format!("{layout}goToRecordsModule"))?;
            boxes.push(info_box(
                format!(
                    "<p>{}</p><button type=\"button\" class=\"btn btn-primary\" data-dispatch-action=\"TYPO3.ModuleMenu.showModule\" data-dispatch-args-list=\"records\">{go}</button>",
                    shell.sl(&format!("{layout}goToListModuleMessage"))?
                ),
                Severity::Info,
                Some(go.clone()),
            ));
        }
        if doktype == 4 {
            boxes.push(self.shortcut_message(&page)?);
        }
        if doktype == 3 {
            return Err(Error::unsupported("the info box of link pages"));
        }
        let utility = shell.utility();
        let content_from = get(&page, "content_from_pid").filter(|value| value.to_bool());
        if let Some(content_from) = content_from {
            let content_page = typo3_backend_utility::record::get_record(
                &utility,
                "pages",
                content_from,
                "*",
                "",
                true,
            )?;
            match content_page {
                None => {
                    boxes.push(info_box(
                        sprintf(
                            &shell.sl(&format!("{layout}content_from_pid_invalid_title"))?,
                            &[&to_string(content_from)],
                        ),
                        Severity::Error,
                        None,
                    ));
                }
                Some(content_page) => {
                    let parameters: Array = [("id", content_from.clone())].into_iter().collect();
                    let link = shell.uri("web_layout", &parameters)?;
                    let title = typo3_backend_utility::record::get_record_title(
                        &utility,
                        "pages",
                        &content_page,
                        false,
                        true,
                    )?;
                    let title =
                        typo3_backend_utility::record::crop_to_title_length(&utility, &title, 0);
                    let anchor = format!(
                        "<a href=\"{}\">{} (PID {})</a>",
                        htmlspecialchars(&link),
                        htmlspecialchars(&title),
                        to_int(content_from)
                    );
                    boxes.push(info_box(
                        sprintf(
                            &shell.sl(&format!("{layout}content_from_pid_title"))?,
                            &[&anchor],
                        ),
                        Severity::Info,
                        None,
                    ));
                }
            }
        } else if context.page_id > 0 {
            let links = self.page_links_where_content_is_also_shown_on()?;
            if !links.is_empty() {
                boxes.push(info_box(
                    sprintf(
                        &shell.sl(&format!("{layout}content_on_pid_title"))?,
                        &[&links],
                    ),
                    Severity::Info,
                    None,
                ));
            }
        }
        Ok(boxes)
    }

    /// The info box of shortcut pages.
    fn shortcut_message(&self, page: &Array) -> Result<Value, Error> {
        let shell = self.shell;
        let layout = "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:";
        let mode = get_int(page, "shortcut_mode");
        let mut state = Severity::Error;
        let message = if mode != 0 || get(page, "shortcut").is_some_and(Value::to_bool) {
            let mut target = Array::new();
            let text = match mode {
                0 => {
                    target = self.visible_target(get_int(page, "shortcut"))?;
                    if target.is_empty() {
                        shell.sl(&format!(
                            "{layout}pageIsMisconfiguredOrNotAccessibleInternalLinkMessage"
                        ))?
                    } else {
                        String::new()
                    }
                }
                1 | 2 => {
                    return Err(Error::unsupported(
                        "shortcut pages to the first subpage or the parent page",
                    ));
                }
                _ => htmlspecialchars(
                    &shell.sl(&format!("{layout}pageIsMisconfiguredInternalLinkMessage"))?,
                ),
            };
            let mut text = htmlspecialchars(&text);
            if !target.is_empty() {
                let utility = shell.utility();
                let target_uid = get_int(&target, "uid");
                let parameters: Array = [("id", Value::Int(target_uid))].into_iter().collect();
                let link = shell.uri("web_layout", &parameters)?;
                let path = typo3_backend_utility::record::get_record_path(
                    &utility,
                    target_uid,
                    &utility.page_perms_clause(Permission::PAGE_SHOW),
                    1000,
                )?;
                let linked = format!(
                    "<a href=\"{}\">{}</a>",
                    htmlspecialchars(&link),
                    htmlspecialchars(&path)
                );
                text.push_str(&sprintf(
                    &htmlspecialchars(&shell.sl(&format!("{layout}pageIsInternalLinkMessage"))?),
                    &[&linked],
                ));
                let label = typo3_backend_utility::processed_value::label_for_field_value(
                    &utility,
                    "pages",
                    "shortcut_mode",
                    &mode.to_string(),
                    page,
                    &Array::new(),
                )?;
                text.push_str(&format!(" ({})", htmlspecialchars(&shell.sl(&label)?)));
                state = Severity::Info;
            }
            text
        } else {
            htmlspecialchars(
                &shell.sl(&format!("{layout}pageIsMisconfiguredInternalLinkMessage"))?,
            )
        };
        let entry: Array = [
            ("message", Value::from(message)),
            ("state", Value::object(state)),
        ]
        .into_iter()
        .collect();
        Ok(Value::Array(entry))
    }

    /// `getTargetPageIfVisible($pageRepository->getPage($uid, true))`.
    fn visible_target(&self, uid: i64) -> Result<Array, Error> {
        let scope = self.shell.scope;
        let globals = typo3_page::Globals {
            sim_exec_time: scope.globals.exec_time,
            sim_access_time: scope.globals.access_time(),
            enable_mount_pids: false,
            hide_pages_if_not_translated_by_default: false,
        };
        let repository = typo3_page::PageRepository::new(
            &scope.instance.connection,
            &scope.instance.tca,
            typo3_page::Context {
                events: scope.instance.events.clone(),
                ..Default::default()
            },
            globals,
        );
        let record = repository.get_page(uid, true).map_err(|error| {
            Error::exception("RuntimeException", error.code as i64, error.message)
        })?;
        let page = crate::page_layout::page_record_to_array(&record);
        if get(&page, "hidden").is_some_and(Value::to_bool) {
            return Ok(Array::new());
        }
        Ok(page)
    }

    /// `getPageLinksWhereContentIsAlsoShownOn()`.
    fn page_links_where_content_is_also_shown_on(&self) -> Result<String, Error> {
        let shell = self.shell;
        let mut restrictions = typo3_database::Restrictions::default();
        restrictions.add(typo3_database::Restriction::Deleted);
        let mut query = shell.scope.database.query_builder(restrictions);
        let parameter = query.create_named_parameter(self.page_context.page_id);
        let condition = query.expr().eq("content_from_pid", &parameter);
        query
            .select(&["*"])
            .from("pages", None)
            .and_where(condition);
        let utility = shell.utility();
        let mut links = Vec::new();
        for row in query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?
        {
            let row = typo3_authentication::row_to_array(&row);
            let parameters: Array = [("id", get(&row, "uid").cloned().unwrap_or(Value::Null))]
                .into_iter()
                .collect();
            let link = shell.uri("web_layout", &parameters)?;
            let title = typo3_backend_utility::record::get_record_title(
                &utility, "pages", &row, false, true,
            )?;
            let title = typo3_backend_utility::record::crop_to_title_length(&utility, &title, 0);
            links.push(format!(
                "<a href=\"{}\">{} (PID {})</a>",
                htmlspecialchars(&link),
                htmlspecialchars(&title),
                get_int(&row, "uid")
            ));
        }
        Ok(links.join(", "))
    }

    fn create_page_layout_context(&self) -> Result<PageLayoutContext, Error> {
        layout::create_page_layout_context(self)
    }
}

/// A record of `typo3-page` as PHP array.
pub(crate) fn page_record_to_array(record: &typo3_page::Record) -> Array {
    record
        .iter()
        .map(|(name, field)| {
            let value = match field {
                typo3_page::Field::Null => Value::Null,
                typo3_page::Field::Bool(b) => Value::Bool(*b),
                typo3_page::Field::Int(i) => Value::Int(*i),
                typo3_page::Field::Float(f) => Value::Float(*f),
                typo3_page::Field::Text(text) => Value::from(text.as_str()),
                typo3_page::Field::Array(inner) => Value::Array(page_record_to_array(inner)),
                typo3_page::Field::Page(inner) => Value::Array(page_record_to_array(inner)),
            };
            (Key::from_bytes(name.as_bytes()), value)
        })
        .collect()
}
