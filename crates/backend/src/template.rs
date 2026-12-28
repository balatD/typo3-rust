//! `ModuleTemplate` with the `DocHeaderComponent`: the `ButtonBar` and its buttons
//! (`GenericButton`, `LinkButton`, `DropDownButton` with its items, `ShortcutButton`), the
//! automatic reload and shortcut buttons, the menu of the `MenuRegistry`, the language selector
//! (`LanguageSelectorBuilder`), flash messages, and `RecordIdentityRenderer`.
//!
//! Buttons are rendered while the template renders them, as upstream, since rendering loads
//! JavaScript modules into the page renderer.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_fluid_typo3::icon::{Icon, IconFactory, IconSize};
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_frontend::Response;
use typo3_page_renderer::PageRenderer;
use typo3_php::{Array, Object, Value};

use crate::Error;
use crate::event::{BackendLabels, BackendUris, HeaderButton, ModifyButtonBarEvent};
use crate::page_context::{LanguageStatus, PageContext};
use crate::php::{htmlspecialchars, path, to_string};
use crate::routing::ReferenceType;
use crate::shell::Shell;
use crate::view::{fluid_error, value_string};

/// Attributes in insertion order; setting an existing one keeps its position (PHP arrays).
#[derive(Debug, Clone, Default)]
pub(crate) struct Attributes(IndexMap<String, String>);

impl Attributes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, name: &str, value: impl Into<String>) -> &mut Self {
        self.0.insert(name.to_string(), value.into());
        self
    }

    /// `$attributes[$name] ??= $value`.
    pub fn set_default(&mut self, name: &str, value: &str) {
        self.0
            .entry(name.to_string())
            .or_insert_with(|| value.to_string());
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    /// The attributes in order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &String)> {
        self.0.iter()
    }

    /// `GeneralUtility::implodeAttributes($attributes, true)`.
    pub fn implode(&self) -> String {
        let list: Vec<(String, String)> = self
            .0
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        typo3_backend_utility::php::implode_attributes(&list)
    }
}

impl<const N: usize> From<[(&str, String); N]> for Attributes {
    fn from(attributes: [(&str, String); N]) -> Self {
        let mut out = Self::new();
        for (name, value) in attributes {
            out.set(name, value);
        }
        out
    }
}

/// What rendering a button needs.
#[derive(Clone)]
pub(crate) struct ButtonEnvironment {
    pub icons: Rc<IconFactory>,
    pub renderer: Rc<RefCell<PageRenderer>>,
}

impl ButtonEnvironment {
    fn icon(&self, identifier: &str) -> Result<String, Error> {
        self.icons
            .get_icon(identifier, IconSize::Small, None, None)
            .and_then(|icon| icon.render(None))
            .map_err(fluid_error)
    }

    fn load(&self, module: &str) -> Result<(), Error> {
        self.renderer
            .borrow_mut()
            .load_java_script_module(module)
            .map_err(crate::page::page_renderer_error)
    }
}

fn render_icon(icon: &Option<Rc<Icon>>) -> Result<String, Error> {
    match icon {
        Some(icon) => icon.render(None).map_err(fluid_error),
        None => Ok(String::new()),
    }
}

/// `GenericButton`.
#[derive(Debug, Clone)]
pub(crate) struct GenericButton {
    pub tag: String,
    pub icon: Option<Rc<Icon>>,
    pub label: String,
    pub title: Option<String>,
    pub href: Option<String>,
    pub classes: String,
    pub attributes: Attributes,
    pub show_label_text: bool,
    pub disabled: bool,
    /// `ButtonSize::MEDIUM` instead of the default `SMALL`.
    pub medium: bool,
}

/// The class of `ButtonSize`.
fn size_class(medium: bool) -> &'static str {
    if medium { "" } else { "btn-sm" }
}

impl Default for GenericButton {
    fn default() -> Self {
        Self {
            tag: "button".into(),
            icon: None,
            label: String::new(),
            title: None,
            href: None,
            classes: String::new(),
            attributes: Attributes::new(),
            show_label_text: false,
            disabled: false,
            medium: false,
        }
    }
}

impl GenericButton {
    /// `setIcon()`: icons of buttons are small.
    pub fn with_icon(mut self, icon: Rc<Icon>) -> Self {
        icon.set_size(IconSize::Small);
        self.icon = Some(icon);
        self
    }

    /// `render()`.
    pub fn render(&self) -> Result<String, Error> {
        let mut attributes = self.attributes.clone();
        if self.tag == "button" {
            attributes.set_default("type", "button");
        }
        attributes.set(
            "class",
            format!(
                "btn {} btn-default {}",
                size_class(self.medium),
                self.classes
            )
            .trim_end()
            .to_string(),
        );
        if let Some(href) = self
            .href
            .as_ref()
            .filter(|href| !href.is_empty() && *href != "0")
        {
            attributes.set("href", href.clone());
        }
        let title = self.title.clone().unwrap_or_else(|| self.label.clone());
        if !title.is_empty() && title != "0" {
            attributes.set("title", title);
        }
        if self.disabled {
            attributes.set("disabled", "disabled");
        }
        Ok(format!(
            "<{tag} {}>{}{}</{tag}>",
            attributes.implode(),
            render_icon(&self.icon)?,
            htmlspecialchars(if self.show_label_text {
                &self.label
            } else {
                ""
            }),
            tag = self.tag
        ))
    }
}

/// `LinkButton`.
#[derive(Debug, Clone, Default)]
pub(crate) struct LinkButton {
    pub href: String,
    pub title: String,
    pub icon: Option<Rc<Icon>>,
    pub classes: String,
    pub show_label_text: bool,
    pub disabled: bool,
    pub attributes: Attributes,
    /// `ButtonSize::MEDIUM` instead of the default `SMALL`.
    pub medium: bool,
}

impl LinkButton {
    /// `render()`.
    pub fn render(&self) -> Result<String, Error> {
        let mut attributes = Attributes::from([
            ("role", "button".to_string()),
            ("href", self.href.clone()),
            (
                "class",
                format!(
                    "btn {} btn-default {}",
                    size_class(self.medium),
                    self.classes
                ),
            ),
            ("title", self.title.clone()),
        ]);
        for (name, value) in &self.attributes.0 {
            attributes.set(name, value.clone());
        }
        let label = if self.show_label_text {
            format!(" {}", self.title)
        } else {
            String::new()
        };
        if self.disabled {
            attributes.set("tabindex", "-1");
            attributes.set("aria-disabled", "true");
            let class = format!("{} disabled", attributes.get("class").unwrap_or_default());
            attributes.set("class", class);
        }
        Ok(format!(
            "<a {}>{}{}</a>",
            attributes.implode(),
            render_icon(&self.icon)?,
            htmlspecialchars(&label)
        ))
    }
}

