//! `TYPO3\CMS\Core\Page\PageRenderer` for frontend requests, with the marker template
//! `core/Resources/Private/Templates/PageRenderer.html`.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_php::array::array_merge;
use typo3_php::format::{FormatArguments, json_encode, sprintf};
use typo3_php::{Array, Key, Value, Warnings};

use crate::asset::{AssetCollector, AssetRenderer};
use crate::csp::{ConsumableNonce, Directive, DirectiveHashCollection, fetch_resource_hash};
use crate::css_path_fixer::fix_relative_url_paths;
use crate::error::{Error, Result};
use crate::javascript::{ImportMaps, JavaScriptModuleInstruction, JavaScriptRenderer};
use crate::meta_tag::{MetaTagManagerRegistry, MetaTagState};
use crate::resource::{Request, Resource, SystemResources, UriGenerationOptions};
use crate::util::{
    dirname, htmlspecialchars, implode_attributes, key_string, md5_hex, php_trim, to_array, truthy,
};

/// `TYPO3\CMS\Core\Type\DocType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocType {
    Html5,
    XhtmlStrict,
    Xhtml11,
    XhtmlTransitional,
    XhtmlBasic,
    XhtmlRdfa10,
    None,
}

impl DocType {
    pub fn is_xml_compliant(self) -> bool {
        matches!(
            self,
            Self::XhtmlRdfa10
                | Self::Xhtml11
                | Self::XhtmlStrict
                | Self::XhtmlBasic
                | Self::XhtmlTransitional
        )
    }

    /// `getDoctypeDeclaration()`.
    pub fn doctype_declaration(self) -> &'static str {
        match self {
            Self::XhtmlTransitional => {
                "<!DOCTYPE html\n    PUBLIC \"-//W3C//DTD XHTML 1.0 Transitional//EN\"\n    \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd\">"
            }
            Self::XhtmlStrict => {
                "<!DOCTYPE html\n    PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\"\n    \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd\">"
            }
            Self::XhtmlBasic => {
                "<!DOCTYPE html\n    PUBLIC \"-//W3C//DTD XHTML Basic 1.0//EN\"\n    \"http://www.w3.org/TR/xhtml-basic/xhtml-basic10.dtd\">"
            }
            Self::Xhtml11 => {
                "<!DOCTYPE html\n    PUBLIC \"-//W3C//DTD XHTML 1.1//EN\"\n    \"http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd\">"
            }
            Self::XhtmlRdfa10 => {
                "<!DOCTYPE html\n    PUBLIC \"-//W3C//DTD XHTML+RDFa 1.0//EN\"\n    \"http://www.w3.org/MarkUp/DTD/xhtml-rdfa-1.dtd\">"
            }
            Self::Html5 => "<!DOCTYPE html>",
            Self::None => "",
        }
    }

    /// `getXmlPrologue()`.
    pub fn xml_prologue(self) -> &'static str {
        match self {
            Self::Xhtml11 | Self::XhtmlRdfa10 => "<?xml version=\"1.1\" encoding=\"utf-8\"?>",
            Self::XhtmlTransitional | Self::XhtmlStrict | Self::XhtmlBasic => {
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>"
            }
            _ => "",
        }
    }

    /// `createFromConfigurationKey()` for `config.doctype`.
    pub fn from_configuration_key(key: &str) -> Self {
        match key {
            "xhtml_trans" => Self::XhtmlTransitional,
            "xhtml_strict" => Self::XhtmlStrict,
            "xhtml_basic" => Self::XhtmlBasic,
            "xhtml_11" => Self::Xhtml11,
            "xhtml+rdfa_10" => Self::XhtmlRdfa10,
            "none" => Self::None,
            _ => Self::Html5,
        }
    }
}

/// The parts of `TYPO3\CMS\Core\Localization\Locale` the `<html>` tag needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locale {
    /// `getName()`, e.g. "de-DE".
    pub name: String,
    /// `isRightToLeftLanguageDirection()`.
    pub right_to_left: bool,
}

impl Locale {
    /// `new Locale($locale)`: the normalized name and the text direction.
    pub fn new(locale: &str) -> Self {
        const RIGHT_TO_LEFT: [&str; 15] = [
            "ar", "arc", "arz", "ckb", "dv", "fa", "ha", "he", "khw", "ks", "ps", "sd", "ur",
            "uz-AF", "yi",
        ];
        let locale = typo3_site::locale::Locale::new(locale);
        let name = locale.name().to_string();
        let right_to_left = RIGHT_TO_LEFT.contains(&locale.language_code())
            || RIGHT_TO_LEFT.contains(&name.as_str());
        Self {
            name,
            right_to_left,
        }
    }
}

impl Default for Locale {
    fn default() -> Self {
        Self::new("en")
    }
}

/// Resolves label files for `addInlineLanguageLabelFile()`, like
/// `LanguageService::getLabelsFromResource()`: label key => translated string.
pub trait LabelLoader {
    fn labels(&self, file_reference: &str, locale: &Locale) -> Array;
}

/// A file argument: an identifier (resolved via `SystemResourceFactory`) or a resource.
#[derive(Debug, Clone)]
pub enum FileArgument {
    Identifier(String),
    Resource(Resource),
}

impl From<&str> for FileArgument {
    fn from(value: &str) -> Self {
        Self::Identifier(value.into())
    }
}

impl From<String> for FileArgument {
    fn from(value: String) -> Self {
        Self::Identifier(value)
    }
}

impl From<Resource> for FileArgument {
    fn from(value: Resource) -> Self {
        Self::Resource(value)
    }
}

/// The options of `addJsLibrary()`, `addJsFooterLibrary()`, `addJsFile()` and `addJsFooterFile()`.
#[derive(Debug, Clone)]
pub struct JsOptions {
    /// `None` is `null`: "text/javascript" unless the document is HTML5.
    pub mime_type: Option<String>,
    pub force_on_top: bool,
    pub all_wrap: String,
    pub split_char: String,
    pub async_: bool,
    /// An SRI hash, or "auto" to compute it from the file.
    pub integrity: String,
    pub defer: bool,
    pub crossorigin: String,
    pub nomodule: bool,
    pub tag_attributes: Array,
}

impl Default for JsOptions {
    fn default() -> Self {
        Self {
            mime_type: Some(String::new()),
            force_on_top: false,
            all_wrap: String::new(),
            split_char: "|".into(),
            async_: false,
            integrity: String::new(),
            defer: false,
            crossorigin: String::new(),
            nomodule: false,
            tag_attributes: Array::new(),
        }
    }
}

/// The options of `addCssFile()` and `addCssLibrary()`.
#[derive(Debug, Clone)]
pub struct CssOptions {
    pub rel: String,
    pub media: String,
    pub title: String,
    pub force_on_top: bool,
    pub all_wrap: String,
    pub split_char: String,
    /// Render the file contents into a `<style>` tag.
    pub inline: bool,
    pub tag_attributes: Array,
    pub integrity: String,
    pub crossorigin: String,
}

