//! The page wizard behind the "new page" buttons: `PageWizardController` (page types, page
//! details, processed values for the summary) and `WizardController` with the
//! `PageWizardProvider`: the FormEngine steps of a page type (`wizardSteps` in TCA) and the
//! creation of the page through the DataHandler.

use typo3_backend_utility::TcaSchema;
use typo3_backend_utility::php::{get, get_int, get_string};
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{data_handler_error, with_data_handler};
use crate::form_engine::data::CompilerInput;
use crate::form_engine::render::module;
use crate::form_engine::{FormEngine, unique_id};
use crate::php::{key_string, to_int, to_string};
use crate::shell::Shell;
use crate::tree::json_response;
use typo3_authentication::user::Permission;

const STEP_MODULE: &str = "@typo3/backend/page-wizard/steps/form-engine-step.js";

/// The providers both page type selectors compile the `doktype` items with.
const PAGE_TYPE_PROVIDERS: [&str; 9] = [
    "InitializeProcessedTca",
    "DatabaseParentPageRow",
    "DatabaseUserPermissionCheck",
    "DatabaseEffectivePid",
    "UserTsConfig",
    "PageTsConfig",
    "DatabaseRowInitializeNew",
    "DatabaseUniqueUidNewRow",
    "TcaSelectItems",
];

fn map<const N: usize>(entries: [(&str, Value); N]) -> Array {
    entries.into_iter().collect()
}

/// `new JsonResponse(null, 403)`.
fn forbidden() -> Response {
    crate::controller::json_response("", 403)
}

/// The `doktype` items the user may select for a new page on `parent`.
pub(crate) fn page_type_items(shell: &Shell<'_, '_>, parent: Value) -> Result<Array, Error> {
    let compiled = FormEngine::new(shell).compile_with_providers(
        CompilerInput {
            table: "pages".into(),
            vanilla_uid: parent,
            command: "new".into(),
            return_url: None,
            default_values: None,
            override_values: None,
            extra: Array::new(),
        },
        &PAGE_TYPE_PROVIDERS,
    )?;
    Ok(compiled.array(&["processedTca", "columns", "doktype", "config", "items"]))
}

/// The parent page of `data.position`: the page itself, or its parent for "after".
fn parent_page(shell: &Shell<'_, '_>, position: &Array) -> Result<Value, Error> {
    let page = get_int(position, "pageUid");
    let inside = get(position, "insertPosition")
        .filter(|value| !value.is_null())
        .is_none_or(|value| to_string(value) == "inside");
    if inside {
        return Ok(Value::Int(page));
    }
    Ok(typo3_backend_utility::record::get_record(
        &shell.utility(),
        "pages",
        &Value::Int(page),
        "pid",
        "",
        true,
    )?
    .and_then(|record| get(&record, "pid").cloned())
    .unwrap_or(Value::Null))
}

fn accessible_page(shell: &Shell<'_, '_>, page: i64) -> Result<Option<Array>, Error> {
    let utility = shell.utility();
    let clause = utility.page_perms_clause(Permission::PAGE_SHOW);
    typo3_backend_utility::record::read_page_access(&utility, page, &clause)
}

/// `PageWizardController::getDoktypesAction()`.
pub(crate) fn get_doktypes(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let position = request
        .query
        .array_at(&["data", "position"])
        .cloned()
        .unwrap_or_default();
    let parent = parent_page(&shell, &position)?;
    let Some(parent_row) = accessible_page(&shell, to_int(&parent))? else {
        return Ok(forbidden());
    };
    let may_create = scope
        .user
        .borrow()
        .as_ref()
        .expect("backend user")
        .does_user_have_access(&scope.auth(), &parent_row, Permission::PAGE_NEW)?;
    if !may_create {
        return Ok(forbidden());
    }
    let items = page_type_items(&shell, parent)?;
    let utility = shell.utility();
    let schema = pages_schema(&utility)?;
    let mut result = Array::new();
    for item in items.values() {
        let Value::Array(item) = item else {
            continue;
        };
        let direct_creation = schema
            .sub_schema(&get_string(item, "value"))
            .and_then(|sub_schema| {
                sub_schema
                    .raw_configuration()
                    .at(&["creationOptions", "enableDirectRecordTypeCreation"])
                    .filter(|value| !value.is_null())
                    .map(Value::to_bool)
            })
            .unwrap_or(true);
        if !direct_creation {
            continue;
        }
        let field = |name: &str| {
            get(item, name)
                .filter(|value| !value.is_null())
                .cloned()
                .unwrap_or_else(|| Value::from(""))
        };
        result.push(map([
            ("value", field("value")),
            ("label", field("label")),
            ("icon", field("icon")),
            ("description", field("description")),
        ]));
    }
    Ok(json_response(&Value::Array(result)))
}

