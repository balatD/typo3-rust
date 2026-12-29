//! `Frontend\Http\RequestHandler`: generates the page from the PAGE object of the request's
//! TypoScript and turns it into the response.

use indexmap::IndexMap;
use md5::{Digest, Md5};
use typo3_page_renderer::page_title::convert_typoscript_array_to_plain_array;
use typo3_page_renderer::{
    ConsumableNonce, CssOptions, DocType, FileArgument, JsOptions, PageTitleProviderManager,
    UriGenerationOptions, UrlConfig,
};
use typo3_typoscript::{ArrayValue, FrontendTypoScript, TypoScriptArray};

use crate::bridge::{
    php_array, php_string, record_to_array, site_array, site_value, ts_array, ts_string, ts_truthy,
    typoscript_to_php,
};
use crate::event::{ModifyHrefLangTagsEvent, listener_error};
use crate::extension::{Hooks, HrefLangGenerator, PageTitleProvider};
use crate::http::Response;
use crate::middleware::csp;
use crate::page_cache::{CacheLifetimeCalculator, CachedPage};
use crate::pipeline::{FrontendRequest, PageInformation, Scope};
use crate::{ContentObjectRenderer, Error, Request, Value, conditions};

const LF: &str = "\n";

/// `Typo3Information::getInlineHeaderComment()`.
fn inline_header_comment(year: &str) -> String {
    format!(
        "\tThis website is powered by TYPO3 - inspiring people to share!\n\tTYPO3 is a free open source Content Management Framework initially created by Kasper Skaarhoj and licensed under GNU/GPL.\n\tTYPO3 is copyright 1998-{year} of Kasper Skaarhoj. Extensions are copyright of their respective owners.\n\tInformation and contribution at https://typo3.org/\n"
    )
}

pub(crate) fn page_renderer_error(error: typo3_page_renderer::Error) -> Error {
    Error::exception(error.code.max(0) as u64, error.message)
}

/// The state of `frontend.page.parts` the handler works with besides what the content
/// object renderer keeps.
struct PageParts {
    http_content_type: String,
    page_title_cache: IndexMap<String, String>,
}

/// The request handler's view on the request.
struct Handler<'s, 'a> {
    scope: &'s Scope<'a>,
    request: &'s FrontendRequest<'a>,
    typoscript: &'s FrontendTypoScript,
    information: &'s PageInformation,
    render: Request,
    parts: PageParts,
    titles: std::rc::Rc<std::cell::RefCell<PageTitleProviderManager>>,
    /// `PageParts::getPageRendererSubstitutionHash()`.
    substitution_hash: String,
    /// The element of `NonceValueSubstitution`: the nonce the content was generated with.
    generated_nonce: Option<String>,
}

/// `handle()`.
pub(crate) fn handle(scope: &Scope<'_>, request: FrontendRequest<'_>) -> Result<Response, Error> {
    let typoscript = request
        .typoscript
        .clone()
        .ok_or_else(|| Error::exception(1761829876, "Attribute frontend.typoscript is missing"))?;
    let information = request.page_information.clone().ok_or_else(|| {
        Error::exception(1761829876, "Attribute frontend.page.information is missing")
    })?;
    if let Some(user) = scope.frontend_user.borrow().as_ref() {
        // $GLOBALS['TYPO3_REQUEST'] is set from here on
        let mut user = user.borrow_mut();
        user.cookie_in_global_request = request.server.cookie_params.contains_key(&user.name);
    }
    if scope.policy_bag.borrow().is_some() {
        let nonce = ConsumableNonce::new(scope.globals.request_id.nonce.clone());
        scope.page_renderer.borrow_mut().set_nonce(Some(nonce));
    }
    let titles = PageTitleProviderManager::new(scope.instance.packages.is_active("seo"));
    let titles = std::rc::Rc::new(std::cell::RefCell::new(titles));
    let mut handler = Handler {
        scope,
        request: &request,
        typoscript: &typoscript,
        information: &information,
        render: content_object_request(
            scope,
            &request,
            Some(&typoscript),
            &information,
            titles.clone(),
        ),
        parts: PageParts {
            http_content_type: "text/html; charset=utf-8".to_string(),
            page_title_cache: IndexMap::new(),
        },
        titles,
        generated_nonce: None,
        substitution_hash: format!(
            "{:x}",
            Md5::digest(
                format!(
                    "{}{}pageRenderer",
                    scope.globals.request_id.short, scope.globals.exec_time
                )
                .as_bytes()
            )
        ),
    };
    let services = handler.render.services.clone();
    let localization = scope.instance.fluid()?.localization.clone();
    scope
        .page_renderer
        .borrow_mut()
        .set_label_loader(std::rc::Rc::new(crate::fluid::Labels { localization }));
    let mut response = match &services {
        Some(services) if services.fal_settings.is_some() => {
            let files = services.fal(&handler.render)?;
            let resources = &services.resources;
            resources.with_stored_files(files, || handler.respond())
        }
        _ => handler.respond(),
    };
    let Some(services) = services else {
        return response;
    };
    match &mut response {
        Ok(response) => {
            response.delay = services.delay.get();
            response.problems = services.problems.take();
        }
        Err(Error::Propagate) => {
            let is_cacheable = handler.render.page_parts.not_cached.is_empty();
            scope.replaces_cacheable_page.set(is_cacheable);
            let propagated = crate::extbase::propagated_response(scope, &request, &services)?;
            *scope.propagated.borrow_mut() = Some(propagated);
        }
        Err(_) => {}
    }
    response
}

impl Handler<'_, '_> {
    /// The response for a page of the cache or a generated one.
    fn respond(&mut self) -> Result<Response, Error> {
        let mut content = match &self.request.cached_page {
            Some(page) => self.restore_page(page),
            None => self.generate_page()?,
        };
        if !self.render.page_parts.not_cached.is_empty() || self.generated_nonce.is_some() {
            content = self.calculate_non_cached_elements(content)?;
        }
        content = self.display_preview_info_message(content)?;
        self.add_http_headers(content)
    }

    fn http_content_type(&self) -> String {
        self.render
            .page_parts
            .http_content_type
            .clone()
            .unwrap_or_else(|| self.parts.http_content_type.clone())
    }

    /// Generates the cacheable content and queues it for the page cache.
    fn generate_page(&mut self) -> Result<String, Error> {
        let record = &self.information.page_record;
        let tstamp = record.get("tstamp").map_or(0, typo3_page::Field::as_int);
        let last_changed = record
            .get("SYS_LASTCHANGED")
            .map_or(0, typo3_page::Field::as_int);
        self.render.page_parts.last_changed = tstamp.max(last_changed);
        let doc_type = DocType::from_configuration_key(self.config_string("doctype").unwrap_or(""));
        self.scope.page_renderer.borrow_mut().set_doc_type(doc_type);
        let mut content = self.generate_page_content()?;
        let has_uncached = !self.render.page_parts.not_cached.is_empty();
        let prepared = csp::prepare_page(self.scope, self.request, &content, has_uncached)?;
        if let Some(prepared) = prepared {
            content = prepared.content;
            self.generated_nonce = prepared.nonce;
        }
        if self.scope.cache_instruction.is_caching_allowed() {
            self.enqueue_cache_entry(&content)?;
        }
        self.update_sys_last_changed()?;
        Ok(content)
    }

    /// The cache tags of the page and the deferred entry of the page cache.
    fn enqueue_cache_entry(&self, content: &str) -> Result<(), Error> {
        let information = self.information;
        let record = &information.page_record;
        let mut collector = self.scope.cache_collector.borrow_mut();
        let lifetime = CacheLifetimeCalculator::new(
            &self.scope.instance.connection,
            &self.scope.instance.tca,
            self.scope.access_time(),
            &collector,
        )
        .lifetime_for_page(information.id, record, self.config())?;
        collector.add_tag(&format!("pageId_{}", information.id), lifetime);
        if information.id != information.content_from_pid {
            collector.add_tag(
                &format!("pageId_{}", information.content_from_pid),
                lifetime,
            );
        }
        let localized = record
            .get("_LOCALIZED_UID")
            .map_or(0, typo3_page::Field::as_int);
        if localized > 0 {
            collector.add_tag(&format!("pageId_{localized}"), lifetime);
        }
        let tags = record
            .get("cache_tags")
            .map(typo3_page::Field::as_string)
            .unwrap_or_default();
        for tag in typo3_core::php::trim_explode(",", &tags, true) {
            collector.add_tag(tag, lifetime);
        }
        let not_cached = self.render.page_parts.not_cached.clone();
        if not_cached
            .iter()
            .any(|element| !element.state.is_cacheable())
        {
            return Ok(());
        }
        let page_renderer = self.scope.page_renderer.borrow();
        *self.scope.cache_entry.borrow_mut() = Some((
            self.request.page_cache_identifier.clone(),
            CachedPage {
                nonce: self.generated_nonce.clone(),
                hashes: page_renderer.hashes.clone(),
                policy_mutations: self.scope.policy_mutations.borrow().clone(),
                content: content.to_string(),
                content_type: self.http_content_type(),
                not_cached,
                substitution_hash: self.substitution_hash.clone(),
                page_renderer: page_renderer.state(),
                asset_collector: page_renderer.asset_collector.clone(),
                page_title_cache: self.parts.page_title_cache.clone(),
            },
        ));
        Ok(())
    }

