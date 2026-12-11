//! `NodeExpansion`: `FieldInformation`, `FieldWizard` and `FieldControl`, the ordered child
//! nodes of an element.

use typo3_php::{Array, Key, Value};

use super::{NodeResult, implode_attributes};
use crate::Error;
use crate::form_engine::{FormData, FormEngine, key_string};
use crate::php::to_string;

/// The configured nodes of an expansion in dependency order, without disabled ones and those
/// without render type: name, render type, options.
fn ordered(expansion: &Array) -> Result<Vec<(String, String, Value)>, Error> {
    let order = typo3_page_renderer::ordering::order_by_dependencies(expansion)
        .map_err(crate::page::page_renderer_error)?;
    let mut nodes = Vec::new();
    for key in order {
        let Some(Value::Array(configuration)) = expansion.get(&key) else {
            continue;
        };
        if configuration
            .get(&Key::from("disabled"))
            .is_some_and(Value::to_bool)
        {
            continue;
        }
        let Some(render_type) = configuration
            .get(&Key::from("renderType"))
            .filter(|v| !v.is_null())
        else {
            continue;
        };
        nodes.push((
            key_string(&key),
            to_string(render_type),
            configuration
                .get(&Key::from("options"))
                .cloned()
                .unwrap_or_else(|| Value::Array(Array::new())),
        ));
    }
    Ok(nodes)
}

impl FormEngine<'_, '_, '_> {
    /// `FieldInformation`.
    pub(super) fn field_information(&self, data: &FormData) -> Result<NodeResult, Error> {
        let mut result = NodeResult::default();
        let Some(Value::Array(information)) = data.at(&["renderData", "fieldInformation"]).cloned()
        else {
            return Ok(result);
        };
        for (_, render_type, options) in ordered(&information)? {
            let mut child = data.clone();
            child.set(&["renderType"], render_type.as_str());
            child.set(&["renderData", "fieldInformationOptions"], options);
            let rendered = self.render(&child)?;
            let allowed = b"<a><br><br/><div><em><i><p><strong><span><code>";
            if typo3_php::string::strip_tags(rendered.html.as_bytes(), Some(allowed))
                != rendered.html.as_bytes()
            {
                return Err(Error::exception(
                    "RuntimeException",
                    1485084419,
                    format!(
                        "The field information API supports only a limited number of HTML tags within the result HTML of children. Allowed tags are: \"<a><br><br/><div><em><i><p><strong><span><code>\" Child {render_type} violated this rule. Either remove offending tags or switch to a different API like \"fieldWizard\" or \"fieldControl\"."
                    ),
                ));
            }
            result.merge(rendered, true);
        }
        Ok(result)
    }

    /// `FieldWizard`.
    pub(super) fn field_wizard(&self, data: &FormData) -> Result<NodeResult, Error> {
        let mut result = NodeResult::default();
        let Some(Value::Array(wizards)) = data.at(&["renderData", "fieldWizard"]).cloned() else {
            return Ok(result);
        };
        for (_, render_type, options) in ordered(&wizards)? {
            let mut child = data.clone();
            child.set(&["renderType"], render_type.as_str());
            child.set(&["renderData", "fieldWizardOptions"], options);
            let rendered = self.render(&child)?;
            result.merge(rendered, true);
        }
        Ok(result)
    }

    /// `FieldControl`.
    pub(super) fn field_control(&self, data: &FormData) -> Result<NodeResult, Error> {
        let mut result = NodeResult::default();
        let Some(Value::Array(controls)) = data.at(&["renderData", "fieldControl"]).cloned() else {
            return Ok(result);
        };
        for (_, render_type, options) in ordered(&controls)? {
            let mut child = data.clone();
            child.set(&["renderType"], render_type.as_str());
            child.set(&["renderData", "fieldControlOptions"], options);
            let Some(control) = self.render_control(&child)? else {
                continue;
            };
            if control.icon_identifier.is_empty() {
                return Err(Error::exception(
                    "RuntimeException",
                    1483890332,
                    "Field controls must return an iconIdentifier",
                ));
            }
            if control.title.is_empty() {
                return Err(Error::exception(
                    "RuntimeException",
                    1483890482,
                    "Field controls must return a title",
                ));
            }
            if control.link_attributes.0.is_empty() {
                return Err(Error::exception(
                    "RuntimeException",
                    1483891272,
                    "Field controls must return link attributes",
                ));
            }
            let title = self.sl(&control.title)?;
            let mut attributes = control.link_attributes.clone();
            match attributes.get("class").map(str::to_string) {
                None => attributes.set("class", "btn btn-default"),
                Some(class) => attributes.set("class", format!("{class} btn btn-default")),
            }
            if attributes.get("href").is_none() {
                attributes.set("href", "#");
            }
            let icon = self.icon(
                &control.icon_identifier,
                typo3_fluid_typo3::icon::IconSize::Small,
            )?;
            icon.set_title(Some(&title));
            let icon = icon.render(None).map_err(crate::view::fluid_error)?;
            let mut rendered = control.result;
            rendered.html = [
                format!("<a {}>", implode_attributes(&attributes.0)),
                icon,
                "</a>".to_string(),
            ]
            .join("\n");
            result.merge(rendered, true);
        }
        Ok(result)
    }
}
