//! The form of redirects: `FormDataProvider`, `Form` and `HitCountDisplayCondition`.

use std::rc::Rc;

use typo3_authentication::php::{to_int, to_string};
use typo3_datahandler::php::md5;
use typo3_extbase::form_node::{FieldControl, FormNodeContext, NodeResult, form_max_width};
use typo3_extbase::{Extbase, Extension, Result};
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::php::hsc;
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::demand::{QR_CODE_TYPE, SHORT_URL_TYPE};
use crate::permission::record;
use crate::{TABLE, class, management};

const LABELS: &str = "LLL:EXT:redirects/Resources/Private/Language/locallang.xlf:";

pub(crate) fn register(extension: Extension) -> Extension {
    extension
        .form_data_provider(
            class!("FormDataProvider\\ValuePickerItemDataProvider"),
            suggest_hosts,
        )
        .form_data_provider(
            class!("FormDataProvider\\QrCodeSourceHostDataProvider"),
            |_, data| {
                fix_in_existing(data, QR_CODE_TYPE, "source_host");
                Ok(())
            },
        )
        .form_data_provider(
            class!("FormDataProvider\\ShortUrlDataProvider"),
            |_, data| {
                fix_in_existing(data, SHORT_URL_TYPE, "short_url");
                Ok(())
            },
        )
        .form_node(class!("Form\\Element\\RenderCreationInformation"), creation)
        .form_node(class!("Form\\Element\\QrCodeElement"), qr_code)
        .form_node(class!("Form\\Element\\ShortUrlElement"), short_url)
        .field_control(class!("Form\\FieldControl\\ShortUrlGenerator"), generator)
        .display_condition(
            class!("UserFunctions\\HitCountDisplayCondition->isEnabled"),
            |extbase, _, _| Ok(management::counts_hits(extbase)),
        )
        .evaluation_script(
            class!("Evaluation\\SourceHost"),
            "@typo3/redirects/form-engine-evaluation.js",
            "FormEngineEvaluation",
        )
}

fn text(data: &Array, path: &[&str]) -> String {
    data.at(path).map(to_string).unwrap_or_default()
}

/// A setting that is not `empty()`.
fn setting(config: &Array, name: &str) -> Option<String> {
    let value = config.at(&[name]).filter(|value| value.to_bool());
    value.map(to_string)
}

/// `ValuePickerItemDataProvider`: all hosts are no choice for QR codes and short URLs.
fn suggest_hosts(extbase: &Rc<Extbase>, data: &mut Array) -> Result<()> {
    let field = ["processedTca", "columns", "source_host"];
    if text(data, &["tableName"]) != TABLE || data.at(&field).is_none_or(Value::is_null) {
        return Ok(());
    }
    let mut hosts = crate::hosts::hosts(extbase)?;
    let kind = text(data, &["databaseRow", "redirect_type"]);
    if ![QR_CODE_TYPE, SHORT_URL_TYPE].contains(&kind.as_str()) {
        hosts.insert(0, "*".into());
    }
    let items = [&field[..], &["config", "valuePicker", "items"]].concat();
    let mut suggestions = match data.at(&items) {
        Some(Value::Array(items)) => items.clone(),
        _ => Array::new(),
    };
    for host in hosts {
        let mut item = Array::new();
        item.insert("label", host.as_str());
        item.insert("value", host);
        suggestions.push(item);
    }
    data.set_at(&items, suggestions);
    Ok(())
}

/// The address of an existing QR code or short URL is known to others and cannot be changed.
fn fix_in_existing(data: &mut Array, kind: &str, field: &str) {
    let is_kind = text(data, &["databaseRow", "redirect_type"]) == kind;
    if is_kind && text(data, &["command"]) == "edit" {
        let path = ["processedTca", "columns", field, "config", "readOnly"];
        data.set_at(&path, true);
    }
}