    /// Sets the state a page of the cache was generated with; the cached content.
    fn restore_page(&mut self, page: &CachedPage) -> String {
        self.parts.http_content_type = page.content_type.clone();
        self.parts.page_title_cache = page.page_title_cache.clone();
        self.substitution_hash = page.substitution_hash.clone();
        self.generated_nonce = page.nonce.clone();
        let has_uncached = page.nonce.is_some() || !page.not_cached.is_empty();
        csp::restore_page(self.scope, has_uncached);
        *self.scope.policy_mutations.borrow_mut() = page.policy_mutations.clone();
        self.render.page_parts.not_cached = page.not_cached.clone();
        let mut page_renderer = self.scope.page_renderer.borrow_mut();
        page_renderer.update_state(page.page_renderer.clone());
        page_renderer.asset_collector = page.asset_collector.clone();
        page_renderer.hashes = page.hashes.clone();
        page.content.clone()
    }

    /// `displayPreviewInfoMessage()`: the preview badge on hidden pages a backend user sees.
    fn display_preview_info_message(&self, content: String) -> Result<String, Error> {
        let offline = self.scope.context.borrow().workspace.id != 0;
        if !self.scope.preview.get()
            || offline
            || ts_truthy(self.config(), "disablePreviewNotification")
        {
            return Ok(content);
        }
        let message = match self
            .config_string("message_preview")
            .filter(|message| !message.is_empty())
        {
            Some(message) => message.to_string(),
            None => {
                let label = self.preview_label()?;
                let styles = [
                    "position: fixed",
                    "top: 15px",
                    "right: 15px",
                    "padding: 8px 18px",
                    "background: #fff3cd",
                    "border: 1px solid #ffeeba",
                    "font-family: sans-serif",
                    "font-size: .875em",
                    "font-weight: bold",
                    "color: #856404",
                    "z-index: 20000",
                    "user-select: none",
                    "pointer-events: none",
                    "text-align: center",
                    "border-radius: 2px",
                ];
                format!(
                    "<div id=\"typo3-preview-info\" style=\"{}\">{}</div>",
                    styles.join(";"),
                    typo3_authentication::php::htmlspecialchars(&label)
                )
            }
        };
        // str_ireplace('</body>', $message . '</body>', $content)
        let mut out = String::with_capacity(content.len() + message.len());
        let lower = content.to_ascii_lowercase();
        let mut last = 0;
        for (position, _) in lower.match_indices("</body>") {
            out.push_str(&content[last..position]);
            out.push_str(&message);
            out.push_str("</body>");
            last = position + "</body>".len();
        }
        out.push_str(&content[last..]);
        Ok(out)
    }

    /// `translate('preview', 'frontend.general')` in the backend user's language.
    fn preview_label(&self) -> Result<String, Error> {
        let lang = self
            .scope
            .backend_user
            .borrow()
            .as_ref()
            .and_then(|user| user.user_field("lang").map(crate::bridge::php_string))
            .unwrap_or_default();
        let instance = self.scope.instance;
        let localization = typo3_localization::Localization::new(
            instance.environment.clone(),
            instance.packages.clone(),
            String::new(),
            typo3_localization::Configuration::default(),
        );
        let locale = localization.locales.create_locale(
            match lang.as_str() {
                "" | "default" => "en",
                lang => lang,
            },
            None,
        );
        let language = localization
            .create_language_service(typo3_localization::LocaleArgument::Locale(&locale));
        language
            .translate(
                "preview",
                "frontend.general",
                &typo3_php::Array::new(),
                None,
            )
            .map(Option::unwrap_or_default)
            .map_err(|error| Error::Engine(format!("{error:?}")))
    }

    fn config(&self) -> &TypoScriptArray {
        &self.typoscript.config_array
    }

    fn config_string(&self, key: &str) -> Option<&str> {
        ts_string(&self.typoscript.config_array, key)
    }

    fn page_array(&self) -> &TypoScriptArray {
        self.typoscript
            .page_array
            .as_ref()
            .expect("PrepareTypoScriptFrontendRendering checked the PAGE object")
    }

    fn page_record_array(&self) -> crate::Array {
        record_to_array(&self.information.page_record)
    }

