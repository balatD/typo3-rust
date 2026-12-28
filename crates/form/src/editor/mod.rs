//! `Controller\FormEditorController`: the JavaScript application that edits a form, the preview of
//! its pages and saving.

mod conversion;
mod converter;
mod setup;
mod validation;

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use typo3_extbase::mvc::{
    ActionArguments, ActionContext, Controller, ModuleCommand, ModuleCommandKind, ModuleHost,
    ModuleView, Response, attach_request,
};
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Type};
use typo3_extbase::{Error, Extension, Result};
use typo3_fluid::TemplateView;
use typo3_fluid_typo3::context::TemplatePathsArray;
use typo3_fluid_typo3::php::{php_empty, to_int, value_to_string};
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::array::{as_array, isset, key_string, map_arrays, matching, reindex};
use crate::event::BeforeFormIsSavedEvent;
use crate::manager::{
    action_uri, assert_allowed, instructions, is_persistence_error, java_script_modules, label,
    response, text, uri,
};
use crate::model::rendering_exception;
use crate::references::references_to;
use crate::storage::persistence_error;
use crate::translation::Translator;
use crate::{Forms, class, render_preview};

const CONTROLLER: &str = class!("Controller\\FormEditorController");
/// `DateRangeValidatorPatterns::RFC3339_FULL_DATE`.
const DATE_PATTERN: &str = r"\d{4}-(0[1-9]|1[012])-(0[1-9]|[12]\d|3[01])";
const EDITOR_STYLES: &str = "EXT:rte_ckeditor/Resources/Public/Css/editor.css";

pub(crate) fn register(extension: Extension) -> Extension {
    extension
        .controller(FormEditorController)
        .class(ClassSchema::plain(converter::DEFINITION))
        .type_converter(converter::CONVERTER, converter::FormDefinitionConverter)
}

struct FormEditorController;

/// The translator with the label files of the editor.
fn translator<'e>(forms: &'e Forms, prototype: &Array) -> Result<Translator<'e>> {
    let files = prototype.array_at(&["formEditor", "translationFiles"]);
    Translator::new(forms.extbase(), &files.cloned().unwrap_or_default())
}

/// `getSelectablePrototypeNamesDefinedInFormEditorSetup()`.
fn is_selectable(settings: &Array, prototype: &str) -> bool {
    let prototypes = settings.array_at(&["formManager", "selectablePrototypesConfiguration"]);
    let names = matching(
        prototypes.unwrap_or(&Array::new()),
        r"^([\d]+)\.identifier$",
    );
    let mut names = names.iter();
    names.any(|(_, name, _)| name.as_str() == Some(prototype))
}

/// `getFormEditorDefinitions()`: the parts of the prototype the editor knows.
fn editor_definitions(
    forms: &Forms,
    host: &dyn ModuleHost,
    translator: &Translator,
    prototype: &Array,
) -> Result<Array> {
    let mut definitions = Array::new();
    let editor = prototype.array_at(&["formEditor"]);
    for (name, items) in [Some(prototype), editor]
        .into_iter()
        .flatten()
        .flat_map(Array::iter)
    {
        let name = key_string(name);
        let (Some(name), Value::Array(items)) = (name.strip_suffix("Definition"), items) else {
            continue;
        };
        let mut reduced = match definitions.get(&name.into()) {
            Some(Value::Array(reduced)) => reduced.clone(),
            _ => Array::new(),
        };
        for (item, configuration) in items.iter() {
            let editor = as_array(configuration);
            let editor = editor.and_then(|configuration| isset(configuration, "formEditor"));
            reduced.insert(item.clone(), editor.unwrap_or(configuration).clone());
        }
        // An empty definition leaves no entry
        if !reduced.is_empty() {
            definitions.insert(name, reduced);
        }
    }
    let mut definitions = reindex(&definitions);
    if has_rich_text(forms) {
        definitions = map_arrays(&definitions, |items| {
            map_arrays(items, |item| with_rich_text_options(host, item))
        })?;
    }
    translator.editor_definitions(&definitions)
}

fn has_rich_text(forms: &Forms) -> bool {
    let fluid = forms.extbase().services().fluid();
    fluid.services().packages.is_active("rte_ckeditor")
}