/// `RenderCreationInformation`: who has created an existing redirect, and when.
fn creation(context: &FormNodeContext) -> Result<NodeResult> {
    let mut result = NodeResult::default();
    if text(context.data, &["command"]) != "edit" {
        return Ok(result);
    }
    let row = |name: &str| context.data.at(&["databaseRow", name]);
    let creator = row("createdby").map_or(0, to_int);
    let user = record(context.extbase, "be_users", creator, &["*"], true)?;
    let user = user.unwrap_or_default();
    let avatar = match user.is_empty() {
        true => String::new(),
        false => management::avatar(context.extbase, &user, 32, true)?,
    };
    let (real_name, name) = (text(&user, &["realName"]), text(&user, &["username"]));
    let utility = context.host.utility();
    let shown = if !real_name.is_empty() {
        format!(
            "<strong>{}</strong> <span class=\"text-variant\">({})</span>",
            hsc(&real_name),
            hsc(&name)
        )
    } else if !name.is_empty() {
        format!("<strong>{}</strong>", hsc(&name))
    } else {
        let label = match creator > 0 {
            true => {
                "LLL:EXT:backend/Resources/Private/Language/locallang_show_rechis.xlf:userNotFound"
            }
            false => &format!("{LABELS}not_tracked"),
        };
        format!("<strong><i>{}</i></strong>", hsc(&utility.sl(label)?))
    };
    let label = text(context.data, &["parameterArray", "fieldConf", "label"]);
    let mut html = vec![
        "<span class=\"form-label\">".to_string(),
        hsc(&label),
        "</span>".into(),
        "<div class=\"form-control-wrap\">".into(),
        "<div class=\"form-wizards-wrap\">".into(),
        "<div class=\"form-wizards-item-element\">".into(),
        "<div class=\"formengine-field-item t3js-formengine-field-item\">".into(),
        "<div class=\"d-flex gap-3 mt-1\">".into(),
        avatar,
        "<div class=\"formengine-field-wrapper\">".into(),
        format!("<p class=\"m-0\">{shown}</p>"),
    ];
    let time = row("createdon").and_then(FormNodeContext::timestamp);
    if let Some(time) = time.filter(|time| *time > 0) {
        html.push(format!(
            "{} ",
            hsc(&utility.sl(&format!("{LABELS}created_on"))?)
        ));
        html.push(hsc(&typo3_backend_utility::date::datetime(&utility, time)));
    }
    html.extend(vec!["</div>".to_string(); 6]);
    result.html = html.join("\n");
    Ok(result)
}

/// `QrCodeElement`.
fn qr_code(context: &FormNodeContext) -> Result<NodeResult> {
    let mut result = NodeResult::default();
    if text(context.data, &["command"]) != "edit" {
        return Ok(result);
    }
    let utility = context.host.utility();
    let host = text(context.data, &["databaseRow", "source_host"]);
    let path = text(context.data, &["databaseRow", "source_path"]);
    if [&host, &path]
        .iter()
        .any(|part| matches!(part.as_str(), "" | "0"))
    {
        let message = hsc(&utility.sl("redirects.messages:no_qrcode")?);
        result.html = format!("<div class=\"alert alert-warning\">{message}</div>");
        return Ok(result);
    }
    result.module(JavaScriptModuleInstruction::create(
        "@typo3/backend/element/qrcode-element.js",
        None,
    ));
    let size = ["parameterArray", "fieldConf", "config", "size"];
    let size = context.data.at(&size).filter(|size| !size.is_null());
    let width = form_max_width(size.map_or(30, to_int).clamp(10, 50));
    let title = hsc(&utility.sl("redirects.db:sys_redirect.redirect_type.qr_code")?);
    let address = hsc(&format!("https://{host}{path}"));
    result.html = format!(
        r#"
                <div class="form-control-wrap" style="max-width: {width}px">
                    <span class="form-label">
                        {title}
                    </span>
                    <div class="card mb-0">
                        <div class="card-body">
                            <div class="text-center">
                                <typo3-qrcode class="text-start" content="{address}" size="large" show-download=""></typo3-qrcode>
                            </div>
                        </div>
                    </div>
                </div>
            "#
    );
    Ok(result)
}

