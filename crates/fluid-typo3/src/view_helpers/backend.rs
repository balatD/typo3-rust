//! The `be:` ViewHelpers (`TYPO3\CMS\Backend\ViewHelpers`).

use std::rc::Rc;

use typo3_fluid::view_helper::{ArgumentDefinitions, render_condition};
use typo3_fluid::view_helpers::register_condition_arguments;
use typo3_fluid::{Exception, Invocation, TagBased, ViewHelper};
use typo3_php::{Array, Key, Object, Value};

use super::link::tag_based;
use super::{arg, arg_default, arg_required, class, request, services, string};
use crate::Result;
use crate::context::Services;
use crate::icon::IconSize;
use crate::php::{hsc, to_int};
use crate::resource::{FalProvider, files_of, fluid_error};

/// `be:avatar`.
#[derive(Default)]
pub struct Avatar;

fn database_row(row: typo3_database::Row) -> Array {
    row.into_iter()
        .map(|(name, value)| {
            let value = match value {
                typo3_database::Value::Null => Value::Null,
                typo3_database::Value::Int(i) => Value::Int(i),
                typo3_database::Value::Float(f) => Value::Float(f),
                typo3_database::Value::Text(s) => Value::from(s),
                typo3_database::Value::Bool(b) => Value::Bool(b),
                typo3_database::Value::Blob(b) => Value::String(b),
            };
            (name, value)
        })
        .collect()
}

impl ViewHelper for Avatar {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\AvatarViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_default(
            arguments,
            "backendUser",
            "int",
            "uid of the backend user",
            0,
        )?;
        arg_default(
            arguments,
            "size",
            "int",
            "width and height of the image",
            32,
        )?;
        arg_default(
            arguments,
            "showIcon",
            "bool",
            "show the record icon as well",
            false,
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let uid = to_int(&this.argument("backendUser"));
        let user = if uid > 0 {
            let Some(connection) = &services.connection else {
                return Err(crate::unsupported(
                    "be:avatar of other users without database",
                ));
            };
            let rows = connection
                .fetch_all(
                    "SELECT * FROM be_users WHERE uid = :uid",
                    &[(":uid".to_string(), typo3_database::Value::Int(uid))],
                )
                .map_err(|error| {
                    Exception::new("RuntimeException", error.message, error.code as i64)
                })?;
            match rows.into_iter().next() {
                Some(row) => database_row(row),
                None => return Ok(Value::from("")),
            }
        } else {
            match &services.backend_user {
                Some(user) => user.user.clone(),
                None => {
                    return Err(Exception::new(
                        "TypeError",
                        "TYPO3\\CMS\\Backend\\Backend\\Avatar\\Avatar::getBackendUser(): Return value must be of type TYPO3\\CMS\\Core\\Authentication\\BackendUserAuthentication, null returned",
                        0,
                    ));
                }
            }
        };
        let size = to_int(&this.argument("size"));
        let show_icon = this.argument("showIcon").to_bool();
        let context = this.rendering_context();
        Ok(Value::from(render_avatar(
            || files_of(&context),
            &services,
            request(this).as_deref(),
            &user,
            size,
            show_icon,
        )?))
    }
}

/// `DefaultAvatarProvider::getAvatarFileUid()`: the `sys_file` uid of the image of a backend
/// user, 0 without one.
pub fn avatar_file_uid(connection: &typo3_database::Connection, user: i64) -> Result<i64> {
    let rows = connection
        .fetch_all(
            "SELECT uid_local FROM sys_file_reference WHERE tablenames = 'be_users' AND fieldname = 'avatar' AND uid_foreign = :user AND deleted = 0 AND hidden = 0",
            &[(":user".to_string(), typo3_database::Value::Int(user))],
        )
        .map_err(|error| Exception::new("RuntimeException", error.message, error.code as i64))?;
    Ok(rows
        .first()
        .and_then(|row| row.get("uid_local"))
        .map_or(0, typo3_database::Value::as_int))
}

