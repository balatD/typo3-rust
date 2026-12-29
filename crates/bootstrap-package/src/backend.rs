//! What the forms of the backend need: the icons to choose from and the title of an entry of a timeline.

use std::rc::Rc;

use typo3_core::path::get_file_abs_file_name;
use typo3_database::Value as DatabaseValue;
use typo3_extbase::form_node::{FormNodeContext, NodeResult};
use typo3_extbase::{Extbase, Extension, ItemsField, Result};
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::class;
use crate::icon::{SETS, inline_svg};

const NONE: &str = "LLL:EXT:bootstrap_package/Resources/Private/Language/Backend.xlf:option.none";
const NAMES: [&str; 2] = ["Glyphicons", "Ionicons"];
const TIMELINE: &str = "tx_bootstrappackage_timeline_item";

pub fn register(extension: Extension) -> Extension {
    extension
        .items_processor(class!("Service\\IconService->getIconSetItems"), icon_sets)
        .items_processor(class!("Service\\IconService->getIconItems"), icons)
        .form_node(class!("Form\\FieldWizard\\IconWizard"), icon_wizard)
        .record_label(class!("Userfuncs\\Tca->timelineItemLabel"), timeline_label)
}

fn icon_sets(_: &Rc<Extbase>, _: &ItemsField<'_>, _: Array) -> Result<Array> {
    let sets = NAMES.into_iter().zip(SETS);
    let items = std::iter::once((NONE, "")).chain(sets);
    let items = items.map(|(label, value)| [Value::from(label), Value::from(value)]);
    Ok(items.map(Array::from_iter).collect())
}

/// The icon set the record has in the field that `itemsProcConfig` names.
fn icon_set(config: &Array, row: &Array) -> Option<&'static str> {
    let field = config.at(&["itemsProcConfig", "iconSetField"]);
    let field = field.and_then(|field| value_to_string(field).ok());
    let field = field.unwrap_or_else(|| "icon_set".into());
    let chosen = value_to_string(row.at(&[field.as_str(), "0"])?).ok()?;
    SETS.into_iter().find(|set| *set == chosen)
}

fn icons(extbase: &Rc<Extbase>, field: &ItemsField<'_>, _: Array) -> Result<Array> {
    let none = "EXT:bootstrap_package/Resources/Public/Images/Icons/none.svg";
    let none = [Value::from(NONE), Value::Int(0), Value::from(none)];
    let mut items: Array = [none.into_iter().collect::<Array>()].into_iter().collect();
    let Some(set) = icon_set(field.config, field.row) else {
        return Ok(items);
    };
    let fluid = extbase.services().fluid();
    let services = fluid.services();
    let directory = get_file_abs_file_name(&services.environment, &services.packages, set);
    let directory = services.environment.real_path(&directory);
    let files = std::fs::read_dir(directory).into_iter().flatten().flatten();
    let files = files.filter(|file| file.path().is_file());
    let mut files: Vec<String> = files
        .filter_map(|file| file.file_name().into_string().ok())
        .collect();
    files.sort();
    for file in files {
        let Some((name, extension)) = file.rsplit_once('.') else {
            continue;
        };
        if extension.eq_ignore_ascii_case("svg") {
            let identifier = format!("{set}{file}");
            let item = [name, &identifier, &identifier];
            items.push(item.into_iter().map(Value::from).collect::<Array>());
        }
    }
    Ok(items)
}

/// `IconWizard`: the icons below the list to click on.
fn icon_wizard(context: &FormNodeContext) -> Result<NodeResult> {
    let config = context
        .data
        .array_at(&["parameterArray", "fieldConf", "config"]);
    let config = config.cloned().unwrap_or_default();
    let row = context.data.array_at(&["databaseRow"]);
    let row = row.cloned().unwrap_or_default();
    let field = context.data.at(&["fieldName"]).map(value_to_string);
    let field = field.transpose()?.unwrap_or_default();
    let chosen = row.at(&[field.as_str(), "0"]).map(value_to_string);
    let chosen = chosen.transpose()?;
    let set = icon_set(&config, &row);
    let files = context.extbase.services().files()?;
    let mut html = Vec::new();
    let mut index = 0;
    for item in config
        .array_at(&["items"])
        .into_iter()
        .flat_map(Array::values)
    {
        let Value::Array(item) = item else {
            continue;
        };
        let text = |name: &str| match item.get(&Key::from(name)) {
            Some(text) => value_to_string(text),
            None => Ok(String::new()),
        };
        let (label, value, icon) = (text("label")?, text("value")?, text("icon")?);
        if value == "--div--" {
            continue;
        }
        let icon = if set.is_some_and(|set| value.starts_with(set)) {
            inline_svg(&*files, &value, &Value::Null, Some(32), Some(32), "")?
        } else if icon.trim().is_empty() {
            String::new()
        } else {
            context.form.icon_html(&icon, &label)?
        };
        if !icon.is_empty() {
            let active = match chosen.as_deref() == Some(&value) {
                true => " active",
                false => "",
            };
            let title = hsc_once(&label);
            html.push("<div class=\"form-wizard-icon-list-item\">".to_string());
            html.push(format!(
                "<a class=\"{active}\" href=\"#\" title=\"{title}\" data-select-index=\"{index}\">"
            ));
            html.extend([icon, "</a>".into(), "</div>".into()]);
        }
        index += 1;
    }
    let mut result = NodeResult::default();
    if !html.is_empty() {
        let list = "<div class=\"t3js-forms-select-single-icons form-wizard-icon-list\">";
        result.html = format!("{list}\n{}\n</div>", html.join("\n"));
    }
    Ok(result)
}

/// `htmlspecialchars($text, ENT_COMPAT, 'UTF-8', false)`
fn hsc_once(text: &str) -> String {
    let compat = typo3_php::string::ENT_COMPAT;
    let text = typo3_fluid_typo3::php::htmlspecialchars(text.as_bytes(), compat, false);
    String::from_utf8_lossy(&text).into_owned()
}

fn timeline_label(extbase: &Rc<Extbase>, table: &str, row: &Array) -> Result<String> {
    let uid = row.at(&["uid"]).filter(|uid| !uid.is_null());
    let Some(uid) = uid.filter(|_| table == TIMELINE) else {
        return Ok(String::new());
    };
    let connection = extbase.services().connection();
    let name = |name: &str| connection.quote_identifier(name);
    let sql = format!(
        "SELECT {}, {} FROM {} WHERE {} = :uid AND {} = 0",
        name("date"),
        name("header"),
        name(TIMELINE),
        name("uid"),
        name("deleted"),
    );
    let uid = DatabaseValue::Int(typo3_fluid_typo3::php::to_int(uid));
    let rows = connection.fetch_all(&sql, &[(":uid".into(), uid)])?;
    let text = |name: &str| {
        rows.first()
            .map_or(String::new(), |row| row[name].as_string())
    };
    Ok(format!("{} - {}", text("date"), text("header")))
}
