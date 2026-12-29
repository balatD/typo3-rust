//! `ScalableVectorGraphicsContentObject`.

use typo3_page_renderer::UriGenerationOptions;
use typo3_svg::{SvgDocument, SvgError};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::php::html::htmlspecialchars;
use crate::request_handler::page_renderer_error;
use crate::{ContentObjectRenderer, Error, Value};

impl ContentObjectRenderer<'_> {
    pub(crate) fn render_svg(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let mode = self.std_wrap_value("renderMode", conf, Value::from(""))?;
        let content = match mode.to_php_string().as_str() {
            "inline" => self.render_inline_svg(conf)?,
            _ => self.render_svg_object(conf)?,
        };
        let properties = match conf.get("stdWrap.") {
            Some(ArrayValue::Array(properties)) => Some(properties),
            Some(ArrayValue::Value(_)) => None,
            None => return Ok(content),
        };
        let content = self.std_wrap_internal(content, properties)?;
        Ok(content.unwrap_or_default())
    }

    fn render_inline_svg(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let source = self.std_wrap_value("src", conf, Value::from(""))?;
        let source = source.to_php_string();
        let (width, height) = self.svg_size(conf)?;
        let services = self.services()?;
        let resource = services.resources.create_public_resource(&source).ok();
        let resource = resource.filter(|resource| resource.is_system_resource());
        let content = resource.and_then(|resource| services.resources.contents(&resource).ok());
        if let Some(content) = content.filter(|content| !content.is_empty()) {
            let mut document = match SvgDocument::from_string_and_sanitize(&content, false) {
                Ok(document) => document,
                Err(SvgError::Invalid(_)) => return Ok(String::new()),
                Err(SvgError::Unsupported(what)) => {
                    return Err(Error::unsupported(format!(
                        "{} (the file {source})",
                        what.0
                    )));
                }
            };
            for (name, size) in [("width", width), ("height", height)] {
                if let Some(size) = size {
                    document.root_mut().set_attribute(name, &size);
                }
            }
            return Ok(document.to_inline_markup());
        }
        let value = self.std_wrap_value("value", conf, Value::from(""))?;
        if !value.truthy() {
            return Ok(String::new());
        }
        let width = width.unwrap_or_else(|| "600".into());
        let height = height.unwrap_or_else(|| "400".into());
        Ok(format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{width}\" height=\"{height}\">\n{}\n</svg>",
            value.to_php_string()
        ))
    }

    fn render_svg_object(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        let source = self.std_wrap_value("src", conf, Value::from(""))?;
        let (width, height) = self.svg_size(conf)?;
        let request = self.resource_request();
        let resources = self.services()?.resources.clone();
        let Ok(resource) = resources.create_public_resource(&source.to_php_string()) else {
            return Ok(String::new());
        };
        let uri = resources
            .generate_uri(&resource, Some(&request), &UriGenerationOptions::default())
            .map_err(page_renderer_error)?;
        let uri = htmlspecialchars(&uri, true, true);
        let size = |size: Option<String>, default| {
            size.map_or(default, |size| crate::php::string_to_int(&size))
        };
        let (width, height) = (size(width, 600), size(height, 400));
        Ok([
            "<!--[if IE]>",
            &format!(
                "  <object src=\"{uri}\" classid=\"image/svg+xml\" width=\"{width}\" height=\"{height}\">"
            ),
            "<![endif]-->",
            "<!--[if !IE]>-->",
            &format!(
                "  <object data=\"{uri}\" type=\"image/svg+xml\" width=\"{width}\" height=\"{height}\">"
            ),
            "<!--<![endif]-->",
            "</object>",
        ]
        .join("\n"))
    }

    /// `getDimensions()`: `None` for the default.
    fn svg_size(
        &mut self,
        conf: &TypoScriptArray,
    ) -> Result<(Option<String>, Option<String>), Error> {
        let mut size = |name: &str| -> Result<Option<String>, Error> {
            let value = self.std_wrap_value(name, conf, Value::from(""))?;
            Ok(value.truthy().then(|| value.to_php_string()))
        };
        Ok((size("width")?, size("height")?))
    }
}