/// `DefaultAvatarProvider::getImage()`: URL, width and height of the image of a backend user.
pub fn avatar_image(
    connection: &typo3_database::Connection,
    fal: &typo3_resource::Fal,
    user: i64,
    size: i64,
) -> Result<Option<(String, i64, i64)>> {
    let file = avatar_file_uid(connection, user)?;
    if file == 0 {
        return Ok(None);
    }
    let file = match typo3_resource::factory::get_file_object(fal, file, None) {
        Ok(file) => file,
        Err(typo3_resource::Error::Exception { class, .. })
            if class.ends_with("\\FileDoesNotExistException") =>
        {
            return Ok(None);
        }
        Err(error) => return Err(fluid_error(error)),
    };
    let instructions: Array = [
        ("width", format!("{size}c").as_str()),
        ("height", format!("{size}c").as_str()),
    ]
    .into_iter()
    .collect();
    let processed = file
        .process(
            fal,
            typo3_resource::processing::CONTEXT_IMAGE_CROP_SCALE_MASK,
            &instructions,
        )
        .map_err(fluid_error)?;
    let url = processed.public_url(fal).map_err(fluid_error)?;
    let Some(url) = url.filter(|url| !url.is_empty() && url != "0") else {
        return Ok(None);
    };
    let dimension = |name: &str| {
        processed
            .property(fal, name)
            .map(|value| to_int(&value))
            .map_err(fluid_error)
    };
    Ok(Some((url, dimension("width")?, dimension("height")?)))
}

/// The URL of the avatar of users without image.
fn default_avatar(
    services: &Services,
    request: Option<&crate::context::Request>,
) -> Result<String> {
    let resource = services
        .resources
        .create_public_resource(
            "EXT:core/Resources/Public/Icons/T3Icons/svgs/avatar/avatar-default.svg",
        )
        .map_err(crate::resource_error)?;
    services
        .resources
        .generate_uri(
            &resource,
            request.map(|r| r.resource_request()).as_ref(),
            &Default::default(),
        )
        .map_err(crate::resource_error)
}

/// `Avatar::render()`.
pub fn render_avatar(
    files: impl FnOnce() -> Result<Rc<dyn FalProvider>>,
    services: &Services,
    request: Option<&crate::context::Request>,
    user: &Array,
    size: i64,
    show_icon: bool,
) -> Result<String> {
    let uid = user.get(&Key::from("uid")).map_or(0, to_int);
    let image = match &services.connection {
        Some(connection) if avatar_file_uid(connection, uid)? != 0 => {
            let files = files()?;
            avatar_image(connection, &files.fal(), uid, size)?
        }
        _ => None,
    };
    let icon = if show_icon {
        services
            .icon_factory
            .get_icon_for_record("be_users", user, IconSize::Small)?
            .render(None)?
    } else {
        String::new()
    };
    let (url, width, height) = match image {
        Some(image) => image,
        None => (default_avatar(services, request)?, size, size),
    };
    let image = format!(
        "<img src=\"{}\" width=\"{width}\" height=\"{height}\" alt=\"\" aria-hidden=\"true\" loading=\"lazy\" />",
        hsc(&url)
    );
    Ok(format!(
        "<span class=\"avatar\" style=\"--avatar-size: {size}px;\"><span class=\"avatar-image\">{image}</span>{}</span>",
        if show_icon {
            format!("<span class=\"avatar-icon\">{icon}</span>")
        } else {
            String::new()
        }
    ))
}

/// `be:languageColumn`: the column of a language column's grid by colPos. The page module
/// passes its grid objects as arrays (`grid.columns` by colPos).
#[derive(Default)]
pub struct LanguageColumn;

impl ViewHelper for LanguageColumn {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\LanguageColumnViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(
            arguments,
            "languageColumn",
            "array",
            "Language column object which is context for column",
        )?;
        arg_required(
            arguments,
            "columnNumber",
            "int",
            "Number (colPos) of column within LanguageColumn to be returned",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let column = to_int(&this.argument("columnNumber"));
        let Value::Array(language_column) = this.argument("languageColumn") else {
            return Err(crate::unsupported("the page layout grid (LanguageColumn)"));
        };
        let columns = match language_column.get(&Key::from("grid")) {
            Some(Value::Array(grid)) => match grid.get(&Key::from("columns")) {
                Some(Value::Array(columns)) => columns.clone(),
                _ => Array::new(),
            },
            _ => Array::new(),
        };
        Ok(columns
            .get(&Key::Int(column))
            .cloned()
            .unwrap_or(Value::Null))
    }
}

/// `be:link.documentation`.
pub struct DocumentationLink {
    tag: TagBased,
}

impl Default for DocumentationLink {
    fn default() -> Self {
        Self {
            tag: TagBased::new("a"),
        }
    }
}

