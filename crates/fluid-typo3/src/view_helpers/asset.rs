//! `f:asset.*` (into the `AssetCollector`) and `f:page.*` (page renderer, meta tags, title).

use std::cell::RefCell;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Invocation, TagBased, TagBuilder, ViewHelper};
use typo3_php::pcre::{preg_match, preg_match_all};
use typo3_php::{Array, Key, Value};

use super::{arg, arg_default, arg_required, class, request, services, string};
use crate::Result;
use crate::context::{Request, Services};

/// The tag-based part of the asset ViewHelpers, whose tag builder never escapes attributes.
#[derive(Default)]
struct RawTag {
    additional: RefCell<Array>,
}

impl RawTag {
    /// `AbstractTagBasedViewHelper::initialize()` with the non-escaping tag builder: the
    /// collected attributes.
    fn attributes(&self, this: &Invocation) -> Result<Array> {
        let mut tag = TagBuilder::new("div", None);
        if let Value::Array(attributes) = this.argument("additionalAttributes") {
            tag.add_attributes(&attributes, false)?;
        }
        for prefix in ["data", "aria"] {
            if let Value::Array(values) = this.argument(prefix) {
                for (key, value) in values.iter() {
                    let key = string(&key.to_value())?;
                    tag.add_attribute(&format!("{prefix}-{key}"), value, false)?;
                }
            }
        }
        for (key, value) in self.additional.borrow().iter() {
            if !value.is_null() && !matches!(value, Value::String(s) if s.is_empty()) {
                tag.add_attribute(&string(&key.to_value())?, value, false)?;
            }
        }
        Ok(tag
            .attributes()
            .iter()
            .map(|(name, value)| (name.as_str(), Value::String(value.clone())))
            .collect())
    }
}

fn csp_option(this: &Invocation, default_for_static: bool) -> bool {
    let use_nonce = this.argument("useNonce");
    if !use_nonce.is_null() {
        return use_nonce.to_bool();
    }
    let csp = this.argument("csp");
    if !csp.is_null() {
        return csp.to_bool();
    }
    default_for_static
}

