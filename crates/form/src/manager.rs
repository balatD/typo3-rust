//! `Controller\FormManagerController`: the list of forms, new forms, copies, references and deletion.

use typo3_backend_utility::record::{get_record, get_record_title};
use typo3_core::path::get_file_abs_file_name;
use typo3_extbase::mvc::{
    ActionArguments, ActionContext, ActionTarget, Controller, JsonView, ModuleCommand,
    ModuleCommandKind, ModuleShortcut, Response,
};
use typo3_extbase::pagination::{Pagination, Paginator};
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Type};
use typo3_extbase::{Error, Result};
use typo3_fluid_typo3::php::{php_empty, php_trim, to_int, value_to_string};
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::array::{isset, key_string, reindex, strip_tags};
use crate::configuration::{Source, load_yaml};
use crate::data::{FormMetadata, SearchCriteria};
use crate::event::{
    BeforeFormIsCreatedEvent, BeforeFormIsDeletedEvent, BeforeFormIsDuplicatedEvent,
};
use crate::references::references_to;
use crate::storage::{TABLE, is_integer, persistence_error};
use crate::translation::Translator;
use crate::{Forms, class};

const MODULE: &str = "web_FormFormbuilder";
const FORMS_PER_PAGE: i64 = 20;
const LABELS: &str = "LLL:EXT:form/Resources/Private/Language/Database.xlf:";
const BLANK_FORM: &str =
    "EXT:form/Resources/Private/Backend/Templates/FormEditor/Yaml/NewForms/BlankForm.yaml";
const CONTROLLER: &str = class!("Controller\\FormManagerController");

pub(crate) struct FormManagerController;

pub(crate) fn text(arguments: &ActionArguments, name: &str) -> Result<String> {
    Ok(value_to_string(&arguments.value(name))?)
}

pub(crate) fn uri(context: &ActionContext, route: &str, parameters: Array) -> Result<String> {
    context.module_host()?.uri(route, &parameters)
}

/// `$this->uriBuilder->uriFor($action, [], $controller)`.
pub(crate) fn action_uri(
    context: &mut ActionContext,
    action: &str,
    controller: Option<&str>,
) -> Result<String> {
    context.uri_builder.uri_for(&ActionTarget {
        action: Some(action),
        controller,
        ..ActionTarget::default()
    })
}

pub(crate) fn json(context: &ActionContext, variables: Array) -> Result<Response> {
    let mut view = JsonView::default();
    view.variables_to_render = variables.keys().map(key_string).collect();
    for (name, value) in variables.iter() {
        view.assign(&key_string(name), value.clone());
    }
    let body = view.render(&context.extbase)?;
    Ok(Response::new("application/json; charset=utf-8", body))
}

pub(crate) fn response(context: &ActionContext, response: Array) -> Result<Response> {
    json(context, [("response", response)].into_iter().collect())
}

/// `getFormSettings()`.
fn settings(forms: &Forms) -> Result<Array> {
    let settings = forms.settings()?;
    if isset(&settings, "formManager").is_none() {
        let message = "Configuration could not be loaded";
        return Err(Error::new("LogicException", 1723717461, message));
    }
    Ok(settings)
}

/// A translator with the label files of the manager.
fn translator<'e>(forms: &'e Forms, settings: &Array) -> Result<Translator<'e>> {
    let files = settings.array_at(&["formManager", "translationFiles"]);
    Translator::new(forms.extbase(), &files.cloned().unwrap_or_default())
}

/// `convertFormNameToIdentifier()`.
fn identifier_of(name: &str) -> String {
    let name = typo3_php::normalizer::normalize(name);
    let ascii = typo3_core::charset::utf8_char_mapping(name.as_bytes());
    let allowed = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'-' || *byte == b'_';
    let mut identifier: String = ascii.into_iter().filter(allowed).map(char::from).collect();
    if let Some(first) = identifier.get_mut(..1) {
        first.make_ascii_lowercase();
    }
    identifier
}