impl ViewHelper for DocumentationLink {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\Link\\DocumentationViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        arg_required(
            arguments,
            "identifier",
            "string",
            "the documentation permalink identifier as displayed in the modal link popup of any rendered documentation manual",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let identifier = string(&this.argument("identifier"))?;
        if identifier.contains('@') {
            return Err(Exception::new(
                "InvalidArgumentException",
                "The identifier must not contain the \"@\" character.",
                1728643940,
            ));
        }
        let href = format!("https://docs.typo3.org/permalink/{identifier}@14.3");
        let content = this.render_children()?;
        let mut tag = self.tag.tag();
        tag.add_attribute("href", &Value::from(href), true)?;
        tag.add_attribute("target", &Value::from("_blank"), true)?;
        tag.add_attribute("rel", &Value::from("noreferrer"), true)?;
        tag.set_content(Some(crate::php::value_to_bytes(&content)?));
        tag.force_closing_tag(true);
        Ok(Value::String(tag.render()))
    }
}

/// The `record_edit` parameters of the edit and new record ViewHelpers.
fn record_parameters(this: &Invocation, uid_key: Value, mode: &str) -> Result<Array> {
    let request = request(this);
    let mut return_url = this.argument("returnUrl");
    if !return_url.to_bool()
        && let Some(request) = &request
    {
        return_url = Value::from(request.normalized_params.request_uri.as_str());
    }
    let table = string(&this.argument("table"))?;
    let key = match uid_key {
        Value::Int(i) => Key::Int(i),
        other => Key::from(string(&other)?.as_str()),
    };
    let records: Array = [(key, Value::from(mode))].into_iter().collect();
    let edit: Array = [(Key::from(table.as_str()), Value::Array(records))]
        .into_iter()
        .collect();
    let module = this.argument("module");
    let module = if module.to_bool() {
        module
    } else {
        Value::from(request.and_then(|r| r.module.clone()).unwrap_or_default())
    };
    let mut parameters: Array = [
        ("edit", Value::Array(edit)),
        ("module", module),
        ("returnUrl", return_url),
    ]
    .into_iter()
    .collect();
    if mode == "edit" {
        let fields = this.argument("fields");
        if fields.to_bool() {
            let list: Array = crate::php::trim_explode(",", &string(&fields)?, true)
                .into_iter()
                .collect();
            let columns: Array = [(Key::from(table.as_str()), Value::Array(list))]
                .into_iter()
                .collect();
            parameters.insert("columnsOnly", Value::Array(columns));
        }
    } else {
        let defaults = this.argument("defaultValues");
        if defaults.to_bool() {
            parameters.insert("defVals", defaults);
        }
    }
    Ok(parameters)
}

fn build_uri(this: &Invocation, route: &str, parameters: &Array) -> Result<String> {
    let services = services(this)?;
    let Some(builder) = services.backend_uri_builder.clone() else {
        return Err(crate::unsupported(
            "backend routes without BackendUriBuilder",
        ));
    };
    builder.build_uri_from_route(route, parameters, "absolute")
}

fn edit_record_arguments(arguments: &mut ArgumentDefinitions, link: bool) -> Result<()> {
    if link {
        TagBased::register_arguments(arguments)?;
    }
    let uid = if link {
        "uid of record to be edited"
    } else {
        "uid of record to be edited, 0 for creation"
    };
    arg_required(arguments, "uid", "int", uid)?;
    arg_required(arguments, "table", "string", "target database table")?;
    arg(
        arguments,
        "fields",
        "string",
        "Edit only these fields (comma separated list)",
    )?;
    arg_default(
        arguments,
        "module",
        "string",
        if link {
            "Set module identifier for context - marking as active when editing the record"
        } else {
            "Set module identifier for context - marking as acitve when editing the record"
        },
        "",
    )?;
    arg_default(
        arguments,
        "returnUrl",
        "string",
        "return to this URL after closing the edit dialog",
        "",
    )?;
    if link {
        arg_default(
            arguments,
            "contextual",
            "bool",
            "Render a contextual edit trigger instead of a classic edit link",
            false,
        )?;
    }
    Ok(())
}

/// `be:link.editRecord`.
pub struct EditRecordLink {
    tag: TagBased,
}

impl Default for EditRecordLink {
    fn default() -> Self {
        Self {
            tag: TagBased::new("a"),
        }
    }
}