/// `ShortUrlElement`: the address of an existing short URL, or its host and path.
fn short_url(context: &FormNodeContext) -> Result<NodeResult> {
    let mut result = NodeResult::default();
    let read_only = ["parameterArray", "fieldConf", "config", "readOnly"];
    let is_read_only = context.data.at(&read_only).is_some_and(Value::to_bool);
    let field = text(context.data, &["fieldName"]);
    let label = context.label(&format!("formengine-{}", md5(field.as_bytes())))?;
    let information = context.field_information(Array::new(), &mut result)?;
    let html = match is_read_only {
        true => {
            result.module(JavaScriptModuleInstruction::create(
                "@typo3/backend/copy-to-clipboard.js",
                None,
            ));
            finished_url(context)?
        }
        false => url_fields(context, &field, &mut result)?,
    };
    result.html = format!(
        "{label}
            <div class=\"formengine-field-item t3js-formengine-field-item\">
                {information}
                {html}
            </div>"
    );
    Ok(result)
}

/// `renderReadOnlyView()`.
fn finished_url(context: &FormNodeContext) -> Result<String> {
    let services = context.extbase.services();
    let is_https = services.http()?.normalized_params;
    let scheme = match is_https.at(&["https"]).is_some_and(Value::to_bool) {
        true => "https",
        false => "http",
    };
    let row = |name: &str| text(context.data, &["databaseRow", name]);
    let address = format!("{scheme}://{}{}", row("source_host"), row("source_path"));
    let address = hsc(&address);
    let title = context
        .host
        .utility()
        .sl("redirects.module_redirect:short_url.copy")?;
    let fluid = services.fluid();
    let icons = &fluid.services().icon_factory;
    let icon = icons.get_icon("actions-clipboard", IconSize::Small, None, None)?;
    Ok(format!(
        r#"<div class="form-control-wrap">
    <div class="form-wizards-wrap">
        <div class="form-wizards-item-element">
            <div class="input-group">
                <span class="input-group-text">{address}</span>
                <typo3-copy-to-clipboard text="{address}" class="btn btn-default" title="{}">
                    {}
                </typo3-copy-to-clipboard>
            </div>
        </div>
    </div>
</div>"#,
        hsc(&title),
        icon.render(None)?
    ))
}

/// `renderEditableView()`.
fn url_fields(context: &FormNodeContext, field: &str, result: &mut NodeResult) -> Result<String> {
    let name = text(context.data, &["parameterArray", "itemFormElName"]);
    let part = |part: &str| {
        let config = context
            .data
            .at(&["processedTca", "columns", part, "config"]);
        let config = match config {
            Some(Value::Array(config)) => config.clone(),
            _ => Array::new(),
        };
        let name = name.replace(&format!("[{field}]"), &format!("[{part}]"));
        (name, text(context.data, &["databaseRow", part]), config)
    };
    let (host_name, host, host_config) = part("source_host");
    let (path_name, path, path_config) = part("source_path");
    let host = host_field(context, &host_name, &host, &host_config)?;
    let path = path_field(context, &path_name, &path, &path_config)?;
    let controls = context.field_control(Array::new(), result)?;
    result.module(JavaScriptModuleInstruction::create(
        "@typo3/backend/element/combobox-element.js",
        None,
    ));
    Ok(format!(
        r#"<div class="form-control-wrap">
    <div class="form-wizards-wrap">
        <div class="form-wizards-item-element">
            <div class="input-group short-url-input-group">
                {host}
                {path}
                {controls}
            </div>
        </div>
    </div>
</div>"#
    ))
}

fn input(attributes: Vec<(String, String)>) -> String {
    let attributes = typo3_backend_utility::php::implode_attributes(&attributes);
    format!("<input {attributes} />")
}

/// What both fields have.
fn attributes(name: &str, value: &str, classes: &str) -> Vec<(String, String)> {
    [
        ("type", "text"),
        ("name", name),
        ("value", value),
        ("class", classes),
        ("data-formengine-input-name", name),
    ]
    .map(|(name, value)| (name.to_string(), value.to_string()))
    .into()
}

