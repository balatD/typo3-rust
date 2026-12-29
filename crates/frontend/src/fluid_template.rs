//! FLUIDTEMPLATE and PAGEVIEW, `ContentDataProcessor` and the record rendering of
//! `f:render.record`.

use std::rc::Rc;

use typo3_fluid::TemplateView;
use typo3_fluid_typo3::TemplatePathsArray;
use typo3_php::{Array as PhpArray, Value as PhpValue};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::fluid::{fluid_error, to_php_value, typoscript_to_plain_array};
use crate::renderer::{ContentObjectRenderer, conf_array, conf_string, conf_value};
use crate::{Array, Error, Value, utility};

/// `ContentRenderingException`.
fn content_rendering(message: impl Into<String>, code: u64) -> Error {
    Error::exception(code, message)
}

impl ContentObjectRenderer<'_> {
    /// `GeneralUtility::getFileAbsFileName()`.
    fn abs_file_name(&self, path: &str) -> Result<String, Error> {
        let services = self.services()?;
        Ok(typo3_core::path::get_file_abs_file_name(
            &services.environment,
            &services.packages,
            path,
        ))
    }

    /// `applyStandardWrapToFluidPaths()`: the paths by key, resolved and absolute.
    fn fluid_paths(&mut self, paths: &TypoScriptArray) -> Result<Vec<(String, String)>, Error> {
        let mut result: Vec<(String, String)> = Vec::new();
        for (key, path) in paths {
            let path = if let Some(base) = key.strip_suffix('.') {
                if paths.contains_key(base) {
                    continue;
                }
                let ArrayValue::Array(properties) = path else {
                    continue;
                };
                self.std_wrap_internal(String::new(), Some(properties))?
                    .unwrap_or_default()
            } else {
                let value = match path {
                    ArrayValue::Value(value) => value.clone(),
                    ArrayValue::Array(_) => "Array".to_string(),
                };
                match conf_array(paths, &format!("{key}.")) {
                    Some(properties) => self
                        .std_wrap_internal(value, Some(properties))?
                        .unwrap_or_default(),
                    None => value,
                }
            };
            let path = self.abs_file_name(&path)?;
            let key = key.to_string();
            match result.iter_mut().find(|(existing, _)| *existing == key) {
                Some(entry) => entry.1 = path,
                None => result.push((key, path)),
            }
        }
        Ok(result)
    }

    /// `getLayoutRootPaths()` and `getPartialRootPaths()`.
    fn root_paths(
        &mut self,
        conf: &TypoScriptArray,
        single: &str,
        multiple: &str,
    ) -> Result<Vec<(String, String)>, Error> {
        let mut paths: Vec<(String, String)> = Vec::new();
        let path = self
            .std_wrap_value(single, conf, Value::from(""))?
            .to_php_string();
        if !path.is_empty() {
            paths.push(("0".to_string(), self.abs_file_name(&path)?));
        }
        if let Some(configured) = conf_array(conf, multiple) {
            for (key, path) in self.fluid_paths(configured)? {
                match paths.iter_mut().find(|(existing, _)| *existing == key) {
                    Some(entry) => entry.1 = path,
                    None => paths.push((key, path)),
                }
            }
        }
        Ok(paths)
    }

    /// `FluidTemplateContentObject::render()`.
    pub(crate) fn render_fluid_template(
        &mut self,
        conf: &TypoScriptArray,
    ) -> Result<String, Error> {
        let extbase = conf_array(conf, "extbase.").cloned().unwrap_or_default();
        let mut extbase_values = Vec::new();
        for key in [
            "pluginName",
            "controllerExtensionName",
            "controllerName",
            "controllerActionName",
        ] {
            extbase_values.push(self.std_wrap_value(key, &extbase, Value::from(""))?);
        }
        let extbase = extbase_values
            .iter()
            .all(Value::truthy)
            .then(|| extbase_values.iter().map(Value::to_php_string));
        let extbase: Option<Vec<String>> = extbase.map(Iterator::collect);
        let services = self.services()?;
        let fluid = services.fluid(self.request)?;
        let mut paths = TemplatePathsArray::default();
        let mut template_name = String::new();
        let mut template_source: Option<String> = None;
        let mut template_file: Option<String> = None;
        let format;
        let template_root_paths = conf_array(conf, "templateRootPaths.").filter(|p| !p.is_empty());
        if (conf_value(conf, "templateName").truthy()
            || conf_array(conf, "templateName.").is_some_and(|c| !c.is_empty()))
            && let Some(template_root_paths) = template_root_paths
        {
            let template_root_paths = template_root_paths.clone();
            paths.template_root_paths = keyed(self.fluid_paths(&template_root_paths)?);
            paths.partial_root_paths =
                keyed(self.root_paths(conf, "partialRootPath", "partialRootPaths.")?);
            paths.layout_root_paths =
                keyed(self.root_paths(conf, "layoutRootPath", "layoutRootPaths.")?);
            format = self.std_wrap_value("format", conf, Value::Null)?;
            template_name = self
                .std_wrap_value("templateName", conf, Value::from(""))?
                .to_php_string();
        } else if conf_value(conf, "template").truthy()
            && conf_array(conf, "template.").is_some_and(|c| !c.is_empty())
        {
            let source = self.cobj_get_single_internal(
                &conf_string(conf, "template"),
                conf_array(conf, "template."),
            )?;
            if source.is_empty() {
                return Err(content_rendering(
                    format!(
                        "Could not find template source for {}",
                        conf_string(conf, "template")
                    ),
                    1437420865,
                ));
            }
            template_source = Some(source);
            paths.partial_root_paths =
                keyed(self.root_paths(conf, "partialRootPath", "partialRootPaths.")?);
            paths.layout_root_paths =
                keyed(self.root_paths(conf, "layoutRootPath", "layoutRootPaths.")?);
            format = self.std_wrap_value("format", conf, Value::Null)?;
        } else {
            let file = self
                .std_wrap_value("file", conf, Value::from(""))?
                .to_php_string();
            let file = self.abs_file_name(&file)?;
            paths.partial_root_paths =
                keyed(self.root_paths(conf, "partialRootPath", "partialRootPaths.")?);
            paths.layout_root_paths =
                keyed(self.root_paths(conf, "layoutRootPath", "layoutRootPaths.")?);
            template_file = Some(file);
            format = self.std_wrap_value("format", conf, Value::Null)?;
        }
        let context = fluid.factory.create(&paths, Some(fluid.view_request()));
        self.attach_files(&fluid, &context)?;
        if let Some([plugin, extension, controller, action]) = extbase.as_deref() {
            self.attach_extbase(&context, [plugin, extension, controller, action])?;
        }
        if let Some(file) = template_file.filter(|file| !file.is_empty()) {
            let file = if services.environment.is_file(&file) {
                let real = services.environment.real_path(&file);
                real.to_string_lossy().into_owned()
            } else {
                file
            };
            context
                .template_paths()
                .set_template_path_and_filename(&file);
        }
        if format.truthy() {
            context.template_paths().set_format(&format.to_php_string());
        }
        let view = TemplateView::new(Some(context));
        if let Some(source) = &template_source {
            view.rendering_context()
                .template_paths()
                .set_template_source(source.as_bytes().to_vec());
        }
        if let Some(settings) = conf_array(conf, "settings.") {
            view.assign(
                "settings",
                PhpValue::Array(typoscript_to_plain_array(settings)),
            )
            .map_err(fluid_error)?;
        }
        let variables = self.fluid_template_variables(conf)?;
        let variables = self.process_data(conf, variables)?;
        view.assign_multiple(&variables).map_err(fluid_error)?;
        let content = self.with_view(&fluid, || {
            let name = (!template_name.is_empty()).then_some(template_name.as_str());
            let content = view.render(name).map_err(|error| {
                template_error(
                    error,
                    &template_name,
                    "FLUIDTEMPLATE",
                    "templateName",
                    1772572794,
                )
            })?;
            let content = string(&content)?;
            for section in ["HeaderAssets", "FooterAssets"] {
                let mut section_variables = variables.clone();
                section_variables.insert("contentObject", PhpValue::Null);
                let assets = view
                    .render_section(section.as_bytes(), section_variables, true)
                    .map_err(fluid_error)?;
                let assets = string(&assets)?;
                if matches!(typo3_core::php::trim(&assets), "" | "0") {
                    continue;
                }
                let mut page_renderer = services.page_renderer.borrow_mut();
                match section {
                    "HeaderAssets" => page_renderer.add_header_data(&assets),
                    _ => page_renderer.add_footer_data(&assets),
                }
            }
            Ok(content)
        })?;
        if let Some(properties) = conf.get("stdWrap.") {
            let properties = match properties {
                ArrayValue::Array(properties) => Some(properties),
                ArrayValue::Value(_) => None,
            };
            return Ok(self
                .std_wrap_internal(content, properties)?
                .unwrap_or_default());
        }
        Ok(content)
    }

    /// `FluidTemplateContentObject::getContentObjectVariables()`.
    fn fluid_template_variables(&mut self, conf: &TypoScriptArray) -> Result<PhpArray, Error> {
        let mut variables = PhpArray::new();
        if let Some(configured) = conf_array(conf, "variables.") {
            let configured = configured.clone();
            for (name, object) in &configured {
                let ArrayValue::Value(object) = object else {
                    continue;
                };
                if name == "data" || name == "current" {
                    return Err(Error::exception(
                        1288095720,
                        format!(
                            "Cannot use reserved name \"{name}\" as variable name in FLUIDTEMPLATE."
                        ),
                    ));
                }
                let object_conf = conf_array(&configured, &format!("{name}."))
                    .cloned()
                    .unwrap_or_default();
                let rendered = self.cobj_get_single_internal(object, Some(&object_conf))?;
                variables.insert(name.as_str(), rendered.as_str());
            }
        }
        variables.insert(
            "data",
            PhpValue::Array(crate::bridge::php_array(&self.data)),
        );
        variables.insert("current", to_php_value(&self.current_val()));
        Ok(variables)
    }

    /// `PageViewContentObject::render()`.
    pub(crate) fn render_page_view(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let Some(configured_paths) = conf_array(conf, "paths.").filter(|p| !p.is_empty()) else {
            return Err(content_rendering(
                "PAGEVIEW content object needs a \"paths.\" TypoScript array",
                1724601907,
            ));
        };
        let services = self.services()?;
        let fluid = services.fluid(self.request)?;
        let mut sanitized: Vec<(String, String)> = Vec::new();
        for (key, path) in configured_paths {
            let ArrayValue::Value(path) = path else {
                return Err(Error::type_error(
                    "PathUtility::sanitizeTrailingSeparator(): Argument #1 ($path) must be of type string, array given",
                ));
            };
            sanitized.push((key.clone(), sanitize_trailing_separator(path)));
        }
        let with_suffix = |suffix: &str| -> Vec<(i64, String)> {
            keyed(
                sanitized
                    .iter()
                    .map(|(key, path)| (key.clone(), format!("{path}{suffix}")))
                    .collect(),
            )
        };
        let paths = TemplatePathsArray {
            template_root_paths: with_suffix("Pages/"),
            partial_root_paths: with_suffix("Partials/"),
            layout_root_paths: with_suffix("Layouts/"),
        };
        let context = fluid.factory.create(&paths, Some(fluid.view_request()));
        self.attach_files(&fluid, &context)?;
        let view = TemplateView::new(Some(context));
        let settings = self
            .request
            .settings
            .clone()
            .map(|settings| typoscript_to_plain_array(&settings))
            .unwrap_or_default();
        view.assign("settings", PhpValue::Array(settings))
            .map_err(fluid_error)?;
        let variables = self.page_view_variables(conf)?;
        let variables = self.process_data(conf, variables)?;
        view.assign_multiple(&variables).map_err(fluid_error)?;
        let layout = crate::page_layout::layout_identifier_without_prefix(
            &services.page.page_record,
            &services.page.root_line,
        );
        self.with_view(&fluid, || {
            let content = view.render(Some(&layout)).map_err(|error| {
                template_error(error, &layout, "PAGEVIEW", "page layout", 1742058289)
            })?;
            string(&content)
        })
    }

    /// `PageViewContentObject::getContentObjectVariables()`.
    fn page_view_variables(&mut self, conf: &TypoScriptArray) -> Result<PhpArray, Error> {
        let services = self.services()?;
        let mut variables = PhpArray::new();
        variables.insert(
            "site",
            services.site.as_ref().map_or(PhpValue::Null, |site| {
                PhpValue::object(typo3_condition::objects::SiteObject::new((**site).clone()))
            }),
        );
        variables.insert(
            "language",
            services
                .language
                .as_ref()
                .map_or(PhpValue::Null, |language| {
                    PhpValue::object(typo3_condition::objects::SiteLanguageObject::new(
                        language.clone(),
                    ))
                }),
        );
        variables.insert(
            "page",
            PhpValue::object(crate::page_layout::PageInformationObject::new(
                self.request,
                &services,
            )),
        );
        if let Some(configured) = conf_array(conf, "variables.").filter(|v| !v.is_empty()) {
            let configured = configured.clone();
            for (name, object) in &configured {
                let ArrayValue::Value(object) = object else {
                    continue;
                };
                if matches!(name.as_str(), "site" | "language" | "page") {
                    return Err(Error::exception(
                        1711748615,
                        format!(
                            "Cannot use reserved name \"{name}\" as variable name in PAGEVIEW."
                        ),
                    ));
                }
                let object_conf = conf_array(&configured, &format!("{name}."))
                    .cloned()
                    .unwrap_or_default();
                let rendered = self.cobj_get_single_internal(object, Some(&object_conf))?;
                variables.insert(name.as_str(), rendered.as_str());
            }
        }
        let content_as = conf_value(conf, "contentAs");
        if !content_as.truthy() && variables.get(&typo3_php::Key::from("content")).is_some() {
            return Err(Error::exception(
                1726475574,
                "No variable name (\"contentAs\" option) for the content areas has been defined in PAGEVIEW, and the fallback name \"content\" is not available because it has been manually set.",
            ));
        }
        let name = if content_as.is_null() {
            "content".to_string()
        } else {
            content_as.to_php_string()
        };
        let areas = crate::page_layout::content_areas(&services)?;
        variables.insert(
            name.as_str(),
            areas.map_or(PhpValue::Null, |areas| PhpValue::Object(Rc::new(areas))),
        );
        Ok(variables)
    }

    /// `ContentDataProcessor::process()`.
    pub(crate) fn process_data(
        &mut self,
        conf: &TypoScriptArray,
        mut variables: PhpArray,
    ) -> Result<PhpArray, Error> {
        let Some(processors) = conf_array(conf, "dataProcessing.").filter(|p| !p.is_empty()) else {
            return Ok(variables);
        };
        let processors = processors.clone();
        for key in utility::filter_and_sort_by_numeric_keys(&processors, false) {
            let name = match processors.get(&key.to_string()) {
                Some(ArrayValue::Value(name)) => name.clone(),
                Some(ArrayValue::Array(_)) => "Array".to_string(),
                None => String::new(),
            };
            let processor_conf = conf_array(&processors, &format!("{key}."))
                .cloned()
                .unwrap_or_default();
            variables =
                crate::data_processing::process(self, &name, conf, &processor_conf, variables)?;
        }
        Ok(variables)
    }

    /// `RecordViewHelper::renderRecord()`: the record rendered with the TypoScript object of
    /// its table.
    pub(crate) fn render_record(&mut self, table: &str, data: Array) -> Result<String, Error> {
        self.start(data, table);
        let setup = self.request.setup.clone().unwrap_or_default();
        let name = match setup.get(table) {
            Some(ArrayValue::Value(name)) => name.clone(),
            Some(ArrayValue::Array(_)) => "Array".to_string(),
            None => String::new(),
        };
        let object_conf = conf_array(&setup, &format!("{table}."))
            .cloned()
            .unwrap_or_default();
        self.cobj_get_single(&name, &object_conf)
    }
}

