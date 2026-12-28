//! The classes of the fixture extension "rust_oracle_seo".

use typo3_extbase::{Error, Extension};
use typo3_frontend::event::ModifyHrefLangTagsEvent;
use typo3_frontend::extension::{FrontendExtension, php_int};
use typo3_frontend::{ContentObjectRenderer, Value};
use typo3_php::Array;
use typo3_php::array::ArrayPath;
use typo3_seo::SitemapExtension;
use typo3_seo::event::ModifyUrlForCanonicalTagEvent;
use typo3_seo::sitemap::{Sitemap, SitemapProvider};

type Result<T> = std::result::Result<T, typo3_frontend::Error>;

pub fn extension(mode: Option<&str>) -> Extension {
    let extension = Extension::new("rust_oracle_seo")
        .page_title_provider("TYPO3\\CMS\\RustOracleSeo\\TitleProvider", title)
        .sitemap_provider("TYPO3\\CMS\\RustOracleSeo\\SitemapProvider", Numbers);
    match mode {
        Some("remove") => extension
            .listen_to_core(|event: &mut ModifyUrlForCanonicalTagEvent, _| {
                event.url.clear();
                Ok(())
            })
            .listen_to_core(|event: &mut ModifyHrefLangTagsEvent, _| {
                event.href_langs.clear();
                Ok(())
            }),
        Some("describe") => extension
            .listen_to_core(|event, _| describe_canonical(event))
            .listen_to_core(|event: &mut ModifyHrefLangTagsEvent, _| {
                let count = event.href_langs.len();
                let url = format!("https://described.example/?a=1&b=\"{count}");
                event.href_langs.insert("xx-<\"&>".into(), url);
                let request = event.request.uri.to_string();
                event.href_langs.insert("yy".into(), request);
                Ok(())
            }),
        _ => extension,
    }
}

fn describe_canonical(event: &mut ModifyUrlForCanonicalTagEvent) -> typo3_extbase::Result<()> {
    let field = |name: &str| {
        event
            .page
            .get(name)
            .map_or_else(String::new, |f| f.as_string())
    };
    let mut query = typo3_site::Array::new();
    let mut insert = |name: &str, value: &str| {
        query.insert(name, typo3_site::Value::from(value));
    };
    insert("url", &event.url);
    insert("page", &field("uid"));
    insert("uid", &field("uid"));
    insert("title", &field("title"));
    if let Some(disabled) = &event.canonical_generation_disabled {
        insert("code", &disabled.code.to_string());
        insert("message", disabled.message);
    }
    insert("request", &event.request.uri.to_string());
    let query = typo3_routing::php::http_build_query(&query).replace("%20", "+");
    event.url = format!("https://described.example/?{query}");
    Ok::<(), Error>(())
}

fn title(renderer: &mut ContentObjectRenderer<'_>) -> Result<String> {
    let page = &renderer.request().page.page_record;
    let subtitle = page
        .get("subtitle")
        .map_or_else(String::new, Value::to_php_string);
    Ok(match subtitle.as_str() {
        "" => String::new(),
        subtitle => format!("Provided <{subtitle}>"),
    })
}

/// `SitemapProvider`.
struct Numbers;

impl SitemapProvider for Numbers {
    fn items(
        &self,
        sitemap: &Sitemap<'_>,
        _: &mut ContentObjectRenderer<'_>,
    ) -> Result<Vec<Array>> {
        let count = sitemap.config.at(&["count"]).map_or(0, php_int);
        let entry = |number: i64| {
            let mut item = Array::new();
            item.insert("number", number);
            item.insert("lastMod", 1700000000 + number * 86400);
            item.insert("changefreq", if number == 2 { "a<b" } else { "" });
            item.insert("priority", number as f64 / 10.0);
            item
        };
        Ok((1..=count).map(entry).collect())
    }

    fn define_url(
        &self,
        sitemap: &Sitemap<'_>,
        mut item: Array,
        _: &mut ContentObjectRenderer<'_>,
    ) -> Result<Array> {
        let number = item.at(&["number"]).map_or(0, php_int);
        let url = format!(
            "https://provided.example/{}?number={number}&a=\"<b>\"",
            sitemap.name
        );
        item.insert("loc", if number == 4 { String::new() } else { url });
        Ok(item)
    }

    fn number_of_items_per_page(&self) -> usize {
        2
    }
}