/// `isValidTemplatePath()`: only the templates the configuration offers for the prototype.
fn is_valid_template(forms: &Forms, settings: &Array, prototype: &str, path: &str) -> Result<bool> {
    let prototypes = settings.array_at(&["formManager", "selectablePrototypesConfiguration"]);
    let is = |value: Option<&Value>, text: &str| value.and_then(Value::as_str) == Some(text);
    let arrays = |array: Option<&Array>| -> Vec<Array> {
        let values = array.into_iter().flat_map(Array::values);
        let arrays = values.filter_map(|value| match value {
            Value::Array(array) => Some(array.clone()),
            _ => None,
        });
        arrays.collect()
    };
    let is_offered = arrays(prototypes)
        .iter()
        .filter(|configuration| is(isset(configuration, "identifier"), prototype))
        .flat_map(|configuration| arrays(configuration.array_at(&["newFormTemplates"])))
        .any(|template| is(isset(&template, "templatePath"), path));
    let fluid = forms.extbase().services().fluid();
    let file = absolute(forms, path);
    Ok(is_offered && !file.is_empty() && fluid.services().environment.is_file(&file))
}

fn absolute(forms: &Forms, path: &str) -> String {
    let fluid = forms.extbase().services().fluid();
    let services = fluid.services();
    get_file_abs_file_name(&services.environment, &services.packages, path)
}

/// Stores a new form: the JSON the wizard gets.
fn store(
    context: &ActionContext,
    forms: &Forms,
    identifier: &str,
    form: &Array,
    location: &str,
) -> Result<Response> {
    let result = forms
        .persistence()
        .save(identifier, &strip_tags(form), Some(location));
    let entries: Vec<(&str, Value)> = match result {
        Ok(identifier) => {
            let parameters = [("formPersistenceIdentifier", identifier)];
            let url = uri(context, "form_editor", parameters.into_iter().collect())?;
            vec![("status", "success".into()), ("url", url.into())]
        }
        Err(Error::Exception(exception)) if is_persistence_error(&exception.class) => vec![
            ("status", "error".into()),
            ("message", exception.message.into()),
            ("code", exception.code.into()),
        ],
        Err(error) => return Err(error),
    };
    response(context, entries.into_iter().collect())
}

/// `catch (PersistenceManagerException)`.
pub(crate) fn is_persistence_error(class: &str) -> bool {
    [
        class!("Mvc\\Persistence\\Exception\\PersistenceManagerException"),
        class!("Mvc\\Persistence\\Exception\\NoUniqueIdentifierException"),
        class!("Mvc\\Persistence\\Exception\\NoUniquePersistenceIdentifierException"),
    ]
    .contains(&class)
}

