//! `ScalableVectorGraphicsContentObject`.

use typo3_page_renderer::UriGenerationOptions;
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
        if content.is_some_and(|content| !content.is_empty()) {
            return Err(Error::unsupported(format!(
                "the file {source} in the content object SVG with renderMode = inline, which has to be sanitized"
            )));
        }
        let value = self.std_wrap_value("value", conf, Value::from(""))?;
        if !value.truthy() {
            return Ok(String::new());
        }
        let (width, height) = (width.unwrap_or(600), height.unwrap_or(400));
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
        let (width, height) = (width.unwrap_or(600), height.unwrap_or(400));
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
    fn svg_size(&mut self, conf: &TypoScriptArray) -> Result<(Option<i64>, Option<i64>), Error> {
        let mut size = |name: &str| -> Result<Option<i64>, Error> {
            let value = self.std_wrap_value(name, conf, Value::from(""))?;
            Ok(value.truthy().then(|| value.to_int()))
        };
        Ok((size("width")?, size("height")?))
    }
}