impl ViewHelper for EditRecordLink {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\Link\\EditRecordViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        edit_record_arguments(arguments, true)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let uid = to_int(&this.argument("uid"));
        if uid < 1 {
            return Err(Exception::invalid_argument_value(
                format!("Uid must be a positive integer, {uid} given."),
                1526127158,
            ));
        }
        let parameters = record_parameters(this, Value::Int(uid), "edit")?;
        if this.argument("contextual").to_bool() {
            let services = services(this)?;
            services
                .page_renderer
                .borrow_mut()
                .load_java_script_module("@typo3/backend/element/contextual-record-edit-trigger.js")
                .map_err(crate::resource_error)?;
            let contextual = build_uri(this, "record_edit_contextual", &parameters)?;
            let edit = build_uri(this, "record_edit", &parameters)?;
            let mut tag = self.tag.tag();
            tag.set_tag_name("typo3-backend-contextual-record-edit-trigger");
            tag.add_attribute("url", &Value::from(contextual), true)?;
            tag.add_attribute("edit-url", &Value::from(edit), true)?;
            tag.add_attribute("context", &this.argument("table"), true)?;
        } else {
            let uri = build_uri(this, "record_edit", &parameters)?;
            self.tag
                .tag()
                .add_attribute("href", &Value::from(uri), true)?;
        }
        let content = string(&this.render_children()?)?;
        let mut tag = self.tag.tag();
        tag.set_content(Some(content.into_bytes()));
        tag.force_closing_tag(true);
        Ok(Value::String(tag.render()))
    }
}

/// `be:uri.editRecord`.
#[derive(Default)]
pub struct EditRecordUri;

impl ViewHelper for EditRecordUri {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\Uri\\EditRecordViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        edit_record_arguments(arguments, false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let uid = to_int(&this.argument("uid"));
        if uid < 1 {
            return Err(Exception::invalid_argument_value(
                format!("Uid must be a positive integer, {uid} given."),
                1526128259,
            ));
        }
        let parameters = record_parameters(this, Value::Int(uid), "edit")?;
        Ok(Value::from(build_uri(this, "record_edit", &parameters)?))
    }
}

fn new_record_arguments(arguments: &mut ArgumentDefinitions, link: bool) -> Result<()> {
    if link {
        TagBased::register_arguments(arguments)?;
    }
    arg(
        arguments,
        "uid",
        "int",
        "uid < 0 will insert the record after the given uid",
    )?;
    arg(
        arguments,
        "pid",
        "int",
        "the page id where the record will be created",
    )?;
    arg_required(arguments, "table", "string", "target database table")?;
    arg_default(
        arguments,
        "module",
        "string",
        "Set module identifier for context - marking as acitve when editing the record",
        "",
    )?;
    arg_default(
        arguments,
        "returnUrl",
        "string",
        if link {
            "return to this URL after closing the new record dialog"
        } else {
            "return to this URL after closing the edit dialog"
        },
        "",
    )?;
    arg_default(
        arguments,
        "defaultValues",
        "array",
        "default values for fields of the new record",
        Array::new(),
    )
}

/// The checks and parameters of the new record ViewHelpers.
fn new_record_parameters(this: &Invocation, codes: (i64, i64)) -> Result<Array> {
    let uid = this.argument("uid");
    let pid = this.argument("pid");
    if uid.to_bool() && pid.to_bool() {
        return Err(Exception::new(
            typo3_fluid::error::INVALID_ARGUMENT_EXCEPTION,
            "Can't handle both uid and pid for new records",
            codes.0,
        ));
    }
    if !uid.is_null() && to_int(&uid) >= 0 {
        return Err(Exception::invalid_argument_value(
            format!("Uid must be negative integer, {} given", to_int(&uid)),
            codes.1,
        ));
    }
    let key = if !uid.is_null() {
        uid
    } else if !pid.is_null() {
        pid
    } else {
        Value::Int(0)
    };
    record_parameters(this, Value::Int(to_int(&key)), "new")
}

/// `be:link.newRecord`.
pub struct NewRecordLink {
    tag: TagBased,
}

impl Default for NewRecordLink {
    fn default() -> Self {
        Self {
            tag: TagBased::new("a"),
        }
    }
}

impl ViewHelper for NewRecordLink {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\Link\\NewRecordViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        new_record_arguments(arguments, true)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let parameters = new_record_parameters(this, (1526129969, 1526134901))?;
        let uri = build_uri(this, "record_edit", &parameters)?;
        let content = string(&this.render_children()?)?;
        let mut tag = self.tag.tag();
        tag.add_attribute("href", &Value::from(uri), true)?;
        tag.set_content(Some(content.into_bytes()));
        tag.force_closing_tag(true);
        Ok(Value::String(tag.render()))
    }
}