/// Paths with numeric keys for `RenderingContextFactory::create()`; other keys sort last.
fn keyed(paths: Vec<(String, String)>) -> Vec<(i64, String)> {
    paths
        .into_iter()
        .map(|(key, path)| (key.parse::<i64>().unwrap_or(i64::MAX), path))
        .collect()
}

/// `PathUtility::sanitizeTrailingSeparator()`.
fn sanitize_trailing_separator(path: &str) -> String {
    format!("{}/", path.trim_end_matches('/'))
}

pub(crate) fn string(value: &PhpValue) -> Result<String, Error> {
    match value {
        PhpValue::String(s) => String::from_utf8(s.clone()).map_err(|_| Error::NotUtf8),
        PhpValue::Object(object) => match object.to_php_string() {
            Some(s) => String::from_utf8(s).map_err(|_| Error::NotUtf8),
            None => Err(Error::exception(
                1731959329,
                "The rendered Fluid view can not be turned into string",
            )),
        },
        PhpValue::Array(_) => Err(Error::exception(
            1731959329,
            "The rendered Fluid view can not be turned into string",
        )),
        other => Ok(crate::bridge::php_string(other)),
    }
}

/// The exception of a missing template, reworded by FLUIDTEMPLATE and PAGEVIEW.
fn template_error(
    error: typo3_fluid::Exception,
    template_name: &str,
    object: &str,
    what: &str,
    code: u64,
) -> Error {
    if error.class == typo3_fluid::error::INVALID_TEMPLATE_RESOURCE_EXCEPTION
        && !template_name.is_empty()
    {
        let link = match object {
            "PAGEVIEW" => "t3tsref:cobj-pageview",
            _ => "t3tsref:cobj-template",
        };
        return Error::exception(
            code,
            format!(
                "{object} TypoScript object: Failed to resolve a template file for {what} \"{template_name}\". See also: https://docs.typo3.org/permalink/{link}@14.3. The following paths were checked: \"{}\"",
                error.evaluated_template_paths().join("\", \"")
            ),
        );
    }
    fluid_error(error)
}
