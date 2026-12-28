//! `NewSchedulerTaskController`: the wizard for a new task.

use indexmap::IndexMap;
use typo3_extbase::event::Event;
use typo3_extbase::mvc::{Response, RouteContext};
use typo3_extbase::{Error, Extension, Result};
use typo3_fluid::TemplateView;
use typo3_fluid_typo3::TemplatePathsArray;
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::array::ArrayPath;
use typo3_php::format::{JSON_HEX_AMP, JSON_HEX_APOS, JSON_HEX_QUOT, JSON_HEX_TAG, json_encode};
use typo3_php::sort::compare_keys;
use typo3_php::standard::array_replace_recursive;
use typo3_php::{Array, Key, Value};

use crate::TABLE;
use crate::scheduler::with_tasks;
use crate::task::{Tasks, set};

pub(crate) const ICON: &str = "mimetypes-x-tx_scheduler_task_group";

/// An entry of the wizard: a category, or a type of tasks in the category before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WizardItem {
    Category {
        label: String,
    },
    Task {
        title: String,
        description: String,
        icon: String,
        icon_overlay: String,
        task_type: String,
    },
}

/// `ModifyNewSchedulerTaskWizardItemsEvent`.
pub struct ModifyNewSchedulerTaskWizardItemsEvent {
    /// `setWizardItems()`.
    pub wizard_items: IndexMap<String, WizardItem>,
}

impl Event for ModifyNewSchedulerTaskWizardItemsEvent {
    const CLASS: &'static str =
        "TYPO3\\CMS\\Scheduler\\Event\\ModifyNewSchedulerTaskWizardItemsEvent";
}

pub(crate) fn register(extension: Extension) -> Extension {
    extension.backend_route(
        "TYPO3\\CMS\\Scheduler\\Controller\\NewSchedulerTaskController::handleRequest",
        handle_request,
    )
}

/// `handleRequest()`.
fn handle_request(context: &RouteContext) -> Result<Response> {
    let request = &context.request;
    let parameter = |name: &str| {
        let body = request
            .parsed_body
            .as_ref()
            .and_then(|body| set(body, name));
        body.or_else(|| set(&request.query_params, name)).cloned()
    };
    let return_url = value_to_string(&parameter("returnUrl").unwrap_or("".into()))?;
    let return_url = context.host.local_url(&return_url);
    let defaults = match parameter("defaultValues") {
        Some(Value::Array(defaults)) => defaults,
        None => Array::new(),
        Some(_) => {
            return Err(Error::new(
                "TypeError",
                0,
                "The default values are no array",
            ));
        }
    };
    let items = with_tasks(context.extbase, context.host, |tasks| Ok(items(tasks)))?;
    let event = || ModifyNewSchedulerTaskWizardItemsEvent {
        wizard_items: items.clone(),
    };
    let event = context.extbase.dispatch(event)?;
    let items = event.map_or(items, |event| event.wizard_items);
    let categories = categories(context, items, &defaults, &return_url)?;

    let path = |name: &str| vec![(0, format!("EXT:scheduler/Resources/Private/{name}"))];
    let paths = TemplatePathsArray {
        template_root_paths: path("Templates"),
        partial_root_paths: path("Partials"),
        layout_root_paths: path("Layouts"),
    };
    let fluid = context.extbase.services().fluid();
    let view = TemplateView::new(Some(fluid.create(&paths, Some(request.clone()))));
    let flags = JSON_HEX_TAG | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_HEX_AMP;
    let json = json_encode(&categories.into(), flags).unwrap_or_default();
    view.assign("categoriesJson", Value::String(json))?;
    let html = view.render(Some("NewSchedulerTask/Wizard"))?;
    Ok(Response::new(
        "text/html; charset=utf-8",
        value_to_string(&html)?,
    ))
}

/// `getWizardItemsFromTaskRegistry()` with `getCategorizedTaskTypes()`.
fn items(tasks: &Tasks) -> IndexMap<String, WizardItem> {
    let mut types: Vec<_> = tasks.types().collect();
    let key = |category: &str| Key::from(category);
    types.sort_by(|a, b| compare_keys(&key(&a.category), &key(&b.category)).cmp(&0));
    let mut items = IndexMap::new();
    for one in types {
        let label = typo3_php::string::ucfirst(one.category.as_bytes());
        let category = WizardItem::Category {
            label: String::from_utf8_lossy(&label).into_owned(),
        };
        items.entry(one.category.clone()).or_insert(category);
        let name = format!("{}_{}", one.category, one.task_type.replace('\\', "_"));
        let item = WizardItem::Task {
            title: one.title.clone(),
            description: one.description.clone(),
            icon: one.icon.clone(),
            icon_overlay: one.icon_overlay.clone(),
            task_type: one.task_type.clone(),
        };
        items.insert(name, item);
    }
    items
}

/// `organizeWizardItems()`: the categories with tasks.
fn categories(
    context: &RouteContext,
    items: IndexMap<String, WizardItem>,
    defaults: &Array,
    return_url: &str,
) -> Result<Array> {
    let mut categories: IndexMap<String, (String, Array)> = IndexMap::new();
    let mut current = String::new();
    for (name, item) in items {
        let (title, description, icon, icon_overlay, task_type) = match item {
            WizardItem::Category { label } => {
                categories.insert(name.clone(), (label, Array::new()));
                current = name;
                continue;
            }
            WizardItem::Task {
                title,
                description,
                icon,
                icon_overlay,
                task_type,
            } => (title, description, icon, icon_overlay, task_type),
        };
        if matches!(task_type.as_str(), "" | "0") {
            continue;
        }
        let own: [(&str, Value); 2] = [("pid", 0.into()), ("tasktype", task_type.as_str().into())];
        let values = array_replace_recursive(defaults, &own.into_iter().collect());
        let mut parameters = Array::new();
        parameters.set_at(
            &["edit", TABLE],
            Array::from_iter([(0i64, Value::from("new"))]),
        );
        parameters.set_at(&["defVals", TABLE], values);
        parameters.insert("returnUrl", return_url);
        let entries: [(&str, Value); 7] = [
            ("identifier", name.into()),
            ("icon", icon.into()),
            ("iconOverlay", icon_overlay.into()),
            ("label", title.into()),
            ("description", description.into()),
            ("taskType", task_type.into()),
            ("url", context.uri("record_edit", &parameters)?.into()),
        ];
        if let Some((_, items)) = categories.get_mut(&current) {
            items.push(entries.into_iter().collect::<Array>());
        }
    }
    let filled = categories
        .into_iter()
        .filter(|(_, (_, items))| !items.is_empty());
    let filled = filled.map(|(name, (label, items))| {
        let entries: [(&str, Value); 3] = [
            ("identifier", name.as_str().into()),
            ("label", label.into()),
            ("items", items.into()),
        ];
        (
            Key::from(name.as_str()),
            Value::Array(entries.into_iter().collect()),
        )
    });
    Ok(filled.collect())
}
