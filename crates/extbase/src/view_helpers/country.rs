//! `f:form.countrySelect`.

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, TagBased, ViewHelper};
use typo3_fluid_typo3::php::{hsc, value_to_string};
use typo3_fluid_typo3::view_helpers::translate;
use typo3_php::{Array, Value};

use super::field::{Field, field_with_errors, register_field_name};
use super::{ExtbaseView, Result, argument, argument_default, optional, tag_based};
use crate::domain::Country;

pub struct CountrySelect {
    tag: TagBased,
}

impl Default for CountrySelect {
    fn default() -> Self {
        Self {
            tag: TagBased::new("select"),
        }
    }
}

/// A list of country codes.
fn codes(this: &Invocation, name: &str) -> Result<Vec<String>> {
    match this.argument(name) {
        Value::Array(codes) => codes.values().map(value_to_string).collect(),
        _ => Ok(Vec::new()),
    }
}

/// `CountryProvider::getFiltered()`.
fn countries(this: &Invocation) -> Result<Vec<Country>> {
    let upper = |name| -> Result<Vec<String>> {
        let codes = codes(this, name)?;
        Ok(codes.iter().map(|code| code.to_ascii_uppercase()).collect())
    };
    let (only, excluded) = (upper("onlyCountries")?, upper("excludeCountries")?);
    let is_possible = |country: &Country| {
        ![country.alpha2_iso_code(), country.alpha3_iso_code()]
            .iter()
            .any(|code| excluded.iter().any(|excluded| excluded == code))
    };
    if only.is_empty() {
        return Ok(Country::all().filter(is_possible).collect());
    }
    let mut countries: Vec<Country> = Vec::new();
    for country in only.iter().filter_map(|code| Country::by_iso_code(code)) {
        let is_known = countries
            .iter()
            .any(|known| known.alpha2_iso_code() == country.alpha2_iso_code());
        if !is_known && is_possible(&country) {
            countries.push(country);
        }
    }
    Ok(countries)
}

fn label_of(this: &Invocation, country: &Country) -> Result<String> {
    if optional(this, "alternativeLanguage")?.is_some_and(|language| !language.is_empty()) {
        return Err(typo3_fluid_typo3::unsupported(
            "alternativeLanguage of f:form.countrySelect",
        ));
    }
    let view = ExtbaseView::for_form(this)?;
    let translate = |label: &str| -> Result<String> {
        let services = view.extbase.services();
        let label = translate(
            services.fluid().services(),
            Some(&services.request()),
            label,
            "",
            "",
            None,
        )?;
        Ok(label.unwrap_or_default())
    };
    let field = optional(this, "optionLabelField")?.unwrap_or_default();
    Ok(match field.as_str() {
        "localizedName" => translate(&country.localized_name_label())?,
        "name" => country.name().to_owned(),
        "officialName" => country.official_name().unwrap_or_default().to_owned(),
        "localizedOfficialName" => {
            let name = translate(&country.localized_official_name_label())?;
            match name.as_str() {
                "" => translate(&country.localized_name_label())?,
                _ => name,
            }
        }
        _ => {
            return Err(Exception::new(
                "TYPO3\\CMS\\Extbase\\Mvc\\Exception\\InvalidArgumentValueException",
                "Argument \"optionLabelField\" of <f:form.countrySelect> must either be set to \"localizedName\", \"name\", \"officialName\", or \"localizedOfficialName\".",
                1674076708,
            ));
        }
    })
}

/// `createOptions()`: codes and labels. Labels are sorted by their bytes, as the original does with
/// PHP 8.6 and before that where the locale of the site is not installed.
fn options(this: &Invocation, prioritized: &[String]) -> Result<Vec<(&'static str, String)>> {
    let mut options = Vec::new();
    for country in countries(this)? {
        options.push((country.alpha2_iso_code(), label_of(this, &country)?));
    }
    if this.argument("sortByOptionLabel").to_bool() {
        options.sort_by(|a, b| a.1.cmp(&b.1));
    } else {
        options.sort_by_key(|(code, _)| *code);
    }
    let mut first = Vec::new();
    for code in prioritized {
        if let Some(position) = options.iter().position(|(known, _)| known == code) {
            first.push(options.remove(position));
        }
    }
    first.extend(options);
    Ok(first)
}

fn option_tag(value: &str, label: &str, is_selected: bool, prioritized: &[String]) -> String {
    let mut tag = format!("<option value=\"{}\"", hsc(value));
    if is_selected {
        tag += " selected=\"selected\"";
    }
    if prioritized.iter().any(|code| code == value) {
        tag += " data-prioritized=\"1\"";
    }
    format!("{tag}>{}</option>", hsc(label))
}

impl ViewHelper for CountrySelect {
    tag_based!("TYPO3\\CMS\\Fluid\\ViewHelpers\\Form\\CountrySelectViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        field_with_errors(arguments)?;
        for name in ["excludeCountries", "onlyCountries", "prioritizedCountries"] {
            argument_default(arguments, name, "array", Array::new())?;
        }
        argument_default(arguments, "optionLabelField", "string", "localizedName")?;
        for name in ["sortByOptionLabel", "multiple", "required"] {
            argument_default(arguments, name, "boolean", false)?;
        }
        for name in [
            "prependOptionLabel",
            "prependOptionValue",
            "alternativeLanguage",
        ] {
            argument(arguments, name, "string")?;
        }
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let field = Field {
            this,
            tag: &self.tag,
        };
        if this.argument("required").to_bool() {
            field.attribute("required", "required")?;
        }
        let mut name = field.name()?;
        if this.argument("multiple").to_bool() {
            field.attribute("multiple", "multiple")?;
            name += "[]";
        }
        field.add_additional_identity_properties()?;
        field.set_error_class()?;
        register_field_name(this, &name);
        field.attribute("name", name)?;

        let prioritized = codes(this, "prioritizedCountries")?;
        let options = options(this, &prioritized)?;
        let selected = match field.raw_value(true)? {
            Value::Object(object) if object.instance_of(crate::domain::COUNTRY) => {
                object.call_method("getAlpha2IsoCode", Vec::new())?
            }
            _ => field.value(true)?,
        };
        let mut content = String::new();
        if this.has_argument("prependOptionLabel") {
            let value = optional(this, "prependOptionValue")?.unwrap_or_default();
            let label = optional(this, "prependOptionLabel")?.unwrap_or_default();
            content += &option_tag(&value, &label, false, &prioritized);
            content += "\n";
        }
        for (code, label) in &options {
            let is_selected = selected.as_str() == Some(*code);
            content += &option_tag(code, label, is_selected, &prioritized);
        }
        let mut tag = self.tag.tag();
        tag.force_closing_tag(true);
        tag.set_content(Some(content.into_bytes()));
        Ok(Value::String(tag.render()))
    }
}