/// `FormEditorEnrichmentService::enrichDefinitionWithRichTextOptions()`.
fn with_rich_text_options(host: &dyn ModuleHost, definition: &Array) -> Result<Array> {
    let mut definition = with_editor_options(host, definition)?;
    if let Some(Value::Array(collections)) = isset(&definition, "propertyCollections") {
        let collections = map_arrays(collections, |collection| {
            map_arrays(collection, |item| with_editor_options(host, item))
        })?;
        definition.insert("propertyCollections", collections);
    }
    Ok(definition)
}

fn with_editor_options(host: &dyn ModuleHost, item: &Array) -> Result<Array> {
    let mut item = item.clone();
    if let Some(Value::Array(editors)) = isset(&item, "editors") {
        let editors = map_arrays(editors, |editor| {
            let mut editor = editor.clone();
            if let Some(preset) = crate::conversion::rich_text_preset(&editor) {
                editor.insert("rteOptions", host.rich_text_editor_options(&preset)?);
            }
            Ok(editor)
        })?;
        item.insert("editors", editors);
    }
    Ok(item)
}

/// `getInsertRenderablesPanelConfiguration()`: the elements or pages of the wizards by group.
fn insertable(
    translator: &Translator,
    prototype: &Array,
    elements: &Array,
    inserts_pages: bool,
) -> Result<Array> {
    let mut groups: Vec<(Value, Vec<(i64, Array)>)> = Vec::new();
    for (name, element) in elements.iter() {
        let Some(group) = as_array(element).and_then(|element| isset(element, "group")) else {
            continue;
        };
        if (group.as_str() == Some("page")) != inserts_pages {
            continue;
        }
        let element = translator.values(as_array(element).unwrap_or(&Array::new()))?;
        let value = |name| isset(&element, name).cloned().unwrap_or(Value::Null);
        let sorting = value("groupSorting");
        let description = isset(&element, "description").cloned();
        let item: [(&str, Value); 7] = [
            ("identifier", name.to_value()),
            ("label", value("label")),
            ("description", description.unwrap_or_else(|| "".into())),
            ("requestType", "event".into()),
            ("event", "typo3:form:insert-element-click".into()),
            ("sorting", sorting.clone()),
            ("icon", value("iconIdentifier")),
        ];
        let item = (to_int(&sorting), item.into_iter().collect());
        let group = value("group");
        match groups
            .iter_mut()
            .find(|(name, _)| typo3_php::compare::identical(name, &group))
        {
            Some((_, items)) => items.push(item),
            None => groups.push((group, vec![item])),
        }
    }
    let mut panel = Array::new();
    let configurations = prototype.array_at(&["formEditor", "formElementGroups"]);
    for (name, configuration) in configurations.into_iter().flat_map(Array::iter) {
        let group = groups
            .iter_mut()
            .find(|(group, _)| value_to_string(group).is_ok_and(|group| group == key_string(name)));
        let Some((_, items)) = group else {
            continue;
        };
        items.sort_by_key(|(sorting, _)| *sorting);
        let items: Array = items.iter().map(|(_, item)| item.clone()).collect();
        let configuration = translator.values(as_array(configuration).unwrap_or(&Array::new()))?;
        let label = isset(&configuration, "label").cloned();
        let entry: [(&str, Value); 3] = [
            ("identifier", name.to_value()),
            ("items", items.into()),
            ("label", label.unwrap_or(Value::Null)),
        ];
        panel.insert(name.clone(), entry.into_iter().collect::<Array>());
    }
    Ok(panel)
}