/// The kinds of dropdown items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DropDownKind {
    Item,
    Radio,
    Toggle,
    Generic,
    Divider,
    Header,
}

/// `AbstractDropDownItem` and its kinds.
#[derive(Debug, Clone)]
pub(crate) struct DropDownItem {
    pub kind: DropDownKind,
    pub tag: String,
    pub icon: Option<Rc<Icon>>,
    pub label: Option<String>,
    pub title: Option<String>,
    pub href: Option<String>,
    pub attributes: Attributes,
    pub active: bool,
}

impl DropDownItem {
    pub fn new(kind: DropDownKind) -> Self {
        Self {
            kind,
            tag: "a".into(),
            icon: None,
            label: None,
            title: None,
            href: None,
            attributes: Attributes::new(),
            active: false,
        }
    }

    /// `setIcon()`: icons of dropdown items are small.
    pub fn with_icon(mut self, icon: Rc<Icon>) -> Self {
        icon.set_size(IconSize::Small);
        self.icon = Some(icon);
        self
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn with_href(mut self, href: impl Into<String>) -> Self {
        self.href = Some(href.into());
        self
    }

    pub fn with_active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    fn attributes_string(&self, attributes: &Attributes) -> String {
        let mut attributes = attributes.clone();
        if self.tag == "button" {
            attributes.set_default("type", "button");
        }
        let class = format!(
            "dropdown-item dropdown-item-spaced {}",
            attributes.get("class").unwrap_or_default()
        );
        attributes.set("class", class.trim_end().to_string());
        if self.active {
            attributes.set("aria-selected", "true");
        }
        if let Some(href) = self
            .href
            .as_ref()
            .filter(|href| !href.is_empty() && *href != "0")
        {
            attributes.set("href", href.clone());
        }
        if let Some(title) = self
            .title
            .clone()
            .or_else(|| self.label.clone())
            .filter(|title| !title.is_empty() && title != "0")
        {
            attributes.set("title", title);
        }
        attributes.implode()
    }

    /// `render()`.
    pub fn render(&self, environment: &ButtonEnvironment) -> Result<String, Error> {
        let label = htmlspecialchars(self.label.as_deref().unwrap_or_default());
        Ok(match self.kind {
            DropDownKind::Divider => "<hr class=\"dropdown-divider\">".to_string(),
            DropDownKind::Header => format!(
                "<h6 class=\"dropdown-header\">{}</h6>",
                htmlspecialchars(self.label.as_deref().unwrap_or_default().trim())
            ),
            DropDownKind::Radio => {
                let status = if self.active {
                    format!(
                        "<span class=\"text-primary\">{}</span>",
                        environment.icon("actions-dot")?
                    )
                } else {
                    environment.icon("empty-empty")?
                };
                format!(
                    "<{tag} {}>{status}{}{label}</{tag}>",
                    self.attributes_string(&self.attributes),
                    render_icon(&self.icon)?,
                    tag = self.tag
                )
            }
            DropDownKind::Toggle => {
                let mut attributes = self.attributes.clone();
                attributes.set(
                    "data-dropdowntoggle-status",
                    if self.active { "active" } else { "inactive" },
                );
                format!(
                    "<{tag} {}><span class=\"dropdown-item-status\"></span>{}{label}</{tag}>",
                    self.attributes_string(&attributes),
                    render_icon(&self.icon)?,
                    tag = self.tag
                )
            }
            DropDownKind::Item | DropDownKind::Generic => format!(
                "<{tag} {}>{}{label}</{tag}>",
                self.attributes_string(&self.attributes),
                render_icon(&self.icon)?,
                tag = self.tag
            ),
        })
    }
}

/// `DropDownButton`.
#[derive(Debug, Clone, Default)]
pub(crate) struct DropDownButton {
    pub icon: Option<Rc<Icon>>,
    pub label: String,
    pub title: Option<String>,
    pub items: Vec<DropDownItem>,
    pub show_label_text: bool,
    pub show_active_label_text: bool,
    pub disabled: bool,
    /// `ButtonSize::MEDIUM` instead of the default `SMALL`.
    pub medium: bool,
}

impl DropDownButton {
    /// `setIcon()`: icons of buttons are small.
    pub fn with_icon(mut self, icon: Rc<Icon>) -> Self {
        icon.set_size(IconSize::Small);
        self.icon = Some(icon);
        self
    }

    /// `isValid()`.
    pub fn is_valid(&self) -> bool {
        !self.label.is_empty()
            && self.label != "0"
            && (self.show_label_text || self.icon.is_some())
            && !self.items.is_empty()
    }

