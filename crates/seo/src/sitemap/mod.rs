//! `XmlSitemapRenderer` and what the providers of sitemaps have in common.

pub(crate) mod pages;
pub(crate) mod records;

use std::rc::Rc;

use typo3_csp::{Mode, Mutation, Source};
use typo3_extbase::Extension;
use typo3_fluid_typo3::TemplatePathsArray;
use typo3_frontend::extension::{php_int, php_string};
use typo3_frontend::{ArrayValue, ContentObjectRenderer, Error, TypoScriptArray};
use typo3_localization::xml;
use typo3_page_renderer::csp::{HashType, HashValue};
use typo3_page_renderer::page_title::convert_typoscript_array_to_plain_array;
use typo3_page_renderer::resource::{Resource, SystemResources, UriGenerationOptions};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::as_array;

pub const PAGES: &str = "TYPO3\\CMS\\Seo\\XmlSitemap\\PagesXmlSitemapDataProvider";
pub const RECORDS: &str = "TYPO3\\CMS\\Seo\\XmlSitemap\\RecordsXmlSitemapDataProvider";

const DEFAULT_XSL: &str = "EXT:seo/Resources/Public/CSS/Sitemap.xsl";

/// A sitemap as TypoScript configures it.
pub struct Sitemap<'c> {
    pub name: &'c str,
    /// `config` of the sitemap as plain array.
    pub config: &'c Array,
}

/// `AbstractXmlSitemapDataProvider`: the entries of a sitemap. The template of the extension shows
/// `loc`, `lastMod` (a timestamp), `changefreq` and `priority` of an entry, and leaves out those
/// with an empty `loc`. It escapes the values.
///
/// A provider leaves out what the visitor may not see; the page cache keeps the sitemap apart for
/// each combination of user groups.
pub trait SitemapProvider {
    /// All entries; their number and the newest `lastMod` are in the index.
    fn items(
        &self,
        sitemap: &Sitemap<'_>,
        renderer: &mut ContentObjectRenderer<'_>,
    ) -> Result<Vec<Array>, Error>;

    /// `defineUrl()`: adds `loc` to an entry that is shown.
    fn define_url(
        &self,
        _sitemap: &Sitemap<'_>,
        item: Array,
        _renderer: &mut ContentObjectRenderer<'_>,
    ) -> Result<Array, Error> {
        Ok(item)
    }

    fn number_of_items_per_page(&self) -> usize {
        1000
    }
}

struct Provider {
    class: String,
    provider: Rc<dyn SitemapProvider>,
}

