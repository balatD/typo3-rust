//! `Mail\FluidEmail` and `Mail\TemplatedEmailFactory`.

use typo3_fluid::{Exception, TemplateView};
use typo3_fluid_typo3::context::Request;
use typo3_fluid_typo3::php::{php_empty, to_int, value_to_bytes, value_to_string};
use typo3_fluid_typo3::{RenderingContextFactory, TemplatePathsArray};
use typo3_php::array::ArrayPath;
use typo3_php::operators::to_array;
use typo3_php::{Array, Key, Value};

use crate::{Email, Result};

/// The path arguments of `TemplatedEmailFactory::createWithOverrides()`.
#[derive(Debug, Clone, Default)]
pub struct TemplatePathOverrides {
    pub templates: Array,
    pub layouts: Array,
    pub partials: Array,
}

/// A mail whose bodies are rendered from `<template>.html` and `<template>.txt`.
#[derive(Clone)]
pub struct FluidEmail {
    pub email: Email,
    pub template: String,
    formats: &'static [&'static str],
    view: TemplateView,
}

type Paths = Vec<(i64, String)>;

/// `array_replace($paths, $overrides)`.
fn replace_paths(paths: &mut Paths, overrides: &Array) -> Result<()> {
    for (key, path) in overrides.iter() {
        let key = to_int(&key.to_value());
        let path = value_to_string(path)?;
        match paths.iter_mut().find(|(existing, _)| *existing == key) {
            Some((_, existing)) => *existing = path,
            None => paths.push((key, path)),
        }
    }
    Ok(())
}

/// `mergeYamlSiteSettingsArrayWithCurrent()`: a list comes after all other paths.
fn merge_site_paths(paths: &mut Paths, request: &Request, name: &str) -> Result<()> {
    let site = request
        .site
        .as_ref()
        .filter(|site| !site.settings.is_empty());
    let Some(typo3_site::Value::Array(configured)) = site.and_then(|site| site.settings.get(name))
    else {
        return Ok(());
    };
    let next = paths.iter().map(|(key, _)| key + 1).max().unwrap_or(1);
    let is_list = (0..)
        .zip(configured.keys())
        .all(|(i, key)| *key == typo3_site::Key::Int(i));
    let mut overrides = Array::new();
    for (position, (key, path)) in (0..).zip(configured.iter()) {
        let path = path.as_str().unwrap_or_default();
        if is_list {
            overrides.insert(next + position, path);
        } else {
            overrides.insert(Key::from(key.to_php_string().as_str()), path);
        }
    }
    replace_paths(paths, &overrides)
}

impl FluidEmail {
    /// `TemplatedEmailFactory::createWithOverrides()`. `variables` is `TYPO3_CONF_VARS` with the
    /// sections `MAIL`, `SYS` and `EXTENSIONS`, `normalized_params` has the getters of the
    /// request's `NormalizedParams` by property name. The variable `request` is not assigned.
    pub fn with_overrides(
        factory: &RenderingContextFactory,
        variables: &Array,
        overrides: &TemplatePathOverrides,
        request: Request,
        normalized_params: Array,
    ) -> Result<Self> {
        let paths = |name: &str, setting: &str, overrides: &Array| -> Result<Paths> {
            let mut paths = Paths::new();
            if let Some(Value::Array(configured)) = variables.at(&["MAIL", name]) {
                replace_paths(&mut paths, configured)?;
            }
            merge_site_paths(&mut paths, &request, setting)?;
            replace_paths(&mut paths, overrides)?;
            Ok(paths)
        };
        let paths = TemplatePathsArray {
            template_root_paths: paths(
                "templateRootPaths",
                "email.templateRootPaths",
                &overrides.templates,
            )?,
            layout_root_paths: paths(
                "layoutRootPaths",
                "email.layoutRootPaths",
                &overrides.layouts,
            )?,
            partial_root_paths: paths(
                "partialRootPaths",
                "email.partialRootPaths",
                &overrides.partials,
            )?,
        };
        let format = match variables.at(&["MAIL", "format"]) {
            None | Some(Value::Null) => "both".to_owned(),
            Some(format) => value_to_string(format)?,
        };
        let mut formats = formats(&format)?;
        let site_format = request
            .site
            .as_ref()
            .and_then(|site| site.settings.get("email.format"));
        if let Some(format) = site_format.and_then(|format| format.as_str())
            && !format.is_empty()
        {
            formats = self::formats(format)?;
        }
        let view = TemplateView::new(Some(factory.create(&paths, Some(request))));
        let variable = |path: &[&str]| variables.at(path).cloned().unwrap_or(Value::Null);
        let mut typo3 = Array::new();
        typo3.insert("sitename", variable(&["SYS", "sitename"]));
        typo3.set_at(&["formats", "date"], variable(&["SYS", "ddmmyy"]));
        typo3.set_at(&["formats", "time"], variable(&["SYS", "hhmm"]));
        typo3.insert("systemConfiguration", variable(&["EXTENSIONS"]));
        view.assign("typo3", typo3)?;
        view.assign("normalizedParams", normalized_params)?;
        Ok(Self {
            email: Email::default(),
            template: "Default".to_owned(),
            formats,
            view,
        })
    }

    /// `assign()`.
    pub fn assign(&self, name: &str, value: impl Into<Value>) -> Result<()> {
        self.view.assign(name, value)?;
        Ok(())
    }

    /// `format()`: "html", "plain" or "both".
    pub fn set_format(&mut self, format: &str) -> Result<()> {
        self.formats = formats(format)?;
        Ok(())
    }

    /// The rendering context of the templates.
    pub fn rendering_context(&self) -> typo3_fluid::RenderingContext {
        self.view.rendering_context()
    }

    /// `generateTemplatedBody()`.
    pub(crate) fn render(&mut self) -> Result<()> {
        let context = self.view.rendering_context();
        for format in self.formats {
            context.template_paths().set_format(format);
            let content = value_to_bytes(&self.view.render(Some(&self.template))?)?;
            if *format == "html" {
                self.email.html = Some(content);
            } else {
                self.email.text = Some(typo3_php::string::trim(&content).to_vec());
            }
        }
        let variables = to_array(&context.variable_provider().get_all());
        let subject = self.view.render_section(b"Subject", variables, true)?;
        let subject = value_to_string(&subject)?;
        if !php_empty(&subject) {
            self.email.set_subject(&subject);
        }
        Ok(())
    }
}

/// `format()` as file extensions.
fn formats(format: &str) -> Result<&'static [&'static str]> {
    match format {
        "both" => Ok(&["html", "txt"]),
        "html" => Ok(&["html"]),
        "plain" => Ok(&["txt"]),
        _ => Err(Exception::new(
            "InvalidArgumentException",
            "Setting FluidEmail->format() must be either \"html\", \"plain\" or \"both\", no other formats are currently supported",
            1580743847,
        )),
    }
}