    fn render(&self, environment: &ButtonEnvironment) -> Result<String, Error> {
        let active = self
            .items
            .iter()
            .find(|item| item.kind == DropDownKind::Radio && item.active);
        let mut attributes = Attributes::from([
            ("type", "button".to_string()),
            (
                "class",
                format!(
                    "btn {} btn-default dropdown-toggle",
                    size_class(self.medium)
                ),
            ),
            ("data-bs-toggle", "dropdown".to_string()),
            ("aria-expanded", "false".to_string()),
        ]);
        if self.disabled {
            attributes.set("disabled", "disabled");
        }
        let title = self.title.clone().unwrap_or_else(|| self.label.clone());
        let mut label = String::new();
        if self.show_label_text {
            label = match active.filter(|_| self.show_active_label_text) {
                Some(active) => format!(
                    "<span class=\"visually-hidden\">{}:</span> {}",
                    htmlspecialchars(&self.label),
                    htmlspecialchars(active.label.as_deref().unwrap_or_default())
                ),
                None => htmlspecialchars(&self.label),
            };
        } else {
            let text = match active.filter(|_| self.show_active_label_text) {
                Some(active) => htmlspecialchars(&format!(
                    "{title}: {}",
                    active.label.as_deref().unwrap_or_default()
                )),
                None => title.clone(),
            };
            attributes.set("aria-label", text.clone());
            attributes.set("title", text);
        }
        let icon = match active.and_then(|active| active.icon.clone()) {
            Some(icon) => icon.render(None).map_err(fluid_error)?,
            None => render_icon(&self.icon)?,
        };
        let separator = if !icon.is_empty() && !label.is_empty() {
            " "
        } else {
            ""
        };
        let mut items = String::new();
        for item in &self.items {
            items.push_str(&format!("<li>{}</li>", item.render(environment)?));
        }
        Ok(format!(
            "<div class=\"btn-group\"><button {}>{icon}{separator}{label}</button><ul class=\"dropdown-menu\">{items}</ul></div>",
            attributes.implode()
        ))
    }
}

/// `ShortcutButton` with what its rendering reads of the user and the router.
#[derive(Debug, Clone)]
pub(crate) struct ShortcutButton {
    pub route: String,
    pub display_name: String,
    /// The JSON of the arguments without `route` and `returnUrl`.
    pub encoded_arguments: String,
    pub can_create_bookmark: bool,
    pub copy_url_to_clipboard: bool,
    /// `buildUriFromRoute($route, $arguments, SHAREABLE_URL)`.
    pub shareable_url: String,
    pub copy_label: String,
    pub share_label: String,
    pub disabled: bool,
}

impl ShortcutButton {
    fn render(&self, environment: &ButtonEnvironment) -> Result<String, Error> {
        if !self.can_create_bookmark && !self.copy_url_to_clipboard {
            return Ok(String::new());
        }
        if self.can_create_bookmark && !self.copy_url_to_clipboard {
            environment.load("@typo3/backend/bookmark/element/bookmark-button-element.js")?;
            let attributes = Attributes::from([
                ("class", "btn btn-default btn-sm".to_string()),
                ("route", self.route.clone()),
                ("arguments", self.encoded_arguments.clone()),
                ("display-name", self.display_name.clone()),
                ("hide-label-text", "true".to_string()),
            ]);
            return Ok(format!(
                "<typo3-backend-bookmark-button {}></typo3-backend-bookmark-button>",
                attributes.implode()
            ));
        }
        let mut items = Vec::new();
        if self.can_create_bookmark {
            environment.load("@typo3/backend/bookmark/element/bookmark-button-element.js")?;
            let mut item = DropDownItem::new(DropDownKind::Generic);
            item.tag = "typo3-backend-bookmark-button".into();
            item.attributes = Attributes::from([
                ("route", self.route.clone()),
                ("arguments", self.encoded_arguments.clone()),
                ("display-name", self.display_name.clone()),
            ]);
            items.push(item);
        }
        if self.copy_url_to_clipboard {
            environment.load("@typo3/backend/copy-to-clipboard.js")?;
            let mut item =
                DropDownItem::new(DropDownKind::Item).with_label(self.copy_label.clone());
            item.tag = "typo3-copy-to-clipboard".into();
            item.attributes = Attributes::from([("text", self.shareable_url.clone())]);
            let icon = environment
                .icons
                .get_icon("actions-link", IconSize::Small, None, None)
                .map_err(fluid_error)?;
            items.push(item.with_icon(icon));
        }
        let icon = environment
            .icons
            .get_icon("actions-share-alt", IconSize::Small, None, None)
            .map_err(fluid_error)?;
        DropDownButton {
            label: self.share_label.clone(),
            disabled: self.disabled,
            items,
            ..Default::default()
        }
        .with_icon(icon)
        .render(environment)
    }
}

/// `InputButton`.
#[derive(Debug, Clone, Default)]
pub(crate) struct InputButton {
    pub name: String,
    pub value: String,
    pub title: String,
    pub form: String,
    pub classes: String,
    pub icon: Option<Rc<Icon>>,
    pub show_label_text: bool,
    pub disabled: bool,
    pub attributes: Attributes,
}

impl InputButton {
    pub fn with_icon(mut self, icon: Rc<Icon>) -> Self {
        icon.set_size(IconSize::Small);
        self.icon = Some(icon);
        self
    }

    pub fn render(&self) -> Result<String, Error> {
        let mut attributes = Attributes::from([
            ("name", self.name.clone()),
            ("class", format!("btn btn-sm btn-default {}", self.classes)),
            ("value", self.value.clone()),
            ("title", self.title.clone()),
            ("form", self.form.trim().to_string()),
        ]);
        if self.disabled {
            attributes.set("disabled", "disabled");
        }
        for (name, value) in &self.attributes.0 {
            attributes.set(name, value.clone());
        }
        let label = if self.show_label_text {
            format!(" {}", self.title)
        } else {
            String::new()
        };
        Ok(format!(
            "<button {}>{}{}</button>",
            attributes.implode(),
            render_icon(&self.icon)?,
            htmlspecialchars(&label)
        ))
    }
}

/// A button of the button bar.
#[derive(Debug, Clone)]
pub(crate) enum Button {
    Generic(GenericButton),
    Link(LinkButton),
    DropDown(DropDownButton),
    Shortcut(ShortcutButton),
    Input(InputButton),
}

impl Button {
    fn classes(&self) -> &str {
        match self {
            Button::Generic(button) => &button.classes,
            Button::Link(button) => &button.classes,
            Button::Input(button) => &button.classes,
            Button::DropDown(_) | Button::Shortcut(_) => "",
        }
    }