/// `be:uri.newRecord`.
pub struct NewRecordUri {
    tag: TagBased,
}

impl Default for NewRecordUri {
    fn default() -> Self {
        Self {
            tag: TagBased::new("div"),
        }
    }
}

impl ViewHelper for NewRecordUri {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\Uri\\NewRecordViewHelper");
    tag_based!();

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        new_record_arguments(arguments, false)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let parameters = new_record_parameters(this, (1526136338, 1526136362))?;
        Ok(Value::from(build_uri(this, "record_edit", &parameters)?))
    }
}

/// `GeneralUtility::explodeUrl2Array()`.
fn explode_url_to_array(query: &str) -> Array {
    let mut output = Array::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = url_decode(key);
        if key.is_empty() {
            continue;
        }
        output.insert(Key::from(key.as_str()), Value::from(url_decode(value)));
    }
    output
}

/// `urldecode()`.
fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit) =>
            {
                out.push(
                    u8::from_str_radix(
                        std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("0"),
                        16,
                    )
                    .unwrap_or(0),
                );
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `be:moduleLink`.
#[derive(Default)]
pub struct ModuleLink;

impl ViewHelper for ModuleLink {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\ModuleLinkViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(arguments, "route", "string", "The route to link to")?;
        arg_default(
            arguments,
            "arguments",
            "array",
            "Additional link arguments (e.g. id or returnUrl)",
            Array::new(),
        )?;
        arg(
            arguments,
            "query",
            "string",
            "Additional link arguments as string  (e.g. id or returnUrl)",
        )?;
        arg(
            arguments,
            "currentUrlParameterName",
            "string",
            "Add current URL as given parameter",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let mut parameters = typo3_php::operators::to_array(&this.argument("arguments"));
        let query = this.argument("query");
        if !query.is_null() {
            let exploded = explode_url_to_array(&string(&query)?);
            parameters = merge_recursive_with_overrule(&parameters, &exploded);
        }
        let name = this.argument("currentUrlParameterName");
        if name.to_bool() {
            let name = string(&name)?;
            let given = typo3_php::operators::to_array(&this.argument("arguments"));
            let empty = !given
                .get(&Key::from(name.as_str()))
                .is_some_and(Value::to_bool);
            if empty && let Some(request) = request(this) {
                parameters.insert(
                    Key::from(name.as_str()),
                    Value::from(request.normalized_params.request_uri.as_str()),
                );
            }
        }
        let route = string(&this.argument("route"))?;
        Ok(Value::from(build_uri(this, &route, &parameters)?))
    }
}

/// `ArrayUtility::mergeRecursiveWithOverrule()` with the defaults (empty values overrule).
fn merge_recursive_with_overrule(original: &Array, overrule: &Array) -> Array {
    let mut result = original.clone();
    for (key, value) in overrule.iter() {
        match (result.get(key), value) {
            (Some(Value::Array(existing)), Value::Array(nested)) => {
                let merged = merge_recursive_with_overrule(existing, nested);
                result.insert(key.clone(), Value::Array(merged));
            }
            _ => result.insert(key.clone(), value.clone()),
        }
    }
    result
}

/// `MfaProviderPropertyManager` of the logged-in backend user.
struct MfaPropertyManager {
    entry: Option<Array>,
}

impl Object for MfaPropertyManager {
    fn class_name(&self) -> &str {
        "TYPO3\\CMS\\Core\\Authentication\\Mfa\\MfaProviderPropertyManager"
    }

    fn has_method(&self, name: &str) -> bool {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "hasproviderentry" | "hasproperty" | "getproperty" | "getproperties"
        )
    }

    fn call_method(
        &self,
        name: &str,
        arguments: Vec<Value>,
    ) -> std::result::Result<Value, typo3_php::Error> {
        let properties = self.entry.clone().unwrap_or_default();
        let key = arguments.first().cloned().unwrap_or(Value::Null);
        let key = match &key {
            Value::String(s) => Key::from_bytes(s),
            Value::Int(i) => Key::Int(*i),
            _ => Key::from(""),
        };
        Ok(match name.to_ascii_lowercase().as_str() {
            "hasproviderentry" => Value::Bool(self.entry.is_some()),
            "hasproperty" => Value::Bool(properties.get(&key).is_some_and(|v| !v.is_null())),
            "getproperty" => properties
                .get(&key)
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or_else(|| arguments.get(1).cloned().unwrap_or(Value::Null)),
            _ => Value::Array(properties),
        })
    }
}

