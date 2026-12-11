//! Rich text: `Richtext::getConfiguration()` (the RTE preset of a field with the `RTE.` page
//! TSconfig, from `typo3-html`) with the `CKEditor5Migrator` of `rte_ckeditor`, the
//! `RteHtmlParser` environment of the backend, and `RichTextElement` of `rte_ckeditor`.

use std::rc::Rc;

use typo3_html::link_service::{LinkService, Resource, Resources};
use typo3_html::rte_html_parser::RteEnvironment;
use typo3_html::{RequestContext, RteHtmlParser, SanitizerBuilderFactory};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::{NodeResult, implode_attributes, json_attribute, module, validation_data};
use crate::Error;
use crate::form_engine::{FormData, FormEngine, array_of};
use crate::php::{htmlspecialchars, to_string};
use crate::shell::Shell;

/// An error of `typo3-html` as error of the backend.
pub(crate) fn html_error(error: typo3_html::Error) -> Error {
    match error {
        typo3_html::Error::Exception {
            class,
            code,
            message,
        } => Error::exception(&class, code, message),
        typo3_html::Error::Unsupported(what) => Error::unsupported(what),
    }
}

/// The presets of `$GLOBALS['TYPO3_CONF_VARS']['RTE']['Presets']`, loaded with the
/// `YamlFileLoader`.
struct Presets<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
}

impl typo3_html::richtext::PresetLoader for Presets<'_, '_, '_> {
    fn load(&self, name: &[u8]) -> Result<Option<Array>, typo3_html::Error> {
        let scope = self.shell.scope;
        let name = String::from_utf8_lossy(name).into_owned();
        let Some(Value::String(file)) = scope
            .backend
            .configuration
            .rte
            .at(&["Presets", &name])
            .cloned()
        else {
            return Ok(None);
        };
        let instance = scope.instance;
        let context = typo3_site::Context {
            environment: instance.environment.clone(),
            packages: instance.packages.clone(),
            sites_path: String::new(),
            env: Default::default(),
        };
        let loader = typo3_site::yaml_loader::YamlFileLoader { context: &context };
        let loaded = loader
            .load(
                &String::from_utf8_lossy(&file),
                typo3_site::yaml_loader::PROCESS_PLACEHOLDERS
                    | typo3_site::yaml_loader::PROCESS_IMPORTS,
            )
            .map_err(|error| {
                typo3_html::Error::exception(&error.class, error.code, error.message)
            })?;
        Ok(Some(crate::routing::site_to_php(&loaded)))
    }
}

/// `Richtext::getConfiguration($table, $field, $pid, $recordType, $tcaFieldConf)`, with the
/// listener of `rte_ckeditor` (`CKEditor5Migrator`) when the extension is active.
pub(crate) fn richtext_configuration(
    shell: &Shell<'_, '_>,
    table: &str,
    field: &str,
    pid: i64,
    record_type: &str,
    tca_field_config: &Array,
) -> Result<Array, Error> {
    let page_ts = typo3_backend_utility::tsconfig::pages_ts_config(&shell.utility(), pid)?;
    let configuration = typo3_html::richtext::get_configuration(
        table,
        field,
        record_type,
        tca_field_config,
        &array_of(&page_ts, "RTE."),
        &Presets { shell },
    )
    .map_err(html_error)?;
    if shell.scope.instance.packages.is_active("rte_ckeditor") {
        return super::ckeditor::migrate(configuration);
    }
    Ok(configuration)
}

/// Files and folders of links in rich text need FAL, which is not ported.
struct FalLite {
    environment: typo3_core::Environment,
}

impl Resources for FalLite {
    fn file(&self, _uid: &[u8]) -> Result<Option<Resource>, typo3_html::Error> {
        Err(typo3_html::Error::unsupported(
            "file links in rich text (FAL)",
        ))
    }

    fn file_by_identifier(
        &self,
        _identifier: &[u8],
    ) -> Result<Option<Resource>, typo3_html::Error> {
        Err(typo3_html::Error::unsupported(
            "file links in rich text (FAL)",
        ))
    }

    fn folder(&self, _combined_identifier: &[u8]) -> Result<Option<Resource>, typo3_html::Error> {
        Err(typo3_html::Error::unsupported(
            "folder links in rich text (FAL)",
        ))
    }

    fn file_or_folder(&self, _input: &[u8]) -> Result<Option<Resource>, typo3_html::Error> {
        Err(typo3_html::Error::unsupported(
            "file links in rich text (FAL)",
        ))
    }

