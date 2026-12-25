//! `UserSysFileStorageIsPublicElement`: a storage that cannot be public shows it.

use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_php::{Array, Key, Value};
use typo3_resource::storage_repository;

use crate::Error;
use crate::fal::fal_error;
use crate::form_engine::render::{NodeResult, field_change_func};
use crate::form_engine::{FormData, FormEngine, unique_id};
use crate::php::htmlspecialchars;

const LABELS: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

impl FormEngine<'_, '_, '_> {
    pub(in crate::form_engine::render) fn storage_is_public_element(
        &self,
        data: &FormData,
    ) -> Result<NodeResult, Error> {
        let mut is_public = data
            .at(&["parameterArray", "fieldConf", "config", "default"])
            .is_some_and(Value::to_bool);
        if data.string(&["command"]) == "edit" {
            let fal = crate::fal::fal(self.shell)?;
            let uid = data.int(&["databaseRow", "uid"]);
            match storage_repository::find_by_uid(&fal.fal, uid) {
                Ok(Some(storage)) => {
                    let record = storage.storage_record();
                    let is_wanted = record
                        .get(&Key::from("is_public"))
                        .is_some_and(Value::to_bool);
                    is_public = storage.is_public() && is_wanted;
                    if is_wanted && !storage.is_public() {
                        let name = "storage_is_no_public";
                        self.enqueue_storage_message(
                            &format!("warning.header.{name}"),
                            &format!("warning.message.{name}"),
                            Severity::Warning,
                        )?;
                    }
                }
                Err(error) if error.is(typo3_resource::class::INVALID_PATH) => {
                    let name = "filestorage.invalidpathexception";
                    self.enqueue_storage_message(
                        &format!("{name}.title"),
                        &format!("{name}.message"),
                        Severity::Error,
                    )?;
                }
                Ok(None) => return Err(Error::engine("the storage does not exist")),
                Err(error) => return Err(fal_error(error)),
            }
        }
        let value = if is_public { "1" } else { "0" };
        let mut result = NodeResult::default();
        let information = self.element_information(data, Array::new(), &mut result)?;
        let name = data.string(&["parameterArray", "itemFormElName"]);
        let changes = field_change_func(data);
        let parameters = self.check_box_params(&name, is_public.into(), 0, 1, &changes, false);
        let id = htmlspecialchars(&unique_id("formengine-fal-is-public-"));
        let name = htmlspecialchars(&name);
        let html = [
            "<div class=\"formengine-field-item t3js-formengine-field-item\">".to_string(),
            information,
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            "<div class=\"form-check form-switch\">".into(),
            "<input type=\"checkbox\"".into(),
            " class=\"form-check-input\"".into(),
            " value=\"1\"".into(),
            format!(" data-formengine-input-name=\"{name}\""),
            format!(" id=\"{id}\""),
            parameters,
            if is_public {
                " checked=\"checked\""
            } else {
                ""
            }
            .into(),
            "/>".into(),
            format!("<label class=\"form-check-label\" for=\"{id}\">"),
            self.debug_label("", &Value::from(value)),
            "</label>".into(),
            "<input type=\"hidden\"".into(),
            format!(" name=\"{name}\""),
            format!(" value=\"{value}\""),
            " />".into(),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
        ];
        result.html = self.wrap_with_fieldset_and_legend(data, &html.join("\n"))?;
        Ok(result)
    }

    fn enqueue_storage_message(
        &self,
        title: &str,
        message: &str,
        severity: Severity,
    ) -> Result<(), Error> {
        let message = FlashMessage {
            message: self.sl(&format!("{LABELS}{message}"))?,
            title: self.sl(&format!("{LABELS}{title}"))?,
            severity,
            store_in_session: false,
        };
        self.shell
            .flash_messages
            .enqueue("core.template.flashMessages", message);
        Ok(())
    }
}