    /// A content object renderer for the page record, as `start($pageRecord, 'pages')`.
    fn renderer(&mut self) -> ContentObjectRenderer<'_> {
        let data = self.page_record_array();
        let mut renderer = ContentObjectRenderer::new(&mut self.render);
        renderer.start(data, "pages");
        renderer
    }

    /// `generatePageContent()`.
    fn generate_page_content(&mut self) -> Result<String, Error> {
        let page_content = self.generate_page_body_content()?;
        if ts_truthy(self.config(), "disableAllHeaderCode") {
            return Ok(page_content);
        }
        self.process_html_based_rendering_settings()?;
        let mut page_renderer = self.scope.page_renderer.borrow_mut();
        page_renderer.add_body_content(&format!("{LF}{page_content}"));
        if !self.render.page_parts.not_cached.is_empty() {
            return page_renderer
                .render_page_with_uncached_objects(&self.substitution_hash)
                .map_err(page_renderer_error);
        }
        let request = self.resource_request();
        let mut hooks = Hooks {
            registered: self.scope.instance.extbase().page_renderer_hooks.clone(),
            request: &mut self.render,
            failure: None,
        };
        let content = page_renderer.render_with(&request, &mut hooks);
        hooks.failure.map_or(Ok(()), Err)?;
        content.map_err(page_renderer_error)
    }

    /// `calculateNonCachedElements()`.
    fn calculate_non_cached_elements(&mut self, content: String) -> Result<String, Error> {
        let content = self.recursively_replace_int_placeholders(content)?;
        let title = self.generate_page_title()?;
        let request = self.resource_request();
        let content = {
            let mut page_renderer = self.scope.page_renderer.borrow_mut();
            page_renderer.set_title(&title);
            let mut hooks = Hooks {
                registered: self.scope.instance.extbase().page_renderer_hooks.clone(),
                request: &mut self.render,
                failure: None,
            };
            let content = page_renderer
                .render_java_script_and_css_for_processing_of_uncached_content_objects(
                    &request,
                    &content,
                    &self.substitution_hash,
                    &mut hooks,
                );
            hooks.failure.map_or(Ok(()), Err)?;
            content.map_err(page_renderer_error)?
        };
        self.recursively_replace_int_placeholders(content)
    }

    /// `recursivelyReplaceIntPlaceholdersInContent()`: repeats while rendering registers new
    /// uncached elements.
    fn recursively_replace_int_placeholders(
        &mut self,
        mut content: String,
    ) -> Result<String, Error> {
        loop {
            let elements = self.render.page_parts.not_cached.clone();
            content = self.substitute_non_cacheable_parts(&elements, &content)?;
            if self.render.page_parts.not_cached.len() <= elements.len() {
                return Ok(content);
            }
        }
    }

    /// `processNonCacheableContentPartsAndSubstituteContentMarkers()`.
    fn substitute_non_cacheable_parts(
        &mut self,
        elements: &[crate::NotCachedElement],
        incoming: &str,
    ) -> Result<String, Error> {
        let mut content = String::new();
        for (counter, part) in incoming.split("<!--INT_SCRIPT.").enumerate() {
            if part.get(32..35) == Some("-->") {
                let key = format!("INT_SCRIPT.{}", &part[..32]);
                if let Some(element) = elements.iter().find(|element| element.subst_key == key) {
                    let mut renderer =
                        ContentObjectRenderer::from_state(&mut self.render, element.state.clone());
                    let rendered = match element.kind.as_str() {
                        "COA" => renderer.cobj_get_single("COA", &element.conf)?,
                        "FUNC" => renderer.cobj_get_single("USER", &element.conf)?,
                        "POSTUSERFUNC" => renderer
                            .call_user_function(
                                &element.post_user_func,
                                &element.conf,
                                Value::String(element.content.clone()),
                            )?
                            .to_php_string(),
                        _ => String::new(),
                    };
                    content.push_str(&rendered);
                }
                content.push_str(&part[35..]);
            } else if counter > 0 {
                content.push_str("<!--INT_SCRIPT.");
                content.push_str(part);
            } else {
                content.push_str(part);
            }
        }
        Ok(self.substitute_nonce(content))
    }

    /// `NonceValueSubstitution::substituteNonce()`.
    fn substitute_nonce(&self, content: String) -> String {
        let mut page_renderer = self.scope.page_renderer.borrow_mut();
        let nonce = page_renderer.nonce_mut();
        match (&self.generated_nonce, nonce) {
            (Some(generated), Some(nonce))
                if *generated != nonce.value && content.contains(generated) =>
            {
                content.replace(generated, &nonce.consume())
            }
            _ => content,
        }
    }

    /// `generatePageBodyContent()`.
    fn generate_page_body_content(&mut self) -> Result<String, Error> {
        let page = self.page_array().clone();
        let mut renderer = self.renderer();
        let mut content = renderer.cobj_get(&page)?;
        if let Some(wrap) = page.get("wrap").filter(|_| ts_truthy(&page, "wrap")) {
            let wrap = match wrap {
                ArrayValue::Value(wrap) => Value::String(wrap.clone()),
                ArrayValue::Array(_) => Value::String("Array".to_string()),
            };
            content = renderer
                .wrap(Value::String(content), &wrap, "|")?
                .to_php_string();
        }
        if let Some(std_wrap) = ts_array(&page, "stdWrap.").filter(|conf| !conf.is_empty()) {
            content = renderer.std_wrap(&content, std_wrap)?.unwrap_or_default();
        }
        Ok(content)
    }

    /// What `SystemResourcePublisher` reads of the request.
    fn resource_request(&self) -> typo3_page_renderer::Request {
        let params = self.request.normalized_params.clone().unwrap_or_default();
        typo3_page_renderer::Request {
            site_path: params.site_path,
            site_url: params.site_url,
            typoscript: Some(UrlConfig {
                abs_ref_prefix: self.config_string("absRefPrefix").unwrap_or("").to_string(),
                force_absolute_urls: ts_truthy(self.config(), "forceAbsoluteUrls"),
            }),
        }
    }

    /// `processHtmlBasedRenderingSettings()`.
    fn process_html_based_rendering_settings(&mut self) -> Result<(), Error> {
        let config = self.config().clone();
        let page = self.page_array().clone();
        let setup = self.typoscript.setup_array.clone();
        if ts_truthy(&config, "moveJsFromHeaderToFooter") {
            self.scope
                .page_renderer
                .borrow_mut()
                .enable_move_js_from_header_to_footer();
        }
        if let Some(template) = ts_string(&config, "pageRendererTemplateFile")
            .filter(|_| ts_truthy(&config, "pageRendererTemplateFile"))
        {
            let mut page_renderer = self.scope.page_renderer.borrow_mut();
            if let Ok(resource) = page_renderer.resources().create_resource(template) {
                page_renderer.set_template_file(&resource.to_string());
            }
        }
        let header_comment =
            typo3_core::php::trim(ts_string(&config, "headerComment").unwrap_or(""));
        if !header_comment.is_empty() && header_comment != "0" {
            self.scope
                .page_renderer
                .borrow_mut()
                .add_inline_comment(&format!(
                    "\t{}{LF}",
                    header_comment.replace(LF, &format!("{LF}\t"))
                ));
        }
        let language = self
            .request
            .language_or_default()
            .ok_or_else(|| Error::exception(0, "The request has no site language"))?;
        let locale = typo3_page_renderer::Locale::new(language.locale.name());
        let mut html_attributes = typo3_php::Array::new();
        if locale.right_to_left {
            html_attributes.insert("dir", "rtl");
        }
        let doc_type = DocType::from_configuration_key(ts_string(&config, "doctype").unwrap_or(""));
        let mut doc_type_parts = Vec::new();
        let mut xml_document = true;
        match ts_string(&config, "xmlprologue").unwrap_or("") {
            "none" => xml_document = false,
            "xml_10" | "xml_11" | "" => {
                if doc_type.is_xml_compliant() {
                    doc_type_parts.push(doc_type.xml_prologue().to_string());
                } else {
                    xml_document = false;
                }
            }
            prologue => doc_type_parts.push(prologue.to_string()),
        }
        if !doc_type.doctype_declaration().is_empty() {
            doc_type_parts.push(doc_type.doctype_declaration().to_string());
        }
        if !doc_type_parts.is_empty() {
            self.scope
                .page_renderer
                .borrow_mut()
                .set_xml_prolog_and_doc_type(&doc_type_parts.join(LF));
        }
        let lang_attribute = if doc_type.is_xml_compliant() {
            "xml:lang"
        } else {
            "lang"
        };
        html_attributes.insert(lang_attribute, language.hreflang().as_str());
        if doc_type.is_xml_compliant() || (doc_type == DocType::Html5 && xml_document) {
            html_attributes.insert("xmlns", "http://www.w3.org/1999/xhtml");
            if let Some(namespaces) = ts_array(&config, "namespaces.") {
                for (prefix, uri) in namespaces {
                    if let ArrayValue::Value(uri) = uri {
                        let name = format!(
                            "xmlns:{}",
                            crate::php::html::htmlspecialchars(prefix, true, true)
                        );
                        html_attributes.insert(name.as_str(), uri.as_str());
                    }
                }
            }
        }
        let html_tag = self.generate_html_tag(html_attributes, &config)?;
        self.scope
            .page_renderer
            .borrow_mut()
            .set_html_tag(&html_tag);

        let mut head_tag = ts_string(&page, "headTag").unwrap_or("<head>").to_string();
        if let Some(conf) = ts_array(&page, "headTag.") {
            head_tag = self
                .renderer()
                .std_wrap(&head_tag, conf)?
                .unwrap_or_default();
        }
        self.scope
            .page_renderer
            .borrow_mut()
            .set_head_tag(&head_tag);
        let year = crate::php::date::date("Y", self.scope.globals.now, true);
        self.scope
            .page_renderer
            .borrow_mut()
            .add_inline_comment(&inline_header_comment(&year));

        if ts_truthy(&page, "shortcutIcon") {
            let icon = ts_string(&page, "shortcutIcon")
                .unwrap_or("Array")
                .to_string();
            self.set_shortcut_icon(&icon)?;
        }

        if let Some(plugins) = ts_array(&setup, "plugin.") {
            let mut styles = String::new();
            for (key, plugin) in plugins {
                let ArrayValue::Array(plugin) = plugin else {
                    continue;
                };
                if ts_truthy(plugin, "_CSS_DEFAULT_STYLE")
                    && !ts_truthy(&config, "removeDefaultCss")
                {
                    let css = self
                        .renderer()
                        .std_wrap_value("_CSS_DEFAULT_STYLE", plugin, Value::Null)?
                        .to_php_string();
                    let name = &key[..key.len().saturating_sub(1)];
                    styles.push_str(&format!(
                        "/* default styles for extension \"{name}\" */{LF}{css}{LF}"
                    ));
                }
            }
            if !styles.is_empty() {
                self.add_css_to_page_renderer(&styles, "InlineDefaultCss")?;
            }
        }
        self.include_css(&page, "includeCSS.", false)?;
        self.include_css(&page, "includeCSSLibs.", true)?;
        let style = match ts_array(&page, "cssInline.") {
            Some(conf) => self.renderer().cobj_get(conf)?,
            None => String::new(),
        };
        if php_truthy(typo3_core::php::trim(&style)) {
            self.add_css_to_page_renderer(&style, "additionalTSFEInlineStyle")?;
        }
        self.include_js(&page, "includeJSLibs.", JsKind::Library { footer: false })?;
        self.include_js(
            &page,
            "includeJSFooterlibs.",
            JsKind::Library { footer: true },
        )?;
        self.include_js(&page, "includeJS.", JsKind::File { footer: false })?;
        self.include_js(&page, "includeJSFooter.", JsKind::File { footer: true })?;

        if let Some(conf) = ts_array(&page, "headerData.") {
            let data = self.renderer().cobj_get(conf)?;
            self.scope.page_renderer.borrow_mut().add_header_data(&data);
        }
        if let Some(conf) = ts_array(&page, "footerData.") {
            let data = self.renderer().cobj_get(conf)?;
            self.scope.page_renderer.borrow_mut().add_footer_data(&data);
        }
        let title = self.generate_page_title()?;
        self.scope.page_renderer.borrow_mut().set_title(&title);

        self.call_meta_tag_hooks()?;
        self.generate_href_lang_tags()?;
        if let Some(meta) = ts_array(&page, "meta.") {
            self.generate_meta_tag_html(meta)?;
        }

        let inline_js = self
            .cobj_get_separated(ts_array(&page, "jsInline.").cloned())?
            .join(LF);
        let inline_footer_js = self
            .cobj_get_separated(ts_array(&page, "jsFooterInline.").cloned())?
            .join(LF);
        let remove_default_js = match config.get("removeDefaultJS") {
            Some(ArrayValue::Value(value)) => value.as_str(),
            Some(ArrayValue::Array(_)) => "Array",
            None => "external",
        };
        if remove_default_js == "external" {
            let (inline_js, int_scripts) = strip_int_object_placeholder(&inline_js);
            let mut page_renderer = self.scope.page_renderer.borrow_mut();
            if !int_scripts.is_empty() {
                page_renderer.add_js_inline_code("TS_inlineJSint", &int_scripts, false, false);
            }
            if php_truthy(typo3_core::php::trim(&inline_js)) {
                let file = self.write_temporary_file("js", &inline_js)?;
                page_renderer
                    .add_js_file(
                        file,
                        JsOptions {
                            mime_type: None,
                            ..JsOptions::default()
                        },
                    )
                    .map_err(page_renderer_error)?;
            }
            if !inline_footer_js.is_empty() && inline_footer_js != "0" {
                let (inline_footer_js, int_scripts) =
                    strip_int_object_placeholder(&inline_footer_js);
                if !int_scripts.is_empty() {
                    page_renderer.add_js_footer_inline_code(
                        "TS_inlineFooterJSint",
                        &int_scripts,
                        false,
                        false,
                    );
                }
                let file = self.write_temporary_file("js", &inline_footer_js)?;
                page_renderer
                    .add_js_footer_file(
                        file,
                        JsOptions {
                            mime_type: None,
                            ..JsOptions::default()
                        },
                    )
                    .map_err(page_renderer_error)?;
            }
        } else {
            let mut page_renderer = self.scope.page_renderer.borrow_mut();
            if !inline_js.is_empty() && inline_js != "0" {
                page_renderer.add_js_inline_code("TS_inlineJS", &inline_js, false, false);
            }
            if !inline_footer_js.is_empty() && inline_footer_js != "0" {
                page_renderer.add_js_footer_inline_code(
                    "TS_inlineFooter",
                    &inline_footer_js,
                    false,
                    false,
                );
            }
        }
        self.include_language_labels(&page)?;
        if let Some(settings) = ts_array(&page, "inlineSettings.") {
            self.scope
                .page_renderer
                .borrow_mut()
                .add_inline_setting_array(Some("TS"), &typoscript_to_php(settings))
                .map_err(page_renderer_error)?;
        }
        if ts_truthy(&config, "disableBodyTag") {
            self.scope.page_renderer.borrow_mut().add_body_content(LF);
        } else {
            let mut body_tag = "<body>".to_string();
            if ts_truthy(&page, "bodyTag") {
                body_tag = ts_string(&page, "bodyTag").unwrap_or_default().to_string();
            } else if ts_truthy(&page, "bodyTagCObject") {
                let name = ts_string(&page, "bodyTagCObject")
                    .unwrap_or_default()
                    .to_string();
                let conf = ts_array(&page, "bodyTagCObject.")
                    .cloned()
                    .unwrap_or_default();
                body_tag = self.renderer().cobj_get_single(&name, &conf)?;
            }
            let add = typo3_core::php::trim(ts_string(&page, "bodyTagAdd").unwrap_or(""));
            if !add.is_empty() {
                let trimmed = typo3_core::php::trim(&body_tag);
                body_tag = format!("{} {add}>", trimmed.strip_suffix('>').unwrap_or(trimmed));
            }
            self.scope
                .page_renderer
                .borrow_mut()
                .add_body_content(&format!("{LF}{body_tag}"));
        }
        Ok(())
    }

    /// `page.shortcutIcon`; icons that do not exist or are not public are left out.
    fn set_shortcut_icon(&mut self, icon: &str) -> Result<(), Error> {
        let request = self.resource_request();
        let resources = self.scope.page_renderer.borrow().resources().clone();
        let Ok(resource) = resources.create_public_resource(icon) else {
            return Ok(());
        };
        if resource.is_system_resource() {
            let Ok(path) = resources.file_path(&resource) else {
                return Ok(());
            };
            let services = self.renderer().services()?;
            let files = services.fal(&self.render)?;
            let mime_type = typo3_resource::mime::file_info_mime_type(&files.get(), &path, "")
                .map_err(crate::fal::fal_error)?;
            let mime_type = mime_type.unwrap_or_default();
            self.scope
                .page_renderer
                .borrow_mut()
                .set_icon_mime_type(&format!(" type=\"{mime_type}\""));
        }
        let options = UriGenerationOptions::default();
        if let Ok(uri) = resources.generate_uri(&resource, Some(&request), &options) {
            self.scope.page_renderer.borrow_mut().set_fav_icon(&uri);
        }
        Ok(())
    }

    /// `page.inlineLanguageLabelFiles`.
    fn include_language_labels(&mut self, page: &TypoScriptArray) -> Result<(), Error> {
        let Some(files) = ts_array(page, "inlineLanguageLabelFiles.").cloned() else {
            return Ok(());
        };
        for (key, file) in &files {
            let ArrayValue::Value(file) = file else {
                continue;
            };
            let conf = ts_array(&files, &format!("{key}.")).cloned();
            let conf = conf.unwrap_or_default();
            if let Some(condition) = ts_array(&conf, "if.")
                && !self.renderer().check_if(condition)?
            {
                continue;
            }
            let option = |name: &str| match ts_string(&conf, name) {
                None | Some("0") => String::new(),
                Some(value) => value.to_string(),
            };
            let mut page_renderer = self.scope.page_renderer.borrow_mut();
            page_renderer.add_inline_language_label_file(
                file,
                &option("selectionPrefix"),
                &option("stripFromSelectionName"),
            );
        }
        Ok(())
    }

    fn include_css(
        &mut self,
        page: &TypoScriptArray,
        key: &str,
        library: bool,
    ) -> Result<(), Error> {
        let Some(files) = ts_array(page, key).cloned() else {
            return Ok(());
        };
        for (name, file) in &files {
            let ArrayValue::Value(file) = file else {
                continue;
            };
            let conf = ts_array(&files, &format!("{name}."))
                .cloned()
                .unwrap_or_default();
            if let Some(condition) = ts_array(&conf, "if.")
                && !self.renderer().check_if(condition)?
            {
                continue;
            }
            let mut page_renderer = self.scope.page_renderer.borrow_mut();
            let Ok(resource) = page_renderer.resources().create_resource(file) else {
                continue;
            };
            let mut attributes = conf.clone();
            for removed in [
                "if.",
                "external",
                "allWrap",
                "allWrap.",
                "forceOnTop",
                "alternate",
                "media",
                "title",
                "inline",
                "internal",
                "integrity",
                "crossorigin",
            ] {
                attributes.shift_remove(removed);
            }
            let options = CssOptions {
                rel: if ts_truthy(&conf, "alternate") {
                    "alternate stylesheet".to_string()
                } else {
                    "stylesheet".to_string()
                },
                media: non_empty(&conf, "media").unwrap_or("all").to_string(),
                title: non_empty(&conf, "title").unwrap_or("").to_string(),
                force_on_top: ts_truthy(&conf, "forceOnTop"),
                all_wrap: ts_string(&conf, "allWrap").unwrap_or("").to_string(),
                split_char: ts_array(&conf, "allWrap.")
                    .and_then(|wrap| ts_string(wrap, "splitChar"))
                    .unwrap_or("|")
                    .to_string(),
                inline: ts_truthy(&conf, "inline"),
                tag_attributes: typoscript_to_php(&attributes),
                integrity: ts_string(&conf, "integrity").unwrap_or("").to_string(),
                crossorigin: ts_string(&conf, "crossorigin").unwrap_or("").to_string(),
            };
            let result = if library {
                page_renderer.add_css_library(resource, options)
            } else {
                page_renderer.add_css_file(resource, options)
            };
            result.map_err(page_renderer_error)?;
        }
        Ok(())
    }

    fn include_js(&mut self, page: &TypoScriptArray, key: &str, kind: JsKind) -> Result<(), Error> {
        let Some(files) = ts_array(page, key).cloned() else {
            return Ok(());
        };
        for (name, file) in &files {
            let ArrayValue::Value(file) = file else {
                continue;
            };
            let conf = ts_array(&files, &format!("{name}."))
                .cloned()
                .unwrap_or_default();
            if let Some(condition) = ts_array(&conf, "if.")
                && !self.renderer().check_if(condition)?
            {
                continue;
            }
            let mut page_renderer = self.scope.page_renderer.borrow_mut();
            let Ok(resource) = page_renderer.resources().create_resource(file) else {
                continue;
            };
            let tag_attributes = match kind {
                JsKind::Library { .. } => {
                    let mut attributes = conf.clone();
                    for removed in [
                        "if.",
                        "external",
                        "allWrap",
                        "allWrap.",
                        "forceOnTop",
                        "type",
                        "crossorigin",
                        "integrity",
                        "defer",
                        "nomodule",
                    ] {
                        attributes.shift_remove(removed);
                    }
                    typoscript_to_php(&attributes)
                }
                JsKind::File { .. } => ts_array(&conf, "data.")
                    .map(typoscript_to_php)
                    .unwrap_or_default(),
            };
            let options = JsOptions {
                mime_type: ts_string(&conf, "type").map(str::to_string),
                force_on_top: ts_truthy(&conf, "forceOnTop"),
                all_wrap: ts_string(&conf, "allWrap").unwrap_or("").to_string(),
                split_char: ts_array(&conf, "allWrap.")
                    .and_then(|wrap| ts_string(wrap, "splitChar"))
                    .unwrap_or("|")
                    .to_string(),
                async_: ts_truthy(&conf, "async"),
                integrity: ts_string(&conf, "integrity").unwrap_or("").to_string(),
                defer: ts_truthy(&conf, "defer"),
                crossorigin: ts_string(&conf, "crossorigin").unwrap_or("").to_string(),
                nomodule: ts_truthy(&conf, "nomodule"),
                tag_attributes,
            };
            let result = match kind {
                JsKind::Library { footer: false } => {
                    page_renderer.add_js_library(name, resource, options)
                }
                JsKind::Library { footer: true } => {
                    page_renderer.add_js_footer_library(name, resource, options)
                }
                JsKind::File { footer: false } => page_renderer.add_js_file(resource, options),
                JsKind::File { footer: true } => {
                    page_renderer.add_js_footer_file(resource, options)
                }
            };
            result.map_err(page_renderer_error)?;
        }
        Ok(())
    }

    /// `addCssToPageRenderer()`.
    fn add_css_to_page_renderer(&mut self, styles: &str, block: &str) -> Result<(), Error> {
        let to_file = match self.config().get("inlineStyle2TempFile") {
            None => true,
            Some(_) => ts_truthy(self.config(), "inlineStyle2TempFile"),
        };
        let mut page_renderer = self.scope.page_renderer.borrow_mut();
        if !to_file {
            page_renderer.add_css_inline_block(block, styles, false, false);
            return Ok(());
        }
        let file = self.write_temporary_file("css", styles)?;
        let identifier = format!(
            "PKG:typo3/app:{}{file}",
            self.scope.instance.relative_public_path()
        );
        page_renderer
            .add_css_file(FileArgument::Identifier(identifier), CssOptions::default())
            .map_err(page_renderer_error)
    }

    /// `GeneralUtility::writeStyleSheetContentToTemporaryFile()` and
    /// `writeJavaScriptContentToTemporaryFile()`: the file below the public path.
    fn write_temporary_file(&self, extension: &str, content: &str) -> Result<String, Error> {
        write_temporary_file(&self.scope.instance.environment, extension, content)
    }

    /// `generateHtmlTag()`.
    fn generate_html_tag(
        &mut self,
        mut attributes: typo3_php::Array,
        config: &TypoScriptArray,
    ) -> Result<String, Error> {
        let html_tag_conf = ts_array(config, "htmlTag.");
        let attribute_string = if let Some(configured) =
            html_tag_conf.and_then(|conf| ts_array(conf, "attributes."))
        {
            let configured = configured.clone();
            let mut extra = String::new();
            for (name, value) in &configured {
                let (name, value) = match name.strip_suffix('.') {
                    Some(base) => {
                        if configured.contains_key(base) {
                            continue;
                        }
                        (base.to_string(), String::new())
                    }
                    None => match value {
                        ArrayValue::Value(value) => (name.clone(), value.clone()),
                        ArrayValue::Array(_) => (name.clone(), "Array".to_string()),
                    },
                };
                let value = match ts_array(&configured, &format!("{name}.")) {
                    Some(conf) => self.renderer().std_wrap(&value, conf)?.unwrap_or_default(),
                    None => value,
                };
                extra.push(' ');
                extra.push_str(&crate::php::html::htmlspecialchars(&name, true, true));
                if !value.is_empty() {
                    extra.push_str(&format!(
                        "=\"{}\"",
                        crate::php::html::htmlspecialchars(&value, true, true)
                    ));
                }
                attributes.remove(&typo3_php::Key::from(name.as_str()));
            }
            typo3_core::php::ltrim(&format!(
                "{}{extra}",
                typo3_page_renderer::util::implode_attributes(&attributes, false, false)
            ))
            .to_string()
        } else if ts_string(config, "htmlTag_setParams") == Some("none") {
            String::new()
        } else if let Some(params) = config.get("htmlTag_setParams") {
            match params {
                ArrayValue::Value(params) => params.clone(),
                ArrayValue::Array(_) => "Array".to_string(),
            }
        } else {
            typo3_page_renderer::util::implode_attributes(&attributes, false, false)
        };
        let mut html_tag = if attribute_string.is_empty() || attribute_string == "0" {
            "<html>".to_string()
        } else {
            format!("<html {attribute_string}>")
        };
        if let Some(conf) = ts_array(config, "htmlTag_stdWrap.") {
            html_tag = self
                .renderer()
                .std_wrap(&html_tag, conf)?
                .unwrap_or_default();
        }
        Ok(html_tag)
    }

    /// The hook `generateMetaTags`.
    fn call_meta_tag_hooks(&mut self) -> Result<(), Error> {
        let functions = self.scope.instance.user_functions();
        for name in &self.scope.instance.extbase().meta_tag_hooks {
            let Some(function) = functions.get(name.trim_start_matches('\\')) else {
                let what = format!("the PHP code of the hook generateMetaTags: {name}");
                self.renderer().leave_out(what)?;
                continue;
            };
            function(&mut self.renderer(), Value::Null, &TypoScriptArray::new())?;
        }
        Ok(())
    }

    /// `generateHrefLangTags()`.
    fn generate_href_lang_tags(&mut self) -> Result<(), Error> {
        if ts_truthy(self.config(), "disableHrefLang") {
            return Ok(());
        }
        let mut event = ModifyHrefLangTagsEvent {
            request: self.request.server.clone(),
            href_langs: IndexMap::new(),
        };
        let extbase = self.scope.instance.extbase();
        for generator in extbase.registry.provided::<HrefLangGenerator>() {
            (generator.0)(&mut self.renderer(), &mut event)?;
        }
        let events = &self.scope.instance.events;
        let mut links = event.href_langs.clone();
        let event = events.dispatch(|| ModifyHrefLangTagsEvent { ..event });
        if let Some(event) = event.map_err(listener_error)? {
            links = event.href_langs;
        }
        if links.len() < 2 {
            return Ok(());
        }
        let doc_type = DocType::from_configuration_key(self.config_string("doctype").unwrap_or(""));
        let ending_slash = if doc_type.is_xml_compliant() { "/" } else { "" };
        let tags: Vec<String> = links
            .iter()
            .map(|(language, url)| {
                let mut attributes = typo3_php::Array::new();
                attributes.insert("rel", "alternate");
                attributes.insert("hreflang", language.as_str());
                attributes.insert("href", url.as_str());
                format!(
                    "<link {}{ending_slash}>",
                    typo3_page_renderer::util::implode_attributes(&attributes, true, false)
                )
            })
            .collect();
        self.scope
            .page_renderer
            .borrow_mut()
            .add_header_data(&tags.join(LF));
        Ok(())
    }

    /// The title of a provider in the Rust code of an extension.
    fn provided_title(&mut self, class: &str) -> Result<Option<String>, Error> {
        let extbase = self.scope.instance.extbase();
        let mut providers = extbase.registry.provided::<PageTitleProvider>();
        match providers.find(|provider| provider.class.eq_ignore_ascii_case(class)) {
            Some(provider) => (provider.title)(&mut self.renderer()).map(Some),
            None => {
                let what = format!("the page title provider {class}");
                self.renderer().leave_out(what).map(|()| None)
            }
        }
    }

    /// `generateMetaTagHtml()`.
    fn generate_meta_tag_html(&mut self, meta: &TypoScriptArray) -> Result<(), Error> {
        let plain = convert_typoscript_array_to_plain_array(&typoscript_to_php(meta));
        for (key, properties) in plain.iter() {
            let key = crate::instance::key_string(key);
            let mut replace = false;
            let values: Vec<String> = match properties {
                typo3_php::Value::Array(properties) => {
                    let node_value = properties
                        .get(&typo3_php::Key::from("_typoScriptNodeValue"))
                        .map(php_string)
                        .unwrap_or_default();
                    let conf = ts_array(meta, &format!("{key}."))
                        .cloned()
                        .unwrap_or_default();
                    let value = self
                        .renderer()
                        .std_wrap(&node_value, &conf)?
                        .unwrap_or_default();
                    let value = typo3_core::php::trim(&value).to_string();
                    let configured = properties.get(&typo3_php::Key::from("value"));
                    if value.is_empty() && configured.is_some_and(typo3_php::Value::to_bool) {
                        match configured {
                            Some(typo3_php::Value::Array(values)) => {
                                values.values().map(php_string).collect()
                            }
                            Some(value) => vec![php_string(value)],
                            None => Vec::new(),
                        }
                    } else {
                        vec![value]
                    }
                }
                value => vec![php_string(value)],
            };
            let property = |name: &str| match properties {
                typo3_php::Value::Array(properties) => properties
                    .get(&typo3_php::Key::from(name))
                    .filter(|value| value.to_bool())
                    .cloned(),
                _ => None,
            };
            let mut attribute = "name".to_string();
            if property("httpEquivalent").is_some() || key.eq_ignore_ascii_case("refresh") {
                attribute = "http-equiv".to_string();
            }
            if let Some(configured) = property("attribute") {
                attribute = php_string(&configured);
            }
            if property("replace").is_some() {
                replace = true;
            }
            for value in values {
                if !typo3_core::php::trim(&value).is_empty() {
                    self.scope
                        .page_renderer
                        .borrow_mut()
                        .set_meta_tag(&attribute, &key, &value, &typo3_php::Array::new(), replace)
                        .map_err(page_renderer_error)?;
                }
            }
        }
        Ok(())
    }

    /// `ContentObjectRenderer::cObjGetSeparated()`.
    fn cobj_get_separated(&mut self, setup: Option<TypoScriptArray>) -> Result<Vec<String>, Error> {
        let Some(setup) = setup.filter(|setup| !setup.is_empty()) else {
            return Ok(Vec::new());
        };
        let mut contents = Vec::new();
        for key in crate::utility::filter_and_sort_by_numeric_keys(&setup, false) {
            let name = key.to_string();
            if key == 0 {
                continue;
            }
            let Some(ArrayValue::Value(object)) = setup.get(&name) else {
                continue;
            };
            let conf = ts_array(&setup, &format!("{name}."))
                .cloned()
                .unwrap_or_default();
            contents.push(self.renderer().cobj_get_single(object, &conf)?);
        }
        Ok(contents)
    }

    /// `generatePageTitle()`.
    fn generate_page_title(&mut self) -> Result<String, Error> {
        let config = self.config().clone();
        let no_page_title = ts_string(&config, "noPageTitle").map_or(0, crate::php::string_to_int);
        if no_page_title == 2 {
            return Ok(String::new());
        }
        let mut separator = self
            .renderer()
            .std_wrap_value("pageTitleSeparator", &config, Value::Null)?
            .to_php_string();
        if !separator.is_empty()
            && Some(separator.as_str()) == ts_string(&config, "pageTitleSeparator")
        {
            separator.push(' ');
        }
        self.titles
            .borrow_mut()
            .set_page_title_cache(self.parts.page_title_cache.clone());
        let page_record = php_array(&self.page_record_array());
        let titles = self.titles.clone();
        let mut page_title =
            titles
                .borrow_mut()
                .title_with(&typoscript_to_php(&config), &page_record, |class| {
                    self.provided_title(class)
                })?;
        self.parts.page_title_cache = self.titles.borrow().page_title_cache().clone();
        let show_page_title_first = ts_truthy(&config, "pageTitleFirst");
        let show_website_title = match config.get("showWebsiteTitle") {
            None => true,
            Some(_) => ts_truthy(&config, "showWebsiteTitle"),
        };
        let mut website_title = String::new();
        if show_website_title {
            let language = self.request.language_or_default();
            let language_title = language
                .as_ref()
                .map(|language| typo3_core::php::trim(&language.website_title).to_string())
                .unwrap_or_default();
            if !language_title.is_empty() {
                website_title = language_title;
            } else if let Some(site) = self.request.site {
                let site_title = site
                    .configuration
                    .get("websiteTitle")
                    .map(typo3_site::Value::to_php_string)
                    .unwrap_or_default();
                website_title = typo3_core::php::trim(&site_title).to_string();
            }
        }
        if no_page_title != 0 || ts_truthy(&config, "noPageTitle") {
            page_title.clear();
        }
        if page_title.is_empty() || website_title.is_empty() {
            separator.clear();
        } else if separator.is_empty() || separator == "0" {
            separator = ": ".to_string();
        }
        let mut title = if show_page_title_first {
            format!("{page_title}{separator}{website_title}")
        } else {
            format!("{website_title}{separator}{page_title}")
        };
        if let Some(conf) = ts_array(&config, "pageTitle.") {
            let mut wrapped = TypoScriptArray::new();
            wrapped.insert("pageTitle".to_string(), ArrayValue::Value(title.clone()));
            wrapped.insert("pageTitle.".to_string(), ArrayValue::Array(conf.clone()));
            title = self
                .renderer()
                .std_wrap_value("pageTitle", &wrapped, Value::Null)?
                .to_php_string();
        }
        Ok(title)
    }

    /// `updateSysLastChangedInPageRecord()`.
    fn update_sys_last_changed(&self) -> Result<(), Error> {
        let context = self.scope.context.borrow();
        if context.workspace.id != 0 {
            return Ok(());
        }
        let record = &self.information.page_record;
        let current = record
            .get("SYS_LASTCHANGED")
            .map_or(0, typo3_page::Field::as_int);
        let last_changed = self.render.page_parts.last_changed;
        if current < last_changed {
            let uid = record
                .get("_LOCALIZED_UID")
                .filter(|value| **value != typo3_page::Field::Null)
                .map_or(self.information.id, typo3_page::Field::as_int);
            let connection = &self.scope.instance.connection;
            let field = connection.quote_identifier("SYS_LASTCHANGED");
            connection
                .execute_batch(&format!(
                    "UPDATE pages SET {field} = {last_changed} WHERE uid = {uid}"
                ))
                .map_err(|error| Error::exception(error.code, error.message))?;
        }
        Ok(())
    }

    /// `addHttpHeadersToResponse()` and the response body.
    fn add_http_headers(&mut self, content: String) -> Result<Response, Error> {
        let config = self.config().clone();
        let mut response = Response::new(200);
        response
            .headers
            .set("Content-Type", vec![self.http_content_type()]);
        if !ts_truthy(&config, "disableLanguageHeader") {
            let language = self.request.language_or_default();
            if let Some(language) = language {
                response
                    .headers
                    .set("Content-Language", vec![language.locale.name().to_string()]);
            }
        }
        let instance = self.scope.instance;
        let is_debug = ts_truthy(&config, "debug") || instance.fe_flag("debug");
        if is_debug && self.request.cached_page.is_some() {
            let identifier = &self.request.page_cache_identifier;
            let (generated, end) = instance.page_cache.times(identifier).unwrap_or_default();
            let format = format!(
                "{} {}",
                instance.sys_string("ddmmyy"),
                instance.sys_string("hhmm")
            );
            let date = |time| crate::php::date::date(&format, time, true);
            let message = format!(
                "Cached page generated {}. Expires {}",
                date(generated),
                date(end)
            );
            response.headers.set("X-TYPO3-Debug-Cache", vec![message]);
        }
        let page_parts = &self.render.page_parts;
        response.status = page_parts.response_status.unwrap_or(200);
        for (name, values) in &page_parts.response_headers {
            response.headers.set(name, values.clone());
        }
        for (name, value) in self.client_cache_headers(&content) {
            response.headers.set(name, vec![value]);
        }
        if let Some(additional) = ts_array(&config, "additionalHeaders.") {
            let mut entries: Vec<(&String, &ArrayValue)> = additional.iter().collect();
            entries.sort_by(|(a, _), (b, _)| typo3_core::php::compare_regular(a, b));
            for (_, options) in entries {
                let ArrayValue::Array(options) = options else {
                    continue;
                };
                let header = typo3_core::php::trim(ts_string(options, "header").unwrap_or(""));
                if header.is_empty() {
                    continue;
                }
                let parts = typo3_core::php::trim_explode_limit(":", header, false, 2);
                let name = parts[0].clone();
                let value = parts.get(1).cloned().unwrap_or_default();
                let status =
                    ts_string(options, "httpResponseCode").map_or(0, crate::php::string_to_int);
                if status != 0 {
                    response.status = status as u16;
                }
                if ts_string(options, "replace") != Some("0") {
                    response.headers.set(&name, vec![value]);
                } else {
                    response.headers.add(&name, vec![value]);
                }
            }
        }
        response.body = content;
        Ok(response)
    }

    /// `getClientCacheHeaders()`: only pages without personal content may be cached by clients
    /// and proxies.
    fn client_cache_headers(&self, content: &str) -> Vec<(&'static str, String)> {
        let config = self.config();
        let scope = self.scope;
        let context = scope.context.borrow();
        let user_or_group_set = context.frontend_user.group_ids != [0, -1]
            || scope
                .frontend_user
                .borrow()
                .as_ref()
                .is_some_and(|user| user.borrow().is_logged_in());
        let possible = scope.cache_instruction.is_caching_allowed()
            && self.render.page_parts.not_cached.is_empty()
            && !user_or_group_set
            && context.workspace.id == 0
            && !scope.is_backend_user_logged_in();
        let behind_proxy = self
            .request
            .normalized_params
            .as_ref()
            .is_some_and(|params| params.is_behind_reverse_proxy);
        let lifetime = scope.cache_collector.borrow().resolve_lifetime();
        let cache_control = match ts_string(config, "sendCacheHeadersForSharedCaches") {
            _ if !possible => None,
            Some("force") => Some(format!("max-age=0, s-maxage={lifetime}")),
            Some("auto") if behind_proxy => Some(format!("max-age=0, s-maxage={lifetime}")),
            _ if ts_truthy(config, "sendCacheHeaders") => Some(format!("max-age={lifetime}")),
            _ => None,
        };
        let Some(cache_control) = cache_control else {
            return vec![("Cache-Control", "private, no-store".to_string())];
        };
        let expires = scope.globals.exec_time.saturating_add(lifetime);
        vec![
            (
                "Expires",
                typo3_authentication::php::gmdate("D, d M Y H:i:s T", expires),
            ),
            ("ETag", format!("\"{:x}\"", Md5::digest(content.as_bytes()))),
            ("Cache-Control", cache_control),
            ("Pragma", "public".to_string()),
        ]
    }
}