/// `PageWizardController::getPageDetailAction()`.
pub(crate) fn get_page_detail(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let Some(page) = get(&request.query, "pageUid").filter(|value| !value.is_null()) else {
        let error = map([(
            "error",
            Value::from("Missing required query parameter: pageUid"),
        )]);
        let mut response = json_response(&Value::Array(error));
        response.status = 400;
        return Ok(response);
    };
    let page = to_int(page);
    if page == 0 {
        return Ok(json_response(&Value::Array(map([
            ("uid", Value::Int(0)),
            ("title", Value::from(crate::page::sitename(scope))),
            ("icon", Value::from("apps-pagetree-root")),
        ]))));
    }
    let shell = Shell::new(scope, request)?;
    let Some(page) = accessible_page(&shell, page)? else {
        return Ok(forbidden());
    };
    let icon = scope
        .backend
        .icon_factory
        .get_icon_for_record("pages", &page, IconSize::Small)
        .map_err(crate::view::fluid_error)?;
    let field = |name: &str| get(&page, name).cloned().unwrap_or(Value::Null);
    Ok(json_response(&Value::Array(map([
        ("uid", field("uid")),
        ("title", field("title")),
        ("icon", Value::from(icon.identifier())),
    ]))))
}

/// `PageWizardController::getProcessedValueAction()`.
pub(crate) fn get_processed_value(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let page = get_int(&request.query, "pageUid");
    if accessible_page(&shell, page)?.is_none() {
        return Ok(forbidden());
    }
    let utility = shell.utility();
    let mut result = Array::new();
    let fields = request
        .query
        .array_at(&["fields"])
        .cloned()
        .unwrap_or_default();
    for (name, value) in fields.iter() {
        let processed = typo3_backend_utility::processed_value::get_processed_value(
            &utility,
            &typo3_backend_utility::processed_value::Request {
                table: "pages",
                column: &key_string(name),
                value: value.clone(),
                pid: page,
                ..Default::default()
            },
        )?;
        result.insert(name.clone(), processed.unwrap_or(Value::Null));
    }
    Ok(json_response(&Value::Array(result)))
}

/// `WizardController::getProviderByRequest()`: the page wizard is the only provider.
fn check_provider(request: &BackendRequest) -> Result<(), Error> {
    let mode = get_string(&request.query, "mode");
    if mode == "page_wizard" {
        return Ok(());
    }
    Err(Error::exception(
        "RuntimeException",
        1772114079,
        format!("WizardProvider \"{mode}\" not found"),
    ))
}

/// `WizardController::getConfigurationAction()`.
pub(crate) fn get_configuration(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    check_provider(request)?;
    let shell = Shell::new(scope, request)?;
    let doktype = request
        .query
        .at(&["data", "doktype"])
        .filter(|value| !value.is_null());
    let steps = match doktype {
        None => vec![map([
            ("title", Value::from("Error")),
            ("key", Value::from("error")),
            ("html", Value::from("Invalid wizard submission!")),
        ])],
        Some(doktype) => {
            let position = request
                .query
                .array_at(&["data", "position"])
                .cloned()
                .unwrap_or_default();
            let parent = to_int(&parent_page(&shell, &position)?);
            steps_for_doktype(&shell, &to_string(doktype), parent)?
        }
    };
    let steps: Array = steps
        .into_iter()
        .map(|configuration| {
            Value::Array(map([
                ("module", Value::from(STEP_MODULE)),
                ("configurationData", Value::Array(configuration)),
            ]))
        })
        .collect();
    Ok(json_response(&Value::Array(map([(
        "steps",
        Value::Array(steps),
    )]))))
}

fn pages_schema(
    utility: &typo3_backend_utility::Context<'_>,
) -> Result<std::rc::Rc<TcaSchema>, Error> {
    utility
        .schema("pages")
        .ok_or_else(|| Error::unsupported("an instance without TCA of pages"))
}

/// `WizardStep`.
struct WizardStep {
    identifier: String,
    title: String,
    fields: Vec<String>,
}

