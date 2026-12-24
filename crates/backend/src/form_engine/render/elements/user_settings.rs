//! The elements of the user settings: `AvatarElement` and `MfaInfoElement`.

use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::form_engine::data::has_active_mfa_provider;
use crate::form_engine::render::{NodeResult, form_max_width, nl2br};
use crate::form_engine::{FormData, FormEngine, unique_id};
use crate::php::{htmlspecialchars, to_int};

const LABELS: &str = "LLL:EXT:backend/Resources/Private/Language/user_profile.xlf:";
const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

impl FormEngine<'_, '_, '_> {
    /// `AvatarElement`.
    pub(in super::super) fn avatar_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let field = htmlspecialchars(&data.string(&["fieldName"]));
        let image = typo3_fluid_typo3::view_helpers::backend::avatar_image(
            &self.shell.scope.instance.connection,
            &self.fal()?.fal,
            data.int(&["databaseRow", "uid"]),
            32,
        )
        .map_err(crate::view::fluid_error)?;
        let mut html = String::new();
        if let Some((url, width, height)) = &image {
            html.push_str(&format!(
                "<span id=\"image_{field}\"><span class=\"avatar avatar-size-medium mb-2\"><span class=\"avatar-image\"><img alt=\"\" src=\"{}\" width=\"{width}\" height=\"{height}\" alt=\"\" /></span></span> </span>",
                htmlspecialchars(url)
            ));
        }
        html.push_str(&format!(
            "<input id=\"field_{field}\" type=\"hidden\" name=\"{}\" value=\"{}\" data-setup-avatar-field=\"{field}\" />",
            htmlspecialchars(&data.string(&["parameterArray", "itemFormElName"])),
            data.int(&["databaseRow", "avatar"]),
        ));
        let graphics = &self.shell.scope.backend.configuration.graphics;
        let extensions = crate::php::path(graphics, &["imagefile_ext"])
            .map(crate::php::to_string)
            .unwrap_or_default();
        let parameters: Array = [
            ("mode", "file".to_string()),
            ("allowedTypes", extensions),
            (
                "irreObjectId",
                format!("-0-be_users-avatar-{}", data.string(&["fieldName"])),
            ),
        ]
        .into_iter()
        .map(|(name, value)| (name, Value::from(value)))
        .collect();
        let open = htmlspecialchars(&self.sl(&format!("{LABELS}avatar.open_file_browser"))?);
        html.push_str(&format!(
            "<div class=\"form-group\"><div class=\"form-group\"><div class=\"form-control-wrap\"><button type=\"button\" id=\"add_button_{field}\" class=\"btn btn-default\" title=\"{open}\" data-setup-avatar-url=\"{}\">{}{open}</button>",
            htmlspecialchars(&self.uri("wizard_element_browser", &parameters)?),
            self.icon_html("actions-insert-record")?,
        ));
        if image.is_some() {
            let clear = htmlspecialchars(&self.sl(&format!("{LABELS}avatar.clear"))?);
            html.push_str(&format!(
                " <button type=\"button\" id=\"clear_button_{field}\" class=\"btn btn-default\" title=\"{clear}\" >{}{clear}</button>",
                self.icon_html("actions-delete")?,
            ));
        }
        html.push_str("</div></div></div>");
        Ok(NodeResult {
            html,
            ..Default::default()
        })
    }

    /// `MfaInfoElement` of backend users without active providers: with one the login is not
    /// supported yet.
    pub(in super::super) fn mfa_info_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let (is_active, is_own_record) = match data.table().as_str() {
            crate::user_settings::TABLE => {
                let user = self.user(|user| user.user.clone().unwrap_or_default());
                (has_active_mfa_provider(&user), true)
            }
            "be_users" => {
                let record = data.array(&["databaseRow"]);
                let uid = record.get(&Key::from("uid")).map(to_int);
                let is_own_record = self.user(|user| user.user_id()) == uid;
                (has_active_mfa_provider(&record), is_own_record)
            }
            _ => {
                return Err(Error::unsupported(
                    "multi-factor authentication of website users",
                ));
            }
        };
        if is_active {
            return Err(Error::unsupported("active multi-factor authentication"));
        }
        let label = |label: &str| self.sl(label).map(|label| htmlspecialchars(&label));
        let status = format!(
            "<span class=\"badge badge-danger badge-space-end t3js-mfa-status-label\" data-alternative-label=\"{}\">{}</span>",
            label(&format!("{CORE}labels.mfa.enabled"))?,
            label(&format!("{CORE}labels.mfa.disabled"))?,
        );
        let id = unique_id("t3js-form-field-mfa-id-");
        let has_form_value =
            crate::shell::json_decode(&data.string(&["parameterArray", "itemFormElValue"]))
                .is_some_and(|value| value.to_bool());
        let setup = [
            format!(
                "<div class=\"form-description\">{}</div>",
                nl2br(&label(&format!("{LABELS}mfa_providers.description"))?)
            ),
            "<div class=\"form-group\"><div class=\"form-control-wrap t3js-file-controls\">".into(),
            format!(
                "<a href=\"{}\" class=\"btn btn-default\">",
                htmlspecialchars(&self.uri("mfa", &Array::new())?)
            ),
            label(&format!("{LABELS}mfa_providers.setup_link_title"))?,
            "</a>".into(),
            "</div></div>".into(),
        ]
        .join("\n");
        let html = [
            format!(
                "{status}<div class=\"formengine-field-item t3js-formengine-field-item\" id=\"{id}\">"
            ),
            if is_own_record && !has_form_value {
                setup
            } else {
                String::new()
            },
            format!(
                "<div class=\"form-control-wrap\" style=\"max-width: {}px\">",
                form_max_width(30)
            ),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            String::new(),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
            "</div>".into(),
        ]
        .join("\n");
        Ok(NodeResult {
            html: self.wrap_with_fieldset_and_legend(data, &html)?,
            ..Default::default()
        })
    }
}
