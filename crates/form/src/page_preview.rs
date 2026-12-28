//! `Hooks\\FormPagePreviewRenderer`: a content element with a form in the page module.

use std::rc::Rc;

use typo3_backend_utility::php::{htmlspecialchars, sprintf};
use typo3_datahandler::flexform::xml2array;
use typo3_extbase::{ContentPreview, Error, Extbase, Result};
use typo3_fluid_typo3::php::{php_empty, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::Array;

use crate::array::isset;
use crate::manager::is_persistence_error;
use crate::{Forms, class};

pub(crate) const RENDERER: &str = class!("Hooks\\FormPagePreviewRenderer");

fn persistence_identifier(row: &Array) -> Result<Option<String>> {
    let xml = isset(row, "pi_flexform").map(value_to_string).transpose()?;
    let Ok(flex_form) = xml2array(&xml.unwrap_or_default()) else {
        return Ok(None);
    };
    let path = [
        "data",
        "sDEF",
        "lDEF",
        "settings.persistenceIdentifier",
        "vDEF",
    ];
    let identifier = flex_form.at(&path).map(value_to_string).transpose()?;
    Ok(identifier.filter(|identifier| !php_empty(identifier)))
}

pub(crate) fn render(
    extbase: &Rc<Extbase>,
    row: &Array,
    type_label: &str,
) -> Result<ContentPreview> {
    let fluid = extbase.services().fluid();
    let services = fluid.services();
    let language = services.backend_language_service();
    let label = |name: &str, arguments: &[&str]| {
        let key = format!(
            "LLL:EXT:form/Resources/Private/Language/Database.xlf:tt_content.preview.{name}"
        );
        let text = language.sl(&key)?;
        Ok::<_, Error>(sprintf(&text, arguments))
    };
    let mut error = None;
    let form_label = match persistence_identifier(row)? {
        None => label("noPersistenceIdentifier", &[])?,
        Some(identifier) => {
            let forms = Forms::new(extbase, extbase.services().backend_user().ok());
            match forms.persistence().load(&identifier, None, None) {
                Ok(definition) => {
                    let label = isset(&definition, "label").map(value_to_string);
                    label.transpose()?.unwrap_or_default()
                }
                Err(Error::Exception(exception)) => {
                    let class = exception.class.as_ref();
                    if class == class!("Mvc\\Configuration\\Exception\\ParseErrorException") {
                        label("invalidPersistenceIdentifier", &[&identifier])?
                    } else if is_persistence_error(class) {
                        label("inaccessiblePersistenceIdentifier", &[&identifier])?
                    } else if class.starts_with(class!("")) {
                        label("notExistingdPersistenceIdentifier", &[&identifier])?
                    } else {
                        let arguments = [identifier.as_str(), &exception.message];
                        let text = label("invalidFrameworkConfiguration.text", &arguments)?;
                        let title = label("invalidFrameworkConfiguration.title", &[])?;
                        error = Some((title, text.clone()));
                        text
                    }
                }
                Err(error) => return Err(error),
            }
        }
    };
    let html = format!(
        "<strong>{}</strong><br />{}",
        htmlspecialchars(type_label),
        htmlspecialchars(&form_label)
    );
    Ok(ContentPreview { html, error })
}
