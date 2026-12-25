//! The elements of the user settings: `AvatarElement` and `MfaInfoElement`.

use typo3_authentication::mfa::{Properties, Provider};
use typo3_fluid_typo3::icon::IconSize;
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::{Array, Value};

use crate::Error;
use crate::form_engine::render::{NodeResult, form_max_width, nl2br};
use crate::form_engine::{FormData, FormEngine, key_string, unique_id};
use crate::php::htmlspecialchars;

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

    /// `MfaInfoElement`.
    pub(in super::super) fn mfa_info_element(&self, data: &FormData) -> Result<NodeResult, Error> {
        let table = match data.table().as_str() {
            crate::user_settings::TABLE | "be_users" => "be_users",
            "fe_users" => "fe_users",
            _ => return Ok(NodeResult::default()),
        };
        let uid = data.int(&["databaseRow", "uid"]);
        let scope = self.shell.scope;
        let user = crate::mfa::user_record(scope, table, uid)?;
        let mut is_deactivation_allowed =
            crate::mfa::is_deactivation_allowed(scope, table, user.as_ref());
        let properties = user.as_ref().map(Properties::of).unwrap_or_default();
        let value = data.string(&["parameterArray", "itemFormElValue"]);
        let submitted = match crate::shell::json_decode(&value) {
            Some(Value::Array(submitted)) => submitted,
            _ => Array::new(),
        };
        let mut setup = String::new();
        let mut active: Vec<Provider> = submitted
            .iter()
            .filter_map(|(identifier, _)| Provider::from_identifier(&key_string(identifier)))
            .filter(|provider| provider.is_active(&properties))
            .collect();
        let can_deactivate_each = !submitted.is_empty() && is_deactivation_allowed;
        if submitted.is_empty() {
            active = Provider::active(&properties);
            // The module always changes the current user.
            if table == "be_users" && self.user(|current| current.user_id()) == Some(uid) {
                setup = self.mfa_setup_link(!active.is_empty())?;
            }
        }
        is_deactivation_allowed &= !active.is_empty();
        let label = |label: &str| self.sl(label).map(|label| htmlspecialchars(&label));
        let (enabled, disabled) = (
            label(&format!("{CORE}labels.mfa.enabled"))?,
            label(&format!("{CORE}labels.mfa.disabled"))?,
        );
        let status = if active.is_empty() {
            format!(
                "<span class=\"badge badge-danger badge-space-end t3js-mfa-status-label\" data-alternative-label=\"{enabled}\">{disabled}</span>"
            )
        } else {
            format!(
                "<span class=\"badge badge-success badge-space-end t3js-mfa-status-label mb-2\" data-alternative-label=\"{disabled}\">{enabled}</span>"
            )
        };
        let id = unique_id("t3js-form-field-mfa-id-");
        let mut html = vec![
            format!(
                "{status}<div class=\"formengine-field-item t3js-formengine-field-item\" id=\"{id}\">"
            ),
            setup,
            format!(
                "<div class=\"form-control-wrap\" style=\"max-width: {}px\">",
                form_max_width(30)
            ),
            "<div class=\"form-wizards-wrap\">".into(),
            "<div class=\"form-wizards-item-element\">".into(),
            self.mfa_provider_list(&active, &properties, can_deactivate_each)?,
        ];
        if is_deactivation_allowed {
            let text = label(&format!("{CORE}buttons.deactivateMfa"))?;
            html.push("<div class=\"form-wizards-item-bottom\">".into());
            html.push("<button type=\"button\"".into());
            html.push(" class=\"t3js-deactivate-mfa-button btn btn-danger mt-2\"".into());
            html.push(format!(" data-confirmation-title=\"{text}\""));
            for (attribute, key) in [
                ("content", "buttons.deactivateMfa.confirmation.text"),
                ("cancel-text", "labels.cancel"),
                ("deactivate-text", "labels.deactivate"),
            ] {
                let text = label(&format!("{CORE}{key}"))?;
                html.push(format!(" data-confirmation-{attribute}=\"{text}\""));
            }
            html.push(">".into());
            html.push(self.inline_icon("actions-toggle-off")?);
            html.push(text);
            html.push("</button>".into());
            html.push("</div>".into());
        }
        html.extend(["</div>"; 4].map(String::from));
        let mut result = NodeResult {
            html: self.wrap_with_fieldset_and_legend(data, &html.join("\n"))?,
            ..Default::default()
        };
        if is_deactivation_allowed {
            let mut instruction = JavaScriptModuleInstruction::create(
                "@typo3/backend/form-engine/element/mfa-info-element.js",
                None,
            );
            let options: Array = [("userId", Value::from(uid)), ("tableName", table.into())]
                .into_iter()
                .collect();
            instruction.instance(vec![format!("#{id}").into(), options.into()]);
            result.java_script_modules.push(instruction);
        }
        Ok(result)
    }

    fn mfa_setup_link(&self, has_active: bool) -> Result<String, Error> {
        let label = |key: &str| {
            let label = self.sl(&format!("{LABELS}mfa_providers.{key}"));
            label.map(|label| htmlspecialchars(&label))
        };
        let link_title = if has_active {
            "manage_link_title"
        } else {
            "setup_link_title"
        };
        Ok([
            format!(
                "<div class=\"form-description\">{}</div>",
                nl2br(&label("description")?)
            ),
            "<div class=\"form-group\"><div class=\"form-control-wrap t3js-file-controls\">".into(),
            format!(
                "<a href=\"{}\" class=\"btn btn-default\">",
                htmlspecialchars(&self.uri("mfa", &Array::new())?)
            ),
            label(link_title)?,
            "</a>".into(),
            "</div></div>".into(),
        ]
        .join("\n"))
    }

    fn inline_icon(&self, identifier: &str) -> Result<String, Error> {
        self.icon(identifier, IconSize::Small)?
            .render(Some("inline"))
            .map_err(crate::view::fluid_error)
    }

    /// `buildProviderListHtml()`.
    fn mfa_provider_list(
        &self,
        active: &[Provider],
        properties: &Properties,
        can_deactivate: bool,
    ) -> Result<String, Error> {
        if active.is_empty() {
            return Ok(String::new());
        }
        let label = |key: &str| self.sl(&format!("{CORE}{key}"));
        let mut html = vec!["<ul class=\"list-group t3js-mfa-active-providers-list\">".to_owned()];
        for provider in active {
            let identifier = provider.identifier();
            let title = self.sl(&provider.label("title"))?;
            let text = |key: &str| -> Result<String, Error> {
                let label = label(key)?;
                let text = typo3_datahandler::php::sprintf(&label, &[title.as_str().into()]);
                Ok(htmlspecialchars(&text.unwrap_or(label)))
            };
            let (class, state) = if provider.is_locked(properties) {
                ("danger", "locked")
            } else {
                ("success", "active")
            };
            html.extend([
                format!(
                    "<li class=\"list-group-item d-flex align-items-center gap-2\" id=\"provider-{identifier}\">"
                ),
                self.icon_html(provider.icon_identifier())?,
                htmlspecialchars(&title),
                format!(
                    "<span class=\"badge badge-{class}\">{}</span>",
                    htmlspecialchars(&label(&format!("labels.{state}"))?)
                ),
            ]);
            if can_deactivate {
                let question = text("buttons.deactivateMfaProvider")?;
                html.extend([
                    "<button type=\"button\"".to_owned(),
                    " class=\"btn btn-default btn-sm ms-auto t3js-deactivate-provider-button\""
                        .into(),
                    format!(" data-confirmation-title=\"{question}\""),
                    format!(
                        " data-confirmation-content=\"{}\"",
                        text("buttons.deactivateMfaProvider.confirmation.text")?
                    ),
                    format!(
                        " data-confirmation-cancel-text=\"{}\"",
                        htmlspecialchars(&label("labels.cancel")?)
                    ),
                    format!(
                        " data-confirmation-deactivate-text=\"{}\"",
                        htmlspecialchars(&label("labels.deactivate")?)
                    ),
                    format!(" data-provider=\"{identifier}\""),
                    format!(" title=\"{question}\""),
                    ">".into(),
                    self.inline_icon("actions-delete")?,
                    "</button>".into(),
                ]);
            }
            html.push("</li>".into());
        }
        html.push("</ul>".into());
        Ok(html.join("\n"))
    }
}