#[derive(Clone, Copy)]
enum JsKind {
    Library { footer: bool },
    File { footer: bool },
}

/// PHP truthiness of a string.
fn php_truthy(s: &str) -> bool {
    !s.is_empty() && s != "0"
}

/// `$conf[$key] ?: null`.
fn non_empty<'c>(conf: &'c TypoScriptArray, key: &str) -> Option<&'c str> {
    ts_string(conf, key).filter(|value| !value.is_empty() && *value != "0")
}

/// `stripIntObjectPlaceholder()`: the content without `<!--INT_SCRIPT.…-->` markers, and the
/// markers.
fn strip_int_object_placeholder(content: &str) -> (String, String) {
    const PREFIX: &str = "<!--INT_SCRIPT";
    let mut rest = String::new();
    let mut markers = String::new();
    let mut position = 0;
    while let Some(found) = content[position..].find(PREFIX) {
        let start = position + found;
        let after = start + PREFIX.len();
        let marker_end = content[after..]
            .chars()
            .next()
            .filter(|c| *c != '\n')
            .and_then(|c| {
                let body = after + c.len_utf8();
                let digits = content[body..]
                    .bytes()
                    .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    .count();
                content[body + digits..]
                    .starts_with("-->")
                    .then_some(body + digits + 3)
            });
        match marker_end {
            Some(end) => {
                rest.push_str(&content[position..start]);
                markers.push_str(&content[start..end]);
                position = end;
            }
            None => {
                rest.push_str(&content[position..after]);
                position = after;
            }
        }
    }
    rest.push_str(&content[position..]);
    (rest, markers)
}