/// The contents of `GeneralUtility::getFileAbsFileName(trim($file))`, `None` like a failing
/// `@file_get_contents()`.
fn file_contents(services: &Services, file: &str) -> Result<Option<String>> {
    let path = typo3_core::path::get_file_abs_file_name(
        &services.environment,
        &services.packages,
        crate::php::php_trim(file),
    );
    if path.is_empty() {
        return Err(crate::Exception::new(
            "ValueError",
            "Path cannot be empty",
            0,
        ));
    }
    // PHP reads nothing from a directory
    if services.environment.is_dir(&path) {
        return Ok(Some(String::new()));
    }
    if !services.environment.is_file(&path) {
        return Ok(None);
    }
    Ok(std::fs::read(services.environment.real_path(&path))
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

fn register_common(arguments: &mut ArgumentDefinitions) -> Result<()> {
    TagBased::register_arguments(arguments)
}

fn options(this: &Invocation, csp: bool) -> Array {
    [
        ("priority", this.argument("priority")),
        ("csp", Value::Bool(csp)),
    ]
    .into_iter()
    .collect()
}

/// `f:asset.css`.
#[derive(Default)]
pub struct Css {
    tag: RawTag,
}

impl ViewHelper for Css {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Asset\\CssViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        register_common(arguments)?;
        arg(
            arguments,
            "disabled",
            "bool",
            "Define whether or not the described stylesheet should be loaded and applied to the document.",
        )?;
        arg(
            arguments,
            "csp",
            "bool",
            "Whether to collect a CSP hash value for this asset (default: true for external files, false for inline)",
        )?;
        arg(
            arguments,
            "useNonce",
            "bool",
            "Whether to use the global nonce value (deprecated, use csp instead)",
        )?;
        arg_required(
            arguments,
            "identifier",
            "string",
            "Use this identifier within templates to only inject your CSS once, even though it is added multiple times.",
        )?;
        arg_default(
            arguments,
            "priority",
            "boolean",
            "Define whether the CSS should be included before other CSS. CSS will always be output in the <head> tag.",
            false,
        )?;
        arg_default(
            arguments,
            "inline",
            "bool",
            "Define whether or not the referenced file should be loaded as inline styles (Only to be used if 'href' is set).",
            false,
        )
    }

    fn validate_additional_arguments(
        &self,
        _node: &typo3_fluid::node::ViewHelperNode,
        _arguments: &[Key],
    ) -> Result<()> {
        Ok(())
    }

    fn handle_additional_arguments(&self, _this: &Invocation, arguments: Array) -> Result<()> {
        *self.tag.additional.borrow_mut() = arguments;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(true)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let identifier = string(&this.argument("identifier"))?;
        let mut attributes = self.tag.attributes(this)?;
        if this.argument("disabled").to_bool() {
            attributes.insert("disabled", "disabled");
        }
        let file = attributes.remove(&Key::from("href"));
        let inline = this.argument("inline").to_bool();
        let csp = csp_option(this, file.is_some() && !inline);
        let options = options(this, csp);
        let mut renderer = services.page_renderer.borrow_mut();
        match file {
            Some(file) => {
                let file = string(&file)?;
                if inline {
                    if let Some(mut content) = file_contents(&services, &file)? {
                        if let Some(request) = request(this) {
                            let directory =
                                typo3_php::standard::dirname(crate::php::php_trim(&file));
                            content = fix_relative_url_paths(
                                &services,
                                &content,
                                &format!("{directory}/"),
                                &request,
                            )?;
                        }
                        renderer.asset_collector.add_inline_style_sheet(
                            &identifier,
                            &content,
                            &attributes,
                            &options,
                        );
                    }
                } else {
                    renderer.asset_collector.add_style_sheet(
                        &identifier,
                        &file,
                        &attributes,
                        &options,
                    );
                }
            }
            None => {
                drop(renderer);
                let content = string(&this.render_children()?)?;
                if !content.is_empty() {
                    services
                        .page_renderer
                        .borrow_mut()
                        .asset_collector
                        .add_inline_style_sheet(&identifier, &content, &attributes, &options);
                }
            }
        }
        Ok(Value::from(""))
    }
}

/// `f:asset.script`.
#[derive(Default)]
pub struct Script {
    tag: RawTag,
}

impl ViewHelper for Script {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Asset\\ScriptViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        register_common(arguments)?;
        arg(
            arguments,
            "async",
            "bool",
            "Define that the script will be fetched in parallel to parsing and evaluation.",
        )?;
        arg(
            arguments,
            "defer",
            "bool",
            "Define that the script is meant to be executed after the document has been parsed.",
        )?;
        arg(
            arguments,
            "nomodule",
            "bool",
            "Define that the script should not be executed in browsers that support ES2015 modules.",
        )?;
        arg(
            arguments,
            "csp",
            "bool",
            "Whether to collect a CSP hash value for this asset (default: true for external files, false for inline)",
        )?;
        arg(
            arguments,
            "useNonce",
            "bool",
            "Whether to use the global nonce value (deprecated, use csp instead)",
        )?;
        arg_required(
            arguments,
            "identifier",
            "string",
            "Use this identifier within templates to only inject your JS once, even though it is added multiple times.",
        )?;
        arg_default(
            arguments,
            "priority",
            "boolean",
            "Define whether the JavaScript should be put in the <head> tag above-the-fold or somewhere in the body part.",
            false,
        )?;
        arg_default(
            arguments,
            "inline",
            "bool",
            "Define whether or not the referenced file should be loaded as inline script (Only to be used if 'src' is set).",
            false,
        )
    }

    fn validate_additional_arguments(
        &self,
        _node: &typo3_fluid::node::ViewHelperNode,
        _arguments: &[Key],
    ) -> Result<()> {
        Ok(())
    }

    fn handle_additional_arguments(&self, _this: &Invocation, arguments: Array) -> Result<()> {
        *self.tag.additional.borrow_mut() = arguments;
        Ok(())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let identifier = string(&this.argument("identifier"))?;
        let mut attributes = self.tag.attributes(this)?;
        for name in ["async", "defer", "nomodule"] {
            if this.argument(name).to_bool() {
                attributes.insert(name, name);
            }
        }
        let src = attributes.remove(&Key::from("src"));
        let inline = this.argument("inline").to_bool();
        let csp = csp_option(this, src.is_some() && !inline);
        let options = options(this, csp);
        match src {
            Some(src) => {
                let src = string(&src)?;
                let mut renderer = services.page_renderer.borrow_mut();
                if inline {
                    if let Some(content) = file_contents(&services, &src)? {
                        renderer.asset_collector.add_inline_java_script(
                            &identifier,
                            &content,
                            &attributes,
                            &options,
                        );
                    }
                } else {
                    renderer.asset_collector.add_java_script(
                        &identifier,
                        &src,
                        &attributes,
                        &options,
                    );
                }
            }
            None => {
                let content = string(&this.render_children()?)?;
                if !content.is_empty() {
                    services
                        .page_renderer
                        .borrow_mut()
                        .asset_collector
                        .add_inline_java_script(&identifier, &content, &attributes, &options);
                }
            }
        }
        Ok(Value::from(""))
    }
}

