//! Replays forms with nodes of an extension, recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/FormNodesOracleTest.php`, with the same
//! nodes in Rust.

mod common;
#[path = "common/module_requests.rs"]
mod module_requests;
#[path = "../../extbase/tests/uploads/mod.rs"]
mod uploads;

use serde_json::Value as Json;
use typo3_extbase::form_node::{FormNodeContext, NodeResult, form_max_width};
use typo3_extbase::{Extension, Result};
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

fn text(array: &Array, path: &[&str]) -> String {
    let value = array
        .at(path)
        .and_then(|value| typo3_fluid_typo3::php::value_to_string(value).ok());
    value.unwrap_or_default()
}

fn escape(text: &str) -> String {
    typo3_backend_utility::php::htmlspecialchars(text)
}

fn array<const N: usize>(entries: [(&str, Value); N]) -> Array {
    entries.into_iter().collect()
}

/// `SummaryElement`.
fn summary(context: &FormNodeContext) -> Result<NodeResult> {
    let mut result = NodeResult::default();
    let wizards = array([(
        "localizationStateSelector",
        array([("renderType", "localizationStateSelector".into())]).into(),
    )]);
    let information = context.field_information(Array::new(), &mut result)?;
    let control = context.field_control(Array::new(), &mut result)?;
    let wizard = context.field_wizard(wizards, &mut result)?;

    let data = context.data;
    let name = text(data, &["parameterArray", "itemFormElName"]);
    let mut child = data.clone();
    child.set_at(&["renderType"], "radio");
    child.set_at(&["containerFieldName"], "choice");
    child.set_at(
        &["parameterArray", "itemFormElName"],
        format!("{name}[choice]"),
    );
    child.set_at(&["parameterArray", "itemFormElValue"], 2);
    child.set_at(&["parameterArray", "fieldChangeFunc"], Array::new());
    child.set_at(&["parameterArray", "fieldConf", "label"], "Choice");
    let item = |label: &str, value: i64| {
        Value::from(array([("label", label.into()), ("value", value.into())]))
    };
    let items: Array = [item("One", 1), item("Two", 2)].into_iter().collect();
    child.set_at(&["parameterArray", "fieldConf", "config", "items"], items);
    result.merge(context.form.render(&child)?, true);

    let title = |option| {
        text(
            data,
            &["processedTca", "columns", "title", "config", option],
        )
    };
    let http = context.extbase.services().http()?;
    let is_https = http.normalized_params.at(&["https"]);
    let is_https = is_https.is_some_and(Value::to_bool);
    let day = data.at(&["databaseRow", "day"]);
    let day = day.and_then(FormNodeContext::timestamp);
    let required = title("required") == "1";
    let field = text(data, &["fieldName"]);
    let utility = context.host.utility();
    let facts = [
        text(data, &["command"]),
        field.clone(),
        text(data, &["databaseRow", "title"]),
        day.map_or("no day".into(), |day| day.to_string()),
        format!(
            "{}/{}/{}",
            title("size"),
            title("max"),
            if required { "required" } else { "optional" }
        ),
        if is_https { "https" } else { "http" }.into(),
        utility.sl("core.core:labels.edit")?,
        text(
            &context
                .extbase
                .services()
                .backend_user()?
                .user
                .unwrap_or_default(),
            &["username"],
        ),
        form_max_width(10).to_string(),
    ];
    let id = format!("summary-{field}");
    let fluid = context.extbase.services().fluid();
    let icon = fluid.services().icon_factory.get_icon(
        "actions-open",
        typo3_fluid_typo3::icon::IconSize::Small,
        None,
        None,
    )?;
    let info = array([("table", "pages".into()), ("uid", 1.into())]);
    result.html = context.fieldset(
        &[
            context.label(&id)?,
            information,
            format!("<p id=\"{id}\">{}</p>", escape(&facts.join("|"))),
            icon.render(None)?,
            format!(
                "<a href=\"{}\">Info</a>",
                escape(&context.host.uri("show_item", &info)?)
            ),
            control,
            wizard,
            result.html.clone(),
        ]
        .join("\n"),
    )?;
    let create = JavaScriptModuleInstruction::create;
    result.module(create("@typo3/backend/copy-to-clipboard.js", None));
    let element = "@typo3/backend/form-engine/element/json-element.js";
    let mut element = create(element, Some("JsonElement"));
    element.instance(vec![id.into()]);
    result.module(element);
    let css = "EXT:backend/Resources/Public/Css/backend.css";
    result.stylesheet_files.push(css.into());
    let labels = "EXT:core/Resources/Private/Language/locallang_core.xlf";
    result.inline_language_label_files.push(labels.into());
    let title = text(data, &["databaseRow", "title"]);
    result.inline_data = array([("oracle", array([("summary", title.into())]).into())]);
    Ok(result)
}

fn html(html: impl Into<String>) -> Result<NodeResult> {
    Ok(NodeResult {
        html: html.into(),
        ..Default::default()
    })
}

fn extension() -> Extension {
    let class = |name: &str| format!("TYPO3Tests\\RustOracleNodes\\{name}");
    Extension::new("rust_oracle_nodes")
        .form_node(&class("SummaryElement"), summary)
        .form_node(&class("EmptyElement"), |context| {
            match text(context.data, &["command"]) == "new" {
                true => Ok(NodeResult::default()),
                false => html("<p>exists</p>"),
            }
        })
        .form_node(&class("Information"), |context| {
            let path = ["renderData", "fieldInformationOptions", "text"];
            let text = escape(&text(context.data, &path));
            html(format!("<div><span>{text}</span></div>"))
        })
        .form_node(&class("ForbiddenInformation"), |_| {
            html("<h1>Not allowed here</h1>")
        })
        .form_node(&class("ReplacedElement"), |context| {
            let value = text(context.data, &["parameterArray", "itemFormElValue"]);
            html(context.fieldset(&format!("<em>{}</em>", escape(&value)))?)
        })
}

#[test]
fn replays_recorded_requests() {
    module_requests::replay("form-nodes.json", &|environment: &Json, instance| {
        instance.set_extbase(typo3_backend::snapshot::extbase(environment, [extension()]));
    });
}