    pub fn render(&self, environment: &ButtonEnvironment) -> Result<String, Error> {
        match self {
            Button::Generic(button) => button.render(),
            Button::Link(button) => button.render(),
            Button::DropDown(button) => button.render(environment),
            Button::Shortcut(button) => button.render(environment),
            Button::Input(button) => button.render(),
        }
    }
}

/// A button as Fluid sees it: rendered by `__toString()` while the template renders.
struct RenderedButton {
    button: Button,
    environment: ButtonEnvironment,
    error: RefCell<Option<Error>>,
}

impl Object for RenderedButton {
    fn class_name(&self) -> &str {
        match &self.button {
            Button::Generic(_) => {
                "TYPO3\\CMS\\Backend\\Template\\Components\\Buttons\\GenericButton"
            }
            Button::Link(_) => "TYPO3\\CMS\\Backend\\Template\\Components\\Buttons\\LinkButton",
            Button::DropDown(_) => {
                "TYPO3\\CMS\\Backend\\Template\\Components\\Buttons\\DropDownButton"
            }
            Button::Shortcut(_) => {
                "TYPO3\\CMS\\Backend\\Template\\Components\\Buttons\\Action\\ShortcutButton"
            }
            Button::Input(_) => "TYPO3\\CMS\\Backend\\Template\\Components\\Buttons\\InputButton",
        }
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        match self.button.render(&self.environment) {
            Ok(html) => Some(html.into_bytes()),
            Err(error) => {
                *self.error.borrow_mut() = Some(error);
                Some(Vec::new())
            }
        }
    }
}

/// A menu of the `MenuRegistry` (`Menu` with its `MenuItem`s).
#[derive(Debug, Clone, Default)]
pub(crate) struct Menu {
    pub label: String,
    /// Title, href and whether the item is active.
    pub items: Vec<(String, String, bool)>,
}

/// The breadcrumb of the document header.
#[derive(Debug, Clone, Default)]
pub(crate) enum Breadcrumb {
    #[default]
    None,
    /// `setPageBreadcrumb()`.
    Page(Array),
    /// The nodes of a breadcrumb context the controller resolved (`setBreadcrumbContext()`).
    Nodes(Array),
}

/// `DocHeaderComponent`.
#[derive(Debug, Clone)]
pub(crate) struct DocHeader {
    pub enabled: bool,
    /// Position, group, buttons.
    buttons: IndexMap<String, BTreeMap<i64, Vec<Button>>>,
    pub breadcrumb: Breadcrumb,
    pub language_selector: Option<Button>,
    pub menu: Option<Menu>,
    pub shortcut: Option<ShortcutButton>,
    pub automatic_reload_button: bool,
}

impl Default for DocHeader {
    fn default() -> Self {
        Self {
            enabled: true,
            buttons: IndexMap::new(),
            breadcrumb: Breadcrumb::None,
            language_selector: None,
            menu: None,
            shortcut: None,
            automatic_reload_button: true,
        }
    }
}

impl DocHeader {
    /// `ButtonBar::addButton($button, $position, $group)`.
    pub fn add_button(&mut self, button: Button, position: &str, group: i64) {
        let (position, group) = match &button {
            Button::Shortcut(_) => ("right", 91),
            _ => (position, group),
        };
        self.buttons
            .entry(position.to_string())
            .or_default()
            .entry(group)
            .or_default()
            .push(button);
    }
}

/// `ModuleTemplate`.
pub(crate) struct ModuleTemplate<'h, 's, 'a> {
    pub shell: &'h Shell<'s, 'a>,
    pub module_name: String,
    /// `setModuleId()`.
    pub module_id: String,
    title: String,
    pub doc_header: DocHeader,
    pub module_class: String,
    pub form_tag: String,
    pub ui_block: bool,
    /// `ModuleLayout` ("wide" or "normal").
    pub layout: &'static str,
    /// Whether the view shares the icon instances the controller created (as upstream, where the
    /// view exists from the start of the action).
    pub shared_icons: bool,
    /// The queue the module layout shows (`setFlashMessageQueue()`).
    pub flash_message_queue: String,
    /// Adds attributes to the rendering context of the view.
    pub prepare_context: Option<PrepareContext>,
}

type PrepareContext = Box<dyn Fn(&typo3_fluid::RenderingContext) -> Result<(), Error>>;

impl<'h, 's, 'a> ModuleTemplate<'h, 's, 'a> {
    /// `ModuleTemplateFactory::create()` with `setUpBasicPageRendererForBackend()`.
    pub fn new(shell: &'h Shell<'s, 'a>, module: &str) -> Result<Self, Error> {
        {
            let mut renderer = shell.renderer.borrow_mut();
            crate::page::set_up_basic_page_renderer(
                shell.scope,
                shell.request,
                &mut renderer,
                shell.locale.name(),
            )?;
        }
        Ok(Self::with_prepared_renderer(shell, module))
    }

    /// A template for a page renderer that is set up already.
    pub fn with_prepared_renderer(shell: &'h Shell<'s, 'a>, module: &str) -> Self {
        Self {
            shell,
            module_name: module.to_string(),
            module_id: String::new(),
            title: String::new(),
            doc_header: DocHeader::default(),
            module_class: String::new(),
            form_tag: String::new(),
            ui_block: false,
            layout: "wide",
            shared_icons: false,
            flash_message_queue: crate::data_handler::FLASH_MESSAGES.to_string(),
            prepare_context: None,
        }
    }

    /// `setTitle($title, $context)`.
    pub fn set_title(&mut self, title: &str, context: &str) {
        self.title = if context.is_empty() {
            title.to_string()
        } else {
            format!("{title} · {context}")
        };
    }

    /// `addFlashMessage()`.
    pub fn add_flash_message(
        &self,
        message: &str,
        title: &str,
        severity: Severity,
        store_in_session: bool,
    ) {
        self.shell.flash_messages.enqueue(
            "core.template.flashMessages",
            FlashMessage {
                message: message.to_string(),
                title: title.to_string(),
                severity,
                store_in_session,
            },
        );
    }

    /// `setShortcutContext()`.
    pub fn set_shortcut_context(
        &mut self,
        route: &str,
        display_name: &str,
        arguments: &Array,
    ) -> Result<(), Error> {
        let shell = self.shell;
        let utility = shell.utility();
        let mut stored = arguments.clone();
        stored.remove(&typo3_php::Key::from("route"));
        stored.remove(&typo3_php::Key::from("returnUrl"));
        self.doc_header.shortcut = Some(ShortcutButton {
            route: route.to_string(),
            display_name: display_name.to_string(),
            encoded_arguments: crate::shell::json(&Value::Array(stored.clone()), 0),
            can_create_bookmark: typo3_backend_utility::access::may_make_shortcut(&utility)?,
            copy_url_to_clipboard: true,
            shareable_url: shell.uri.build(route, &stored, ReferenceType::Shareable)?,
            copy_label: shell.sl(
                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.copyCurrentUrl",
            )?,
            share_label: shell
                .sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.share")?,
            disabled: false,
        });
        Ok(())
    }

    /// `ComponentFactory::createViewButton($previewDataAttributes)`.
    pub fn view_button(&self, preview_attributes: &[(String, String)]) -> Result<Button, Error> {
        let mut attributes = Attributes::new();
        attributes.set("type", "button");
        for (name, value) in preview_attributes {
            attributes.set(&format!("data-{name}"), value.clone());
        }
        let icon = self.icon("actions-view-page", IconSize::Small)?;
        Ok(Button::Generic(
            GenericButton {
                tag: "button".into(),
                attributes,
                disabled: preview_attributes.is_empty(),
                label: self.shell.sl(
                    "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.showPage",
                )?,
                show_label_text: true,
                ..Default::default()
            }
            .with_icon(icon),
        ))
    }