/// `renderFormEditorTemplates()`.
fn render_templates(
    context: &ActionContext,
    translator: &Translator,
    prototype: &Array,
    definitions: &Array,
) -> Result<String> {
    use typo3_php::format::{
        JSON_HEX_AMP, JSON_HEX_APOS, JSON_HEX_QUOT, JSON_HEX_TAG, json_encode,
    };
    const FLAGS: u32 = JSON_HEX_TAG | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_HEX_AMP;
    let fluid = prototype.array_at(&["formEditor", "formEditorFluidConfiguration"]);
    let fluid = fluid.cloned().unwrap_or_default();
    let missing =
        |name: &str, code| rendering_exception(code, format!("The option {name} must be set."));
    let template = isset(&fluid, "templatePathAndFilename");
    let template = template.ok_or_else(|| missing("templatePathAndFilename", 1485636499))?;
    let paths = |name: &str, code| {
        let Some(Value::Array(paths)) = isset(&fluid, name) else {
            return Err(missing(name, code));
        };
        let paths = paths.iter();
        let paths = paths.map(|(key, path)| Ok((to_int(&key.to_value()), value_to_string(path)?)));
        paths.collect::<Result<Vec<_>>>()
    };
    let paths = TemplatePathsArray {
        layout_root_paths: paths("layoutRootPaths", 1480294721)?,
        partial_root_paths: paths("partialRootPaths", 1480294722)?,
        ..TemplatePathsArray::default()
    };
    let services = context.extbase.services();
    let factory = services.fluid();
    let rendering = factory.create(&paths, Some(services.request()));
    attach_request(&context.extbase, &context.request, &rendering)?;
    rendering
        .template_paths()
        .set_template_path_and_filename(&factory.real_path(&value_to_string(template)?));
    let view = TemplateView::new(Some(rendering));
    let elements = definitions.array_at(&["formElements"]).cloned();
    let elements = elements.unwrap_or_default();
    let json = |inserts_pages| -> Result<Value> {
        let panel = insertable(translator, prototype, &elements, inserts_pages)?;
        Ok(json_encode(&panel.into(), FLAGS).map_or(Value::Bool(false), Value::String))
    };
    view.assign("elementsCategoriesJson", json(false)?)?;
    view.assign("pagesCategoriesJson", json(true)?)?;
    let partials = prototype.at(&["formEditor", "formEditorPartials"]);
    view.assign(
        "formEditorPartials",
        partials.cloned().unwrap_or(Value::Null),
    )?;
    Ok(value_to_string(&view.render(None)?)?)
}

/// The buttons of `initializeModuleTemplate()`, which the JavaScript shows.
fn buttons(context: &ActionContext, return_url: String) -> Result<Vec<ModuleCommand>> {
    let close_url = match return_url.is_empty() {
        true => uri(context, "web_FormFormbuilder", Array::new())?,
        false => return_url,
    };
    let utility = context.module_host()?.utility();
    let close =
        utility.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.close")?;
    let button =
        |name: &str, icon: &str, kind, label, classes: &str, shows_label, group| ModuleCommand {
            kind,
            icon: icon.into(),
            label,
            classes: classes.into(),
            attributes: vec![("data-identifier".into(), format!("{name}Button"))],
            shows_label,
            group,
        };
    let input = |name: &str| ModuleCommandKind::Input {
        name: format!("formeditor-{name}-form"),
        value: name.into(),
    };
    Ok(vec![
        button(
            "close",
            "actions-close",
            ModuleCommandKind::Link { href: close_url },
            close,
            "formeditor-element-close-form-button hidden",
            true,
            2,
        ),
        button(
            "save",
            "actions-document-save",
            input("save"),
            label(context, "formEditor.save_button")?,
            "formeditor-element-save-form-button hidden",
            true,
            3,
        ),
        button(
            "undo",
            "actions-edit-undo",
            input("undo"),
            label(context, "formEditor.undo_button")?,
            "formeditor-element-undo-form-button hidden disabled",
            false,
            5,
        ),
        button(
            "redo",
            "actions-edit-redo",
            input("redo"),
            label(context, "formEditor.redo_button")?,
            "formeditor-element-redo-form-button hidden disabled",
            false,
            5,
        ),
    ])
}

/// The definition of an argument of [`converter::FormDefinitionConverter`], as a storage gets it.
fn definition(
    context: &ActionContext,
    forms: &Forms,
    arguments: &ActionArguments,
) -> Result<Array> {
    let Value::Array(definition) = arguments.value("formDefinition") else {
        return Err(Error::unsupported("form definitions that are no array"));
    };
    let prototype = forms.prototype(&prototype_name(&definition)?)?;
    conversion::for_storage(
        &context.extbase,
        context.module_host()?,
        &definition,
        &prototype,
    )
}