/// `TcaSchema::getWizardSteps()` of a page type.
fn wizard_steps(schema: &TcaSchema, doktype: &str) -> Result<Vec<WizardStep>, Error> {
    let Some(definitions) = schema
        .definition()
        .array_at(&["types", doktype, "wizardSteps"])
    else {
        return Ok(Vec::new());
    };
    let order = typo3_page_renderer::ordering::order_by_dependencies(definitions)
        .map_err(crate::page::page_renderer_error)?;
    let mut steps = Vec::new();
    for key in order {
        let Some(Value::Array(definition)) = definitions.get(&key) else {
            continue;
        };
        let Some(Value::Array(fields)) = get(definition, "fields") else {
            return Err(Error::exception(
                "UnexpectedValueException",
                1774356281,
                "Wizard step fields are missing",
            ));
        };
        let fields: Vec<String> = fields.values().map(to_string).collect();
        let undefined: Vec<&str> = fields
            .iter()
            .filter(|field| !schema.has_field(field))
            .map(String::as_str)
            .collect();
        if !undefined.is_empty() {
            return Err(Error::exception(
                "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedFieldException",
                1774355993,
                format!(
                    "Wizard step fields: \"{}\" are not configured in TCA schema: \"{doktype}\"",
                    undefined.join(",")
                ),
            ));
        }
        steps.push(WizardStep {
            identifier: key_string(&key),
            title: get_string(definition, "title"),
            fields: schema
                .fields()
                .iter()
                .map(|field| field.name.clone())
                .filter(|name| fields.contains(name))
                .collect(),
        });
    }
    Ok(steps)
}

/// The names of the required fields of a schema.
pub(crate) fn required_fields(schema: &TcaSchema) -> Vec<String> {
    schema
        .fields()
        .iter()
        .filter(|field| {
            field
                .config("required")
                .filter(|value| !value.is_null())
                .map_or(field.is_type("uuid"), Value::to_bool)
        })
        .map(|field| field.name.clone())
        .collect()
}

/// `PageWizardStepBuilder::getStepsForDokType()`: the configuration data of the steps.
fn steps_for_doktype(
    shell: &Shell<'_, '_>,
    doktype: &str,
    parent: i64,
) -> Result<Vec<Array>, Error> {
    let engine = FormEngine::new(shell);
    let Some(schema) = pages_schema(&engine.utility)?.sub_schema(doktype) else {
        return Err(Error::exception(
            "RuntimeException",
            1773673880,
            "Requested doktype is missing.",
        ));
    };
    let mut required = required_fields(&schema);
    let new_id = unique_id("NEW");
    let mut steps = Vec::new();
    for step in wizard_steps(&schema, doktype)? {
        required.retain(|field| !step.fields.contains(field));
        let data = form_data(&engine, doktype, parent, &step, &new_id)?;
        steps.push(build_step(&engine, &step, &data)?);
    }
    if !required.is_empty() {
        let step = WizardStep {
            identifier: "requiredFields".into(),
            title: shell.sl("core.wizard:wizard.step.required")?,
            fields: required,
        };
        let data = form_data(&engine, doktype, parent, &step, &new_id)?;
        let columns = data.array(&["processedTca", "columns"]);
        if step
            .fields
            .iter()
            .any(|field| get(&columns, field).is_some())
        {
            steps.push(build_step(&engine, &step, &data)?);
        }
    }
    Ok(steps)
}

/// `PageWizardStepBuilder::getFormData()`.
fn form_data(
    engine: &FormEngine<'_, '_, '_>,
    doktype: &str,
    parent: i64,
    step: &WizardStep,
    new_id: &str,
) -> Result<crate::form_engine::FormData, Error> {
    let fields = step.fields.join(",");
    let mut tca = engine.tca("pages").unwrap_or_default();
    tca.set_at(&["types", doktype, "showitem"], fields.as_str());
    let mut data = engine.compile(CompilerInput {
        table: "pages".into(),
        vanilla_uid: Value::Int(parent),
        command: "new".into(),
        return_url: None,
        default_values: None,
        override_values: None,
        extra: map([
            ("recordTypeValue", Value::from(doktype)),
            ("processedTca", Value::Array(tca)),
            (
                "databaseRow",
                Value::Array(map([("uid", Value::from(new_id))])),
            ),
        ]),
    })?;
    data.set(&["renderType"], "listOfFieldsContainer");
    data.set(&["fieldListToRender"], fields);
    Ok(data)
}

/// `PageWizardStepBuilder::buildStep()`.
fn build_step(
    engine: &FormEngine<'_, '_, '_>,
    step: &WizardStep,
    data: &crate::form_engine::FormData,
) -> Result<Array, Error> {
    let result = engine.render(data)?;
    let mut initialize = module("@typo3/backend/form-engine.js");
    initialize.invoke(
        Some("initialize"),
        vec![Value::from(
            engine.uri("wizard_element_browser", &Array::new())?,
        )],
    );
    let modules: Array = std::iter::once(&initialize)
        .chain(&result.java_script_modules)
        .map(|module| Value::Array(module.state()))
        .collect();
    let labels: Array = data
        .array(&["processedTca", "columns"])
        .iter()
        .map(|(name, column)| {
            let label = match column {
                Value::Array(column) => get(column, "label").cloned(),
                _ => None,
            };
            (name.clone(), label.unwrap_or_else(|| Value::from("")))
        })
        .collect();
    Ok(map([
        ("title", Value::from(engine.sl(&step.title)?)),
        ("key", Value::from(step.identifier.as_str())),
        (
            "html",
            Value::from(format!(
                "<form name=\"editform\">{}<input type=\"submit\" hidden></form>",
                result.html
            )),
        ),
        ("modules", Value::Array(modules)),
        ("labels", Value::Array(labels)),
    ]))
}