    /// `ComponentFactory::createQrCodeButton($previewUrl)`.
    pub fn qr_code_button(&self, uri: &str) -> Result<Button, Error> {
        const LABEL: &str =
            "LLL:EXT:backend/Resources/Private/Language/locallang_layout.xlf:showPageQrCode";
        let shell = self.shell;
        shell
            .renderer
            .borrow_mut()
            .load_java_script_module("@typo3/backend/element/qrcode-modal-button.js")
            .map_err(crate::page::page_renderer_error)?;
        let label = shell.sl(LABEL)?;
        let button = GenericButton {
            tag: "typo3-qrcode-modal-button".into(),
            label: label.clone(),
            title: Some(label),
            attributes: Attributes::from([
                ("content", uri.to_string()),
                ("modal-title", shell.sl(&format!("{LABEL}.modalTitle"))?),
                ("show-url", "1".to_string()),
            ]),
            disabled: uri.is_empty(),
            ..Default::default()
        };
        Ok(Button::Generic(button.with_icon(
            self.icon("actions-qrcode", IconSize::Small)?,
        )))
    }

    /// `makeDocHeaderModuleMenu()`: the modules next to this one, or below it.
    pub fn add_module_menu(&mut self, parameters: &Array) -> Result<(), Error> {
        let shell = self.shell;
        let registry = &shell.scope.backend.modules;
        let parent = registry.parent(&self.module_name);
        let identifier = parent
            .filter(|parent| registry.parent(parent).is_some())
            .unwrap_or(&self.module_name);
        let menu = {
            let user = shell.scope.user.borrow();
            let user = shell.module_user(user.as_ref().expect("backend user"))?;
            shell.modules().module_for_menu(identifier, &user)
        };
        let Some(menu) = menu.filter(|menu| !menu.sub_modules.is_empty()) else {
            return Ok(());
        };
        let label = |key: &str| shell.sl(&format!("backend.messages:moduleMenu.dropdown.{key}"));
        let mut button = DropDownButton {
            label: label("label")?,
            show_active_label_text: true,
            show_label_text: true,
            ..Default::default()
        };
        let mut entries = Vec::new();
        if crate::module_overview::has_overview(shell.scope, &menu.identifier) {
            entries.push((menu.identifier.clone(), label("overview")?));
        }
        for module in &menu.sub_modules {
            let definition = registry.module(&module.identifier).expect("registered module");
            entries.push((module.identifier.clone(), shell.sl(&definition.title)?));
        }
        for (identifier, title) in entries {
            button.items.push(
                DropDownItem::new(DropDownKind::Radio)
                    .with_href(shell.uri(&identifier, parameters)?)
                    .with_label(title)
                    .with_active(identifier == self.module_name),
            );
        }
        if button.items.len() > 1 {
            self.doc_header
                .add_button(Button::DropDown(button), "left", 0);
        }
        Ok(())
    }

    /// `IconFactory::getIcon()`.
    pub fn icon(&self, identifier: &str, size: IconSize) -> Result<Rc<Icon>, Error> {
        self.shell
            .scope
            .backend
            .icon_factory
            .get_icon(identifier, size, None, None)
            .map_err(fluid_error)
    }

    /// `ModifyButtonBarEvent`.
    fn dispatch_buttons(&mut self) -> Result<(), Error> {
        let shell = self.shell;
        let core = |button: &Button| HeaderButton::Core {
            classes: button.classes().to_string(),
        };
        let groups = |groups: &BTreeMap<i64, Vec<Button>>| {
            let groups = groups.iter();
            groups
                .map(|(group, list)| (*group, list.iter().map(core).collect()))
                .collect()
        };
        let buttons = self.doc_header.buttons.iter();
        let buttons = buttons.map(|(position, list)| (position.clone(), groups(list)));
        let (instance, request) = (shell.scope.instance, shell.request);
        let event = instance.events.dispatch(|| {
            let return_url = path(&request.query, &["returnUrl"]).map(to_string);
            let return_url = crate::simple_data_handler::sanitize_local_url(
                &return_url.unwrap_or_default(),
                request,
                &instance.environment,
            );
            let route = request.route.as_ref();
            ModifyButtonBarEvent {
                buttons: buttons.collect(),
                java_script_modules: Vec::new(),
                route: route.map_or(String::new(), |result| result.route.identifier.clone()),
                query: request.query.clone(),
                return_url: match return_url.as_str() {
                    "" | "0" => request.normalized_params.request_uri.clone(),
                    _ => return_url,
                },
                uris: BackendUris(shell.uri.clone()),
                labels: BackendLabels {
                    localization: shell.scope.backend.localization.clone(),
                    locale: shell.locale.clone(),
                },
            }
        })?;
        let Some(event) = event else {
            return Ok(());
        };
        for module in &event.java_script_modules {
            let mut renderer = shell.renderer.borrow_mut();
            renderer
                .load_java_script_module(module)
                .map_err(crate::page::page_renderer_error)?;
        }
        for (position, groups) in event.buttons {
            for (group, list) in groups {
                let groups = self.doc_header.buttons.entry(position.clone()).or_default();
                let old = groups.remove(&group).unwrap_or_default();
                let mut new = Vec::new();
                for (index, button) in list.into_iter().enumerate() {
                    match button {
                        HeaderButton::Core { .. } => new.extend(old.get(index).cloned()),
                        HeaderButton::Link { icon, title, href } => {
                            new.push(Button::Link(LinkButton {
                                href,
                                title: shell.sl(&title)?,
                                icon: Some(self.icon(&icon, IconSize::Small)?),
                                show_label_text: true,
                                ..Default::default()
                            }));
                        }
                        HeaderButton::Element {
                            tag,
                            icon,
                            label,
                            attributes: values,
                        } => {
                            let mut attributes = Attributes::new();
                            for (name, value) in values {
                                attributes.set(&name, value);
                            }
                            new.push(Button::Generic(GenericButton {
                                tag,
                                icon: Some(self.icon(&icon, IconSize::Small)?),
                                label,
                                attributes,
                                show_label_text: true,
                                ..Default::default()
                            }));
                        }
                    }
                }
                let groups = self.doc_header.buttons.entry(position.clone()).or_default();
                groups.insert(group, new);
            }
        }
        Ok(())
    }

