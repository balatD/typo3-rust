//! `ConfirmationFinisher`: a message or a content element.

use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::php::{php_trim, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use super::{Execution, Finisher, array_option, finisher_exception};
use crate::array::isset;

pub(super) struct Confirmation;

impl Finisher for Confirmation {
    fn default_options(&self) -> Array {
        let mut options = Array::new();
        options.insert("message", "The form has been submitted.");
        options.insert("contentElementUid", 0);
        options.insert(
            "typoscriptObjectPath",
            "lib.tx_form.contentElementRendering",
        );
        options
    }

    fn execute(&self, finisher: &Execution) -> Result<Option<String>> {
        let options = finisher.options.borrow().clone();
        let Some(Value::String(template)) = isset(&options, "templateName") else {
            return Err(finisher_exception(
                1521573955,
                "The option \"templateName\" must be set for the ConfirmationFinisher.",
            ));
        };
        let content_element = finisher.option("contentElementUid")?;
        let is_content_element = content_element.to_bool();
        let message = match is_content_element {
            true => render_content_element(finisher, &content_element)?.into(),
            false => finisher.display_option("message")?,
        };
        let view = finisher.view(&options)?;
        view.assign_multiple(&array_option(&options, "variables"))?;
        view.assign("form", finisher.runtime().to_value())?;
        view.assign(
            "finisherVariableProvider",
            Value::Object(finisher.context.variables.clone()),
        )?;
        view.assign("message", message)?;
        view.assign("isPreparedMessage", is_content_element)?;
        let template = String::from_utf8_lossy(template);
        Ok(Some(value_to_string(&view.render(Some(&template))?)?))
    }
}

/// The TypoScript object of the option "typoscriptObjectPath" with the uid as current value.
fn render_content_element(finisher: &Execution, uid: &Value) -> Result<String> {
    let path = match finisher.option("typoscriptObjectPath")? {
        Value::String(path) => String::from_utf8_lossy(&path).into_owned(),
        _ => String::new(),
    };
    let segments: Vec<&str> = path.split('.').map(php_trim).collect();
    let services = finisher.extbase().services();
    let setup = services.typoscript_setup()?;
    let mut setup: &Array = &setup;
    let (last, parents) = segments.split_last().expect("split() has a first part");
    for segment in parents {
        setup = setup.array_at(&[&format!("{segment}.")]).ok_or_else(|| {
            finisher_exception(
                1489238980,
                format!("TypoScript object path \"{path}\" does not exist"),
            )
        })?;
    }
    let name = setup.at(&[last]);
    let configuration = setup.array_at(&[&format!("{last}.")]);
    let (Some(name), Some(configuration)) = (name, configuration) else {
        return Err(Error::unsupported(format!(
            "the TypoScript object path \"{path}\" without object"
        )));
    };
    let fluid = services.fluid();
    let renderer = fluid.services().content_object_renderer.clone();
    let renderer = renderer
        .ok_or_else(|| Error::unsupported("a content element as confirmation of this host"))?;
    let current = Value::String(typo3_fluid_typo3::php::value_to_bytes(uid)?);
    Ok(renderer.c_obj_get_single(
        &services.request(),
        &[uid.clone()].into_iter().collect(),
        "",
        Some(&current),
        &value_to_string(name)?,
        configuration,
        last,
    )?)
}