impl FormManagerController {
    fn index(&self, context: &mut ActionContext, arguments: &ActionArguments) -> Result<Response> {
        let page = to_int(&arguments.value("page"));
        let search_term = text(arguments, "searchTerm")?;
        let direction = arguments.value("orderDirection");
        let direction = direction.as_str().map(str::to_owned);
        let forms = Forms::of_module(context)?;
        let settings = settings(&forms)?;
        let has_forms = forms.persistence().has_forms()?;
        let criteria = SearchCriteria::new(
            Some(php_trim(&search_term)),
            Some(&text(arguments, "orderField")?),
            direction.as_deref(),
            None,
        );
        let request = context.extbase.services().request();
        let return_url = request.normalized_params.request_uri;
        let list = match has_forms {
            true => available_forms(context, &forms, &criteria, &return_url)?,
            false => Array::new(),
        };
        let paginator = Paginator::of_array(&list, page, FORMS_PER_PAGE)?;
        let initial_data = initial_data(context, &forms, &settings)?;

        let mut view = context.module_view("Backend/FormManager/Index");
        view.commands.push(ModuleCommand {
            kind: ModuleCommandKind::Button,
            icon: "actions-plus".into(),
            label: label(context, "formManager.create_new_form")?,
            classes: String::new(),
            attributes: vec![
                ("type".into(), "button".into()),
                ("data-identifier".into(), "newForm".into()),
            ],
            shows_label: true,
            group: 1,
        });
        view.shortcut = Some(ModuleShortcut {
            route: MODULE.into(),
            display_name: label(context, "module.shortcut_name")?,
            arguments: shortcut_arguments(&search_term, page),
        });
        let json = typo3_php::format::json_encode(&initial_data.clone().into(), 0);
        let variables: [(&str, Value); 8] = [
            ("paginator", Value::object(paginator.clone())),
            ("pagination", Value::object(Pagination::simple(paginator))),
            ("searchTerm", search_term.into()),
            ("orderField", criteria.order_field().into()),
            ("orderDirection", criteria.order_direction().into()),
            ("hasForms", has_forms.into()),
            (
                "stylesheets",
                settings
                    .at(&["formManager", "stylesheets"])
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            (
                "formManagerAppInitialData",
                json.map_or(Value::Bool(false), Value::String),
            ),
        ];
        for (name, value) in variables {
            view.variables.insert(name, value);
        }
        let modules = settings.array_at(&["formManager", "dynamicJavaScriptModules"]);
        let modules = java_script_modules(modules, &["app", "viewModel"])?;
        view.java_script_instructions = instructions("dispatchFormManager", &modules, initial_data);
        view.module_class = format!(
            "{}_{}",
            context.request.plugin_name, context.request.controller_name
        );
        view.shows_flash_messages = true;
        view.title = context
            .translate("form.module:title", "", None)?
            .unwrap_or_default();
        Ok(context.module_response(view))
    }

    fn create(&self, context: &mut ActionContext, arguments: &ActionArguments) -> Result<Response> {
        let forms = Forms::of_module(context)?;
        let settings = settings(&forms)?;
        let name = text(arguments, "formName")?;
        let location = text(arguments, "storageLocation")?;
        assert_location(&forms, &location, 1614500657)?;
        let mut template = text(arguments, "templatePath")?;
        let prototype = text(arguments, "prototypeName")?;
        if template.is_empty() {
            template = BLANK_FORM.into();
        } else if !is_valid_template(&forms, &settings, &prototype, &template)? {
            return Err(Error::new(
                class!("Exception"),
                1329233410,
                format!("The template path \"{template}\" is not allowed"),
            ));
        }
        if php_empty(&name) {
            return Err(Error::new(class!("Exception"), 1472312204, "No form name"));
        }
        let file = absolute(&forms, &template);
        let mut form = load_yaml(forms.extbase(), &[Source::Path(&file)])?;
        let persistence = forms.persistence();
        let form_identifier = persistence.unique_identifier(&identifier_of(&name))?;
        form.insert("label", name);
        form.insert("identifier", form_identifier.as_str());
        form.insert("prototypeName", prototype);
        let storage = text(arguments, "storage")?;
        let identifier =
            persistence.unique_persistence_identifier(&storage, &form_identifier, &location)?;
        let event = context.extbase.dispatch(|| BeforeFormIsCreatedEvent {
            form_persistence_identifier: identifier.clone(),
            form: form.clone(),
            request: context.request.clone(),
        })?;
        let (identifier, form) = event.map_or((identifier, form), |event| {
            (event.form_persistence_identifier, event.form)
        });
        store(context, &forms, &identifier, &form, &location)
    }

    fn duplicate(
        &self,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let forms = Forms::of_module(context)?;
        let source = text(arguments, "formPersistenceIdentifier")?;
        let location = text(arguments, "storageLocation")?;
        assert_location(&forms, &location, 1614500658)?;
        assert_allowed(&forms, &source, 1614500659, "Read of", "is not allowed")?;
        let persistence = forms.persistence();
        let name = text(arguments, "formName")?;
        let mut form = persistence.load(&source, None, None)?;
        let form_identifier = persistence.unique_identifier(&identifier_of(&name))?;
        form.insert("label", name);
        form.insert("identifier", form_identifier.as_str());
        let storage = text(arguments, "storage")?;
        let identifier =
            persistence.unique_persistence_identifier(&storage, &form_identifier, &location)?;
        let event = context.extbase.dispatch(|| BeforeFormIsDuplicatedEvent {
            form_persistence_identifier: identifier.clone(),
            form: form.clone(),
            request: context.request.clone(),
        })?;
        let (identifier, form) = event.map_or((identifier, form), |event| {
            (event.form_persistence_identifier, event.form)
        });
        store(context, &forms, &identifier, &form, &location)
    }

    fn references(
        &self,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let forms = Forms::of_module(context)?;
        let identifier = text(arguments, "formPersistenceIdentifier")?;
        assert_allowed(
            &forms,
            &identifier,
            1614500661,
            "Access to",
            "is not allowed",
        )?;
        let references = reference_rows(context, &identifier)?;
        let variables: [(&str, Value); 2] = [
            ("references", references.into()),
            ("formPersistenceIdentifier", identifier.into()),
        ];
        json(context, variables.into_iter().collect())
    }

    fn delete(&self, context: &mut ActionContext, arguments: &ActionArguments) -> Result<Response> {
        let forms = Forms::of_module(context)?;
        let settings = settings(&forms)?;
        let identifier = text(arguments, "formPersistenceIdentifier")?;
        assert_allowed(&forms, &identifier, 1768562524, "Delete", "is not allowed")?;
        let is_kept = !references_to(&context.extbase, &identifier)?.is_empty()
            || context
                .extbase
                .dispatch(|| BeforeFormIsDeletedEvent {
                    form_persistence_identifier: identifier.clone(),
                    request: context.request.clone(),
                    prevent_deletion: false,
                })?
                .is_some_and(|event| event.prevent_deletion);
        let entries: Vec<(&str, Value)> = if is_kept {
            let controller = settings.array_at(&["formManager", "controller"]);
            let controller = controller.cloned().unwrap_or_default();
            let controller = translator(&forms, &settings)?.values(&controller)?;
            let label = |name| {
                let label = controller.at(&["deleteAction", name]);
                label.map_or(Ok(String::new()), value_to_string)
            };
            let message = label("errorMessage")?.replacen("%s", &identifier, 1);
            vec![
                ("status", "error".into()),
                ("title", label("errorTitle")?.into()),
                ("message", message.into()),
            ]
        } else {
            forms.persistence().delete(&identifier)?;
            let url = action_uri(context, "index", Some("FormManager"))?;
            vec![("status", "success".into()), ("url", url.into())]
        };
        response(context, entries.into_iter().collect())
    }
}

pub(crate) fn label(context: &ActionContext, name: &str) -> Result<String> {
    let utility = context.module_host()?.utility();
    Ok(utility.sl(&format!("{LABELS}{name}"))?)
}

fn assert_location(forms: &Forms, location: &str, code: i64) -> Result<()> {
    if forms.persistence().is_allowed_storage_location(location)? {
        return Ok(());
    }
    let message = format!("Save to storage location \"{location}\" is not allowed");
    Err(persistence_error(code, message))
}

pub(crate) fn assert_allowed(
    forms: &Forms,
    identifier: &str,
    code: i64,
    action: &str,
    refusal: &str,
) -> Result<()> {
    let persistence = forms.persistence();
    if persistence.is_allowed_persistence_identifier(identifier)? {
        return Ok(());
    }
    let message = format!("{action} \"{identifier}\" {refusal}");
    Err(persistence_error(code, message))
}

fn shortcut_arguments(search_term: &str, page: i64) -> Array {
    const NAMESPACE: &str = "tx_form_web_formformbuilder";
    let mut arguments = Array::new();
    if !php_empty(search_term) {
        arguments.set_at(&[NAMESPACE, "searchTerm"], search_term);
        arguments.set_at(&[NAMESPACE, "controller"], "FormManager");
    }
    if page > 1 {
        arguments.set_at(&[NAMESPACE, "page"], page);
        arguments.set_at(&[NAMESPACE, "controller"], "FormManager");
    }
    arguments
}

/// The modules with one of these names.
pub(crate) fn java_script_modules(
    modules: Option<&Array>,
    names: &[&str],
) -> Result<Vec<(String, JavaScriptModuleInstruction)>> {
    let mut instructions = Vec::new();
    for (name, module) in modules.into_iter().flat_map(Array::iter) {
        let name = key_string(name);
        if names.contains(&name.as_str()) {
            let module = value_to_string(module)?;
            let instruction = JavaScriptModuleInstruction::create(&module, None);
            instructions.push((name, instruction));
        }
    }
    Ok(instructions)
}

/// The start of the JavaScript application, then its modules.
pub(crate) fn instructions(
    method: &str,
    modules: &[(String, JavaScriptModuleInstruction)],
    data: Array,
) -> Vec<JavaScriptModuleInstruction> {
    let helper = "@typo3/form/backend/helper.js";
    let mut start = JavaScriptModuleInstruction::create(helper, Some("Helper"));
    let states = modules.iter();
    let states: Array = states
        .map(|(name, module)| (name.as_str(), module.state()))
        .collect();
    start.invoke(Some(method), vec![states.into(), data.into()]);
    let modules = modules.iter().map(|(_, module)| module.clone());
    std::iter::once(start).chain(modules).collect()
}

/// `getFormManagerAppInitialData()`.
fn initial_data(context: &mut ActionContext, forms: &Forms, settings: &Array) -> Result<Array> {
    let mut endpoints = Array::new();
    for action in ["create", "duplicate", "delete", "references"] {
        endpoints.insert(action, action_uri(context, action, None)?);
    }
    let prototypes = settings.at(&["formManager", "selectablePrototypesConfiguration"]);
    let storages = forms.persistence().accessible_storage_adapters()?;
    let data: [(&str, Value); 3] = [
        (
            "selectablePrototypesConfiguration",
            prototypes.cloned().unwrap_or(Value::Null),
        ),
        ("endpoints", endpoints.into()),
        ("accessibleStorageAdapters", storages.into()),
    ];
    translator(forms, settings)?.values(&reindex(&data.into_iter().collect()))
}

/// `getAvailableFormDefinitions()`.
fn available_forms(
    context: &ActionContext,
    forms: &Forms,
    criteria: &SearchCriteria,
    return_url: &str,
) -> Result<Array> {
    let term = criteria.search_term.as_deref().unwrap_or_default();
    let term = term.to_ascii_lowercase();
    let contains = |text: &str| text.to_ascii_lowercase().contains(&term);
    let mut list = Array::new();
    for mut form in forms.persistence().list_forms(criteria)? {
        let identifier = form.persistence_identifier.clone().unwrap_or_default();
        let has_identifier = !php_empty(&identifier);
        if has_identifier && !form.invalid && !form.read_only {
            let mut parameters: Array = [("formPersistenceIdentifier", identifier.as_str())]
                .into_iter()
                .collect();
            if !php_empty(return_url) {
                parameters.insert("returnUrl", return_url);
            }
            form.edit_url = Some(uri(context, "form_editor", parameters)?);
        }
        if is_integer(&identifier) {
            let parameters = [
                ("element", format!("{TABLE}:{identifier}")),
                ("returnUrl", return_url.to_owned()),
            ];
            let url = uri(context, "record_history", parameters.into_iter().collect())?;
            form.actions = [("recordHistoryUrl", url)].into_iter().collect();
        }
        if term.is_empty() || contains(&form.name) || has_identifier && contains(&identifier) {
            list.push(properties(&form));
        }
    }
    Ok(list)
}

/// The metadata with the values of its properties, as templates read it.
fn properties(form: &FormMetadata) -> Array {
    let mut properties = form.to_array();
    properties.insert("persistenceIdentifier", form.persistence_identifier.clone());
    properties.insert("storageLocation", form.storage_location.clone());
    properties
}

/// `getProcessedReferencesRows()`.
fn reference_rows(context: &ActionContext, identifier: &str) -> Result<Array> {
    if php_empty(identifier) {
        return Err(Error::new(
            "InvalidArgumentException",
            1477071939,
            "$persistenceIdentifier must not be empty.",
        ));
    }
    let host = context.module_host()?;
    let utility = host.utility();
    let record = |table: &str, uid: &Value| get_record(&utility, table, uid, "*", "", true);
    let title = |table: &str, row: &Array| get_record_title(&utility, table, row, false, true);
    let mut references = Array::new();
    for reference in references_to(&context.extbase, identifier)? {
        let value = |name| isset(&reference, name).cloned().unwrap_or(Value::Null);
        let table = value_to_string(&value("tablename"))?;
        let uid = value("recuid");
        let Some(row) = record(&table, &uid)?.filter(|row| !row.is_empty()) else {
            continue;
        };
        let page = record("pages", isset(&row, "pid").unwrap_or(&Value::Null))?;
        let mut parameters = Array::new();
        parameters.set_at(&["edit", &table, &value_to_string(&uid)?], "edit");
        parameters.insert("module", MODULE);
        parameters.insert("returnUrl", host.uri(MODULE, &Array::new())?);
        let entries: [(&str, Value); 5] = [
            (
                "recordPageTitle",
                page.map_or(Ok(String::new()), |page| title("pages", &page))?
                    .into(),
            ),
            ("recordTitle", title(&table, &row)?.into()),
            ("recordIcon", host.record_icon(&table, &row)?.into()),
            ("recordUid", uid),
            (
                "recordEditUrl",
                host.uri("record_edit", &parameters)?.into(),
            ),
        ];
        references.push(entries.into_iter().collect::<Array>());
    }
    Ok(references)
}

impl Controller for FormManagerController {
    fn schema(&self) -> ClassSchema {
        let string = |name: &str| Parameter::new(name, Type::string());
        let index = Method::action("indexAction")
            .parameter(Parameter::new("page", Type::int()).default(1))
            .parameter(string("searchTerm").default(""))
            .parameter(string("orderField").default(""))
            .parameter(
                Parameter::new("orderDirection", Type::string().nullable()).default(Value::Null),
            );
        let action = |name: &str, parameters: &[&str]| {
            let parameters = parameters.iter().map(|name| string(name));
            parameters.fold(Method::action(name), Method::parameter)
        };
        ClassSchema::controller(CONTROLLER)
            .method(index)
            .method(action(
                "createAction",
                &[
                    "formName",
                    "templatePath",
                    "prototypeName",
                    "storage",
                    "storageLocation",
                ],
            ))
            .method(action(
                "duplicateAction",
                &[
                    "formName",
                    "formPersistenceIdentifier",
                    "storage",
                    "storageLocation",
                ],
            ))
            .method(action("referencesAction", &["formPersistenceIdentifier"]))
            .method(action("deleteAction", &["formPersistenceIdentifier"]))
    }

    fn initialize_action(&self, method: &str, context: &mut ActionContext) -> Result<()> {
        match method {
            "createAction" | "duplicateAction" | "deleteAction" => {
                context.assert_allowed_http_method("POST")
            }
            _ => Ok(()),
        }
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        match method {
            "indexAction" => self.index(context, arguments),
            "createAction" => self.create(context, arguments),
            "duplicateAction" => self.duplicate(context, arguments),
            "referencesAction" => self.references(context, arguments),
            "deleteAction" => self.delete(context, arguments),
            _ => context.unknown_action(method),
        }
    }
}
