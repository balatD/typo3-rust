//! `formvh:form.datePicker` and `formvh:form.timePicker`.

use typo3_extbase::view_helpers::{Field, field_with_errors, register_field_name, tag_based};
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Invocation, Result, TagBased, ViewHelper};
use typo3_fluid_typo3::context::Services;
use typo3_fluid_typo3::date::PhpDateTime;
use typo3_fluid_typo3::php::{hsc, php_empty, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::datetime::DateTime;
use typo3_php::{Array, Value};

use super::{argument, form_runtime, required, with_default};
use crate::{class, validation};

/// `getSelectedDate()`.
fn selected_date(this: &Invocation) -> Result<Option<DateTime>> {
    let runtime = form_runtime(this)?;
    let mut value = runtime.value(&value_to_string(&this.argument("property"))?)?;
    if value.is_null() {
        if !this.has_argument("initialDate") {
            return Ok(None);
        }
        let initial = value_to_string(&this.argument("initialDate"))?;
        return Ok(Some(validation::parse_date(&initial, runtime.extbase())?));
    }
    if !matches!(value, Value::Object(_)) {
        let mapper = runtime.extbase().property_mapper();
        value = mapper.convert(&value, "DateTime", None)?;
    }
    Ok(match &value {
        Value::Object(object) => object
            .as_any()
            .and_then(|object| object.downcast_ref::<PhpDateTime>())
            .map(PhpDateTime::get),
        _ => None,
    })
}

fn format(date: &DateTime, pattern: &str) -> String {
    String::from_utf8_lossy(&date.format(pattern.as_bytes())).into_owned()
}

/// `convertDateFormatToDatePickerFormat()`.
fn picker_format(format: &str) -> String {
    let replace = |character: char| match character {
        'd' => "dd".to_owned(),
        'j' => "o".to_owned(),
        'l' => "DD".to_owned(),
        'F' => "MM".to_owned(),
        'm' => "mm".to_owned(),
        'n' => "m".to_owned(),
        'Y' => "yy".to_owned(),
        character => character.to_string(),
    };
    format.chars().map(replace).collect()
}

pub(super) struct DatePicker {
    tag: TagBased,
}

impl Default for DatePicker {
    fn default() -> Self {
        Self {
            tag: TagBased::new("input"),
        }
    }
}

impl ViewHelper for DatePicker {
    tag_based!(|_: &Self| class!("ViewHelpers\\Form\\DatePickerViewHelper"));

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_with_errors(arguments)?;
        argument(arguments, "initialDate", "string")?;
        with_default(arguments, "enableDatePicker", "bool", true)?;
        required(arguments, "previewMode", "bool")?;
        with_default(arguments, "dateFormat", "string", "Y-m-d")?;
        with_default(
            arguments,
            "datePickerInitializationJavaScriptFile",
            "string",
            "EXT:form/Resources/Public/JavaScript/frontend/date-picker.js",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let field = Field {
            this,
            tag: &self.tag,
        };
        let date_format = value_to_string(&this.argument("dateFormat"))?;
        let additional = self.tag.additional_arguments();
        let placeholder = match this.argument("additionalAttributes") {
            Value::Array(attributes) => attributes.at(&["placeholder"]).cloned(),
            _ => None,
        };
        let placeholder = placeholder.filter(|placeholder| !placeholder.is_null());
        let placeholder = placeholder.or_else(|| additional.at(&["placeholder"]).cloned());
        let name = field.name()?;
        register_field_name(this, &name);
        field.attribute("type", "text")?;
        field.attribute("name", format!("{name}[date]"))?;
        if !placeholder.is_some_and(|placeholder| placeholder.to_bool()) {
            field.attribute("placeholder", date_format.as_str())?;
        }
        if this.argument("enableDatePicker").to_bool() {
            field.attribute("readonly", "readonly")?;
            if !this.argument("previewMode").to_bool() {
                field.attribute("data-format", picker_format(&date_format))?;
                field.attribute("data-t3-form-datepicker", "")?;
                let file = this.argument("datePickerInitializationJavaScriptFile");
                let file = value_to_string(&file)?;
                if !php_empty(&file) {
                    let services = this.rendering_context().attribute::<Services>();
                    let services = services.ok_or_else(|| {
                        typo3_fluid_typo3::unsupported("formvh:form.datePicker without services")
                    })?;
                    let mut renderer = services.page_renderer.borrow_mut();
                    renderer.asset_collector.add_java_script(
                        "t3-form-datepicker",
                        &file,
                        &Array::new(),
                        &Array::new(),
                    );
                }
            }
        }
        if let Some(date) = selected_date(this)? {
            field.attribute("value", format(&date, &date_format))?;
        }
        let id = match additional.at(&["id"]).filter(|id| !id.is_null()) {
            Some(id) => id.clone(),
            None => format!("field{}", typo3_authentication::php::random_hex(32)).into(),
        };
        field.attribute("id", id)?;
        field.set_error_class()?;
        let mut html = self.tag.tag().render();
        let hidden = format!(
            "<input type=\"hidden\" name=\"{}[dateFormat]\" value=\"{}\" />",
            hsc(&name),
            hsc(&date_format)
        );
        html.extend(hidden.into_bytes());
        Ok(Value::String(html))
    }
}

pub(super) struct TimePicker {
    tag: TagBased,
}

impl Default for TimePicker {
    fn default() -> Self {
        Self {
            tag: TagBased::new("select"),
        }
    }
}

impl ViewHelper for TimePicker {
    tag_based!(|_: &Self| class!("ViewHelpers\\Form\\TimePickerViewHelper"));

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_with_errors(arguments)?;
        argument(arguments, "initialDate", "string")?;
        argument(arguments, "timeType", "string")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let field = Field {
            this,
            tag: &self.tag,
        };
        let name = field.name()?;
        register_field_name(this, &name);
        field.attribute("name", format!("{name}[hour]"))?;
        let date = selected_date(this)?;
        field.set_error_class()?;
        let is_hour = this.argument("timeType").as_str() == Some("hour");
        // An hour has a space more in its tag.
        let (count, pattern, space) = if is_hour {
            (24, "H", " ")
        } else {
            (60, "i", "")
        };
        if !is_hour {
            let additional = self.tag.additional_arguments();
            if let Some(id) = additional.at(&["id"]).filter(|id| !id.is_null()) {
                field.attribute("id", format!("{}-minute", value_to_string(id)?))?;
            }
            field.attribute("name", format!("{name}[minute]"))?;
        }
        let selected = date.map(|date| format(&date, pattern));
        let mut options = String::new();
        for number in 0..count {
            let number = format!("{number:02}");
            let is_selected = selected.as_deref() == Some(number.as_str());
            let attribute = if is_selected {
                " selected=\"selected\""
            } else {
                ""
            };
            options += &format!("<option value=\"{number}\"{space}{attribute}>{number}</option>");
        }
        let mut tag = self.tag.tag();
        tag.set_content(Some(options.into_bytes()));
        Ok(Value::String(tag.render()))
    }
}
