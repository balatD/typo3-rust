//! `EditFileController` of `typo3/cms-filelist` (`file_edit`): text files in a FormEngine form,
//! with the code editor of `InitializeCodeEditorInEditFileForm`.

use std::rc::Rc;

use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_resource::factory::FileOrFolder;

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{FLASH_MESSAGES, enqueue_in_session};
use crate::fal::fal_error;
use crate::form_engine::{FormData, FormEngine};
use crate::page_context::BackendSite;
use crate::php::to_string;
use crate::shell::Shell;
use crate::template::{Button, InputButton, LinkButton, ModuleTemplate};
use crate::view::fluid_error;

const CORE: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:";

fn parameter(request: &BackendRequest, name: &str) -> Option<Value> {
    request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from(name)))
        .or_else(|| request.query.get(&Key::from(name)))
        .cloned()
}

/// `EditFileController::mainAction()`.
pub(crate) fn main_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut view = ModuleTemplate::new(&shell, "file_edit")?;
    let fal = crate::fal::fal(&shell)?;
    let combined_identifier = parameter(request, "target")
        .map(|value| to_string(&value))
        .unwrap_or_default();
    let file = match typo3_resource::factory::retrieve_file_or_folder_object(
        &fal.fal,
        &combined_identifier,
    )
    .map_err(fal_error)?
    {
        Some(FileOrFolder::File(file)) => file,
        _ => {
            return Err(Error::exception(
                "TYPO3\\CMS\\Core\\Resource\\Exception\\InvalidFileException",
                1294586841,
                format!(
                    "Referenced target \"{combined_identifier}\" could not be resolved to a valid file"
                ),
            ));
        }
    };
    let typo3_resource::AnyFile::File(file) = file else {
        return Err(Error::unsupported("editing processed files or file references"));
    };
    if file.storage().is_fallback_storage() {
        return Err(Error::exception(
            "TYPO3\\CMS\\Core\\Resource\\Exception\\InsufficientFileAccessPermissionsException",
            1375889832,
            "You are not allowed to access files outside your storages",
        ));
    }
    let parent = file.parent_folder(&fal.fal).map_err(fal_error)?;
    let return_url = match parameter(request, "returnUrl") {
        Some(url) => to_string(&url),
        None => shell.uri(
            "media_management",
            &[("id", Value::from(parent.combined_identifier()))]
                .into_iter()
                .collect(),
        )?,
    };
    let return_url = crate::edit_document::sanitize_local_url(scope, request, &return_url)?;
    if !file.is_text_file(&fal.fal) {
        let message = FlashMessage {
            message: format!(
                "Files with that extension are not editable. Allowed extensions are: {}",
                scope.sys_string(&["textfile_ext"])
            ),
            title: String::new(),
            severity: Severity::Error,
            store_in_session: true,
        };
        enqueue_in_session(&shell, FLASH_MESSAGES, message)?;
        return Ok(Response::new(400).with_header("location", &return_url));
    }
    // addDocHeaderButtons()
    let save = InputButton {
        name: "_savedok".into(),
        value: "1".into(),
        title: shell.sl("LLL:EXT:filelist/Resources/Private/Language/locallang.xlf:file_edit.php.submit")?,
        form: "EditFileController".into(),
        show_label_text: true,
        ..Default::default()
    }
    .with_icon(icon(&shell, "actions-document-save")?);
    view.doc_header.add_button(Button::Input(save), "left", 20);
    let close = LinkButton {
        href: return_url.clone(),
        title: shell.sl(&format!("{CORE}labels.close"))?,
        icon: Some(icon(&shell, "actions-close")?),
        show_label_text: true,
        ..Default::default()
    };
    view.doc_header.add_button(Button::Link(close), "left", 10);

    let label = format!(
        "{} {}",
        crate::php::htmlspecialchars(
            &shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_common.xlf:file")?
        ),
        crate::php::htmlspecialchars(&combined_identifier)
    );
    let contents = file.contents(&fal.fal).map_err(fal_error)?;
    let redirect = shell.uri(
        "file_edit",
        &[
            ("target", Value::from(combined_identifier.as_str())),
            ("returnUrl", Value::from(return_url.as_str())),
        ]
        .into_iter()
        .collect(),
    )?;
    // InitializeCodeEditorInEditFileForm: the mode bound to the extension, else the default mode
    let extension = file.extension().to_string();
    let modes = scope
        .backend
        .configuration
        .code_editor
        .array_at(&["modes"])
        .cloned()
        .unwrap_or_default();
    let bound = modes.iter().find_map(|(format_code, mode)| match mode {
        Value::Array(mode) => match mode.get(&Key::from("extensions")) {
            Some(Value::Array(extensions))
                if extensions
                    .values()
                    .any(|value| matches!(value, Value::String(_)) && to_string(value) == extension) =>
            {
                Some(crate::php::key_string(format_code))
            }
            _ => None,
        },
        _ => None,
    });
    let format = match bound {
        Some(format) => format,
        None => modes
            .iter()
            .filter(|(_, mode)| match mode {
                Value::Array(mode) => mode.get(&Key::from("default")).is_some_and(Value::to_bool),
                _ => false,
            })
            .map(|(format_code, _)| crate::php::key_string(format_code))
            .last()
            .ok_or_else(|| Error::engine("no default mode of the code editor"))?,
    };

    let hidden: Array = [("type", "input"), ("renderType", "hidden")]
        .into_iter()
        .map(|(key, value)| (key, Value::from(value)))
        .collect();
    let mut hidden_column = Array::new();
    hidden_column.insert("config", hidden);
    let data_config: Array = [
        ("type", Value::from("text")),
        ("cols", Value::Int(48)),
        ("wrap", Value::from("off")),
        ("enableTabulator", Value::Bool(true)),
        ("fixedFont", Value::Bool(true)),
        ("renderType", Value::from("codeEditor")),
        ("format", Value::from(format.as_str())),
    ]
    .into_iter()
    .collect();
    let mut data_column = Array::new();
    data_column.insert("label", label);
    data_column.insert("config", data_config);
    let mut columns = Array::new();
    columns.insert("data", data_column);
    columns.insert("target", hidden_column.clone());
    columns.insert("redirect", hidden_column);
    let mut showitem = Array::new();
    showitem.insert("showitem", "data,target,redirect");
    let mut types = Array::new();
    types.insert(Key::Int(1), showitem);
    let mut processed_tca = Array::new();
    processed_tca.insert("columns", columns);
    processed_tca.insert("types", types);
    let database_row: Array = [
        ("uid", Value::Int(0)),
        (
            "data",
            Value::from(String::from_utf8_lossy(&contents).into_owned()),
        ),
        ("target", Value::Int(file.uid())),
        ("redirect", Value::from(redirect.as_str())),
    ]
    .into_iter()
    .collect();
    let mut data = Array::new();
    data.insert("databaseRow", database_row);
    data.insert("tableName", "editfile");
    data.insert("processedTca", processed_tca);
    data.insert("recordTypeValue", Value::Int(1));
    data.insert("inlineStructure", Value::Array(Array::new()));
    data.insert("renderType", "fullRecordContainer");
    let engine = FormEngine::new(&shell);
    // the listener registered the code editor configuration once before the element does
    engine.code_editor_registrations.set(1);
    let result = engine.render(&FormData {
        data,
        site: Rc::new(BackendSite::Null),
    })?;
    crate::edit_document::add_assets(&shell, std::slice::from_ref(&result))?;
    let variables: Array = [
        (
            "moduleUrlTceFile",
            Value::from(shell.uri("tce_file", &Array::new())?),
        ),
        ("fileName", Value::from(file.name())),
        ("form", Value::from(result.html.as_str())),
    ]
    .into_iter()
    .collect();
    view.render_response(Some("File/EditFile"), None, variables)
}

fn icon(shell: &Shell<'_, '_>, identifier: &str) -> Result<Rc<typo3_fluid_typo3::icon::Icon>, Error> {
    shell
        .scope
        .backend
        .icon_factory
        .get_icon(identifier, IconSize::Small, None, None)
        .map_err(fluid_error)
}