fn prototype_name(definition: &Array) -> Result<String> {
    let name = isset(definition, "prototypeName").map(value_to_string);
    Ok(name.transpose()?.unwrap_or_else(|| "standard".into()))
}

/// `flushPageCache()`: the pages with content that refers to the form.
fn flush_page_cache(context: &ActionContext, form: &str) -> Result<()> {
    let utility = context.module_host()?.utility();
    let mut tags = Vec::new();
    for reference in references_to(&context.extbase, form)? {
        let value = |name| isset(&reference, name).cloned().unwrap_or(Value::Null);
        let table = value_to_string(&value("tablename"))?;
        let record = typo3_backend_utility::record::get_record(
            &utility,
            &table,
            &value("recuid"),
            "*",
            "",
            true,
        )?;
        let page = record.as_ref().and_then(|record| isset(record, "pid"));
        if let Some(page) = page {
            tags.push(format!("pageId_{}", value_to_string(page)?));
        }
    }
    match tags.is_empty() {
        true => Ok(()),
        false => context.extbase.services().flush_page_cache(Some(&tags)),
    }
}

impl FormEditorController {
    fn index(&self, context: &mut ActionContext, arguments: &ActionArguments) -> Result<Response> {
        let form = text(arguments, "formPersistenceIdentifier")?;
        if form.is_empty() {
            let uri = uri(context, "form_manager", Array::new())?;
            let mut response = Response::new("", "").with_status(302);
            response.headers = vec![("location".into(), uri)];
            return Ok(response);
        }
        let forms = Forms::of_module(context)?;
        let host = context.module_host()?;
        let settings = forms.settings()?;
        if isset(&settings, "formManager").is_none() {
            let message = "Configuration could not be loaded";
            return Err(Error::new("LogicException", 1681549038, message));
        }
        assert_allowed(&forms, &form, 1614500662, "Read", "is not allowed")?;
        let allows_extensions = settings.at(&["persistenceManager", "allowSaveToExtensionPaths"]);
        if form.starts_with("EXT:") && !allows_extensions.is_some_and(Value::to_bool) {
            let message = "Edit an extension formDefinition is not allowed.";
            return Err(persistence_error(1478265661, message));
        }
        let mut definition = forms.persistence().load(&form, None, None)?;
        let prototype_name = match arguments.value("prototypeName") {
            Value::Null => prototype_name(&definition)?,
            name => {
                let name = value_to_string(&name)?;
                if !is_selectable(&settings, &name) {
                    return Err(Error::new(
                        class!("Domain\\Exception\\RenderingException"),
                        1528625039,
                        format!(
                            "The prototype name \"{name}\" is not configured within \"formManager.selectablePrototypesConfiguration\" "
                        ),
                    ));
                }
                name
            }
        };
        definition.insert("prototypeName", prototype_name.as_str());
        let prototype = forms.prototype(&prototype_name)?;
        let definition =
            conversion::for_editor(&context.extbase, host, &definition, &prototype, &form)?;
        let form_label = isset(&definition, "label").unwrap_or(&Value::Null);
        let Value::String(form_label) = form_label else {
            let message = format!(
                "TYPO3\\CMS\\Backend\\Dto\\Breadcrumb\\BreadcrumbNode::__construct(): Argument #2 ($label) must be of type string, {} given",
                typo3_php::php::type_name(form_label)
            );
            return Err(Error::new(typo3_php::Error::TYPE_ERROR, 0, message));
        };
        let form_label = String::from_utf8_lossy(form_label).into_owned();
        let translator = translator(&forms, &prototype)?;
        let definitions = editor_definitions(&forms, host, &translator, &prototype)?;

        let modules = prototype.array_at(&["formEditor", "dynamicJavaScriptModules"]);
        let additional =
            modules.and_then(|modules| modules.array_at(&["additionalViewModelModules"]));
        let additional = additional.into_iter().flat_map(Array::iter);
        let additional = additional.map(|(key, module)| {
            let module = JavaScriptModuleInstruction::create(&value_to_string(module)?, None);
            Ok((key.clone(), module))
        });
        let additional = additional.collect::<Result<Vec<(Key, _)>>>()?;
        let states = additional.iter();
        let states: Array = states
            .map(|(key, module)| (key.clone(), Value::from(module.state())))
            .collect();
        let endpoints: Array = [
            (
                "formPageRenderer",
                action_uri(context, "renderFormPage", None)?,
            ),
            ("saveForm", action_uri(context, "saveForm", None)?),
        ]
        .into_iter()
        .collect();
        let undo_steps = prototype.at(&["formEditor", "maximumUndoSteps"]);
        let data: [(&str, Value); 7] = [
            ("formEditorDefinitions", definitions.clone().into()),
            ("formDefinition", definition.into()),
            ("formPersistenceIdentifier", form.as_str().into()),
            ("prototypeName", prototype_name.into()),
            ("endpoints", endpoints.into()),
            ("additionalViewModelModules", states.into()),
            (
                "maximumUndoSteps",
                undo_steps.cloned().unwrap_or(Value::Null),
            ),
        ];
        let data = data.into_iter().collect();

        let mut view = context.module_view("Backend/FormEditor/Index");
        let action = context.request.arguments.get(&"action".into());
        if action.and_then(Value::as_str) == Some("index") {
            view.commands = buttons(context, text(arguments, "returnUrl")?)?;
        }
        let templates = render_templates(context, &translator, &prototype, &definitions)?;
        view.variables.insert("formEditorTemplates", templates);
        view.breadcrumb_suffix = Some([form, form_label.clone(), "content-form".into()]);
        let modules = java_script_modules(modules, &["app", "mediator", "viewModel"])?;
        let additional = additional.into_iter().map(|(_, module)| module);
        view.java_script_instructions = additional
            .chain(instructions("dispatchFormEditor", &modules, data))
            .collect();
        add_page_settings(context, &forms, &prototype, &mut view)?;
        view.module_class = format!(
            "{}_{}",
            context.request.plugin_name, context.request.controller_name
        );
        view.shows_flash_messages = true;
        let title = context.translate("form.module:title", "", None)?;
        view.title = title.unwrap_or_default();
        view.title_context = form_label;
        Ok(context.module_response(view))
    }

