//! `SERVER.skipUnsupportedContent`: a content element that needs PHP code of an extension is left
//! out, instead of the whole page. Only [`Error::Unsupported`] is caught, all other errors go on as
//! without the setting.

use std::cell::{Cell, RefCell};

use typo3_authentication::FrontendUser;
use typo3_page_renderer::{AssetCollector, DirectiveHashCollection, PageRendererState};
use typo3_php::array::ArrayPath;

use crate::extbase::ExtbaseSettings;
use crate::instance::key_string;
use crate::page_cache::CacheDataCollector;
use crate::php::html::htmlspecialchars;
use crate::renderer::ContentObjectRenderer;
use crate::request::{PageParts, RegisterStack};
use crate::services::Services;
use crate::{Error, Value};

/// The start of a problem of [`crate::http::Response::problems`] about something that is left out.
pub const LEFT_OUT: &str = "Left out: ";
/// What comes next for a content element, before "<uid> (<CType>): <reason>".
pub const ELEMENT: &str = "content element ";
/// The start of the reason of a page that does not work because the request is for a plugin that is
/// left out.
pub const ADDRESSED: &str = "detail pages and forms of the plugin ";

const TABLE: &str = "tt_content";

/// The elements that are left out on a page.
#[derive(Debug, Default)]
pub(crate) struct LeftOut {
    /// Whether the user may see the page in the backend, and with it a note in place of the element.
    has_notes: bool,
    /// The records that are rendered now, from the outermost to the innermost.
    open: RefCell<Vec<String>>,
    /// The request is for an element that is missing, so that the page has to fail.
    is_refused: Cell<bool>,
}

impl LeftOut {
    pub fn new(has_notes: bool) -> Self {
        Self {
            has_notes,
            ..Self::default()
        }
    }
}

/// What an element changes outside of itself.
struct Before {
    page_parts: PageParts,
    registers: RegisterStack,
    cache: CacheDataCollector,
    renderer: PageRendererState,
    assets: AssetCollector,
    hashes: DirectiveHashCollection,
    title: String,
    policy_mutations: Vec<typo3_csp::Mutation>,
    delay: u32,
    user: Option<FrontendUser>,
}