/// The `ContentObjectRenderer` input of a request: its attributes, the context and globals.
pub(crate) fn content_object_request(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    typoscript: Option<&FrontendTypoScript>,
    information: &PageInformation,
    titles: std::rc::Rc<std::cell::RefCell<PageTitleProviderManager>>,
) -> Request {
    crate::fal::set_clock(scope.globals.now);
    let instance = scope.instance;
    let root_line: crate::Array = information
        .root_line
        .iter()
        .enumerate()
        .map(|(index, record)| {
            (
                (information.root_line.len() - 1 - index).to_string(),
                Value::Array(record_to_array(record)),
            )
        })
        .collect();
    let local_root_line: crate::Array = information
        .local_root_line
        .iter()
        .enumerate()
        .map(|(index, record)| (index.to_string(), Value::Array(record_to_array(record))))
        .collect();
    let site = request.site.map(|site| crate::Site {
        identifier: site.identifier.clone(),
        base: site.base.to_string(),
        configuration: site_array(&site.configuration),
        settings: site
            .settings
            .all_flat()
            .iter()
            .map(|(key, value)| (key.to_php_string(), site_value(value)))
            .collect(),
        default_language: site
            .default_language()
            .map(site_language)
            .unwrap_or_default(),
    });
    let dependencies = match instance.sys(&["localization", "locales", "dependencies"]) {
        Some(typo3_php::Value::Array(dependencies)) => dependencies
            .iter()
            .map(|(key, list)| {
                let list = match list {
                    typo3_php::Value::Array(list) => list.values().map(php_string).collect(),
                    _ => Vec::new(),
                };
                (crate::instance::key_string(key), list)
            })
            .collect(),
        _ => IndexMap::new(),
    };
    let mut env: Vec<(&String, &String)> = instance.env.iter().collect();
    env.sort();
    Request {
        exec_time: scope.globals.exec_time,
        now: scope.globals.now,
        page: crate::PageInformation {
            id: information.id,
            content_from_pid: information.content_from_pid,
            page_record: record_to_array(&information.page_record),
            root_line,
            local_root_line,
        },
        setup: typoscript.map(|typoscript| typoscript.setup_array.clone()),
        settings: typoscript.map(|typoscript| typoscript.settings.to_array()),
        config: typoscript
            .map(|typoscript| typoscript.config_array.clone())
            .unwrap_or_default(),
        site,
        language: request.language.as_ref().map(site_language),
        normalized_params: request.normalized_params.clone().unwrap_or_default(),
        query_params: site_array(&request.server.query_params),
        method: request.server.method.clone(),
        uploaded_files: request.server.uploaded_files.clone(),
        parsed_body: request
            .server
            .parsed_body
            .as_ref()
            .map(site_array)
            .unwrap_or_default(),
        context: context_aspects(scope),
        globals: crate::Array::new(),
        env: env
            .into_iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        application_context: instance.application_context.clone(),
        routing: request
            .page_arguments
            .as_ref()
            .map(routing_attribute)
            .unwrap_or_default(),
        system_locale: request
            .language
            .as_ref()
            .map(|language| site_language(language).locale.posix)
            .filter(|locale| !locale.is_empty())
            .unwrap_or_else(|| "C".into()),
        locale_dependencies: dependencies,
        request_id: scope.globals.request_id.short.clone(),
        nonce: scope.globals.request_id.nonce.clone(),
        global_request: true,
        cache_collector: scope.cache_collector.clone(),
        cache_instruction: scope.cache_instruction.clone(),
        frontend_user: scope.frontend_user.borrow().clone(),
        security: Some(scope.security.clone()),
        user_functions: instance.user_functions(),
        services: Some(std::rc::Rc::new(crate::services::Services {
            policy_mutations: scope.policy_mutations.clone(),
            server_request: Some(request.server.clone()),
            left_out: instance
                .skips_unsupported_content
                .then(|| crate::left_out::LeftOut::new(sees_page(scope, information))),
            original_uri: request.original_uri.as_ref().map(ToString::to_string),
            ..services(scope, request, information, titles)
        })),
        ..Request::default()
    }
}