    fn save(&self, context: &mut ActionContext, arguments: &ActionArguments) -> Result<Response> {
        let forms = Forms::of_module(context)?;
        let form = definition(context, &forms, arguments)?;
        let form_persistence_identifier = text(arguments, "formPersistenceIdentifier")?;
        let request = context.request.clone();
        let event = context.extbase.dispatch(|| BeforeFormIsSavedEvent {
            form_persistence_identifier: form_persistence_identifier.clone(),
            form: form.clone(),
            request,
        })?;
        let (identifier, form) = match event {
            Some(event) => (event.form_persistence_identifier, event.form),
            None => (form_persistence_identifier, form),
        };
        let result = self.store(context, &forms, &identifier, &form);
        let entries: Vec<(&str, Value)> = match result {
            Ok(form) => vec![
                ("status", "success".into()),
                ("formDefinition", form.into()),
            ],
            Err(Error::Exception(exception)) if is_persistence_error(&exception.class) => vec![
                ("status", "error".into()),
                ("message", exception.message.into()),
                ("code", exception.code.into()),
            ],
            Err(error) => return Err(error),
        };
        response(context, entries.into_iter().collect())
    }

    fn store(
        &self,
        context: &ActionContext,
        forms: &Forms,
        identifier: &str,
        form: &Array,
    ) -> Result<Array> {
        assert_allowed(forms, identifier, 1614500663, "Save", "is not allowed")?;
        forms.persistence().save(identifier, form, None)?;
        flush_page_cache(context, identifier)?;
        let prototype = forms.prototype(&prototype_name(form)?)?;
        let host = context.module_host()?;
        conversion::for_editor(&context.extbase, host, form, &prototype, identifier)
    }