/// `be:mfa.ifHasState`.
#[derive(Default)]
pub struct MfaIfHasState;

impl ViewHelper for MfaIfHasState {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\Mfa\\IfHasStateViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        register_condition_arguments(arguments)?;
        arg_required(
            arguments,
            "state",
            "string",
            "The state to check for (e.g. active or locked)",
        )?;
        arg_required(
            arguments,
            "provider",
            "TYPO3\\CMS\\Core\\Authentication\\Mfa\\MfaProviderManifestInterface",
            "The provider in question",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let state = string(&this.argument("state"))?;
        let method = format!(
            "is{}",
            String::from_utf8_lossy(&typo3_php::string::ucfirst(state.as_bytes()))
        );
        let Value::Object(provider) = this.argument("provider") else {
            return render_condition(this, false);
        };
        let identifier = string(&provider.call_method("getIdentifier", Vec::new())?)?;
        let mfa = services
            .backend_user
            .as_ref()
            .and_then(|user| user.user.get(&Key::from("mfa")).cloned())
            .map(|mfa| string(&mfa))
            .transpose()?
            .unwrap_or_default();
        let decoded: serde_json::Value =
            serde_json::from_str(&mfa).unwrap_or(serde_json::Value::Null);
        let entry = match decoded.get(&identifier) {
            Some(entry) if !entry.is_null() => match crate::php::json_to_value(entry) {
                Value::Array(array) => Some(array),
                _ => Some(Array::new()),
            },
            _ => None,
        };
        let manager = Value::object(MfaPropertyManager { entry });
        let verdict =
            provider.has_method(&method) && provider.call_method(&method, vec![manager])?.to_bool();
        render_condition(this, verdict)
    }
}

/// `be:toolbar.attributes`.
#[derive(Default)]
pub struct ToolbarAttributes;

const TOOLBAR_ITEM: &str = "TYPO3\\CMS\\Backend\\Toolbar\\ToolbarItemInterface";

impl ViewHelper for ToolbarAttributes {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\Toolbar\\AttributesViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(
            arguments,
            "class",
            TOOLBAR_ITEM,
            "Class being converted to a string for usage as id attribute",
        )
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let mut class = "toolbar-item dropdown".to_string();
        let mut id = None;
        if let Value::Object(item) = this.argument("class")
            && item.instance_of(TOOLBAR_ITEM)
        {
            let attributes = item.call_method("getAdditionalAttributes", Vec::new())?;
            let extra = match &attributes {
                Value::Array(attributes) => attributes
                    .get(&Key::from("class"))
                    .map(string)
                    .transpose()?
                    .unwrap_or_default(),
                _ => String::new(),
            };
            class = format!("{class} {extra}");
            let name = crate::php::underscored_to_lower_camel_case(item.class_name());
            let name = crate::php::camel_case_to_lower_case_underscored(&name);
            id = Some(name.replace(['_', '\\'], "-"));
        }
        let mut attributes = vec![("class", class)];
        if let Some(id) = id {
            attributes.push(("id", id));
        }
        Ok(Value::from(crate::php::implode_attributes(
            &attributes,
            false,
        )))
    }
}

/// `be:toolbar.ifHasDropdown`.
#[derive(Default)]
pub struct ToolbarIfHasDropdown;

impl ViewHelper for ToolbarIfHasDropdown {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\Toolbar\\IfHasDropdownViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        register_condition_arguments(arguments)?;
        arg_required(
            arguments,
            "class",
            TOOLBAR_ITEM,
            "The toolbar item class to be checked for providing a drop down",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let verdict = match this.argument("class") {
            Value::Object(item) if item.instance_of(TOOLBAR_ITEM) => {
                item.call_method("hasDropDown", Vec::new())?.to_bool()
            }
            _ => false,
        };
        render_condition(this, verdict)
    }
}

/// `be:type.isArray`.
#[derive(Default)]
pub struct IsArray;

impl ViewHelper for IsArray {
    class!("TYPO3\\CMS\\Backend\\ViewHelpers\\Type\\IsArrayViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arguments.register(
            typo3_fluid::ArgumentDefinition::new("value", "mixed", "The variable being checked")
                .required(),
        )?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        Ok(Value::Bool(matches!(
            this.argument("value"),
            Value::Array(_)
        )))
    }
}