/// Whether the backend user of the request may see the page in the backend.
fn sees_page(scope: &Scope<'_>, information: &PageInformation) -> bool {
    let user = scope.backend_user.borrow();
    let user = user.as_ref().filter(|user| user.is_logged_in());
    user.is_some_and(|user| {
        let page = typo3_condition::objects::record(&information.page_record);
        let show = typo3_authentication::Permission::PAGE_SHOW;
        // Also outside of the web mounts there is no access
        user.does_user_have_access(&scope.auth(""), &page, show)
            .unwrap_or(false)
    })
}

/// The services content rendering uses, from the instance and the request.
fn services(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &PageInformation,
    titles: std::rc::Rc<std::cell::RefCell<PageTitleProviderManager>>,
) -> crate::services::Services {
    let context = scope.context.borrow().clone();
    let frontend_user = scope.frontend_user.borrow().clone();
    let frontend_user = frontend_user.as_ref().map(|user| user.borrow());
    crate::services::Services::new(
        scope.instance,
        crate::services::RequestServices {
            conditions: scope.condition_environment(),
            condition_variables: crate::conditions::request_variables(
                request,
                frontend_user.as_deref(),
            ),
            context,
            globals: scope.page_globals(),
            page_renderer: scope.page_renderer.clone(),
            page_titles: titles,
            site: request.site.map(|site| std::rc::Rc::new(site.clone())),
            language: request.language.clone(),
            page_arguments: request.page_arguments.clone(),
            page: crate::services::PageDetails {
                mount_point: information.mount_point.clone(),
                root_line: information.root_line.clone(),
                page_record: information.page_record.clone(),
            },
        },
    )
}