    fn render_page(
        &self,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let forms = Forms::of_module(context)?;
        let definition = definition(context, &forms, arguments)?;
        let prototype = match arguments.value("prototypeName") {
            name if name.to_bool() => value_to_string(&name)?,
            _ => prototype_name(&definition)?,
        };
        let form = match arguments.value("formPersistenceIdentifier") {
            Value::Null => None,
            form => Some(value_to_string(&form)?),
        };
        let page = to_int(&arguments.value("pageIndex"));
        let html = render_preview(
            &context.extbase,
            &context.request,
            &definition,
            Some(&prototype),
            page,
            form.as_deref(),
            || content_previews(context, &definition, page, form.as_deref()),
        )?;
        context.html_response(Some(&html))
    }
}

/// The content elements of a page; the links to edit them return to the editor.
fn content_previews(
    context: &ActionContext,
    definition: &Array,
    page: i64,
    form: Option<&str>,
) -> Result<HashMap<i64, String>> {
    let uri = match form.filter(|form| !php_empty(form)) {
        Some(form) => {
            let parameters = [("formPersistenceIdentifier", form)].into_iter().collect();
            Some(uri(context, "form_editor", parameters)?)
        }
        None => None,
    };
    let host = context.module_host()?;
    let mut previews = HashMap::new();
    let pages = definition.array_at(&["renderables"]);
    let page = usize::try_from(page).ok().zip(pages);
    let page = page.and_then(|(index, pages)| as_array(pages.values().nth(index)?));
    for (_, uid, _) in matching(
        page.unwrap_or(&Array::new()),
        r"\.properties\.contentElementUid$",
    ) {
        let uid = to_int(&uid);
        if let Entry::Vacant(entry) = previews.entry(uid) {
            entry.insert(host.content_element_preview(uid, uri.clone())?);
        }
    }
    Ok(previews)
}

/// The inline settings and stylesheets of the editor.
fn add_page_settings(
    context: &ActionContext,
    forms: &Forms,
    prototype: &Array,
    view: &mut ModuleView,
) -> Result<()> {
    let browser = uri(context, "wizard_element_browser", Array::new())?;
    view.inline_settings
        .set_at(&["FormEditor", "typo3WinBrowserUrl"], browser);
    view.inline_settings.set_at(
        &["FormEditor", "dateEditor", "absolutePattern"],
        DATE_PATTERN,
    );
    if let Some(settings) = prototype.array_at(&["formEditor", "addInlineSettings"]) {
        view.inline_settings =
            typo3_php::standard::array_replace_recursive(&view.inline_settings, settings);
    }
    let files = prototype.array_at(&["formEditor", "stylesheets"]);
    let files = files
        .into_iter()
        .flat_map(Array::values)
        .map(value_to_string);
    let mut files = files.collect::<std::result::Result<Vec<_>, _>>()?;
    if has_rich_text(forms) {
        files.push(EDITOR_STYLES.into());
    }
    for file in files {
        if !view.css_files.contains(&file) {
            view.css_files.push(file);
        }
    }
    Ok(())
}

impl Controller for FormEditorController {
    fn schema(&self) -> ClassSchema {
        let string = |name: &str| Parameter::new(name, Type::string());
        let nullable =
            |name: &str| Parameter::new(name, Type::string().nullable()).default(Value::Null);
        let definition = || Parameter::new("formDefinition", Type::object(converter::DEFINITION));
        ClassSchema::controller(CONTROLLER)
            .method(
                Method::action("indexAction")
                    .parameter(string("formPersistenceIdentifier").default(""))
                    .parameter(nullable("prototypeName"))
                    .parameter(string("returnUrl").default("")),
            )
            .method(
                Method::action("saveFormAction")
                    .parameter(string("formPersistenceIdentifier"))
                    .parameter(definition()),
            )
            .method(
                Method::action("renderFormPageAction")
                    .parameter(definition())
                    .parameter(Parameter::new("pageIndex", Type::int()))
                    .parameter(nullable("prototypeName"))
                    .parameter(nullable("formPersistenceIdentifier")),
            )
    }

    fn initialize_action(&self, method: &str, context: &mut ActionContext) -> Result<()> {
        match method {
            "saveFormAction" => context.assert_allowed_http_method("POST"),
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
            "saveFormAction" => self.save(context, arguments),
            "renderFormPageAction" => self.render_page(context, arguments),
            _ => context.unknown_action(method),
        }
    }
}