    fn public_file_exists(&self, path: &[u8]) -> Result<bool, typo3_html::Error> {
        Ok(self
            .environment
            .real_path(&format!(
                "{}/{}",
                self.environment.public_path,
                String::from_utf8_lossy(path)
            ))
            .is_file())
    }
}

/// The environment of the `RteHtmlParser` of a request.
pub(crate) fn rte_environment(shell: &Shell<'_, '_>) -> RteEnvironment {
    let scope = shell.scope;
    let lock_root_paths = match scope.backend.be(&["lockRootPath"]) {
        Some(Value::Array(paths)) => paths
            .values()
            .map(to_string)
            .filter(|path| !path.is_empty())
            .map(String::into_bytes)
            .collect(),
        Some(path) if path.to_bool() => vec![to_string(path).into_bytes()],
        _ => Vec::new(),
    };
    let context = RequestContext {
        request_host: Some(
            shell
                .request
                .normalized_params
                .request_host
                .clone()
                .into_bytes(),
        ),
        project_path: scope.instance.environment.project_path.clone().into_bytes(),
        lock_root_paths,
    };
    let broken_link_analysis: Option<Rc<typo3_html::rte_html_parser::BrokenLinkAnalysis>> =
        if scope.instance.packages.is_active("linkvalidator") {
            Some(Rc::new(|_: &[u8], _: &Array| {
                Err(typo3_html::Error::unsupported(
                    "the broken link analysis of linkvalidator",
                ))
            }))
        } else {
            None
        };
    RteEnvironment {
        html_sanitize_rte: scope
            .sys(&["features", "security.backend.htmlSanitizeRte"])
            .is_some_and(Value::to_bool),
        sanitizers: SanitizerBuilderFactory::with_default_presets(context),
        link_service: LinkService::new(Rc::new(FalLite {
            environment: scope.instance.environment.clone(),
        })),
        broken_link_analysis,
    }
}