/// `f:asset.module`.
#[derive(Default)]
pub struct Module;

impl ViewHelper for Module {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Asset\\ModuleViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(
            arguments,
            "identifier",
            "string",
            "Bare module identifier like \"@my/package/filename.js\".",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let identifier = string(&this.argument("identifier"))?;
        services(this)?
            .page_renderer
            .borrow_mut()
            .asset_collector
            .add_java_script_module(&identifier);
        Ok(Value::from(""))
    }
}

/// `f:asset.styleAttr`.
#[derive(Default)]
pub struct StyleAttr;

impl ViewHelper for StyleAttr {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Asset\\StyleAttrViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(
            arguments,
            "value",
            "string",
            "The inline style value (e.g. \"color: green; text-decoration: underline;\")",
        )?;
        arg_default(
            arguments,
            "csp",
            "bool",
            "Whether to collect a CSP hash for this style value",
            true,
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let value = match this.argument("value") {
            Value::Null => this.render_children()?,
            value => value,
        };
        let value = crate::php::php_trim(&string(&value)?).to_string();
        let csp = this.argument("csp");
        if csp.is_null() || csp.to_bool() {
            return Err(crate::unsupported(
                "style-src-attr hashes (typo3-page-renderer has no Directive::StyleSrcAttr)",
            ));
        }
        Ok(Value::from(value))
    }
}

/// `f:page.headerData`.
#[derive(Default)]
pub struct HeaderData;

impl ViewHelper for HeaderData {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Page\\HeaderDataViewHelper");

    fn render(&self, this: &Invocation) -> Result<Value> {
        let content = string(&this.render_children()?)?;
        services(this)?
            .page_renderer
            .borrow_mut()
            .add_header_data(&content);
        Ok(Value::from(""))
    }
}

/// `f:page.footerData`.
#[derive(Default)]
pub struct FooterData;

impl ViewHelper for FooterData {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Page\\FooterDataViewHelper");

    fn render(&self, this: &Invocation) -> Result<Value> {
        let content = string(&this.render_children()?)?;
        services(this)?
            .page_renderer
            .borrow_mut()
            .add_footer_data(&content);
        Ok(Value::from(""))
    }
}

/// `f:page.meta`.
#[derive(Default)]
pub struct Meta;