impl Default for CssOptions {
    fn default() -> Self {
        Self {
            rel: "stylesheet".into(),
            media: "all".into(),
            title: String::new(),
            force_on_top: false,
            all_wrap: String::new(),
            split_char: "|".into(),
            inline: false,
            tag_attributes: Array::new(),
            integrity: String::new(),
            crossorigin: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct JsEntry {
    pub file: String,
    pub footer: bool,
    pub options: JsOptions,
    pub mime_type: String,
}

#[derive(Debug, Clone)]
pub struct CssEntry {
    pub file: String,
    pub options: CssOptions,
}

#[derive(Debug, Clone)]
pub struct InlineEntry {
    pub code: String,
    pub footer: bool,
    pub force_on_top: bool,
    pub csp: bool,
}

/// `$params` of the hook `render-preProcess`: what is included, by its key.
pub struct PageAssets<'s> {
    pub js_libs: &'s mut IndexMap<String, JsEntry>,
    pub js_files: &'s mut IndexMap<String, JsEntry>,
    pub css_libs: &'s mut IndexMap<String, CssEntry>,
    pub css_files: &'s mut IndexMap<String, CssEntry>,
    pub header_data: &'s mut Vec<String>,
    pub footer_data: &'s mut Vec<String>,
    pub js_inline: &'s mut IndexMap<String, InlineEntry>,
    pub css_inline: &'s mut IndexMap<String, InlineEntry>,
}

/// `$params` of the hook `render-postProcess` that extensions use: the rendered tags.
pub struct RenderedAssets<'s> {
    pub js_libs: &'s mut String,
    pub js_files: &'s mut String,
    pub js_footer_libs: &'s mut String,
    pub js_footer_files: &'s mut String,
    pub css_libs: &'s mut String,
    pub css_files: &'s mut String,
    pub js_inline: &'s mut String,
    pub css_inline: &'s mut String,
    pub js_footer_inline: &'s mut String,
    pub header_data: &'s mut Vec<String>,
    pub footer_data: &'s mut Vec<String>,
}

/// The hooks of `t3lib/class.t3lib_pagerenderer.php`.
pub trait RenderHooks {
    fn pre_process(&mut self, _: &mut PageAssets<'_>) {}
    fn post_process(&mut self, _: &mut RenderedAssets<'_>) {}
}

pub struct NoHooks;
impl RenderHooks for NoHooks {}

#[derive(Debug, Clone)]
struct LabelFile {
    file_reference: String,
    selection_prefix: String,
    strip_from_selection_name: String,
}

const DEFAULT_TEMPLATE: &str = "PKG:typo3/cms-core:Resources/Private/Templates/PageRenderer.html";

/// Everything `getState()` returns: the page renderer without its services, plus the meta
/// tag managers. It is what the frontend caches with a page that has uncached content.
#[derive(Debug, Clone)]
pub struct PageRendererState {
    move_js_from_header_to_footer: bool,
    locale: Locale,
    js_files: IndexMap<String, JsEntry>,
    js_libs: IndexMap<String, JsEntry>,
    css_files: IndexMap<String, CssEntry>,
    css_libs: IndexMap<String, CssEntry>,
    title: String,
    fav_icon: String,
    xml_prolog_and_doc_type: String,
    inline_comments: Vec<String>,
    header_data: Vec<String>,
    footer_data: Vec<String>,
    title_tag: String,
    html_tag: String,
    head_tag: String,
    icon_mime_type: String,
    shortcut_tag: String,
    js_inline: IndexMap<String, InlineEntry>,
    css_inline: IndexMap<String, InlineEntry>,
    body_content: String,
    template_file: String,
    inline_language_labels: Array,
    inline_language_label_files: IndexMap<String, LabelFile>,
    inline_settings: Array,
    ending_slash: String,
    java_script_renderer: JavaScriptRenderer,
    doc_type: DocType,
    apply_nonce_hint: bool,
    meta_tags: MetaTagState,
}

/// The rendered parts in the order of `renderJavaScriptAndCss()`.
struct Parts {
    js_libs: String,
    js_files: String,
    js_footer_files: String,
    css_libs: String,
    css_files: String,
    js_inline: String,
    css_inline: String,
    js_footer_inline: String,
    js_footer_libs: String,
}

/// What `renderMainJavaScriptLibraries()` adds for the backend (`applicationType` BE): the
/// values PHP takes from the router, the icon registry and import map event listeners.
#[derive(Debug, Clone, Default)]
pub struct BackendSettings {
    /// `addAjaxUrlsToInlineSettings()`: route identifier (without "ajax_") => URL.
    pub ajax_urls: Array,
    /// `sha1(IconRegistry::getBackendIconsCacheIdentifier())`.
    pub icon_cache_identifier: String,
    /// Resolutions of `VIRTUAL:` import map names, e.g. "labels/".
    pub virtual_imports: IndexMap<String, String>,
}

/// The page renderer of one frontend request. It owns the request-scoped services PHP
/// injects (asset collector, meta tag registry, CSP hash collection, nonce).
pub struct PageRenderer {
    resources: Rc<SystemResources>,
    import_maps: ImportMaps,
    labels: Option<Rc<dyn LabelLoader>>,
    state: PageRendererState,
    nonce: Option<ConsumableNonce>,
    /// Set for backend rendering.
    backend: Option<BackendSettings>,
    pub asset_collector: AssetCollector,
    pub meta_tags: MetaTagManagerRegistry,
    pub hashes: DirectiveHashCollection,
}

const LF: &str = "\n";

impl PageRenderer {
    /// The constructor: HTML5, `<html lang="en">` and the "generator" meta tag.
    pub fn new(
        resources: Rc<SystemResources>,
        import_maps: ImportMaps,
        meta_tags: MetaTagManagerRegistry,
    ) -> Result<Self> {
        let state = PageRendererState {
            move_js_from_header_to_footer: false,
            locale: Locale::default(),
            js_files: IndexMap::new(),
            js_libs: IndexMap::new(),
            css_files: IndexMap::new(),
            css_libs: IndexMap::new(),
            title: String::new(),
            fav_icon: String::new(),
            xml_prolog_and_doc_type: DocType::Html5.doctype_declaration().into(),
            inline_comments: Vec::new(),
            header_data: Vec::new(),
            footer_data: Vec::new(),
            title_tag: "<title>|</title>".into(),
            html_tag: "<html lang=\"en\">".into(),
            head_tag: "<head>".into(),
            icon_mime_type: String::new(),
            shortcut_tag: "<link rel=\"icon\" href=\"%1$s\"%2$s />".into(),
            js_inline: IndexMap::new(),
            css_inline: IndexMap::new(),
            body_content: String::new(),
            template_file: DEFAULT_TEMPLATE.into(),
            inline_language_labels: Array::new(),
            inline_language_label_files: IndexMap::new(),
            inline_settings: Array::new(),
            ending_slash: String::new(),
            java_script_renderer: JavaScriptRenderer::new(import_maps.clone()),
            doc_type: DocType::Html5,
            apply_nonce_hint: false,
            meta_tags: MetaTagState::new(),
        };
        let mut renderer = Self {
            resources,
            import_maps,
            labels: None,
            state,
            nonce: None,
            backend: None,
            asset_collector: AssetCollector::new(),
            meta_tags,
            hashes: DirectiveHashCollection::new(),
        };
        renderer.set_meta_tag("name", "generator", "TYPO3 CMS", &Array::new(), true)?;
        Ok(renderer)
    }

    pub fn set_label_loader(&mut self, labels: Rc<dyn LabelLoader>) {
        self.labels = Some(labels);
    }

    pub fn resources(&self) -> &SystemResources {
        &self.resources
    }

    /// `getState()`.
    pub fn state(&self) -> PageRendererState {
        let mut state = self.state.clone();
        state.meta_tags = self.meta_tags.state();
        state
    }

    /// `updateState()`; the nonce is not part of the state.
    pub fn update_state(&mut self, state: PageRendererState) {
        self.meta_tags.update_state(state.meta_tags.clone());
        self.state = state;
    }

    pub fn nonce(&self) -> Option<&ConsumableNonce> {
        self.nonce.as_ref()
    }

    pub fn nonce_mut(&mut self) -> Option<&mut ConsumableNonce> {
        self.nonce.as_mut()
    }

    pub fn set_nonce(&mut self, nonce: Option<ConsumableNonce>) {
        self.nonce = nonce;
    }

    /// Renders for the backend application (`applicationType` BE).
    pub fn set_backend(&mut self, settings: BackendSettings) {
        self.backend = Some(settings);
    }

    pub fn java_script_renderer_mut(&mut self) -> &mut JavaScriptRenderer {
        &mut self.state.java_script_renderer
    }

    /// `getJavaScriptRenderer()->addJavaScriptModuleInstruction()`.
    pub fn add_java_script_module_instruction(
        &mut self,
        instruction: JavaScriptModuleInstruction,
    ) -> Result<()> {
        self.state
            .java_script_renderer
            .add_java_script_module_instruction(&self.resources, instruction)
    }

    pub fn set_title(&mut self, title: &str) {
        self.state.title = title.into();
    }

    pub fn set_xml_prolog_and_doc_type(&mut self, value: &str) {
        self.state.xml_prolog_and_doc_type = value.into();
    }

    pub fn set_language(&mut self, locale: Locale) {
        self.state.locale = locale;
        self.set_default_html_tag();
    }

    pub fn set_html_tag(&mut self, html_tag: &str) {
        self.state.html_tag = html_tag.into();
    }

    pub fn set_head_tag(&mut self, head_tag: &str) {
        self.state.head_tag = head_tag.into();
    }

    pub fn set_fav_icon(&mut self, fav_icon: &str) {
        self.state.fav_icon = fav_icon.into();
    }

    pub fn set_icon_mime_type(&mut self, icon_mime_type: &str) {
        self.state.icon_mime_type = icon_mime_type.into();
    }

    pub fn set_template_file(&mut self, file: &str) {
        self.state.template_file = file.into();
    }

    pub fn set_body_content(&mut self, content: &str) {
        self.state.body_content = content.into();
    }

    pub fn add_body_content(&mut self, content: &str) {
        self.state.body_content.push_str(content);
    }

    pub fn set_apply_nonce_hint(&mut self, apply: bool) {
        self.state.apply_nonce_hint = apply;
    }

    pub fn enable_move_js_from_header_to_footer(&mut self) {
        self.state.move_js_from_header_to_footer = true;
    }

    pub fn disable_move_js_from_header_to_footer(&mut self) {
        self.state.move_js_from_header_to_footer = false;
    }

    pub fn set_doc_type(&mut self, doc_type: DocType) {
        self.state.doc_type = doc_type;
        self.state.xml_prolog_and_doc_type = doc_type.doctype_declaration().into();
        self.set_default_html_tag();
    }

    /// `setMetaTag()`; `kind` is "property", "name" or "http-equiv".
    pub fn set_meta_tag(
        &mut self,
        kind: &str,
        name: &str,
        content: &str,
        sub_properties: &Array,
        replace: bool,
    ) -> Result<()> {
        let kind = kind.to_ascii_lowercase();
        let name = name.to_ascii_lowercase();
        if !matches!(kind.as_str(), "property" | "name" | "http-equiv") {
            return Err(Error::new(
                "InvalidArgumentException",
                1496402460,
                format!(
                    "When setting a meta tag the only types allowed are property, name or http-equiv. \"{kind}\" given."
                ),
            ));
        }
        self.meta_tags.with_manager_for_property(&name, |manager| {
            manager.add_property(&name, content, sub_properties, replace, &kind)
        })?
    }

    pub fn add_inline_comment(&mut self, comment: &str) {
        if !self
            .state
            .inline_comments
            .iter()
            .any(|existing| existing == comment)
        {
            self.state.inline_comments.push(comment.into());
        }
    }

    pub fn add_header_data(&mut self, data: &str) {
        if !self
            .state
            .header_data
            .iter()
            .any(|existing| existing == data)
        {
            self.state.header_data.push(data.into());
        }
    }

    pub fn add_footer_data(&mut self, data: &str) {
        if !self
            .state
            .footer_data
            .iter()
            .any(|existing| existing == data)
        {
            self.state.footer_data.push(data.into());
        }
    }

    fn handle_added_resource(&self, file: FileArgument) -> Result<Resource> {
        match file {
            FileArgument::Resource(resource) => Ok(resource),
            FileArgument::Identifier(identifier) => self.resources.create_resource(&identifier),
        }
    }

    /// Resolves "auto" integrity and the implicit crossorigin of URLs with integrity.
    fn integrity(
        &self,
        resource: &Resource,
        integrity: &str,
        crossorigin: &str,
    ) -> (String, String) {
        let integrity = if integrity == "auto" {
            fetch_resource_hash(&self.resources, resource)
                .map(|hash| hash.export())
                .unwrap_or_default()
        } else {
            integrity.to_string()
        };
        let crossorigin = if crossorigin.is_empty()
            && !integrity.is_empty()
            && matches!(resource, Resource::Uri(_))
        {
            "anonymous".to_string()
        } else {
            crossorigin.to_string()
        };
        (integrity, crossorigin)
    }

    fn js_entry(
        &self,
        file: FileArgument,
        footer: bool,
        options: JsOptions,
    ) -> Result<(String, JsEntry)> {
        let resource = self.handle_added_resource(file)?;
        let mime_type = match &options.mime_type {
            None if self.state.doc_type == DocType::Html5 => String::new(),
            None => "text/javascript".into(),
            Some(mime_type) => mime_type.clone(),
        };
        let (integrity, crossorigin) =
            self.integrity(&resource, &options.integrity, &options.crossorigin);
        let file = resource.to_string();
        Ok((
            file.clone(),
            JsEntry {
                file,
                footer,
                mime_type,
                options: JsOptions {
                    integrity,
                    crossorigin,
                    ..options
                },
            },
        ))
    }

    fn add_js_library_entry(
        &mut self,
        name: &str,
        file: FileArgument,
        footer: bool,
        options: JsOptions,
    ) -> Result<()> {
        let (_, entry) = self.js_entry(file, footer, options)?;
        let key = if footer {
            format!("{name}_jsFooterLibrary")
        } else {
            name.to_string()
        }
        .to_ascii_lowercase();
        self.state.js_libs.entry(key).or_insert(entry);
        Ok(())
    }

    /// `addJsLibrary()`.
    pub fn add_js_library(
        &mut self,
        name: &str,
        file: impl Into<FileArgument>,
        options: JsOptions,
    ) -> Result<()> {
        self.add_js_library_entry(name, file.into(), false, options)
    }

    /// `addJsFooterLibrary()`.
    pub fn add_js_footer_library(
        &mut self,
        name: &str,
        file: impl Into<FileArgument>,
        options: JsOptions,
    ) -> Result<()> {
        self.add_js_library_entry(name, file.into(), true, options)
    }

    fn add_js_file_entry(
        &mut self,
        file: FileArgument,
        footer: bool,
        options: JsOptions,
    ) -> Result<()> {
        let (key, entry) = self.js_entry(file, footer, options)?;
        self.state.js_files.entry(key).or_insert(entry);
        Ok(())
    }

    /// `addJsFile()`.
    pub fn add_js_file(&mut self, file: impl Into<FileArgument>, options: JsOptions) -> Result<()> {
        self.add_js_file_entry(file.into(), false, options)
    }

    /// `addJsFooterFile()`.
    pub fn add_js_footer_file(
        &mut self,
        file: impl Into<FileArgument>,
        options: JsOptions,
    ) -> Result<()> {
        self.add_js_file_entry(file.into(), true, options)
    }

    fn add_inline_code(
        &mut self,
        name: &str,
        block: &str,
        footer: bool,
        force_on_top: bool,
        csp: bool,
    ) {
        if !self.state.js_inline.contains_key(name) && truthy(block) {
            self.state.js_inline.insert(
                name.into(),
                InlineEntry {
                    code: format!("{block}{LF}"),
                    footer,
                    force_on_top,
                    csp,
                },
            );
        }
    }

    /// `addJsInlineCode()`.
    pub fn add_js_inline_code(&mut self, name: &str, block: &str, force_on_top: bool, csp: bool) {
        self.add_inline_code(name, block, false, force_on_top, csp);
    }

    /// `addJsFooterInlineCode()`.
    pub fn add_js_footer_inline_code(
        &mut self,
        name: &str,
        block: &str,
        force_on_top: bool,
        csp: bool,
    ) {
        self.add_inline_code(name, block, true, force_on_top, csp);
    }

    fn css_entry(&self, file: FileArgument, options: CssOptions) -> Result<(String, CssEntry)> {
        let resource = self.handle_added_resource(file)?;
        let (integrity, crossorigin) =
            self.integrity(&resource, &options.integrity, &options.crossorigin);
        let file = resource.to_string();
        Ok((
            file.clone(),
            CssEntry {
                file,
                options: CssOptions {
                    integrity,
                    crossorigin,
                    ..options
                },
            },
        ))
    }

    /// `addCssFile()`.
    pub fn add_css_file(
        &mut self,
        file: impl Into<FileArgument>,
        options: CssOptions,
    ) -> Result<()> {
        let (key, entry) = self.css_entry(file.into(), options)?;
        self.state.css_files.entry(key).or_insert(entry);
        Ok(())
    }

    /// `addCssLibrary()`.
    pub fn add_css_library(
        &mut self,
        file: impl Into<FileArgument>,
        options: CssOptions,
    ) -> Result<()> {
        let (key, entry) = self.css_entry(file.into(), options)?;
        self.state.css_libs.entry(key).or_insert(entry);
        Ok(())
    }

    /// `addCssInlineBlock()`.
    pub fn add_css_inline_block(&mut self, name: &str, block: &str, force_on_top: bool, csp: bool) {
        if !self.state.css_inline.contains_key(name) && truthy(block) {
            self.state.css_inline.insert(
                name.into(),
                InlineEntry {
                    code: block.into(),
                    footer: false,
                    force_on_top,
                    csp,
                },
            );
        }
    }

    /// `loadJavaScriptModule()`.
    pub fn load_java_script_module(&mut self, specifier: &str) -> Result<()> {
        self.add_java_script_module_instruction(JavaScriptModuleInstruction::create(
            specifier, None,
        ))
    }

    /// `addInlineLanguageLabel()`; a value may also be a list of translation units with
    /// "source" and "target".
    pub fn add_inline_language_label(&mut self, key: &str, value: Value) {
        self.state.inline_language_labels.insert(key, value);
    }

    pub fn add_inline_language_label_array(&mut self, labels: &Array) {
        self.state.inline_language_labels =
            array_merge(&[&self.state.inline_language_labels, labels]);
    }

    /// `addInlineLanguageLabelFile()`; the labels are read with the [`LabelLoader`] at rendering.
    pub fn add_inline_language_label_file(
        &mut self,
        file_reference: &str,
        selection_prefix: &str,
        strip_from_selection_name: &str,
    ) {
        let index = md5_hex(
            format!("{file_reference}{selection_prefix}{strip_from_selection_name}").as_bytes(),
        );
        if truthy(file_reference) && !self.state.inline_language_label_files.contains_key(&index) {
            self.state.inline_language_label_files.insert(
                index,
                LabelFile {
                    file_reference: file_reference.into(),
                    selection_prefix: selection_prefix.into(),
                    strip_from_selection_name: strip_from_selection_name.into(),
                },
            );
        }
    }

    /// `addInlineSetting()`; a namespace with dots is a path.
    pub fn add_inline_setting(
        &mut self,
        namespace: Option<&str>,
        key: &str,
        value: Value,
    ) -> Result<()> {
        let settings = std::mem::take(&mut self.state.inline_settings);
        self.state.inline_settings = match namespace {
            Some(namespace) if !namespace.is_empty() => {
                let path: Vec<&str> = if namespace.find('.').is_some_and(|position| position > 0) {
                    namespace.split('.').collect()
                } else {
                    vec![namespace]
                };
                set_path(settings, &path, &|target| {
                    let mut target = match target {
                        Value::Null => Array::new(),
                        Value::Array(array) => array,
                        _ => {
                            return Err(Error::new(
                                "Error",
                                0,
                                "Cannot use a scalar value as an array",
                            ));
                        }
                    };
                    target.insert(key, value.clone());
                    Ok(Value::Array(target))
                })?
            }
            _ => {
                let mut settings = settings;
                settings.insert(key, value);
                settings
            }
        };
        Ok(())
    }

    /// `addInlineSettingArray()`.
    pub fn add_inline_setting_array(
        &mut self,
        namespace: Option<&str>,
        settings: &Array,
    ) -> Result<()> {
        let current = std::mem::take(&mut self.state.inline_settings);
        self.state.inline_settings = match namespace {
            Some(namespace) if truthy(namespace) => {
                let path: Vec<&str> = if namespace.find('.').is_some_and(|position| position > 0) {
                    namespace.split('.').collect()
                } else {
                    vec![namespace]
                };
                set_path(current, &path, &|target| {
                    Ok(Value::Array(array_merge(&[
                        &to_array(Some(&target)),
                        settings,
                    ])))
                })?
            }
            _ => array_merge(&[&current, settings]),
        };
        Ok(())
    }

    /// `render()`/`renderFrontendPage()`: the complete page; resets the renderer afterwards.
    pub fn render(&mut self, request: &Request) -> Result<String> {
        self.render_with(request, &mut NoHooks)
    }

    /// [`Self::render`] with hooks.
    pub fn render_with(
        &mut self,
        request: &Request,
        hooks: &mut dyn RenderHooks,
    ) -> Result<String> {
        self.prepare_rendering();
        let parts = self.render_java_script_and_css(request, hooks)?;
        let meta = self.meta_tags.render(self.state.doc_type)?.join(LF);
        let markers = self.markers(Some(parts), meta);
        let template = self.template()?;
        self.reset();
        Ok(php_trim(&substitute_markers(&template, &markers)).to_string())
    }

    /// `renderPageWithUncachedObjects()`: the page with placeholders for the parts uncached
    /// content may still change; keeps the state for
    /// [`Self::render_java_script_and_css_for_processing_of_uncached_content_objects()`].
    pub fn render_page_with_uncached_objects(&mut self, substitute_hash: &str) -> Result<String> {
        self.prepare_rendering();
        let placeholder = |name: &str| format!("<!-- ###{name}{substitute_hash}### -->");
        let mut markers = self.markers(None, placeholder("META"));
        for (name, value) in &mut markers {
            if !matches!(
                *name,
                "XMLPROLOG_DOCTYPE"
                    | "HTMLTAG"
                    | "HEADTAG"
                    | "INLINECOMMENT"
                    | "SHORTCUT"
                    | "META"
                    | "BODY"
                    | "TRAILING_SLASH_FOR_SELF_CLOSING_TAG"
            ) {
                *value = placeholder(name);
            }
        }
        self.state.body_content.clear();
        let template = self.template()?;
        Ok(php_trim(&substitute_markers(&template, &markers)).to_string())
    }

    /// `renderJavaScriptAndCssForProcessingOfUncachedContentObjects()`: fills the placeholders
    /// of a cached page; resets the renderer afterwards.
    pub fn render_java_script_and_css_for_processing_of_uncached_content_objects(
        &mut self,
        request: &Request,
        cached_page_content: &str,
        substitute_hash: &str,
        hooks: &mut dyn RenderHooks,
    ) -> Result<String> {
        self.prepare_rendering();
        self.state.body_content = cached_page_content.into();
        let parts = self.render_java_script_and_css(request, hooks)?;
        let title = self.title_markup();
        let meta = self.meta_tags.render(self.state.doc_type)?.join(LF);
        let replacements = [
            ("TITLE", title),
            ("CSS_LIBS", parts.css_libs),
            ("CSS_INCLUDE", parts.css_files),
            ("CSS_INLINE", parts.css_inline),
            ("JS_INLINE", parts.js_inline),
            ("JS_INCLUDE", parts.js_files),
            ("JS_LIBS", parts.js_libs),
            ("META", meta),
            ("HEADERDATA", self.state.header_data.join(LF)),
            ("FOOTERDATA", self.state.footer_data.join(LF)),
            ("JS_LIBS_FOOTER", parts.js_footer_libs),
            ("JS_INCLUDE_FOOTER", parts.js_footer_files),
            ("JS_INLINE_FOOTER", parts.js_footer_inline),
        ];
        let mut content = cached_page_content.to_string();
        for (name, value) in replacements {
            content = content.replace(&format!("<!-- ###{name}{substitute_hash}### -->"), &value);
        }
        self.reset();
        Ok(content)
    }

    /// `reset()`: what a rendered page leaves behind for the next one. Title, meta tags, labels,
    /// settings, the favicon and CSS libraries are kept like upstream.
    pub fn reset(&mut self) {
        self.state.locale = Locale::default();
        self.set_doc_type(DocType::Html5);
        self.state.template_file = DEFAULT_TEMPLATE.into();
        self.state.body_content.clear();
        self.state.js_files.clear();
        self.state.js_inline.clear();
        self.state.js_libs.clear();
        self.state.css_files.clear();
        self.state.css_inline.clear();
        self.state.inline_comments.clear();
        self.state.header_data.clear();
        self.state.footer_data.clear();
        self.state.java_script_renderer = JavaScriptRenderer::new(self.import_maps.clone());
    }

    fn set_default_html_tag(&mut self) {
        if self.state.doc_type != DocType::Html5 {
            return;
        }
        let mut attributes: Array = [("lang", self.state.locale.name.as_str())]
            .into_iter()
            .collect();
        if self.state.locale.right_to_left {
            attributes.insert("dir", "rtl");
        }
        self.state.html_tag = format!("<html {}>", implode_attributes(&attributes, true, false));
    }

    fn prepare_rendering(&mut self) {
        if self.state.doc_type.is_xml_compliant() {
            self.state.ending_slash = " /".into();
        } else {
            self.state.shortcut_tag = self.state.shortcut_tag.replace(" />", ">");
            self.state.ending_slash.clear();
        }
    }

    fn title_markup(&self) -> String {
        if truthy(&self.state.title) {
            self.state
                .title_tag
                .replace('|', &htmlspecialchars(&self.state.title))
        } else {
            String::new()
        }
    }

    /// The markers of the template; without parts, the JavaScript and CSS markers are empty.
    fn markers(&self, parts: Option<Parts>, meta: String) -> Vec<(&'static str, String)> {
        let state = &self.state;
        let parts = parts.unwrap_or(Parts {
            js_libs: String::new(),
            js_files: String::new(),
            js_footer_files: String::new(),
            css_libs: String::new(),
            css_files: String::new(),
            js_inline: String::new(),
            css_inline: String::new(),
            js_footer_inline: String::new(),
            js_footer_libs: String::new(),
        });
        let inline_comment = if state.inline_comments.is_empty() {
            String::new()
        } else {
            format!(
                "{LF}{LF}<!-- {LF}{}-->{LF}{LF}",
                state.inline_comments.join(LF)
            )
        };
        let shortcut = if truthy(&state.fav_icon) {
            let arguments = [
                Value::from(htmlspecialchars(&state.fav_icon)),
                Value::from(state.icon_mime_type.as_str()),
            ];
            sprintf(
                state.shortcut_tag.as_bytes(),
                &arguments,
                FormatArguments::Variadic,
                &mut Warnings(&mut Vec::new()),
            )
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
        } else {
            String::new()
        };
        let markers = vec![
            ("XMLPROLOG_DOCTYPE", state.xml_prolog_and_doc_type.clone()),
            ("HTMLTAG", state.html_tag.clone()),
            ("HEADTAG", state.head_tag.clone()),
            ("INLINECOMMENT", inline_comment),
            ("SHORTCUT", shortcut),
            ("CSS_LIBS", parts.css_libs),
            ("CSS_INCLUDE", parts.css_files),
            ("CSS_INLINE", parts.css_inline),
            ("JS_INLINE", parts.js_inline),
            ("JS_INCLUDE", parts.js_files),
            ("JS_LIBS", parts.js_libs),
            ("TITLE", self.title_markup()),
            ("META", meta),
            ("HEADERDATA", state.header_data.join(LF)),
            ("FOOTERDATA", state.footer_data.join(LF)),
            ("JS_LIBS_FOOTER", parts.js_footer_libs),
            ("JS_INCLUDE_FOOTER", parts.js_footer_files),
            ("JS_INLINE_FOOTER", parts.js_footer_inline),
            ("BODY", state.body_content.clone()),
            (
                "TRAILING_SLASH_FOR_SELF_CLOSING_TAG",
                if state.ending_slash.is_empty() {
                    String::new()
                } else {
                    format!(" {}", state.ending_slash)
                },
            ),
        ];
        markers
            .into_iter()
            .map(|(name, value)| (name, php_trim(&value).to_string()))
            .collect()
    }

    /// `getTemplate()`: the template contents, "" when it is no system resource or missing.
    fn template(&self) -> Result<String> {
        let resource = self.resources.create_resource(&self.state.template_file)?;
        if !resource.is_system_resource() {
            return Ok(String::new());
        }
        Ok(self
            .resources
            .contents(&resource)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default())
    }

    fn render_java_script_and_css(
        &mut self,
        request: &Request,
        hooks: &mut dyn RenderHooks,
    ) -> Result<Parts> {
        hooks.pre_process(&mut PageAssets {
            js_libs: &mut self.state.js_libs,
            js_files: &mut self.state.js_files,
            css_libs: &mut self.state.css_libs,
            css_files: &mut self.state.css_files,
            header_data: &mut self.state.header_data,
            footer_data: &mut self.state.footer_data,
            js_inline: &mut self.state.js_inline,
            css_inline: &mut self.state.css_inline,
        });
        let main = self.render_main_java_script_libraries(request)?;
        let mut css_libs = self.render_css(true, request)?;
        let mut css_files = self.render_css(false, request)?;
        let mut css_inline = self.render_css_inline();
        let (js_libs, mut js_footer_libs) = self.render_java_script_entries(true, request)?;
        let (mut js_files, mut js_footer_files) =
            self.render_java_script_entries(false, request)?;
        let (mut js_inline, mut js_footer_inline) = self.render_inline_java_script();
        let mut js_libs = format!("{main}{js_libs}");
        if self.state.move_js_from_header_to_footer {
            js_footer_libs = format!("{js_libs}{LF}{js_footer_libs}");
            js_libs.clear();
            js_footer_files = format!("{js_files}{LF}{js_footer_files}");
            js_files.clear();
            js_footer_inline = format!("{js_inline}{LF}{js_footer_inline}");
            js_inline.clear();
        }
        let ending_slash = self.state.ending_slash.clone();
        let mut assets = AssetRenderer {
            collector: &self.asset_collector,
            resources: &self.resources,
            request: Some(request),
            hashes: &mut self.hashes,
        };
        js_inline.push_str(&assets.render_inline_java_script(true, self.nonce.as_mut()));
        js_footer_inline.push_str(&assets.render_inline_java_script(false, self.nonce.as_mut()));
        js_files.push_str(&assets.render_java_script(true, self.nonce.as_mut())?);
        js_footer_files.push_str(&assets.render_java_script(false, self.nonce.as_mut())?);
        css_inline.push_str(&assets.render_inline_style_sheets(true, self.nonce.as_mut()));
        js_footer_files.push_str(&assets.render_inline_style_sheets(false, self.nonce.as_mut()));
        css_libs.push_str(&assets.render_style_sheets(true, &ending_slash, self.nonce.as_mut())?);
        css_files.push_str(&assets.render_style_sheets(
            false,
            &ending_slash,
            self.nonce.as_mut(),
        )?);
        hooks.post_process(&mut RenderedAssets {
            js_libs: &mut js_libs,
            js_files: &mut js_files,
            js_footer_libs: &mut js_footer_libs,
            js_footer_files: &mut js_footer_files,
            css_libs: &mut css_libs,
            css_files: &mut css_files,
            js_inline: &mut js_inline,
            css_inline: &mut css_inline,
            js_footer_inline: &mut js_footer_inline,
            header_data: &mut self.state.header_data,
            footer_data: &mut self.state.footer_data,
        });
        Ok(Parts {
            js_libs,
            js_files,
            js_footer_files,
            css_libs,
            css_files,
            js_inline,
            css_inline,
            js_footer_inline,
            js_footer_libs,
        })
    }

    fn render_main_java_script_libraries(&mut self, request: &Request) -> Result<String> {
        for module in self.asset_collector.java_script_modules() {
            self.load_java_script_module(&module)?;
        }
        if self.state.apply_nonce_hint
            && let Some(nonce) = self.nonce.as_mut()
        {
            let lit_nonce = nonce.consume_inline(Directive::ScriptSrcElem);
            self.state
                .java_script_renderer
                .add_global_assignment([("litNonce", lit_nonce)].into_iter().collect());
        }
        let site_path = request.site_path.clone();
        let backend = self.backend.clone();
        if let Some(backend) = &backend {
            self.state
                .java_script_renderer
                .import_map_mut()
                .set_virtual_imports(backend.virtual_imports.clone());
        }
        let import_map_nonce = match backend {
            Some(_) => self.nonce.as_mut(),
            None => None,
        };
        let mut out = self.state.java_script_renderer.render_import_map(
            &self.resources,
            &site_path,
            import_map_nonce,
        )?;
        self.load_java_script_language_strings();
        if let Some(backend) = &backend {
            self.state
                .inline_settings
                .insert("ajaxUrls", backend.ajax_urls.clone());
            let css: Array = [(
                "backend",
                Value::from(
                    self.public_url("EXT:backend/Resources/Public/Css/backend.css", request)?,
                ),
            )]
            .into_iter()
            .collect();
            self.state.inline_settings.insert("cssUrls", css);
            let mut cache = match self.state.inline_settings.get(&Key::from("cache")) {
                Some(Value::Array(cache)) => cache.clone(),
                _ => Array::new(),
            };
            cache.insert(
                "iconCacheIdentifier",
                backend.icon_cache_identifier.as_str(),
            );
            self.state.inline_settings.insert("cache", cache);
        }
        let mut assignments = Array::new();
        if !self.state.inline_settings.is_empty() {
            assignments.insert("settings", self.state.inline_settings.clone());
        }
        let labels = self.parse_language_labels_for_java_script();
        if !labels.is_empty() {
            assignments.insert("lang", labels);
        }
        if !assignments.is_empty() && backend.is_some() {
            self.state.java_script_renderer.add_global_assignment(
                [("TYPO3", Value::Array(assignments))].into_iter().collect(),
            );
        } else if !assignments.is_empty() {
            let json = json_encode(&Value::Array(assignments), 0)
                .map(|json| String::from_utf8_lossy(&json).into_owned())
                .unwrap_or_default();
            let content = format!(
                "var TYPO3 = Object.assign(TYPO3 || {{}}, Object.fromEntries(Object.entries({json}).filter((entry) => !['__proto__', 'prototype', 'constructor'].includes(entry[0]))));\r\n"
            );
            let attributes: Array = match self.nonce.as_mut() {
                Some(nonce) => [("nonce", nonce.consume_inline(Directive::ScriptSrcElem))]
                    .into_iter()
                    .collect(),
                None => Array::new(),
            };
            out.push_str(&self.wrap_inline_script(&content, attributes));
        }
        out.push_str(&self.state.java_script_renderer.render(
            &self.resources,
            self.nonce.as_mut(),
            &site_path,
        )?);
        Ok(out)
    }

    fn parse_language_labels_for_java_script(&self) -> Array {
        let mut labels = Array::new();
        for (key, unit) in self.state.inline_language_labels.iter() {
            let value = match unit {
                Value::Array(units) => match units.values().next() {
                    Some(Value::Array(unit)) => match unit.get(&Key::from("target")) {
                        Some(target) if !target.is_null() => target.clone(),
                        _ => unit
                            .get(&Key::from("source"))
                            .cloned()
                            .unwrap_or(Value::Null),
                    },
                    _ => Value::Null,
                },
                other => other.clone(),
            };
            labels.insert(key.clone(), value);
        }
        labels
    }

    fn load_java_script_language_strings(&mut self) {
        let files = std::mem::take(&mut self.state.inline_language_label_files);
        for file in files.values() {
            let all = match &self.labels {
                Some(loader) => loader.labels(&file.file_reference, &self.state.locale),
                None => Array::new(),
            };
            let mut from_file = Array::new();
            for (label, value) in all.iter() {
                let label = key_string(label);
                if file.selection_prefix.is_empty() || label.starts_with(&file.selection_prefix) {
                    let label = if file.strip_from_selection_name.is_empty() {
                        label
                    } else {
                        label.replace(&file.strip_from_selection_name, "")
                    };
                    from_file.insert(label, value.clone());
                }
            }
            self.state.inline_language_labels =
                array_merge(&[&self.state.inline_language_labels, &from_file]);
        }
    }

    /// `getPublicUrlForFile()`.
    fn public_url(&self, file: &str, request: &Request) -> Result<String> {
        let resource = self.resources.create_public_resource(file)?;
        self.resources
            .generate_uri(&resource, Some(request), &UriGenerationOptions::default())
    }

    /// The hash of a static file for the CSP header: its integrity, else its contents.
    fn collect_file_hash(
        &mut self,
        directive: Directive,
        integrity: &str,
        file: &str,
    ) -> Result<()> {
        if !integrity.is_empty() {
            self.hashes.add_generic_hash_value(directive, integrity);
            return Ok(());
        }
        let resource = self.resources.create_resource(file)?;
        if resource.is_system_resource() {
            self.hashes
                .add_resource_hash(&self.resources, directive, &resource);
        }
        Ok(())
    }

    fn render_css(&mut self, libraries: bool, request: &Request) -> Result<String> {
        let entries: Vec<CssEntry> = if libraries {
            &self.state.css_libs
        } else {
            &self.state.css_files
        }
        .values()
        .cloned()
        .collect();
        let mut out = String::new();
        for entry in entries {
            let tag = self.css_tag(&entry, request)?;
            if entry.options.force_on_top {
                out = format!("{tag}{out}");
            } else {
                out.push_str(&tag);
            }
        }
        Ok(out)
    }

    /// `createCssTag()`: a `<link>`, or a `<style>` with the file contents for inline files.
    fn css_tag(&mut self, entry: &CssEntry, request: &Request) -> Result<String> {
        let options = &entry.options;
        let resource = if options.inline {
            Some(self.resources.create_resource(&entry.file)?)
        } else {
            None
        };
        let mut tag = match resource.filter(Resource::is_system_resource) {
            Some(resource) => self.inline_css_tag(&resource, options, request)?,
            None => {
                self.collect_file_hash(Directive::StyleSrcElem, &options.integrity, &entry.file)?;
                let mut attributes = Array::new();
                if truthy(&options.rel) {
                    attributes.insert("rel", options.rel.as_str());
                }
                attributes.insert("href", self.public_url(&entry.file, request)?);
                for (name, value) in [
                    ("media", &options.media),
                    ("title", &options.title),
                    ("integrity", &options.integrity),
                    ("crossorigin", &options.crossorigin),
                ] {
                    if truthy(value) {
                        attributes.insert(name, value.as_str());
                    }
                }
                if let Some(nonce) = self.nonce.as_mut() {
                    attributes.insert("nonce", nonce.consume_static(Directive::StyleSrcElem));
                }
                let attributes = array_merge(&[&attributes, &options.tag_attributes]);
                format!(
                    "<link {}{}>",
                    implode_attributes(&attributes, true, true),
                    self.state.ending_slash
                )
            }
        };
        tag = all_wrap(tag, &options.all_wrap, &options.split_char);
        tag.push_str(LF);
        Ok(tag)
    }

    /// `createInlineCssTagFromFile()`.
    fn inline_css_tag(
        &mut self,
        resource: &Resource,
        options: &CssOptions,
        request: &Request,
    ) -> Result<String> {
        let Ok(contents) = self.resources.contents(resource) else {
            return Ok(String::new());
        };
        let contents = String::from_utf8_lossy(&contents).into_owned();
        let directory = format!("{}/", dirname(&resource.to_string()));
        let fixed = fix_relative_url_paths(&self.resources, &contents, &directory, request)?;
        self.hashes
            .add_inline_hash(Directive::StyleSrcElem, &format!("{LF}{fixed}{LF}"));
        let mut attributes = Array::new();
        if truthy(&options.media) {
            attributes.insert("media", options.media.as_str());
        }
        if truthy(&options.title) {
            attributes.insert("title", options.title.as_str());
        }
        if let Some(nonce) = self.nonce.as_mut() {
            attributes.insert("nonce", nonce.consume_inline(Directive::StyleSrcElem));
        }
        let attributes = array_merge(&[&attributes, &options.tag_attributes]);
        Ok(self.wrap_inline_style(&fixed, attributes))
    }

    fn render_css_inline(&mut self) -> String {
        if self.state.css_inline.is_empty() {
            return String::new();
        }
        let mut items: [Vec<String>; 2] = [Vec::new(), Vec::new()];
        for (name, entry) in &self.state.css_inline {
            let code = format!("/*{}*/{LF}{}{LF}", htmlspecialchars(name), entry.code);
            let group = &mut items[usize::from(entry.csp)];
            if entry.force_on_top {
                group.insert(0, code);
            } else {
                group.push(code);
            }
        }
        let mut rendered = Vec::new();
        for (csp, group) in items.iter().enumerate() {
            if group.is_empty() {
                continue;
            }
            let content = group.concat();
            if csp == 1 {
                self.hashes
                    .add_inline_hash(Directive::StyleSrcElem, &format!("{LF}{content}{LF}"));
            }
            let attributes: Array = match self.nonce.as_mut() {
                Some(nonce) if csp == 1 => {
                    [("nonce", nonce.consume_inline(Directive::StyleSrcElem))]
                        .into_iter()
                        .collect()
                }
                _ => Array::new(),
            };
            rendered.push(self.wrap_inline_style(&content, attributes));
        }
        rendered.join(LF)
    }

    /// `renderAdditionalJavaScriptLibraries()` and `renderJavaScriptFiles()`.
    fn render_java_script_entries(
        &mut self,
        libraries: bool,
        request: &Request,
    ) -> Result<(String, String)> {
        let entries: Vec<JsEntry> = if libraries {
            &self.state.js_libs
        } else {
            &self.state.js_files
        }
        .values()
        .cloned()
        .collect();
        let (mut header, mut footer) = (String::new(), String::new());
        for entry in entries {
            let options = &entry.options;
            self.collect_file_hash(Directive::ScriptSrcElem, &options.integrity, &entry.file)?;
            let mut attributes = Array::new();
            attributes.insert("src", self.public_url(&entry.file, request)?);
            if truthy(&entry.mime_type) {
                attributes.insert("type", entry.mime_type.as_str());
            }
            for (name, enabled) in [
                ("async", options.async_),
                ("defer", options.defer),
                ("nomodule", options.nomodule),
            ] {
                if enabled {
                    attributes.insert(name, name);
                }
            }
            for (name, value) in [
                ("integrity", &options.integrity),
                ("crossorigin", &options.crossorigin),
            ] {
                if truthy(value) {
                    attributes.insert(name, value.as_str());
                }
            }
            if let Some(nonce) = self.nonce.as_mut() {
                attributes.insert("nonce", nonce.consume_static(Directive::ScriptSrcElem));
            }
            let attributes = array_merge(&[&attributes, &options.tag_attributes]);
            let mut tag = format!(
                "<script {}></script>",
                implode_attributes(&attributes, true, true)
            );
            tag = all_wrap(tag, &options.all_wrap, &options.split_char);
            tag.push_str(LF);
            let target = if entry.footer {
                &mut footer
            } else {
                &mut header
            };
            if options.force_on_top {
                *target = format!("{tag}{target}");
            } else {
                target.push_str(&tag);
            }
        }
        if self.state.move_js_from_header_to_footer {
            footer = if libraries {
                format!("{header}{LF}{footer}")
            } else {
                format!("{header}{footer}")
            };
            header.clear();
        }
        Ok((header, footer))
    }

    /// `renderInlineJavaScript()`.
    fn render_inline_java_script(&mut self) -> (String, String) {
        if self.state.js_inline.is_empty() {
            return (String::new(), String::new());
        }
        let mut regular: [Vec<String>; 2] = [Vec::new(), Vec::new()];
        let mut footer: [Vec<String>; 2] = [Vec::new(), Vec::new()];
        for (name, entry) in &self.state.js_inline {
            let code = format!("/*{}*/{LF}{}{LF}", htmlspecialchars(name), entry.code);
            let groups = if entry.footer {
                &mut footer
            } else {
                &mut regular
            };
            let group = &mut groups[usize::from(entry.csp)];
            if entry.force_on_top {
                group.insert(0, code);
            } else {
                group.push(code);
            }
        }
        let regular = self.wrap_inline_groups(&regular);
        let footer = self.wrap_inline_groups(&footer);
        if self.state.move_js_from_header_to_footer {
            return (String::new(), format!("{regular}{footer}"));
        }
        (regular, footer)
    }

    fn wrap_inline_groups(&mut self, groups: &[Vec<String>; 2]) -> String {
        let mut rendered = Vec::new();
        for (csp, group) in groups.iter().enumerate() {
            if group.is_empty() {
                continue;
            }
            let content = group.concat();
            if csp == 1 {
                self.hashes
                    .add_inline_hash(Directive::ScriptSrcElem, &format!("{LF}{content}{LF}"));
            }
            let attributes: Array = match self.nonce.as_mut() {
                Some(nonce) if csp == 1 => {
                    [("nonce", nonce.consume_inline(Directive::ScriptSrcElem))]
                        .into_iter()
                        .collect()
                }
                _ => Array::new(),
            };
            rendered.push(self.wrap_inline_script(&content, attributes));
        }
        rendered.join(LF)
    }

    fn wrap_inline_style(&self, content: &str, attributes: Array) -> String {
        let list = implode_attributes(&attributes, true, false);
        let attributes = if list.is_empty() {
            String::new()
        } else {
            format!(" {list}")
        };
        if self.state.doc_type != DocType::Html5 || self.state.doc_type.is_xml_compliant() {
            return format!(
                "<style{attributes}>\n/*<![CDATA[*/\n<!-- \n{content}-->\n/*]]>*/\n</style>\n"
            );
        }
        format!("<style{attributes}>\n{content}\n</style>\n")
    }

    fn wrap_inline_script(&self, content: &str, mut attributes: Array) -> String {
        let cdata = self.state.doc_type != DocType::Html5 || self.state.doc_type.is_xml_compliant();
        if cdata {
            attributes.insert("type", "text/javascript");
        }
        let list = implode_attributes(&attributes, true, false);
        let attributes = if list.is_empty() {
            String::new()
        } else {
            format!(" {list}")
        };
        if cdata {
            return format!("<script{attributes}>\n/*<![CDATA[*/\n{content}/*]]>*/\n</script>\n");
        }
        format!("<script{attributes}>\n{content}\n</script>\n")
    }
}

/// `explode($splitChar ?: '|', $allWrap, 2)` around the tag; a wrap without the split
/// character only prefixes.
fn all_wrap(tag: String, wrap: &str, split_char: &str) -> String {
    if !truthy(wrap) {
        return tag;
    }
    let split = if truthy(split_char) { split_char } else { "|" };
    match wrap.split_once(split) {
        Some((before, after)) => format!("{before}{tag}{after}"),
        None => format!("{wrap}{tag}"),
    }
}

/// `MarkerBasedTemplateService::substituteMarkerArray($template, $markers, '###|###')`:
/// markers are replaced one after another, so earlier values can contain later markers.
fn substitute_markers(template: &str, markers: &[(&str, String)]) -> String {
    let mut content = template.to_string();
    for (name, value) in markers {
        content = content.replace(&format!("###{name}###"), value);
    }
    content
}

/// `$a = &$settings[$part]` for each part of the path, then `$a = $f($a)`.
fn set_path(settings: Array, path: &[&str], f: &dyn Fn(Value) -> Result<Value>) -> Result<Array> {
    let mut settings = settings;
    let key = Key::from(path[0]);
    let current = settings.get(&key).cloned().unwrap_or(Value::Null);
    let value = if path.len() == 1 {
        f(current)?
    } else {
        let nested = match current {
            Value::Null => Array::new(),
            Value::Array(array) => array,
            _ => {
                return Err(Error::new(
                    "Error",
                    0,
                    "Cannot use a scalar value as an array",
                ));
            }
        };
        Value::Array(set_path(nested, &path[1..], f)?)
    };
    settings.insert(key, value);
    Ok(settings)
}