    /// `ModuleTemplate::renderResponse()` of a template file (below the template root paths)
    /// or of Fluid source.
    pub fn render_response(
        mut self,
        template: Option<&str>,
        source: Option<&str>,
        variables: Array,
    ) -> Result<Response, Error> {
        let shell = self.shell;
        let scope = shell.scope;
        let request = shell.request;
        let view = if self.shared_icons {
            shell.view_keeping_icons()?
        } else {
            shell.view()?
        };
        if let Some(prepare) = &self.prepare_context {
            prepare(&view.rendering_context())?;
        }
        let environment = ButtonEnvironment {
            icons: scope.backend.icon_factory.clone(),
            renderer: shell.renderer.clone(),
        };
        // docHeaderContent(): the menu, then the automatic reload and shortcut buttons
        if let Some(menu) = self.doc_header.menu.take()
            && menu.items.len() >= 2
        {
            let mut label = menu.label.clone();
            let mut button = DropDownButton {
                show_active_label_text: true,
                show_label_text: true,
                ..Default::default()
            };
            for (title, href, active) in &menu.items {
                if label.is_empty() {
                    label = title.clone();
                }
                button.items.push(
                    DropDownItem::new(DropDownKind::Radio)
                        .with_href(href.clone())
                        .with_label(title.clone())
                        .with_active(*active),
                );
            }
            button.label = label;
            self.doc_header
                .add_button(Button::DropDown(button), "left", 0);
        }
        if self.doc_header.automatic_reload_button {
            let reload = LinkButton {
                href: request.normalized_params.request_uri.clone(),
                title: shell.sl(
                    "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.reload",
                )?,
                icon: Some(self.icon("actions-refresh", IconSize::Small)?),
                ..Default::default()
            };
            self.doc_header
                .add_button(Button::Link(reload), "right", 90);
        }
        if let Some(shortcut) = self.doc_header.shortcut.take() {
            self.doc_header
                .add_button(Button::Shortcut(shortcut), "right", 91);
        }
        self.dispatch_buttons()?;
        let errors: Rc<RefCell<Vec<Rc<RenderedButton>>>> = Rc::new(RefCell::new(Vec::new()));
        let object = |button: Button| {
            let rendered = Rc::new(RenderedButton {
                button,
                environment: environment.clone(),
                error: RefCell::new(None),
            });
            errors.borrow_mut().push(rendered.clone());
            Value::Object(rendered)
        };
        let mut buttons = Array::new();
        for (position, groups) in &self.doc_header.buttons {
            for button in groups.values().flatten() {
                if let Button::DropDown(dropdown) = button
                    && !dropdown.is_valid()
                {
                    return Err(Error::exception(
                        "InvalidArgumentException",
                        1441706370,
                        "Button \"TYPO3\\CMS\\Backend\\Template\\Components\\Buttons\\DropDownButton\" is not valid",
                    ));
                }
            }
            let mut position_array = Array::new();
            for (group, list) in groups {
                let list: Array = list.iter().map(|button| object(button.clone())).collect();
                position_array.insert(typo3_php::Key::Int(*group), Value::Array(list));
            }
            buttons.insert(position.as_str(), Value::Array(position_array));
        }
        let breadcrumb = match &self.doc_header.breadcrumb {
            Breadcrumb::Page(page) => {
                crate::modules::breadcrumb(shell, &self.module_name, Some(page))?
            }
            Breadcrumb::None => crate::modules::breadcrumb(shell, &self.module_name, None)?,
            Breadcrumb::Nodes(nodes) => nodes.clone(),
        };
        let language_selector = match self.doc_header.language_selector.take() {
            Some(selector) => object(selector),
            None => Value::Null,
        };
        let doc_header: Array = [
            ("enabled", Value::Bool(self.doc_header.enabled)),
            ("buttons", Value::Array(buttons)),
            ("breadcrumb", Value::Array(breadcrumb)),
            ("languageSelector", language_selector),
        ]
        .into_iter()
        .collect();
        let mut all = variables;
        for (name, value) in [
            ("docHeader", Value::Array(doc_header)),
            ("moduleId", Value::from(self.module_id.as_str())),
            ("moduleName", Value::from(self.module_name.as_str())),
            ("moduleClass", Value::from(self.module_class.as_str())),
            ("moduleLayout", Value::from(self.layout)),
            ("uiBlock", Value::Bool(self.ui_block)),
            (
                "flashMessageQueueIdentifier",
                Value::from(self.flash_message_queue.as_str()),
            ),
            ("formTag", Value::from(self.form_tag.as_str())),
        ] {
            all.insert(name, value);
        }
        view.assign_multiple(&all).map_err(fluid_error)?;
        {
            let mut renderer = shell.renderer.borrow_mut();
            renderer
                .java_script_renderer_mut()
                .import_map_mut()
                .include_all_imports();
            for module in [
                "bootstrap",
                "@typo3/backend/dropdown.js",
                "@typo3/backend/context-help.js",
                "@typo3/backend/global-event-handler.js",
                "@typo3/backend/action-dispatcher.js",
                "@typo3/backend/element/immediate-action-element.js",
                "@typo3/backend/hotkeys.js",
            ] {
                renderer
                    .load_java_script_module(module)
                    .map_err(crate::page::page_renderer_error)?;
            }
        }
        if let Some(source) = source {
            view.rendering_context()
                .template_paths()
                .set_template_source(source.as_bytes().to_vec());
        }
        // the messages a previous request stored in the session come first; a module with a queue
        // of its own leaves them to the next one
        let shows_backend_messages =
            self.flash_message_queue == crate::data_handler::FLASH_MESSAGES;
        let stored =
            crate::data_handler::session_flash_messages(shell, crate::data_handler::FLASH_MESSAGES);
        if shows_backend_messages && !stored.is_empty() {
            let queued = shell
                .flash_messages
                .take_all(crate::data_handler::FLASH_MESSAGES);
            for message in stored.into_iter().chain(queued) {
                shell
                    .flash_messages
                    .enqueue(crate::data_handler::FLASH_MESSAGES, message);
            }
        }
        let content = view.render(template).map_err(fluid_error)?;
        for rendered in errors.borrow().iter() {
            if let Some(error) = rendered.error.borrow_mut().take() {
                return Err(error);
            }
        }
        // f:flashMessages of the layout flushes its queue
        if shows_backend_messages {
            let ctx = scope.auth();
            let mut user = scope.user.borrow_mut();
            let user = user.as_mut().expect("backend user");
            user.set_and_save_session_data(&ctx, crate::data_handler::FLASH_MESSAGES, Value::Null)?;
        }
        let update_signals = crate::data_handler::update_signal_details(shell)?;
        // dispatchNotificationMessages()
        let notifications =
            crate::data_handler::take_all_flash_messages(shell, NOTIFICATION_QUEUE)?;
        let mut renderer = shell.renderer.borrow_mut();
        renderer.add_body_content(&format!("<body>{}", value_string(&content)));
        renderer.set_title(&self.title);
        if !update_signals.is_empty() {
            renderer.add_header_data(&update_signals.join("\n"));
        }
        for message in notifications {
            let mut instruction = typo3_page_renderer::JavaScriptModuleInstruction::create(
                "@typo3/backend/notification.js",
                None,
            );
            instruction.invoke(
                Some("showMessage"),
                vec![
                    Value::from(message.title.as_str()),
                    Value::from(message.message.as_str()),
                    Value::Int(message.severity.value()),
                ],
            );
            renderer
                .add_java_script_module_instruction(instruction)
                .map_err(crate::page::page_renderer_error)?;
        }
        renderer.set_backend(crate::page::backend_settings(
            scope,
            request,
            shell.locale.name(),
        )?);
        let html = renderer
            .render(&crate::page::resource_request(request))
            .map_err(crate::page::page_renderer_error)?;
        if let Some(nonce) = renderer.nonce() {
            *scope.nonce.borrow_mut() = nonce.clone();
        }
        Ok(Response::html(&html, 200, &[]))
    }
}