impl ViewHelper for Meta {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Page\\MetaViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(
            arguments,
            "property",
            "string",
            "The meta property name (e.g. \"description\", \"og:title\")",
        )?;
        arg(
            arguments,
            "type",
            "string",
            "The meta type attribute (name, property, http-equiv). If not set, the appropriate manager will determine the type.",
        )?;
        arg_default(
            arguments,
            "subProperties",
            "array",
            "Array of sub-properties for complex meta tags (e.g. og:image width/height)",
            Array::new(),
        )?;
        arg_default(
            arguments,
            "replace",
            "bool",
            "Replace existing meta tags with the same property",
            false,
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let property = string(&this.argument("property"))?;
        let content = this.render_children()?;
        if content.is_null() || matches!(&content, Value::String(s) if s.is_empty()) {
            return Ok(Value::from(""));
        }
        let content = string(&content)?;
        let sub_properties = match this.argument("subProperties") {
            Value::Array(array) => array,
            _ => Array::new(),
        };
        let replace = this.argument("replace").to_bool();
        let kind = match this.argument("type") {
            Value::Null => String::new(),
            other => string(&other)?,
        };
        let services = services(this)?;
        let mut renderer = services.page_renderer.borrow_mut();
        renderer
            .meta_tags
            .with_manager_for_property(&property, |manager| {
                manager.add_property(&property, &content, &sub_properties, replace, &kind)
            })
            .map_err(crate::resource_error)?
            .map_err(crate::resource_error)?;
        Ok(Value::from(""))
    }
}

/// `f:page.title`.
#[derive(Default)]
pub struct Title;

impl ViewHelper for Title {
    class!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Page\\TitleViewHelper");

    fn render(&self, this: &Invocation) -> Result<Value> {
        let title = this.render_children()?;
        if !title.is_null() {
            services(this)?.page_titles.borrow_mut().record_title = string(&title)?;
        }
        Ok(Value::from(""))
    }
}

/// `RelativeCssPathFixer::fixRelativeUrlPaths()`.
fn fix_relative_url_paths(
    services: &Services,
    contents: &str,
    new_dir: &str,
    request: &Request,
) -> Result<String> {
    let mut contents = contents.to_string();
    if contents.to_ascii_lowercase().contains("url") {
        contents = replace_paths(
            services,
            &contents,
            r#"/url(\(\s*["']?(?!\/)([^"']+)["']?\s*\))/iU"#,
            new_dir,
            ("('", "')"),
            request,
        )?;
    }
    if contents.to_ascii_lowercase().contains("@import") {
        contents = replace_paths(
            services,
            &contents,
            r#"/@import\s*(["']?(?!\/)([^"']+)["']?)/i"#,
            new_dir,
            ("\"", "\""),
            request,
        )?;
    }
    Ok(contents)
}

fn replace_paths(
    services: &Services,
    contents: &str,
    regex: &str,
    new_dir: &str,
    wrap: (&str, &str),
    request: &Request,
) -> Result<String> {
    let matches = preg_match_all(regex.as_bytes(), contents.as_bytes()).unwrap_or_default();
    let mut replacements: Vec<(String, String)> = Vec::new();
    for captures in matches {
        let text =
            |i: usize| String::from_utf8_lossy(captures.get(i).unwrap_or_default()).into_owned();
        let found = text(2);
        let path = found.trim_matches(['\'', '"', ' ']);
        let nested = preg_match(br"/url\s*\(/i", path.as_bytes())
            .ok()
            .flatten()
            .is_some();
        if path.starts_with('#') || path.contains(':') || nested {
            continue;
        }
        let new_path = resolve_back_path(&format!("{new_dir}{path}"));
        let resource = services
            .resources
            .create_public_resource(&new_path)
            .map_err(crate::resource_error)?;
        let uri = services
            .resources
            .generate_uri(
                &resource,
                Some(&request.resource_request()),
                &Default::default(),
            )
            .map_err(crate::resource_error)?;
        let key = text(1);
        let value = format!("{}{uri}{}", wrap.0, wrap.1);
        match replacements
            .iter_mut()
            .find(|(existing, _)| *existing == key)
        {
            Some(entry) => entry.1 = value,
            None => replacements.push((key, value)),
        }
    }
    let mut contents = contents.to_string();
    for (search, replace) in replacements {
        contents = contents.replace(&search, &replace);
    }
    Ok(contents)
}

fn resolve_back_path(path: &str) -> String {
    if !path.contains("..") {
        return path.to_string();
    }
    let mut output: Vec<&str> = Vec::new();
    let mut count = 0;
    for part in path.split('/') {
        if part == ".." {
            if count > 0 {
                output.pop();
                count -= 1;
            } else {
                output.push(part);
            }
        } else {
            count += 1;
            output.push(part);
        }
    }
    output.join("/")
}