/// The hook `CreateSiteConfiguration` writes a site configuration for new pages on the root
/// level, which the running instance cannot take up.
pub(crate) fn check_site_creation(parent: i64, doktype: &str) -> Result<(), Error> {
    if parent == 0 && matches!(doktype, "1" | "3" | "4") {
        return Err(Error::unsupported(
            "creating the site configuration of a new page on the root level",
        ));
    }
    Ok(())
}

/// `SubmissionResult::createErrorResult()`.
fn error_result(errors: impl IntoIterator<Item = impl Into<Value>>) -> Response {
    let errors: Array = errors.into_iter().map(Into::into).collect();
    json_response(&Value::Array(map([
        ("success", Value::Bool(false)),
        ("errors", Value::Array(errors)),
    ])))
}

/// `WizardController::submitDataAction()` with `PageWizardProvider::handleSubmit()`.
pub(crate) fn submit_data(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    check_provider(request)?;
    let shell = Shell::new(scope, request)?;
    let body = request.body.clone().unwrap_or_default();
    let isset = |keys: &[&str]| body.at(keys).filter(|value| !value.is_null());
    let Some(page_data) = isset(&["data", "pages"]) else {
        return Ok(error_result(["No data was submitted."]));
    };
    let Value::Array(page_data) = page_data else {
        return Err(Error::unsupported("a page wizard submission without array"));
    };
    let Some(placeholder) = page_data.iter().next().map(|(key, _)| key_string(key)) else {
        return Err(Error::unsupported("an empty page wizard submission"));
    };
    let Some(page) = isset(&["position", "pageUid"]) else {
        return Ok(error_result(["Page position is not set"]));
    };
    let page = to_int(page);
    let after = isset(&["position", "insertPosition"])
        .is_some_and(|position| to_string(position) == "after");
    let Some(doktype) = isset(&["doktype"]) else {
        return Ok(error_result(["Doktype is not set"]));
    };
    let parent = if after {
        to_int(&parent_page(
            &shell,
            &map([
                ("pageUid", Value::Int(page)),
                ("insertPosition", Value::from("after")),
            ]),
        )?)
    } else {
        page
    };
    check_site_creation(parent, &to_string(doktype))?;
    let mut data_map = map([("pages", Value::Array(page_data.clone()))]);
    data_map.set_at(
        &["pages", &placeholder, "pid"],
        if after { -page } else { page },
    );
    data_map.set_at(&["pages", &placeholder, "doktype"], to_string(doktype));
    let (errors, new_page) = with_data_handler(&shell, |data_handler| {
        data_handler
            .start(data_map, Array::new())
            .map_err(data_handler_error)?;
        data_handler.process_datamap().map_err(data_handler_error)?;
        Ok((
            data_handler.error_log().to_vec(),
            get(&data_handler.state.subst_new_with_ids, &placeholder).cloned(),
        ))
    })?;
    if !errors.is_empty() {
        return Ok(error_result(errors));
    }
    let url = shell.uri(
        "web_layout",
        &map([("id", new_page.unwrap_or(Value::Null))]),
    )?;
    let label = |key: &str| -> Result<Value, Error> {
        Ok(shell
            .language()
            .translate(key, "backend.wizards.page", &Array::new(), None)
            .map_err(crate::controller::localization_error)?
            .map_or(Value::Null, Value::from))
    };
    let finisher = map([
        ("identifier", Value::from("redirect")),
        (
            "module",
            Value::from("@typo3/backend/wizard/finisher/redirect-finisher.js"),
        ),
        (
            "data",
            Value::Array(map([
                ("url", Value::from(url)),
                (
                    "resetButtonTitle",
                    label("page_wizard.button.create_another_page")?,
                ),
            ])),
        ),
        (
            "labels",
            Value::Array(map([
                ("successTitle", label("page_wizard.success.title")?),
                (
                    "successDescription",
                    label("page_wizard.success.description")?,
                ),
            ])),
        ),
    ]);
    Ok(json_response(&Value::Array(map([
        ("success", Value::Bool(true)),
        ("finisher", Value::Array(finisher)),
    ]))))
}