impl ContentObjectRenderer<'_> {
    /// Renders something of the current record. If that is the content element itself and it is not
    /// supported, the result is empty and the page as before.
    pub(crate) fn or_leave_out(
        &mut self,
        render: impl FnOnce(&mut Self) -> Result<String, Error>,
    ) -> Result<String, Error> {
        let services = self.request.services.clone();
        let Some((services, left_out)) = services
            .as_ref()
            .and_then(|services| Some((services, services.left_out.as_ref()?)))
        else {
            return render(self);
        };
        let is_open = left_out.open.borrow().last() == Some(&self.current_record);
        if self.table != TABLE || is_open {
            return render(self);
        }
        let before = self.before(services);
        left_out.open.borrow_mut().push(self.current_record.clone());
        let result = render(self);
        left_out.open.borrow_mut().pop();
        let Err(Error::Unsupported(reason)) = result else {
            return result;
        };
        let element = |key: &str| {
            let value = self.data.get(key).cloned().unwrap_or(Value::Null);
            value.to_php_string()
        };
        let (uid, content_type) = (element("uid").parse().unwrap_or(0), element("CType"));
        let missing = services.extbase_settings.missing_controllers(&content_type);
        if left_out.is_refused.get() || self.is_addressed(&content_type, missing.is_some()) {
            if left_out.is_refused.replace(true) {
                return Err(Error::Unsupported(reason));
            }
            return Err(Error::Unsupported(format!(
                "{ADDRESSED}{content_type}: {reason}"
            )));
        }
        self.restore(services, before);
        self.request.cache_instruction.disable_cache();
        let problem = format!("{LEFT_OUT}{ELEMENT}{uid} ({content_type}): {reason}");
        services.problems.borrow_mut().push(problem);
        Ok(match left_out.has_notes {
            true => note(uid, &content_type, &missing.unwrap_or_default()),
            false => String::new(),
        })
    }

    /// Leaves out something that only adds to the head of a page or to a sitemap, on which neither
    /// the content nor access depends. An error without the setting.
    pub fn leave_out(&mut self, what: String) -> Result<(), Error> {
        let services = self.services()?;
        if services.left_out.is_none() {
            return Err(Error::Unsupported(what));
        }
        self.request.cache_instruction.disable_cache();
        let problem = format!("{LEFT_OUT}{what}");
        services.problems.borrow_mut().push(problem);
        Ok(())
    }

    fn before(&self, services: &Services) -> Before {
        let renderer = services.page_renderer.borrow();
        let user = self.request.frontend_user.as_ref();
        Before {
            page_parts: self.request.page_parts.clone(),
            registers: self.request.register_stack.clone(),
            cache: self.request.cache_collector.borrow().clone(),
            renderer: renderer.state(),
            assets: renderer.asset_collector.clone(),
            hashes: renderer.hashes.clone(),
            title: services.page_titles.borrow().record_title.clone(),
            policy_mutations: services.policy_mutations.borrow().clone(),
            delay: services.delay.get(),
            user: user.map(|user| user.borrow().clone()),
        }
    }

    fn restore(&mut self, services: &Services, before: Before) {
        self.request.page_parts = before.page_parts;
        self.request.register_stack = before.registers;
        *self.request.cache_collector.borrow_mut() = before.cache;
        let mut renderer = services.page_renderer.borrow_mut();
        renderer.update_state(before.renderer);
        renderer.asset_collector = before.assets;
        renderer.hashes = before.hashes;
        services.page_titles.borrow_mut().record_title = before.title;
        *services.policy_mutations.borrow_mut() = before.policy_mutations;
        services.delay.set(before.delay);
        if let (Some(user), Some(before)) = (&self.request.frontend_user, before.user) {
            *user.borrow_mut() = before;
        }
    }

    /// Whether the request is for this element: it has arguments of the plugin, or it sends
    /// something and nobody knows to whom.
    fn is_addressed(&self, content_type: &str, is_plugin: bool) -> bool {
        if !is_plugin {
            return !["GET", "HEAD"].contains(&self.request.method.as_str());
        }
        let namespace = format!("tx_{content_type}");
        let arguments = [&self.request.query_params, &self.request.parsed_body];
        arguments
            .into_iter()
            .any(|arguments| arguments.get(&namespace).is_some())
    }
}

impl ExtbaseSettings {
    /// The controllers without Rust code of the plugin with this CType, `None` if it is no plugin.
    fn missing_controllers(&self, content_type: &str) -> Option<Vec<String>> {
        let extensions = self
            .extension_configuration
            .array_at(&["extbase", "extensions"])?;
        for extension in extensions.keys().map(key_string) {
            let plugins = extensions.array_at(&[&extension, "plugins"]);
            for plugin in plugins.into_iter().flat_map(|plugins| plugins.keys()) {
                let plugin = key_string(plugin);
                let signature = format!("{extension}_{plugin}").to_ascii_lowercase();
                if signature != content_type {
                    continue;
                }
                let controllers = plugins?.array_at(&[&plugin, "controllers"]);
                let controllers = controllers.into_iter().flat_map(|classes| classes.keys());
                let is_missing = |class: &String| self.registry.controller(class).is_err();
                return Some(controllers.map(key_string).filter(is_missing).collect());
            }
        }
        None
    }
}

impl crate::Instance {
    /// The controllers without Rust code of a content element whose visitors do not see it.
    pub fn left_out_controllers(&self, content_type: &str) -> Vec<String> {
        if !self.skips_unsupported_content {
            return Vec::new();
        }
        let missing = self.extbase().missing_controllers(content_type);
        missing.unwrap_or_default()
    }
}

/// The text for editors in place of an element. It has nothing of the request or the record but
/// uid and type.
fn note(uid: i64, content_type: &str, controllers: &[String]) -> String {
    let missing = match controllers {
        [] => "it needs PHP code of an extension".to_string(),
        controllers => format!("{} has no Rust code", controllers.join(", ")),
    };
    let text =
        format!("Content element {uid} ({content_type}) is not shown to visitors: {missing}.");
    format!(
        "<p class=\"typo3-rust-left-out\"><strong>{}</strong></p>",
        htmlspecialchars(&text, true, true)
    )
}