/// `FlashMessageQueue::NOTIFICATION_QUEUE`.
pub(crate) const NOTIFICATION_QUEUE: &str = "core.template.notifications";
/// `LanguageSelectorBuilder::build()` for the page module (`multi_select`: comparison mode).
pub(crate) fn language_selector(
    template: &ModuleTemplate<'_, '_, '_>,
    context: &PageContext,
    multi_select: bool,
    url: &dyn Fn(&[i64]) -> Result<String, Error>,
    show_toggle_all: bool,
) -> Result<Button, Error> {
    let shell = template.shell;
    let information = &context.language_information;
    let selected = &context.selected_language_ids;
    let existing = information.all_existing_language_ids();
    let selected_existing: Vec<i64> = selected
        .iter()
        .copied()
        .filter(|id| existing.contains(id))
        .collect();
    let mut icon = None;
    let label = if selected_existing.len() == 1 && selected_existing[0] == 0 {
        match information.available_languages.get(&0) {
            Some(language) => {
                icon = Some(template.icon(&language.flag_identifier, IconSize::Medium)?);
                language.title.clone()
            }
            None => shell
                .sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.language")?,
        }
    } else {
        let mut count = selected_existing.len();
        if !selected_existing.contains(&0) {
            count += 1;
        }
        icon = Some(template.icon("flags-multiple", IconSize::Medium)?);
        format!(
            "{} ({count})",
            shell.sl(
                "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.languages"
            )?
        )
    };
    let mut button = DropDownButton {
        label,
        show_active_label_text: true,
        show_label_text: true,
        ..Default::default()
    };
    if let Some(icon) = icon {
        button = button.with_icon(icon);
    }
    let mut default_item = None;
    let mut existing_items = Vec::new();
    let mut new_items = Vec::new();
    for item in &information.language_items {
        if item.status == LanguageStatus::Unavailable {
            continue;
        }
        let language = &item.language;
        let flag = template.icon(&language.flag_identifier, IconSize::Medium)?;
        if item.status == LanguageStatus::Creatable {
            let help = typo3_backend_utility::php::sprintf(
                &shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.createTranslationFor")?,
                &[&language.title],
            );
            let mut new_item = DropDownItem::new(DropDownKind::Item)
                .with_icon(flag)
                .with_label(language.title.clone());
            new_item.tag = "typo3-backend-localization-button".into();
            new_item.title = Some(help.clone());
            new_item.attributes = Attributes::from([
                ("record-type", "pages".to_string()),
                ("record-uid", context.page_id.to_string()),
                ("target-language", language.language_id.to_string()),
                ("aria-label", help),
            ]);
            new_items.push(new_item);
            continue;
        }
        if multi_select {
            if language.language_id == 0 {
                let help = shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.defaultLanguageAlwaysShown")?;
                let mut toggle = DropDownItem::new(DropDownKind::Toggle)
                    .with_active(true)
                    .with_icon(flag)
                    .with_label(language.title.clone());
                toggle.tag = "button".into();
                toggle.title = Some(help.clone());
                toggle.attributes = Attributes::from([
                    ("type", "button".to_string()),
                    ("disabled", "disabled".to_string()),
                    ("aria-label", format!("{} ({help})", language.title)),
                ]);
                default_item = Some(toggle);
                continue;
            }
            let is_selected = selected.contains(&language.language_id);
            let mut languages = selected.clone();
            if is_selected {
                languages.retain(|id| *id != language.language_id);
                if !languages.contains(&0) {
                    languages.insert(0, 0);
                }
            } else if !languages.contains(&language.language_id) {
                languages.push(language.language_id);
            }
            existing_items.push(
                DropDownItem::new(DropDownKind::Toggle)
                    .with_active(is_selected)
                    .with_icon(flag)
                    .with_href(url(&languages)?)
                    .with_label(language.title.clone()),
            );
        } else {
            existing_items.push(
                DropDownItem::new(DropDownKind::Radio)
                    .with_active(language.language_id == context.primary_language_id())
                    .with_icon(flag)
                    .with_href(url(&[language.language_id])?)
                    .with_label(language.title.clone()),
            );
        }
    }
    if let Some(default_item) = default_item {
        button.items.push(default_item);
        if !existing_items.is_empty() {
            button.items.push(DropDownItem::new(DropDownKind::Divider));
        }
    }
    button.items.extend(existing_items);
    if multi_select && show_toggle_all && !information.existing_translations.is_empty() {
        button.items.push(DropDownItem::new(DropDownKind::Divider));
        let translations: Vec<i64> = information.existing_translations.keys().copied().collect();
        let all_selected = translations
            .iter()
            .all(|id| selected.contains(id) && *id != 0);
        let toggle_url = if all_selected {
            url(&[0])?
        } else {
            url(&information.all_existing_language_ids())?
        };
        let count = translations.len();
        let (label, icon, title) = if all_selected {
            (
                format!("{} ({count})", shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.uncheckAll")?),
                "actions-selection-elements-none",
                shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.deselectAllLanguages")?,
            )
        } else {
            (
                format!("{} ({count})", shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.checkAll")?),
                "actions-selection-elements-all",
                shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.selectAllLanguages")?,
            )
        };
        let mut item = DropDownItem::new(DropDownKind::Item)
            .with_icon(template.icon(icon, IconSize::Medium)?)
            .with_href(toggle_url)
            .with_label(label);
        item.title = Some(title.clone());
        item.attributes = Attributes::from([("aria-label", title)]);
        button.items.push(item);
    }
    if !new_items.is_empty() {
        button.items.push(DropDownItem::new(DropDownKind::Divider));
        button.items.push(
            DropDownItem::new(DropDownKind::Header)
                .with_label(shell.sl("core.core:labels.new_page_translation")?),
        );
        button.items.extend(new_items);
    }
    Ok(Button::DropDown(button))
}

/// `RecordIdentityRenderer::render($table, $row, $withContextMenu)`.
pub(crate) fn record_identity(
    shell: &Shell<'_, '_>,
    table: &str,
    row: &Array,
    with_context_menu: bool,
) -> Result<String, Error> {
    let utility = shell.utility();
    let mut icon = shell
        .scope
        .backend
        .icon_factory
        .get_icon_for_record(table, row, IconSize::Small)
        .and_then(|icon| icon.render(None))
        .map_err(fluid_error)?;
    let uid = row
        .get(&typo3_php::Key::from("uid"))
        .filter(|uid| !uid.is_null())
        .cloned();
    if with_context_menu {
        icon = typo3_backend_utility::record::wrap_click_menu_on_icon(
            &utility,
            &icon,
            table,
            uid.as_ref().unwrap_or(&Value::Int(0)),
            "",
            Some(row),
        )?;
    }
    let table_title = record_type_label(shell, table, row)?;
    let uid = uid.map(|uid| to_string(&uid)).unwrap_or_default();
    let debug = if utility.shall_display_debug_information() {
        format!("{table}:")
    } else {
        String::new()
    };
    Ok(format!(
        "<div class=\"recordidentity\"><span class=\"recordidentity-type\">{icon}{}</span><small class=\"recordidentity-id\" title=\"{}\">[{}{}]</small></div>",
        htmlspecialchars(&table_title),
        htmlspecialchars(&format!("{} {uid}", shell.sl("core.core:labels.uid")?)),
        htmlspecialchars(&debug),
        htmlspecialchars(&uid)
    ))
}

/// `RecordTypeLabelResolver::resolve()`: the label of the record type, the table title for
/// tables without types.
pub(crate) fn record_type_label(
    shell: &Shell<'_, '_>,
    table: &str,
    row: &Array,
) -> Result<String, Error> {
    let utility = shell.utility();
    let Some(schema) = utility.schema(table) else {
        return Ok(table.to_string());
    };
    let mut type_label = shell.sl(&schema.title())?;
    if !schema.supports_sub_schema() {
        return Ok(type_label);
    }
    if schema.type_is_foreign_pointer() {
        // resolveTypeValueFromForeignRecord()
        let type_information = schema.ctrl_string("type");
        let (local, foreign_field) = type_information
            .split_once(':')
            .unwrap_or((type_information.as_str(), ""));
        let foreign_table = schema
            .field(local)
            .and_then(|field| match field.kind().as_str() {
                "select" | "category" => Some(typo3_backend_utility::php::get_string(
                    &field.configuration,
                    "foreign_table",
                )),
                "group" => Some(
                    typo3_backend_utility::php::trim_explode(
                        ",",
                        &typo3_backend_utility::php::get_string(&field.configuration, "allowed"),
                        true,
                    )
                    .into_iter()
                    .next()
                    .unwrap_or_default(),
                ),
                _ => None,
            })
            .filter(|table| !table.is_empty())
            .ok_or_else(|| {
                Error::unsupported("foreign record types without a relation of the pointer field")
            })?;
        let mut pointer = row
            .get(&typo3_php::Key::from(local))
            .cloned()
            .unwrap_or_else(|| Value::from(""));
        if let Value::Array(values) = &pointer {
            pointer = values
                .get(&typo3_php::Key::Int(0))
                .cloned()
                .unwrap_or_else(|| Value::from(""));
            if let Value::Array(item) = &pointer {
                pointer = item
                    .get(&typo3_php::Key::from("uid"))
                    .cloned()
                    .unwrap_or_else(|| Value::from(""));
            }
        }
        let mut type_value = String::new();
        if typo3_backend_utility::php::can_be_interpreted_as_integer(&pointer)
            && crate::php::to_int(&pointer) > 0
        {
            let foreign = typo3_backend_utility::record::get_record(
                &utility,
                &foreign_table,
                &Value::Int(crate::php::to_int(&pointer)),
                foreign_field,
                "",
                true,
            )?
            .unwrap_or_default();
            type_value = foreign
                .get(&typo3_php::Key::from(foreign_field))
                .map(to_string)
                .unwrap_or_default();
        }
        if !type_value.is_empty()
            && let Some(sub_schema) = schema.sub_schema(&type_value)
        {
            let label = shell.sl(&sub_schema.title())?;
            if !label.is_empty() {
                type_label = label;
            }
        }
        return Ok(type_label);
    }
    let field = schema.type_field().unwrap_or_default();
    let type_value = match row.get(&typo3_php::Key::from_bytes(field.as_bytes())) {
        Some(Value::Array(values)) => values
            .get(&typo3_php::Key::Int(0))
            .map(to_string)
            .unwrap_or_default(),
        Some(value) => to_string(value),
        None => String::new(),
    };
    let mut label = if type_value.is_empty() {
        String::new()
    } else {
        shell.sl(
            &typo3_backend_utility::processed_value::label_for_field_value(
                &utility,
                table,
                &field,
                &type_value,
                row,
                &Array::new(),
            )?,
        )?
    };
    if !type_value.is_empty() {
        if label.is_empty()
            && let Some(sub_schema) = schema.sub_schema(&type_value)
        {
            label = shell.sl(&sub_schema.title())?;
        }
        if !label.is_empty() {
            type_label = label;
        }
    }
    Ok(type_label)
}