impl FormEngine<'_, '_, '_> {
    /// `RichTextNodeResolver::resolve()`: whether a text field renders as rich text element.
    pub(crate) fn rich_text_resolved(&self, data: &FormData) -> Result<bool, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        Ok(config
            .get(&Key::from("enableRichtext"))
            .is_some_and(Value::to_bool)
            && matches!(
                config.get(&Key::from("richtextConfiguration")),
                Some(Value::Array(_))
            )
            && !config
                .at(&["richtextConfiguration", "disabled"])
                .is_some_and(Value::to_bool))
    }

    /// `Richtext::getConfiguration()` of a field.
    pub(crate) fn richtext_configuration(
        &self,
        table: &str,
        field: &str,
        pid: i64,
        record_type: &str,
        tca_field_config: &Array,
    ) -> Result<Array, Error> {
        richtext_configuration(self.shell, table, field, pid, record_type, tca_field_config)
    }

    /// `RteHtmlParser::transformTextForRichTextEditor()`, with the parser shared by the fields
    /// of the request.
    pub(crate) fn transform_text_for_rich_text_editor(
        &self,
        value: &str,
        proc: &Array,
    ) -> Result<String, Error> {
        let mut parser = self.rte_parser.borrow_mut();
        let parser = parser.get_or_insert_with(|| RteHtmlParser::new(rte_environment(self.shell)));
        let transformed = parser
            .transform_text_for_rich_text_editor(value.as_bytes(), proc)
            .map_err(html_error)?;
        Ok(String::from_utf8_lossy(&transformed).into_owned())
    }

    /// `RichTextElement` of `rte_ckeditor`.
    pub(crate) fn render_rich_text(&self, data: &FormData) -> Result<NodeResult, Error> {
        let config = data.array(&["parameterArray", "fieldConf", "config"]);
        let item_name = data.string(&["parameterArray", "itemFormElName"]);
        let field_id = sanitize_field_id(&item_name);
        let value = data
            .at(&["parameterArray", "itemFormElValue"])
            .cloned()
            .unwrap_or(Value::Null);
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let control = self.element_control(data, Array::new(), &mut result)?;
        let wizard = self.element_wizard(data, super::elements::standard_wizards(), &mut result)?;
        let rte_configuration = match config.at(&["richtextConfiguration", "editor"]) {
            Some(Value::Array(editor)) => editor.clone(),
            _ => Array::new(),
        };
        let ckeditor = self.ckeditor_configuration(data, &rte_configuration)?;
        let ckeditor_attributes = implode_attributes(&[
            ("id".to_string(), format!("{field_id}ckeditor5")),
            (
                "options".to_string(),
                json_attribute(&Value::Array(ckeditor.clone())),
            ),
        ]);
        let textarea_attributes = implode_attributes(&[
            ("slot".to_string(), "textarea".to_string()),
            ("id".into(), field_id.clone()),
            ("name".into(), item_name.clone()),
            ("rows".into(), "18".into()),
            ("class".into(), "form-control".into()),
            (
                "data-formengine-validation-rules".into(),
                validation_data(&config, self.timezone_offset()),
            ),
        ]);
        let mut html = vec![
            information,
            "<div class=\"form-control-wrap\">".into(),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            format!("<typo3-rte-ckeditor-ckeditor5 {ckeditor_attributes}>"),
            format!("<textarea {textarea_attributes}>"),
            htmlspecialchars(&to_string(&value)),
            "</textarea>".into(),
            "</typo3-rte-ckeditor-ckeditor5>".into(),
            "</div>".into(),
        ];
        if !control.is_empty() && control != "0" {
            html.extend([
                "<div class=\"form-wizards-item-aside form-wizards-item-aside--field-control\">"
                    .to_string(),
                "<div class=\"btn-group\">".into(),
                control,
                "</div>".into(),
                "</div>".into(),
            ]);
        }
        if !wizard.is_empty() && wizard != "0" {
            html.extend([
                "<div class=\"form-wizards-item-bottom\">".to_string(),
                wizard,
                "</div>".into(),
            ]);
        }
        html.extend(["</div>".to_string(), "</div>".into()]);
        let nullable = config
            .get(&Key::from("nullable"))
            .is_some_and(Value::to_bool)
            && !data.filled(&["flexFormDataStructureIdentifier"]);
        let full = if nullable {
            if crate::form_engine::string_of(&config, "mode") == "useOrOverridePlaceholder" {
                return Err(Error::unsupported(
                    "rich text fields with placeholders of nullable values",
                ));
            }
            let control_name = htmlspecialchars(&format!(
                "control[active][{}][{}][{}]",
                data.table(),
                data.string(&["databaseRow", "uid"]),
                data.string(&["fieldName"])
            ));
            let checked = if value.is_null() {
                ""
            } else {
                " checked=\"checked\""
            };
            [
                "<div class=\"t3-form-field-disable\"></div>".to_string(),
                "<div class=\"form-check t3-form-field-eval-null-checkbox\">".into(),
                format!("<input type=\"hidden\" name=\"{control_name}\" value=\"0\" />"),
                format!(
                    "<input type=\"checkbox\" class=\"form-check-input\" name=\"{control_name}\" id=\"{control_name}\" value=\"1\"{checked} />"
                ),
                format!("<label class=\"form-check-label\" for=\"{control_name}\">"),
                self.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.nullCheckbox")?,
                "</label>".into(),
                "</div>".into(),
                html.join("\n"),
            ]
            .join("\n")
        } else {
            html.join("\n")
        };
        result.html = self.wrap_with_fieldset_and_legend(
            data,
            &format!(
                "<div class=\"formengine-field-item t3js-formengine-field-item\">{full}</div>"
            ),
        )?;
        result.module(module("@typo3/rte-ckeditor/ckeditor5.js"));
        for key in ["ui", "content"] {
            let language = ckeditor
                .at(&["language", key])
                .map(to_string)
                .unwrap_or_default();
            if self.ckeditor_translation_exists(&language) {
                result.module(module(&format!(
                    "@typo3/ckeditor5/translations/{language}.js"
                )));
            }
        }
        result
            .stylesheet_files
            .push("EXT:rte_ckeditor/Resources/Public/Css/editor.css".into());
        Ok(result)
    }

    /// `resolveCkEditorConfiguration()`.
    fn ckeditor_configuration(&self, data: &FormData, rte: &Array) -> Result<Array, Error> {
        let mut configuration = self.prepare_configuration_for_editor(data, rte)?;
        for (name, plugin) in self.external_plugins(data, rte)?.iter() {
            let Value::Array(plugin) = plugin else {
                continue;
            };
            let config_name = plugin
                .get(&Key::from("configName"))
                .filter(|v| !v.is_null())
                .map(to_string)
                .unwrap_or_else(|| crate::form_engine::key_string(name));
            let Some(Value::Array(plugin_config)) = plugin.get(&Key::from("config")).cloned()
            else {
                continue;
            };
            if plugin_config.is_empty() {
                continue;
            }
            match configuration.get(&Key::from(config_name.as_str())).cloned() {
                None => configuration.insert(config_name.as_str(), plugin_config),
                Some(existing) if !existing.to_bool() => {
                    configuration.insert(config_name.as_str(), plugin_config)
                }
                Some(Value::Array(existing)) => configuration.insert(
                    config_name.as_str(),
                    typo3_php::standard::array_replace_recursive(&plugin_config, &existing),
                ),
                Some(_) => {}
            }
        }
        if let Some(placeholder) = data
            .at(&["parameterArray", "fieldConf", "config", "placeholder"])
            .filter(|v| !v.is_null())
        {
            configuration.insert(
                "placeholder",
                typo3_backend_utility::php::strip_tags(&to_string(placeholder)),
            );
        }
        Ok(configuration)
    }

    /// `getExtraPlugins()`.
    fn external_plugins(&self, data: &FormData, rte: &Array) -> Result<Array, Error> {
        let plugins = match rte.get(&Key::from("externalPlugins")) {
            Some(Value::Array(plugins)) => plugins.clone(),
            _ => Array::new(),
        };
        let parameters: Array = [(
            "P",
            Value::Array(
                [
                    (
                        "table",
                        data.at(&["tableName"]).cloned().unwrap_or(Value::Null),
                    ),
                    (
                        "uid",
                        data.at(&["databaseRow", "uid"])
                            .cloned()
                            .unwrap_or(Value::Null),
                    ),
                    (
                        "fieldName",
                        data.at(&["fieldName"]).cloned().unwrap_or(Value::Null),
                    ),
                    (
                        "recordType",
                        data.at(&["recordTypeValue"])
                            .cloned()
                            .unwrap_or(Value::Null),
                    ),
                    (
                        "pid",
                        data.at(&["effectivePid"]).cloned().unwrap_or(Value::Null),
                    ),
                    (
                        "richtextConfigurationName",
                        data.at(&[
                            "parameterArray",
                            "fieldConf",
                            "config",
                            "richtextConfigurationName",
                        ])
                        .cloned()
                        .unwrap_or(Value::Null),
                    ),
                ]
                .into_iter()
                .collect(),
            ),
        )]
        .into_iter()
        .collect();
        let mut result = Array::new();
        for (name, configuration) in plugins.iter() {
            let mut configuration = match configuration {
                Value::Array(configuration) => configuration.clone(),
                _ => {
                    return Err(Error::unsupported(
                        "external plugins of the rich text editor that are not arrays",
                    ));
                }
            };
            let config_name = configuration
                .get(&Key::from("configName"))
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or_else(|| name.to_value());
            configuration.remove(&Key::from("configName"));
            configuration.remove(&Key::from("resource"));
            if let Some(route) = configuration
                .get(&Key::from("route"))
                .filter(|v| v.to_bool())
                .map(to_string)
            {
                configuration.insert("routeUrl", self.uri(&route, &parameters)?);
            }
            let plugin: Array = [
                ("configName", config_name),
                ("config", Value::Array(configuration)),
            ]
            .into_iter()
            .collect();
            result.insert(name.clone(), Value::Array(plugin));
        }
        Ok(result)
    }

    /// `prepareConfigurationForEditor()`.
    fn prepare_configuration_for_editor(
        &self,
        data: &FormData,
        rte: &Array,
    ) -> Result<Array, Error> {
        let mut configuration = Array::new();
        configuration.insert("customConfig", "");
        configuration.insert(
            "label",
            data.at(&["parameterArray", "fieldConf", "label"])
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or_else(|| Value::from("")),
        );
        if data.filled(&["parameterArray", "fieldConf", "config", "readOnly"]) {
            configuration.insert("readOnly", true);
        }
        if let Some(Value::Array(config)) = rte.get(&Key::from("config")) {
            configuration = typo3_php::standard::array_replace_recursive(&configuration, config);
        }
        let language = configuration.get(&Key::from("language")).cloned();
        match language {
            Some(Value::Array(language))
                if language.get(&Key::from("ui")).is_some_and(Value::to_bool) => {}
            Some(other) if other.to_bool() && !matches!(other, Value::Array(_)) => {
                configuration.insert(
                    "language",
                    Value::Array([("ui", other)].into_iter().collect()),
                );
            }
            Some(Value::String(_)) => {
                return Err(Error::unsupported(
                    "an empty string as language of the rich text editor",
                ));
            }
            _ => {
                let user_language = self.user(|user| {
                    user.user_field("lang")
                        .filter(|v| v.to_bool())
                        .map(to_string)
                        .unwrap_or_else(|| "en".into())
                });
                let ui = if user_language == "default" {
                    "en".to_string()
                } else {
                    user_language
                };
                configuration.set_at(&["language", "ui"], ui);
            }
        }
        configuration.set_at(
            &["language", "content"],
            self.language_iso_code_of_content(data, rte),
        );
        let configuration = self.replace_language_file_references(&configuration)?;
        let mut configuration = self.replace_extension_paths(&configuration)?;
        if !configuration.contains_key(&Key::from("debug"))
            || configuration
                .get(&Key::from("debug"))
                .is_some_and(Value::is_null)
        {
            let debug = self
                .shell
                .scope
                .backend
                .be(&["debug"])
                .is_some_and(Value::to_bool)
                && self
                    .shell
                    .scope
                    .instance
                    .application_context
                    .starts_with("Development");
            configuration.insert("debug", debug);
        }
        Ok(configuration)
    }

    /// `getLanguageIsoCodeOfContent()`.
    fn language_iso_code_of_content(&self, data: &FormData, rte: &Array) -> String {
        let mut current = data
            .at(&["databaseRow", "sys_language_uid"])
            .cloned()
            .unwrap_or(Value::Int(0));
        if let Value::Array(values) = &current {
            current = values.get(&Key::Int(0)).cloned().unwrap_or(Value::Null);
        }
        let current_id = crate::php::to_int(&current);
        let language = if current_id.max(0) != 0 {
            data.at(&["systemLanguageRows", &current_id.to_string(), "iso"])
                .filter(|v| !v.is_null())
                .map(to_string)
                .unwrap_or_else(|| "en-US".into())
        } else {
            rte.at(&["config", "defaultContentLanguage"])
                .filter(|v| !v.is_null())
                .map(to_string)
                .unwrap_or_else(|| "en-US".into())
        };
        let parts: Vec<&str> = language.split('_').collect();
        let mut language = parts[0].to_lowercase();
        if let Some(region) = parts
            .get(1)
            .filter(|region| !region.is_empty() && **region != "0")
        {
            language.push('_');
            language.push_str(&region.to_uppercase());
        }
        if language == "default"
            || !self
                .shell
                .scope
                .backend
                .localization
                .locales
                .is_valid_language_key(&language)
        {
            return "en".into();
        }
        language
    }

    /// `replaceLanguageFileReferences()`.
    fn replace_language_file_references(&self, configuration: &Array) -> Result<Array, Error> {
        let mut out = Array::new();
        for (key, value) in configuration.iter() {
            let value = match value {
                Value::Array(inner) => Value::Array(self.replace_language_file_references(inner)?),
                Value::String(s) => Value::from(self.sl(&String::from_utf8_lossy(s))?),
                other => other.clone(),
            };
            out.insert(key.clone(), value);
        }
        Ok(out)
    }

    /// `replaceAbsolutePathsToRelativeResourcesPath()`.
    fn replace_extension_paths(&self, configuration: &Array) -> Result<Array, Error> {
        let mut out = Array::new();
        for (key, value) in configuration.iter() {
            let value = match value {
                Value::Array(inner) => Value::Array(self.replace_extension_paths(inner)?),
                Value::String(s)
                    if !s.is_empty()
                        && String::from_utf8_lossy(s)
                            .to_uppercase()
                            .starts_with("EXT:") =>
                {
                    let resources = &self.shell.scope.backend.resources;
                    let resource = resources
                        .create_public_resource(&String::from_utf8_lossy(s))
                        .map_err(crate::page::page_renderer_error)?;
                    Value::from(
                        resources
                            .generate_uri(&resource, None, &Default::default())
                            .map_err(crate::page::page_renderer_error)?,
                    )
                }
                other => other.clone(),
            };
            out.insert(key.clone(), value);
        }
        Ok(out)
    }

    /// `translationExists()`: a translation file of CKEditor for the language.
    fn ckeditor_translation_exists(&self, language: &str) -> bool {
        let instance = self.shell.scope.instance;
        let file = typo3_core::path::get_file_abs_file_name(
            &instance.environment,
            &instance.packages,
            &format!("EXT:rte_ckeditor/Resources/Public/Contrib/translations/{language}.js"),
        );
        !file.is_empty() && instance.environment.real_path(&file).exists()
    }
}

/// `sanitizeFieldId()`.
fn sanitize_field_id(name: &str) -> String {
    // preg_replace() without the u modifier replaces each byte
    let mut id: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b == b'_' || b == b':' || b == b'-' {
                b as char
            } else {
                '_'
            }
        })
        .collect();
    if id.chars().next().is_some_and(|c| !c.is_ascii_alphabetic()) {
        id.replace_range(..1, "x");
    }
    htmlspecialchars(&id)
}
