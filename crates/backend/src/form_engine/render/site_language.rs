//! `SiteLanguageContainer`: the languages of a site with the selectors for new rows.

use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::{NodeResult, implode_attributes, json, module, validation_data};
use crate::Error;
use crate::form_engine::inline::{dom_object_id_prefix, form_prefix, structure_level};
use crate::form_engine::{FormData, FormEngine, array_of, list, string_of};
use crate::php::{to_int, to_string};

const FOREIGN_TABLE: &str = "site_language";
const FOREIGN_FIELD: &str = "languageId";

impl FormEngine<'_, '_, '_> {
    pub(super) fn site_language_container(&self, data: &FormData) -> Result<NodeResult, Error> {
        let row = data.array(&["databaseRow"]);
        let row_uid = row.get(&Key::from("uid")).cloned().unwrap_or(Value::Null);
        let mut config = data.array(&["parameterArray", "fieldConf", "config"]);
        let mut level = Array::new();
        level.insert("table", data.table());
        level.insert("uid", row_uid.clone());
        level.insert("field", data.string(&["fieldName"]));
        level.insert("config", config.clone());
        let mut structure = data.array(&["inlineStructure"]);
        let mut stable = array_of(&structure, "stable");
        stable.push(level);
        structure.insert("stable", stable);
        config.insert(
            "originalReturnUrl",
            data.at(&["returnUrl"]).cloned().unwrap_or(Value::Null),
        );

        let form_name = form_prefix(&structure);
        let object_id = dom_object_id_prefix(&structure, &data.string(&["inlineFirstPid"]));
        let object_group = format!("{object_id}-{FOREIGN_TABLE}");
        let top = structure_level(&structure, 0).unwrap_or_default();
        let value =
            |array: &Array, key: &str| array.get(&Key::from(key)).cloned().unwrap_or(Value::Null);
        let (min, max) = (value(&config, "minitems"), value(&config, "maxitems"));

        let mut inline_data = data.array(&["inlineData"]);
        inline_data.set_at(&["config", &object_id, "table"], FOREIGN_TABLE);
        let config_json = json(&Value::Array(config.clone()));
        let hmac = self.shell.scope.backend.hash.hmac(
            &config_json,
            "InlineContext",
            typo3_authentication::security::HashAlgo::Sha1,
        );
        let mut group = Array::new();
        group.insert("min", min.clone());
        group.insert("max", max.clone());
        group.insert("sortable", false);
        group.set_at(&["top", "table"], value(&top, "table"));
        group.set_at(&["top", "uid"], value(&top, "uid"));
        group.set_at(&["context", "config"], config_json);
        group.set_at(&["context", "hmac"], hmac);
        inline_data.set_at(&["config", &object_group], group);
        inline_data.set_at(&["nested", &object_id], data.array(&["tabAndInlineStack"]));

        let children: Vec<Array> = data
            .array(&["parameterArray", "fieldConf", "children"])
            .values()
            .filter_map(|child| match child {
                Value::Array(child) => Some(child.clone()),
                _ => None,
            })
            .collect();
        let child_uid = |child: &Array| {
            child
                .at(&["databaseRow", "uid"])
                .filter(|uid| !uid.is_null())
                .map(to_string)
        };
        let mut used = Array::new();
        let mut used_ids = Vec::new();
        for child in &children {
            let id = child
                .at(&["databaseRow", FOREIGN_FIELD, "0"])
                .map_or(0, to_int);
            if let Some(uid) = child_uid(child) {
                used.insert(uid.as_str(), id.to_string());
                used_ids.push(id);
            }
        }
        let mut possible = Array::new();
        let mut selector_options = Array::new();
        for record in array_of(&config, "uniquePossibleRecords").values() {
            let Value::Array(record) = record else {
                continue;
            };
            let id = value(record, "value");
            possible.insert(to_string(&id).as_str(), value(record, "label"));
            // the placeholder of new languages and those of the site are not offered
            if !matches!(&id, Value::Int(id) if *id == i64::MAX || used_ids.contains(id)) {
                let mut option = Array::new();
                option.insert("value", to_string(&id));
                option.insert("label", string_of(record, "label"));
                selector_options.push(option);
            }
        }
        let mut unique = Array::new();
        unique.insert("max", max.clone());
        unique.insert("used", used);
        unique.insert("table", FOREIGN_TABLE);
        unique.insert("elTable", FOREIGN_TABLE);
        unique.insert("field", FOREIGN_FIELD);
        unique.insert("possible", possible);
        inline_data.set_at(&["unique", &object_group], unique);

        let mut result = NodeResult {
            inline_data: inline_data.clone(),
            ..Default::default()
        };
        let information =
            self.container_expansion_with_defaults(data, "fieldInformation", Array::new())?;
        let information_html = information.html.clone();
        result.merge(information, false);
        let mut records = Vec::new();
        let mut uids = Vec::new();
        for child in children {
            uids.extend(child_uid(&child));
            let mut options = FormData {
                data: child,
                site: data.site.clone(),
            };
            options.set(&["inlineParentUid"], row_uid.clone());
            options.set(&["inlineFirstPid"], value(&data.data, "inlineFirstPid"));
            options.set(&["inlineParentConfig"], config.clone());
            options.set(&["inlineData"], inline_data.clone());
            options.set(&["inlineStructure"], structure.clone());
            options.set(
                &["inlineExpandCollapseStateArray"],
                value(&data.data, "inlineExpandCollapseStateArray"),
            );
            options.set(&["renderType"], "inlineRecordContainer");
            let child = self.render(&options)?;
            records.push(child.html.clone());
            result.merge(child, false);
        }

        let attributes = [
            ("id", object_id.clone()),
            ("data-type", "language".into()),
            ("data-object-group", object_group.clone()),
            ("data-form-field", form_name.clone()),
            (
                "data-expand-single",
                config
                    .at(&["appearance", "expandSingle"])
                    .is_some_and(Value::to_bool)
                    .to_string(),
            ),
            ("data-sortable", "false".into()),
            ("data-min", to_int(&min).to_string()),
            ("data-max", to_int(&max).to_string()),
        ]
        .map(|(name, value)| (name.to_string(), value));
        let mut validation = Array::new();
        validation.insert("type", "inline");
        validation.insert("minitems", min);
        validation.insert("maxitems", max);
        let mut variables = Array::new();
        variables.insert("nameObject", object_id.as_str());
        variables.insert("nameForm", form_name);
        variables.insert("webComponentAttributes", implode_attributes(&attributes));
        variables.insert("fieldInformation", information_html);
        variables.set_at(
            &["selectorConfiguration", "identifier"],
            format!("{object_group}_selector"),
        );
        variables.set_at(&["selectorConfiguration", "options"], selector_options);
        let label = data.string(&["parameterArray", "fieldConf", "label"]);
        variables.insert(
            "inlineRecords",
            [
                ("identifier", format!("{object_id}_records")),
                ("title", label.trim().to_string()),
                ("records", records.join("\n")),
            ]
            .into_iter()
            .map(|(name, value)| (name, Value::from(value)))
            .collect::<Array>(),
        );
        variables.insert("childRecordUids", uids.join(","));
        variables.insert("validationRules", validation_data(&validation, 0));
        variables.set_at(
            &["presetOptions", "identifier"],
            format!("{object_id}_preset"),
        );
        variables.set_at(
            &["presetOptions", "options"],
            list(crate::site_language_presets::options().values().cloned()),
        );
        let html = self.render_template("Form/SiteLanguageContainer", variables)?;
        result.html = self.wrap_container_with_fieldset_and_legend(data, &html)?;
        result.module(module(
            "@typo3/backend/form-engine/container/inline-control-container.js",
        ));
        Ok(result)
    }
}