fn evaluations(name: &str, config: &Array) -> Option<(String, String)> {
    let mut parameters = Array::new();
    parameters.insert("field", name);
    parameters.insert("evalList", setting(config, "eval")?);
    let json = typo3_php::format::json_encode(&parameters.into(), 0).unwrap_or_default();
    let json = String::from_utf8_lossy(&json).into_owned();
    Some(("data-formengine-input-params".into(), json))
}

const REQUIRED: &str = r#"[{"type":"required"}]"#;

/// `renderSourceHostField()`.
fn host_field(
    context: &FormNodeContext,
    name: &str,
    value: &str,
    config: &Array,
) -> Result<String> {
    let mut attributes = attributes(name, value, "form-control");
    if setting(config, "required").is_some() {
        attributes.push(("required".into(), "required".into()));
        attributes.push(("data-formengine-validation-rules".into(), REQUIRED.into()));
    }
    attributes.extend(evaluations(name, config));
    let mut html = format!("<typo3-backend-combobox>{}", input(attributes));
    let utility = context.host.utility();
    if let Some(Value::Array(items)) = config.at(&["valuePicker", "items"]) {
        for item in items.values() {
            let Value::Array(item) = item else {
                continue;
            };
            let value = text(item, &["value"]);
            let label = item
                .get(&Key::from("label"))
                .filter(|label| !label.is_null());
            let label = utility.sl(&label.map_or(value.clone(), to_string))?;
            html.push_str(&format!(
                "<typo3-backend-combobox-choice value=\"{}\">{}</typo3-backend-combobox-choice>",
                hsc(&value),
                hsc(&label)
            ));
        }
    }
    html.push_str("</typo3-backend-combobox>");
    Ok(html)
}

/// `renderSourcePathField()`.
fn path_field(
    context: &FormNodeContext,
    name: &str,
    value: &str,
    config: &Array,
) -> Result<String> {
    let classes = "form-control form-control-clearable t3js-clearable";
    let mut attributes = attributes(name, value, classes);
    let mut set = |name: &str, value: String| attributes.push((name.into(), value));
    for (setting_name, attribute) in [("size", "size"), ("max", "maxlength")] {
        if let Some(value) = setting(config, setting_name) {
            set(attribute, value);
        }
    }
    let is_required = setting(config, "required").is_some();
    if is_required {
        set("required", "required".into());
    }
    if let Some(placeholder) = setting(config, "placeholder") {
        let placeholder = context.host.utility().sl(&placeholder)?;
        if !placeholder.is_empty() {
            set("placeholder", placeholder);
        }
    }
    attributes.extend(evaluations(name, config));
    if is_required {
        attributes.push(("data-formengine-validation-rules".into(), REQUIRED.into()));
    }
    Ok(input(attributes))
}

/// `ShortUrlGenerator`: the button that asks for a path nobody uses.
fn generator(context: &FormNodeContext) -> Result<Option<FieldControl>> {
    let id = context.form.unique_id("t3js-formengine-fieldcontrol-");
    let title = context
        .data
        .at(&["renderData", "fieldControlOptions", "title"]);
    let title = title.filter(|title| !title.is_null()).map(to_string);
    let mut module =
        JavaScriptModuleInstruction::create("@typo3/redirects/short-url-generator.js", None);
    module.instance(vec![Value::from(id.as_str())]);
    Ok(Some(FieldControl {
        icon_identifier: "actions-dice".into(),
        title: title.unwrap_or_else(|| {
            "LLL:EXT:redirects/Resources/Private/Language/Modules/short_urls.xlf:generate_short_url"
                .into()
        }),
        link_attributes: vec![
            ("id".into(), id),
            (
                "data-item-name".into(),
                text(context.data, &["parameterArray", "itemFormElName"]),
            ),
        ],
        java_script_modules: vec![module],
    }))
}