fn routing_attribute(
    arguments: &typo3_routing::PageArguments,
) -> indexmap::IndexMap<String, Value> {
    let arrays = [
        ("arguments", arguments.arguments()),
        ("staticarguments", arguments.static_arguments()),
        ("dynamicarguments", arguments.dynamic_arguments()),
        ("routearguments", arguments.route_arguments()),
        ("queryarguments", arguments.query_arguments()),
    ];
    let arrays = arrays.map(|(name, array)| (name, Value::Array(site_array(array))));
    [
        ("pageid", Value::Int(arguments.page_id())),
        ("pagetype", Value::from(arguments.page_type())),
    ]
    .into_iter()
    .chain(arrays)
    .map(|(name, value)| (name.to_string(), value))
    .collect()
}

fn site_language(language: &typo3_site::SiteLanguage) -> crate::SiteLanguage {
    crate::SiteLanguage {
        typo3_language: language.typo3_language(),
        locale: crate::Locale {
            name: language.locale.name().to_string(),
            language_code: language.locale.language_code().to_string(),
            country_code: language.locale.country_code().map(str::to_string),
            posix: language.locale.posix_formatted(),
        },
        configuration: site_array(&language.to_array()),
    }
}

/// The `Context` aspects `getData` reads with `context:`.
fn context_aspects(scope: &Scope<'_>) -> crate::Context {
    let context = scope.context.borrow();
    let timestamp = context.date.timestamp;
    let mut aspects: IndexMap<String, IndexMap<String, Value>> = IndexMap::new();
    let mut set = |aspect: &str, property: &str, value: Value| {
        aspects
            .entry(aspect.to_string())
            .or_default()
            .insert(property.to_string(), value);
    };
    set("date", "timestamp", Value::Int(timestamp));
    set(
        "date",
        "iso",
        Value::String(crate::php::date::date("c", timestamp, true)),
    );
    set(
        "date",
        "timezone",
        Value::String(crate::php::date::date("e", timestamp, true)),
    );
    set("date", "full", Value::Null);
    set("date", "accessTime", Value::Int(context.date.access_time()));
    let visibility = context.visibility;
    set(
        "visibility",
        "includeHiddenPages",
        Value::Bool(visibility.include_hidden_pages),
    );
    set(
        "visibility",
        "includeHiddenContent",
        Value::Bool(visibility.include_hidden_content),
    );
    set(
        "visibility",
        "includeDeletedRecords",
        Value::Bool(visibility.include_deleted_records),
    );
    set(
        "visibility",
        "includeScheduledRecords",
        Value::Bool(visibility.include_scheduled_records),
    );
    let groups: crate::Array = context
        .frontend_user
        .group_ids
        .iter()
        .enumerate()
        .map(|(index, id)| (index.to_string(), Value::Int(*id)))
        .collect();
    for (aspect, groups) in [
        ("frontend.user", groups),
        ("backend.user", crate::Array::new()),
    ] {
        set(aspect, "id", Value::Int(0));
        set(aspect, "username", Value::String(String::new()));
        set(aspect, "isLoggedIn", Value::Bool(false));
        set(aspect, "isAdmin", Value::Bool(false));
        set(aspect, "groupIds", Value::Array(groups));
        set(aspect, "groupNames", Value::Array(crate::Array::new()));
    }
    if let Some(user) = scope.frontend_user.borrow().as_ref() {
        let user = user.borrow();
        set("frontend.user", "id", Value::Int(user.user_id()));
        let username = user.user_field("username").map(php_string);
        set(
            "frontend.user",
            "username",
            Value::String(username.unwrap_or_default()),
        );
        set(
            "frontend.user",
            "isLoggedIn",
            Value::Bool(user.is_logged_in()),
        );
        let names: crate::Array = user
            .group_names()
            .into_iter()
            .enumerate()
            .map(|(index, name)| (index.to_string(), Value::String(name)))
            .collect();
        set("frontend.user", "groupNames", Value::Array(names));
    }
    let backend_user = scope.backend_user.borrow();
    if let Some(user) = backend_user.as_ref().filter(|user| user.is_logged_in()) {
        let aspect = crate::conditions::backend_user_aspect(Some(user));
        set("backend.user", "id", Value::Int(aspect.id));
        set("backend.user", "username", Value::String(aspect.username));
        set("backend.user", "isLoggedIn", Value::Bool(true));
        set("backend.user", "isAdmin", Value::Bool(aspect.is_admin));
        let ids: crate::Array = user
            .user_groups_uid
            .iter()
            .enumerate()
            .map(|(index, id)| (index.to_string(), Value::Int(*id)))
            .collect();
        set("backend.user", "groupIds", Value::Array(ids));
        let names: crate::Array = aspect
            .group_names
            .into_iter()
            .enumerate()
            .map(|(index, name)| (index.to_string(), Value::String(name)))
            .collect();
        set("backend.user", "groupNames", Value::Array(names));
    }
    set("workspace", "id", Value::Int(context.workspace.id));
    set(
        "workspace",
        "isLive",
        Value::Bool(context.workspace.id == 0),
    );
    set(
        "workspace",
        "isOffline",
        Value::Bool(context.workspace.id != 0),
    );
    let language = &context.language;
    set("language", "id", Value::Int(language.id));
    set("language", "contentId", Value::Int(language.content_id()));
    let chain: crate::Array = language
        .fallback_chain
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let value = match entry {
                typo3_page::FallbackEntry::Language(id) => Value::Int(*id),
                typo3_page::FallbackEntry::Other(marker) => Value::String(marker.clone()),
            };
            (index.to_string(), value)
        })
        .collect();
    set("language", "fallbackChain", Value::Array(chain));
    set(
        "language",
        "overlayType",
        Value::String(conditions::overlay_type(language.overlay_type).to_string()),
    );
    crate::Context { aspects }
}

/// `GeneralUtility::writeStyleSheetContentToTemporaryFile()` and
/// `writeJavaScriptContentToTemporaryFile()`: the file below `typo3temp/assets/`.
pub(crate) fn write_temporary_file(
    environment: &typo3_core::Environment,
    extension: &str,
    content: &str,
) -> Result<String, Error> {
    let hash = format!("{:x}", Md5::digest(content.as_bytes()));
    let file = format!("typo3temp/assets/{extension}/{hash}.{extension}");
    let path = format!("{}/{file}", environment.public_path);
    if !environment.is_file(&path) {
        let real = environment.real_path(&path);
        let written = real
            .parent()
            .map(std::fs::create_dir_all)
            .unwrap_or(Ok(()))
            .and_then(|()| std::fs::write(&real, content));
        if let Err(error) = written {
            return Err(Error::exception(
                0,
                format!("Could not write {path}: {error}"),
            ));
        }
    }
    Ok(file)
}
