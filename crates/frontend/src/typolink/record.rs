//! `DatabaseRecordLinkBuilder`: links to records (`t3://record`), configured by page TSconfig
//! `TCEMAIN.linkHandler` and `config.recordLinks`.

use typo3_page::{Field, LanguageAspect};
use typo3_php::Array as PhpArray;
use typo3_routing::php::{array_replace_recursive, parse_str};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use super::{LinkError, LinkResult, decode, detail, encode, php_empty, unable};
use crate::Error;
use crate::renderer::{ContentObjectRenderer, conf_array, conf_string, conf_truthy};
use crate::services::{Services, page_error};

impl ContentObjectRenderer<'_> {
    /// `buildLink()`; `query_parameters` is `$configuration['queryParameters']`.
    pub(super) fn build_record_link(
        &mut self,
        details: &PhpArray,
        conf: &TypoScriptArray,
        link_text: &str,
        query_parameters: Option<typo3_site::Array>,
    ) -> Result<LinkResult, LinkError> {
        let services = self.services()?;
        let page_ts_config = services.page_ts_config()?;
        let key = format!("{}.", detail(details, "identifier"));
        let parameter = detail(details, "typoLinkParameter");
        let configured = |array: Option<&TypoScriptArray>, path: [&str; 2]| {
            conf_array(conf_array(conf_array(array?, path[0])?, path[1])?, &key).cloned()
        };
        let (Some(type_script), Some(handler)) = (
            configured(self.request.setup.as_ref(), ["config.", "recordLinks."]),
            configured(Some(&page_ts_config), ["TCEMAIN.", "linkHandler."]),
        ) else {
            return Err(unable(
                format!(
                    "Configuration how to link \"{parameter}\" was not found, so \"{link_text}\" was not linked."
                ),
                1490989149,
                link_text,
            ));
        };
        let (Some(link_conf), Some(handler)) = (
            conf_array(&type_script, "typolink."),
            conf_array(&handler, "configuration."),
        ) else {
            return Err(Error::type_error(
                "DatabaseRecordLinkBuilder: \"typolink.\" and \"configuration.\" must be arrays",
            )
            .into());
        };
        let table = conf_string(handler, "table");
        let uid = crate::php::string_to_int(&detail(details, "uid"));
        let link_parameters =
            parse_str(detail(details, "parameters").trim_start_matches(['?', '&']));

        let pages = services.page_repository();
        let record = if conf_truthy(&type_script, "forceLink") {
            pages
                .get_raw_record(&table, uid, &["*"])
                .map_err(page_error)?
        } else {
            let record = pages.check_record(&table, uid, false).map_err(page_error)?;
            let language_field = services
                .tca
                .is_language_aware(&table)
                .then(|| services.tca.language_field(&table))
                .flatten();
            match (record, language_field) {
                (Some(record), Some(field)) => {
                    let aspect =
                        target_language_aspect(&services, &link_parameters, link_conf, conf)
                            .unwrap_or_else(|| services.context.language.clone());
                    let default_language = record.get(&field).map_or(0, Field::as_int) == 0;
                    let hidden = default_language
                        && aspect.do_overlays()
                        && pages
                            .get_language_overlay(&table, record.clone(), Some(&aspect))
                            .map_err(page_error)?
                            .is_none();
                    (!hidden).then_some(record)
                }
                (record, _) => record,
            }
        };
        let Some(record) = record else {
            return Err(unable(
                format!(
                    "Record not found for \"{parameter}\" was not found, so \"{link_text}\" was not linked."
                ),
                1490989659,
                link_text,
            ));
        };

        let mut conf = conf.clone();
        let query_parameters = query_parameters
            .filter(|_| !link_conf.contains_key("queryParameters"))
            .or_else(|| super::page::text_query_parameters(link_conf))
            .or_else(|| super::page::text_query_parameters(&conf));
        conf.shift_remove("parameter.");
        let mut parts = decode(&conf_string(link_conf, "parameter"));
        for (name, value) in decode(&conf_string(&conf, "parameter")) {
            if name != "url" && !php_empty(&value) {
                parts.insert(name, value);
            }
        }
        replace_recursive(&mut conf, link_conf);
        conf.insert("parameter".into(), ArrayValue::Value(encode(&parts)));
        let fragment = detail(details, "fragment");
        if !php_empty(&fragment) {
            conf.insert("section".into(), ArrayValue::Value(fragment));
        }

        let parameters = self.parameters.clone();
        let mut renderer = ContentObjectRenderer::new(&mut *self.request);
        renderer.start(crate::bridge::record_to_array(&record), &table);
        renderer.parameters = parameters;
        renderer.link_query_parameters = if link_parameters.is_empty() {
            query_parameters
        } else {
            Some(array_replace_recursive(
                &query_parameters.unwrap_or_default(),
                &link_parameters,
            ))
        };
        renderer.create_link(link_text, &conf)
    }
}

/// `getTargetLanguageAspect()`.
fn target_language_aspect(
    services: &Services,
    query_parameters: &typo3_site::Array,
    link_conf: &TypoScriptArray,
    conf: &TypoScriptArray,
) -> Option<LanguageAspect> {
    if link_conf.contains_key("language") || conf.contains_key("language") {
        return None;
    }
    let language = ["_language", "L"]
        .into_iter()
        .find_map(|name| query_parameters.get(name).filter(|value| !value.is_null()))?;
    if matches!(language, typo3_site::Value::Array(_)) {
        return None;
    }
    let id = crate::php::string_to_int(&language.to_php_string());
    let language = services.site.as_ref()?.language_by_id(id).ok()?;
    Some(typo3_routing::language_aspect(language))
}

/// `array_replace_recursive()`.
fn replace_recursive(array: &mut TypoScriptArray, replacements: &TypoScriptArray) {
    for (key, value) in replacements {
        match (array.get_mut(key), value) {
            (Some(ArrayValue::Array(existing)), ArrayValue::Array(value)) => {
                replace_recursive(existing, value);
            }
            _ => {
                array.insert(key.clone(), value.clone());
            }
        }
    }
}