pub trait SitemapExtension {
    /// The `provider` of sitemaps in `plugin.tx_seo.config` by its class name.
    fn sitemap_provider(self, class: &str, provider: impl SitemapProvider + 'static) -> Self;
}

impl SitemapExtension for Extension {
    fn sitemap_provider(self, class: &str, provider: impl SitemapProvider + 'static) -> Self {
        self.provide(Provider {
            class: class.trim_start_matches('\\').to_string(),
            provider: Rc::new(provider),
        })
    }
}

fn exception(code: u64, message: String) -> Error {
    Error::Exception { code, message }
}

/// The provider of a sitemap, `None` if its configuration has none.
fn provider(
    renderer: &ContentObjectRenderer<'_>,
    configuration: &Array,
) -> Result<Option<Rc<dyn SitemapProvider>>, Error> {
    let class = configuration.at(&["provider"]).and_then(Value::as_str);
    let Some(class) = class.filter(|class| !class.is_empty()) else {
        return Ok(None);
    };
    let providers = renderer.provided::<Provider>()?;
    let name = class.trim_start_matches('\\');
    match providers
        .iter()
        .rfind(|provider| provider.class.eq_ignore_ascii_case(name))
    {
        Some(provider) => Ok(Some(provider.provider.clone())),
        None => Err(Error::Unsupported(format!("the sitemap provider {class}"))),
    }
}

/// `render()`.
pub(crate) fn render(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
) -> Result<String, Error> {
    let settings = settings(renderer);
    let sitemap_type = match configuration.get("sitemapType") {
        Some(ArrayValue::Value(name)) => name.as_str(),
        _ => "xmlSitemap",
    };
    let query = renderer.request().query_params.get("tx_seo").cloned();
    let parameter = |name: &str| match &query {
        Some(typo3_frontend::Value::Array(parameters)) => parameters.get(name).cloned(),
        _ => None,
    };
    let name = match parameter("sitemap") {
        Some(typo3_frontend::Value::String(name)) if !name.is_empty() => Some(name),
        _ => None,
    };
    let empty = Array::new();
    let config = settings.array_at(&["config"]).unwrap_or(&empty);
    let services = renderer.services()?;
    let mut variables = Array::new();
    let arguments = services.page_arguments.as_ref();
    let page_type = arguments.map_or("0", |arguments| arguments.page_type());
    variables.insert("type", page_type);
    variables.insert("sitemapType", sitemap_type);
    if let Some(xsl) = xsl_resource(
        &services.resources,
        config,
        sitemap_type,
        name.as_deref().unwrap_or_default(),
    )? {
        renderer.append_policy_mutations(policy_mutations(&services.resources, &xsl))?;
        let request = renderer.resource_request();
        let options = UriGenerationOptions::default();
        let uri = services
            .resources
            .generate_uri(&xsl, Some(&request), &options)?;
        variables.insert("xslFile", uri);
    }
    let template = match &name {
        None => {
            let index = index(
                renderer,
                config
                    .array_at(&[sitemap_type, "sitemaps"])
                    .unwrap_or(&empty),
            )?;
            variables.insert("sitemaps", index);
            "Index".to_string()
        }
        Some(name) => {
            let sitemap = config.array_at(&[sitemap_type, "sitemaps", name]);
            let Some(sitemap) = sitemap.filter(|sitemap| !sitemap.is_empty()) else {
                let message = format!("No valid configuration found for sitemap {name}");
                return Err(renderer.page_not_found(message));
            };
            let page = parameter("page").map_or(0, |page| page.to_int()).max(0);
            variables.insert("items", items(renderer, name, sitemap, page as usize)?);
            let own = |value: Option<&Value>| value.filter(|value| !value.is_null()).cloned();
            own(sitemap.at(&["config", "template"]))
                .or_else(|| own(sitemap.at(&["template"])))
                .map_or_else(|| "Sitemap".to_string(), |template| php_string(&template))
        }
    };
    let paths = |name: &str| -> Vec<(i64, String)> {
        let paths = settings.array_at(&["view", name]).into_iter();
        let paths = paths.flat_map(Array::iter).map(|(key, path)| match key {
            Key::Int(key) => (*key, php_string(path)),
            Key::String(_) => (i64::MAX, php_string(path)),
        });
        paths.collect()
    };
    let paths = TemplatePathsArray {
        template_root_paths: paths("templateRootPaths"),
        partial_root_paths: paths("partialRootPaths"),
        layout_root_paths: paths("layoutRootPaths"),
    };
    renderer.render_view(&paths, "xml", &template, &variables)
}

/// `plugin.tx_seo` as plain array.
fn settings(renderer: &ContentObjectRenderer<'_>) -> Array {
    let nested = |array: Option<&TypoScriptArray>, name: &str| match array?.get(name) {
        Some(ArrayValue::Array(array)) => Some(array.clone()),
        _ => None,
    };
    let plugin = nested(renderer.request().setup.as_ref(), "plugin.");
    let settings = nested(plugin.as_ref(), "tx_seo.").unwrap_or_default();
    convert_typoscript_array_to_plain_array(&typo3_frontend::extension::typoscript_to_php(
        &settings,
    ))
}

/// The entries of `renderIndex()`: one for each page of a sitemap.
fn index(renderer: &mut ContentObjectRenderer<'_>, sitemaps: &Array) -> Result<Array, Error> {
    let mut index = Array::new();
    for (name, configuration) in sitemaps.iter() {
        let (Key::String(name), Some(configuration)) = (name, as_array(configuration)) else {
            continue;
        };
        let provider = match provider(renderer, configuration) {
            Err(Error::Unsupported(what)) => {
                renderer.leave_out(what)?;
                continue;
            }
            provider => provider?,
        };
        let Some(provider) = provider else {
            continue;
        };
        let name = String::from_utf8_lossy(name);
        let empty = Array::new();
        let sitemap = Sitemap {
            name: &name,
            config: configuration.array_at(&["config"]).unwrap_or(&empty),
        };
        let items = provider.items(&sitemap, renderer)?;
        let last_modified = items
            .iter()
            .map(|item| item.at(&["lastMod"]).map_or(0, php_int))
            .fold(0, i64::max);
        for page in 0..items.len().div_ceil(provider.number_of_items_per_page()) {
            let mut entry = Array::new();
            entry.insert("key", &*name);
            entry.insert("page", page as i64);
            entry.insert("lastMod", last_modified);
            index.push(entry);
        }
    }
    Ok(index)
}

/// The entries of `renderSitemap()`.
fn items(
    renderer: &mut ContentObjectRenderer<'_>,
    name: &str,
    configuration: &Array,
    page: usize,
) -> Result<Array, Error> {
    let Some(provider) = provider(renderer, configuration)? else {
        let message = format!("No valid provider set for {name}");
        return Err(exception(1535578522, message));
    };
    let empty = Array::new();
    let sitemap = Sitemap {
        name,
        config: configuration.array_at(&["config"]).unwrap_or(&empty),
    };
    let size = provider.number_of_items_per_page();
    let items = provider.items(&sitemap, renderer)?.into_iter();
    items
        .skip(page.saturating_mul(size))
        .take(size)
        .map(|item| Ok(provider.define_url(&sitemap, item, renderer)?.into()))
        .collect::<Result<Vec<Value>, Error>>()
        .map(|items| items.into_iter().collect())
}

/// `getXslResource()`: `None` when the most specific setting is empty.
fn xsl_resource(
    resources: &SystemResources,
    config: &Array,
    sitemap_type: &str,
    name: &str,
) -> Result<Option<Resource>, Error> {
    let paths: [&[&str]; 3] = [
        &[sitemap_type, "sitemaps", name, "config", "xslFile"],
        &[sitemap_type, "sitemaps", "xslFile"],
        &["xslFile"],
    ];
    let configured = paths.iter().find_map(|path| config.at(path));
    let identifier = configured.map_or_else(|| DEFAULT_XSL.to_string(), php_string);
    let identifier = typo3_core::php::trim(&identifier);
    if identifier.is_empty() {
        return Ok(None);
    }
    let resource = resources.create_public_resource(identifier)?;
    if !resource.is_system_resource() {
        let message = "Can not resolve xslFile \"%s\" to a system resource".to_string();
        return Err(exception(1761032332, message));
    }
    Ok(Some(resource))
}

/// `applyContentSecurityPolicy()`: browsers load the stylesheet as a script of the own site, and its
/// styles need their hashes.
fn policy_mutations(resources: &SystemResources, xsl: &Resource) -> Vec<Mutation> {
    let scripts = ["script-src", "script-src-elem"];
    let of_scripts = |mode: Mode, source: &'static str| {
        scripts.map(|directive| Mutation {
            mode,
            directive,
            sources: vec![Source::Keyword(source)],
        })
    };
    let mut mutations = Vec::new();
    mutations.extend(of_scripts(Mode::Reduce, "strict-dynamic"));
    mutations.extend(of_scripts(Mode::Extend, "self"));
    let hashes = style_hashes(resources, xsl);
    if !hashes.is_empty() {
        mutations.push(Mutation::extend("style-src-elem", hashes));
    }
    mutations
}

/// `resolveStyleHashes()`; none for a file that does not exist or is no XML.
fn style_hashes(resources: &SystemResources, xsl: &Resource) -> Vec<Source> {
    let content = resources.contents(xsl).ok();
    let Some(root) = content.and_then(|content| xml::parse(&content).ok()) else {
        return Vec::new();
    };
    let elements = root.descendants();
    let styles = std::iter::once(&root).chain(elements).filter(|element| {
        element.name == "style"
            && element
                .namespace
                .as_ref()
                .is_none_or(|namespace| namespace.prefix.is_none())
            && element.attribute("type") == Some("text/css")
    });
    styles
        .filter_map(|style| {
            let hash = HashValue::hash(style.text().as_bytes(), HashType::Sha256);
            Source::parse(&format!("'{}'", hash.export())).ok()
        })
        .collect()
}
