//! `ViewHelpers/`, the namespace "bk2k".

use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;
use typo3_extbase::Extension;
use typo3_extbase::pagination::{Pagination, Paginator};
use typo3_extbase::persistence::QueryResult;
use typo3_fluid::node::ViewHelperNode;
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{ArgumentDefinition, Exception, Invocation, Result, TagBased, ViewHelper};
use typo3_fluid_typo3::context::{request_of, view_of};
use typo3_fluid_typo3::php::{
    get, implode_attributes, php_trim, to_float, to_int, trim_explode, value_to_bytes,
    value_to_string,
};
use typo3_fluid_typo3::resource::{self, Resource, files_of, fluid_error};
use typo3_fluid_typo3::view_helpers::{apply_processing_instructions, get_image, image_uri};
use typo3_fluid_typo3::{Request, Services, TemplatePathsArray, unsupported};
use typo3_php::{Array, Key, Value};
use typo3_resource::FileType;
use typo3_resource::imaging::CropVariantCollection;
use typo3_resource::{file_repository, online_media};

use crate::icon::{Icon, file_exists, inline_svg, with_code};
use crate::image_variants::{Options, image_variants};
use crate::settings::flatten;
use crate::{as_array, class};

/// Each ViewHelper is a function with the arguments of the class.
struct Simple {
    class: &'static str,
    /// Name, type and default; a type with "!" is required.
    arguments: &'static [(&'static str, &'static str, Preset)],
    escape_output: bool,
    render: fn(&Invocation) -> Result<Value>,
}

#[derive(Clone, Copy)]
enum Preset {
    None,
    Text(&'static str),
    EmptyArray,
    /// That of `bk2k:data.paginate`.
    Pagination,
}

impl Preset {
    fn value(self) -> Option<Value> {
        Some(match self {
            Preset::None => return None,
            Preset::Text(text) => Value::from(text),
            Preset::EmptyArray => Value::Array(Array::new()),
            Preset::Pagination => {
                let entries = [
                    ("itemsPerPage", Value::Int(10)),
                    ("insertAbove", Value::Bool(false)),
                    ("insertBelow", Value::Bool(true)),
                ];
                Value::Array(entries.into_iter().collect())
            }
        })
    }
}

fn register_arguments(
    arguments: &mut ArgumentDefinitions,
    list: &[(&str, &str, Preset)],
) -> Result<()> {
    for (name, kind, default) in list {
        let mut argument = ArgumentDefinition::new(name, kind.trim_end_matches('!'), name);
        if kind.ends_with('!') {
            argument = argument.required();
        }
        if let Some(default) = default.value() {
            argument = argument.default(default);
        }
        arguments.register(argument)?;
    }
    Ok(())
}

impl ViewHelper for Simple {
    fn class_name(&self) -> &str {
        self.class
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        register_arguments(arguments, self.arguments)
    }

    fn argument_definitions(&self) -> Result<Rc<ArgumentDefinitions>> {
        let mut arguments = ArgumentDefinitions::default();
        self.initialize_arguments(&mut arguments)?;
        Ok(Rc::new(arguments))
    }

    fn escape_output(&self) -> bool {
        self.escape_output
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        (self.render)(this)
    }
}

/// A ViewHelper that renders a link.
struct Link {
    class: &'static str,
    arguments: &'static [(&'static str, &'static str, Preset)],
    render: fn(&Invocation, &TagBased) -> Result<Value>,
    tag: TagBased,
}

impl ViewHelper for Link {
    fn class_name(&self) -> &str {
        self.class
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        TagBased::register_arguments(arguments)?;
        register_arguments(arguments, self.arguments)
    }

    fn argument_definitions(&self) -> Result<Rc<ArgumentDefinitions>> {
        let mut arguments = ArgumentDefinitions::default();
        self.initialize_arguments(&mut arguments)?;
        Ok(Rc::new(arguments))
    }

    fn validate_additional_arguments(&self, _: &ViewHelperNode, _: &[Key]) -> Result<()> {
        Ok(())
    }

    fn handle_additional_arguments(&self, _: &Invocation, arguments: Array) -> Result<()> {
        self.tag.handle_additional_arguments(arguments);
        Ok(())
    }

    fn initialize(&self, this: &Invocation) -> Result<()> {
        self.tag.initialize(this)
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        (self.render)(this, &self.tag)
    }
}

pub fn register(mut extension: Extension) -> Extension {
    use Preset::{EmptyArray, None, Pagination, Text};
    type Arguments = &'static [(&'static str, &'static str, Preset)];
    type Render = fn(&Invocation) -> Result<Value>;
    let simple: [(&'static str, Arguments, bool, Render); 17] = [
        (
            class!("ViewHelpers\\Data\\ImageInfoViewHelper"),
            &[("src", "string", None), ("property", "string", None)],
            true,
            image_info,
        ),
        (
            class!("ViewHelpers\\Data\\ImageVariantsViewHelper"),
            &[
                ("as", "string!", None),
                ("variants", "array", None),
                ("multiplier", "array", None),
                ("gutters", "array", None),
                ("corrections", "array", None),
                ("aspectRatio", "float", None),
            ],
            true,
            variants,
        ),
        (
            class!("ViewHelpers\\Data\\PaginateViewHelper"),
            &[
                ("id", "string!", None),
                ("objects", "mixed!", None),
                ("configuration", "array", Pagination),
            ],
            false,
            paginate,
        ),
        (
            class!("ViewHelpers\\ExplodeViewHelper"),
            &[
                ("data", "string", None),
                ("as", "string", Text("items")),
                ("delimiter", "string", Text("\n")),
            ],
            false,
            explode,
        ),
        (
            class!("ViewHelpers\\ExternalMediaViewHelper"),
            &[
                ("title", "string", None),
                ("url", "string", None),
                ("class", "string", None),
                ("referrerpolicy", "string", None),
            ],
            false,
            external_media,
        ),
        (
            class!("ViewHelpers\\FalViewHelper"),
            &[
                ("data", "array!", None),
                ("table", "string", Text("tt_content")),
                ("field", "string", Text("image")),
                ("as", "string", Text("items")),
            ],
            false,
            related_files,
        ),
        (
            class!("ViewHelpers\\File\\IsAudioViewHelper"),
            &[],
            true,
            |this| is_file(this, FileType::Audio),
        ),
        (
            class!("ViewHelpers\\File\\IsImageViewHelper"),
            &[],
            true,
            |this| is_file(this, FileType::Image),
        ),
        (
            class!("ViewHelpers\\File\\IsMediaViewHelper"),
            &[],
            true,
            |this| is_file(this, FileType::Video),
        ),
        (
            class!("ViewHelpers\\File\\IsOnlineMediaViewHelper"),
            &[],
            true,
            is_online_media,
        ),
        (
            class!("ViewHelpers\\Format\\LowercaseDashedViewHelper"),
            &[],
            true,
            lowercase_dashed,
        ),
        (
            class!("ViewHelpers\\Format\\UpperCamelCaseViewHelper"),
            &[],
            true,
            upper_camel_case,
        ),
        (
            class!("ViewHelpers\\FrameViewHelper"),
            &[
                ("id", "string!", None),
                ("frameClass", "string", Text("default")),
                ("frameAttributes", "array", EmptyArray),
                ("type", "string", Text("default")),
                ("size", "string", Text("default")),
                ("height", "string", Text("default")),
                ("layout", "string", Text("default")),
                ("backgroundColor", "string", Text("none")),
                ("spaceBefore", "string", Text("none")),
                ("spaceAfter", "string", Text("none")),
                ("options", "mixed", EmptyArray),
                ("variants", "array", EmptyArray),
                ("backgroundImage", "mixed", None),
                ("backgroundImageOptions", "mixed", None),
            ],
            false,
            frame,
        ),
        (
            class!("ViewHelpers\\IconViewHelper"),
            &[
                ("icon", "object!", None),
                ("height", "int", None),
                ("width", "int", None),
            ],
            false,
            icon,
        ),
        (
            class!("ViewHelpers\\ImplodeViewHelper"),
            &[
                ("data", "array", None),
                ("as", "string", None),
                ("delimiter", "string", Text(" ")),
            ],
            true,
            implode,
        ),
        (
            class!("ViewHelpers\\InlineSvgViewHelper"),
            &[
                ("image", "object", None),
                ("src", "string", None),
                ("class", "string", None),
                ("width", "string", None),
                ("height", "string", None),
            ],
            false,
            svg,
        ),
        (
            class!("ViewHelpers\\TypoScript\\ConstantViewHelper"),
            &[("constant", "string", None)],
            false,
            constant,
        ),
    ];
    for (class, arguments, escape_output, render) in simple {
        extension = extension.view_helper(class, move || {
            Rc::new(Simple {
                class,
                arguments,
                escape_output,
                render,
            })
        });
    }
    type RenderLink = fn(&Invocation, &TagBased) -> Result<Value>;
    let links: [(&'static str, Arguments, RenderLink); 2] = [
        (
            class!("ViewHelpers\\Link\\LightboxViewHelper"),
            &[
                ("caption", "string", None),
                ("lightbox-title", "string", None),
                ("lightbox-alt", "string", None),
                ("lightbox-caption", "string", None),
                ("image", "object!", None),
                ("crop", "string|bool", None),
                ("cropVariant", "string", Text("default")),
                ("width", "string", None),
                ("height", "string", None),
                ("minWidth", "int", None),
                ("minHeight", "int", None),
                ("maxWidth", "int", None),
                ("maxHeight", "int", None),
                ("absolute", "bool", None),
            ],
            lightbox,
        ),
        (
            class!("ViewHelpers\\Link\\PaginateViewHelper"),
            &[
                ("paginationId", "string!", None),
                ("paginationPage", "int!", None),
                ("section", "string", Text("")),
            ],
            paginate_link,
        ),
    ];
    for (class, arguments, render) in links {
        extension = extension.view_helper(class, move || {
            Rc::new(Link {
                class,
                arguments,
                render,
                tag: TagBased::new("a"),
            })
        });
    }
    extension
}

fn request(this: &Invocation) -> Result<Rc<Request>> {
    request_of(&this.rendering_context()).ok_or_else(|| {
        let class = this.view_helper().class_name();
        unsupported(format!("{class} without a request"))
    })
}

fn text(this: &Invocation, name: &str) -> Result<String> {
    value_to_string(&this.argument(name))
}

fn optional_text(this: &Invocation, name: &str) -> Result<Option<String>> {
    match this.argument(name) {
        Value::Null => Ok(None),
        value => value_to_string(&value).map(Some),
    }
}

/// `(int)$this->arguments[$name]`, `None` when it is not set.
fn optional_int(this: &Invocation, name: &str) -> Option<i64> {
    match this.argument(name) {
        Value::Null => None,
        value => Some(to_int(&value)),
    }
}

fn optional_array(this: &Invocation, name: &str) -> Option<Array> {
    as_array(&this.argument(name)).cloned()
}

/// Renders the children while they have a variable more.
fn with_variable(this: &Invocation, name: &str, value: Value) -> Result<Value> {
    let variables = this.rendering_context().variable_provider();
    variables.add(name.as_bytes(), value)?;
    let content = this.render_children()?;
    variables.remove(name.as_bytes());
    Ok(content)
}

/// Adds a variable for the children, or for what follows when the value was among them.
fn add_variable(this: &Invocation, value: Value) -> Result<Value> {
    let name = text(this, "as")?;
    if !this.argument("data").is_null() {
        let content = with_variable(this, &name, value.clone())?;
        if !content.is_null() {
            return Ok(content);
        }
    }
    let variables = this.rendering_context().variable_provider();
    variables.add(name.as_bytes(), value)?;
    Ok(Value::from(""))
}

fn data(this: &Invocation) -> Result<Value> {
    match this.argument("data") {
        Value::Null => this.render_children(),
        data => Ok(data),
    }
}

fn explode(this: &Invocation) -> Result<Value> {
    let Value::String(data) = data(this)? else {
        return Ok(Value::from(""));
    };
    let data = value_to_string(&Value::String(data))?;
    let delimiter = text(this, "delimiter")?;
    if delimiter.is_empty() {
        let message = "explode(): Argument #1 ($separator) cannot be empty";
        return Err(Exception::new("ValueError", message, 0));
    }
    let items = trim_explode(&delimiter, &data, false);
    let items: Array = items.into_iter().map(Value::from).collect();
    add_variable(this, Value::Array(items))
}

fn implode(this: &Invocation) -> Result<Value> {
    let Value::Array(data) = data(this)? else {
        return Ok(Value::from(""));
    };
    let parts = data.values().map(value_to_string);
    let parts = parts.collect::<Result<Vec<_>>>()?;
    let result = Value::from(parts.join(&text(this, "delimiter")?));
    match this.argument("as") {
        Value::Null => Ok(result),
        _ => add_variable(this, result),
    }
}

fn external_media(this: &Invocation) -> Result<Value> {
    let media = crate::external_media::embed_code(
        &text(this, "url")?,
        optional_text(this, "class")?.as_deref(),
        optional_text(this, "title")?.as_deref(),
        optional_text(this, "referrerpolicy")?.as_deref(),
    );
    with_variable(
        this,
        "externalMedia",
        media.map_or(Value::Null, Value::from),
    )
}

fn related_files(this: &Invocation) -> Result<Value> {
    let data = optional_array(this, "data").unwrap_or_default();
    let (table, field) = (text(this, "table")?, text(this, "field")?);
    let is_set = |name: &str| get(&data, name).is_some_and(|value| !value.is_null());
    let mut items = Value::Null;
    if is_set("uid") && is_set(&field) {
        let files = files_of(&this.rendering_context())?;
        let fal = files.fal();
        let mut uid = get(&data, "uid").unwrap_or(&Value::Null);
        let control = |name: &str| {
            let control = fal.tca.table(&table).and_then(|table| table.get("ctrl"));
            let value = control
                .and_then(|control| control.get(name))
                .and_then(|value| value.as_str());
            value.is_some_and(|value| !value.is_empty())
        };
        if control("languageField")
            && control("transOrigPointerField")
            && let Some(localized) = get(&data, "_LOCALIZED_UID").filter(|uid| !uid.is_null())
        {
            uid = localized;
        }
        let references =
            file_repository::find_by_relation(&fal, &table, &field, to_int(uid), Option::None);
        let references = references.map_err(fluid_error)?;
        let references = references.into_iter().map(Resource::Reference).collect();
        items = Value::Array(resource::values(references, &files));
    }
    with_variable(this, &text(this, "as")?, items)
}

/// Whether the children are a file with one of the extensions for `kind` or of this type.
fn is_file(this: &Invocation, kind: FileType) -> Result<Value> {
    let file = resource::of_value(&this.render_children()?);
    let Some((file @ (Resource::File(_) | Resource::Reference(_)), files)) = file else {
        return Ok(Value::Bool(false));
    };
    let fal = files.fal();
    let extensions = match kind {
        FileType::Image => fal.configuration.graphics.imagefile_ext.as_str(),
        FileType::Video => fal.configuration.mediafile_ext.as_str(),
        // `SYS.audiofile_ext`, which TYPO3 does not have
        _ => "",
    };
    let is_known = trim_explode(",", extensions, false).contains(&file.extension());
    let is_kind = is_known || file.file_type(&fal).map_err(fluid_error)? == kind;
    Ok(Value::Bool(is_kind))
}

fn is_online_media(this: &Invocation) -> Result<Value> {
    let file = resource::of_value(&this.render_children()?);
    let Some((file @ (Resource::File(_) | Resource::Reference(_)), files)) = file else {
        return Ok(Value::Bool(false));
    };
    let is_online = online_media::has_online_media_helper(&files.fal(), &file.extension());
    Ok(Value::Bool(is_online))
}

fn upper_camel_case(this: &Invocation) -> Result<Value> {
    let text = value_to_string(&this.render_children()?)?;
    let text = text.to_ascii_lowercase().replace('_', " ");
    let mut result = String::new();
    let mut starts_word = true;
    for character in text.chars() {
        if starts_word {
            result.push(character.to_ascii_uppercase());
        } else {
            result.push(character);
        }
        starts_word = matches!(character, ' ' | '\t' | '\r' | '\n' | '\x0c' | '\x0b');
    }
    Ok(Value::from(result.replace(' ', "")))
}

fn lowercase_dashed(this: &Invocation) -> Result<Value> {
    let text = value_to_string(&this.render_children()?)?;
    // An abbreviation ends before the last capital, which starts a word: the pattern of the original
    // looks ahead for it
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[A-Za-z][a-z0-9]+").expect("valid pattern"));
    let bytes = text.as_bytes();
    let starts_word = |at: usize| {
        bytes.get(at).is_some_and(u8::is_ascii_uppercase)
            && bytes
                .get(at + 1)
                .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    };
    let is_end = |at: usize| at == bytes.len() || at + 1 == bytes.len() && bytes[at] == b'\n';
    let mut words = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let run = bytes[at..]
            .iter()
            .take_while(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
            .count();
        let abbreviation = bytes[at].is_ascii_uppercase().then(|| {
            (1..=run)
                .rev()
                .find(|length| is_end(at + length) || starts_word(at + length))
        });
        let length = match abbreviation.flatten() {
            Some(length) => length,
            Option::None => match WORD.find_at(&text, at).filter(|found| found.start() == at) {
                Some(found) => found.len(),
                Option::None => {
                    at += 1;
                    continue;
                }
            },
        };
        let word = &text[at..at + length];
        words.push(match word == word.to_ascii_uppercase() {
            true => word.to_ascii_lowercase(),
            false => word[..1].to_ascii_lowercase() + &word[1..],
        });
        at += length;
    }
    Ok(Value::from(words.join("-")))
}

fn icon(this: &Invocation) -> Result<Value> {
    let Value::Object(object) = this.argument("icon") else {
        return Err(unsupported("bk2k:icon without an icon"));
    };
    let icon = object
        .as_any()
        .and_then(|object| object.downcast_ref::<Icon>());
    let Some(icon) = icon else {
        let class = object.class_name();
        return Err(unsupported(format!("bk2k:icon with the class {class}")));
    };
    icon.set_size(optional_int(this, "width"), optional_int(this, "height"));
    icon.render(this).map(Value::from)
}

fn svg(this: &Invocation) -> Result<Value> {
    let files = files_of(&this.rendering_context())?;
    let content = inline_svg(
        &*files,
        &text(this, "src")?,
        &this.argument("image"),
        optional_int(this, "width"),
        optional_int(this, "height"),
        &text(this, "class")?,
    );
    content.map(Value::from)
}

fn constant(this: &Invocation) -> Result<Value> {
    let name = text(this, "constant")?;
    let request = request(this)?;
    let typoscript = request.typoscript.as_ref();
    let constants = typoscript.map(|typoscript| flatten(&typoscript.settings));
    let mut constants = constants.into_iter().flatten();
    let value = constants.find(|(constant, _)| *constant == name);
    Ok(value.map_or(Value::from(""), |(_, value)| value))
}

fn image_info(this: &Invocation) -> Result<Value> {
    let (source, property) = (text(this, "src")?, text(this, "property")?);
    let key = match property.as_str() {
        "width" => Key::Int(0),
        "height" => Key::Int(1),
        "type" => Key::Int(3),
        "origFile" | "origFile_mtime" => Key::from(property.as_str()),
        _ => {
            return Err(Exception::new(
                "InvalidArgumentException",
                "The value of property is invalid. Valid properties are: width, height, type, origFile or origFile_mtime",
                0,
            ));
        }
    };
    let services = Services::of(&this.rendering_context())?;
    let page_renderer = services.page_renderer.borrow();
    let media = page_renderer.asset_collector.media().iter();
    let mut media = media.filter(|(name, _)| source.contains(name.as_str()));
    match media
        .next()
        .and_then(|(_, information)| information.get(&key))
    {
        Some(value) => value_to_bytes(value).map(Value::String),
        Option::None => Ok(Value::from("")),
    }
}

fn variants(this: &Invocation) -> Result<Value> {
    let options = Options {
        multiplier: optional_array(this, "multiplier"),
        gutters: optional_array(this, "gutters"),
        corrections: optional_array(this, "corrections"),
        aspect_ratio: match this.argument("aspectRatio") {
            Value::Null => Option::None,
            ratio => Some(to_float(&ratio)),
        },
    };
    let variants = image_variants(optional_array(this, "variants"), options);
    let variables = this.rendering_context().variable_provider();
    variables.add(text(this, "as")?.as_bytes(), Value::Array(variants))?;
    Ok(Value::from(""))
}

/// The templates of the ViewHelpers: those of the extension, and below the paths of
/// `plugin.tx_bootstrappackage.view`.
fn template_paths(request: &Request) -> TemplatePathsArray {
    let setup = request
        .typoscript
        .as_ref()
        .map(|typoscript| &typoscript.setup);
    let view = ["plugin.", "tx_bootstrappackage.", "view."]
        .into_iter()
        .fold(setup.map(|setup| &**setup), |array, name| {
            as_array(get(array?, name)?)
        });
    let paths = |directory: &str, name: &str| {
        let own = format!("EXT:bootstrap_package/Resources/Private/{directory}/ViewHelpers/");
        let more = view.and_then(|view| as_array(get(view, name)?));
        let more = more.into_iter().flat_map(Array::values);
        let more = more.filter_map(|path| value_to_string(path).ok());
        let more = more.map(|path| format!("{}/ViewHelpers/", path.trim_end_matches('/')));
        (0..).zip(std::iter::once(own).chain(more)).collect()
    };
    TemplatePathsArray {
        layout_root_paths: paths("Layouts", "layoutRootPaths."),
        partial_root_paths: paths("Partials", "partialRootPaths."),
        template_root_paths: paths("Templates", "templateRootPaths."),
    }
}

fn paginate(this: &Invocation) -> Result<Value> {
    let request = request(this)?;
    let mut configuration: Array = [
        ("itemsPerPage", Value::Int(10)),
        ("insertAbove", Value::Bool(false)),
        ("insertBelow", Value::Bool(true)),
        ("section", Value::from("")),
    ]
    .into_iter()
    .collect();
    // mergeRecursiveWithOverrule() without new keys
    for (name, value) in optional_array(this, "configuration")
        .unwrap_or_default()
        .iter()
    {
        if configuration.contains_key(name) {
            configuration.insert(name.clone(), value.clone());
        }
    }
    let id = text(this, "id")?;
    let items_per_page = get(&configuration, "itemsPerPage").map_or(0, to_int);
    let asked = get(&request.query_params, "paginate").and_then(as_array);
    let asked = asked.map_or_else(Array::new, Array::clone);
    let is_asked = match get(&asked, "id") {
        Some(asked) => value_to_string(asked)? == id,
        Option::None => id.is_empty(),
    };
    let page = match get(&asked, "page") {
        Some(page) if is_asked => to_int(page).max(1),
        _ => 1,
    };
    let objects = this.argument("objects");
    let paginator = match (&objects, QueryResult::from_value(&objects)) {
        (_, Some(result)) => Paginator::of_query_result(&result, page, items_per_page),
        (Value::Array(objects), _) => Paginator::of_array(objects, page, items_per_page),
        (Value::Object(object), _) => {
            let message = format!(
                "Supplied file object type {} must be QueryResultInterface or be an array.",
                object.class_name()
            );
            return Err(Exception::new(
                "UnexpectedValueException",
                message,
                1623322979,
            ));
        }
        (value, _) => {
            let message = format!(
                "get_class(): Argument #1 ($object) must be of type object, {} given",
                typo3_php::php::type_name(value)
            );
            return Err(Exception::new("TypeError", message, 0));
        }
    };
    let paginator = paginator?;
    let view = view_of(&this.rendering_context(), &template_paths(&request))?;
    view.assign("id", id)?;
    view.assign("paginator", Value::object(paginator.clone()))?;
    view.assign(
        "pagination",
        Value::object(Pagination::simple(paginator.clone())),
    )?;
    view.assign("configuration", configuration.clone())?;
    let pagination = value_to_bytes(&view.render(Some("Paginate/Index"))?)?;
    let children = with_variable(this, "paginator", Value::object(paginator))?;
    let children = value_to_bytes(&children)?;
    let is_on = |name: &str| matches!(get(&configuration, name), Some(Value::Bool(true)));
    let mut content = Vec::new();
    if is_on("insertAbove") {
        content.extend(&pagination);
    }
    content.extend(children);
    if is_on("insertBelow") {
        content.extend(&pagination);
    }
    Ok(Value::String(content))
}

fn paginate_link(this: &Invocation, tag: &TagBased) -> Result<Value> {
    let request = request(this)?;
    if !request.is_frontend() {
        return Err(unsupported("bk2k:link.paginate in the backend"));
    }
    let page = to_int(&this.argument("paginationPage"));
    let mut arguments = Array::new();
    if page > 1 {
        let paginate = [
            ("id", Value::from(text(this, "paginationId")?)),
            ("page", Value::Int(page)),
        ];
        arguments.insert("paginate", paginate.into_iter().collect::<Array>());
    }
    // HttpUtility::buildQueryString()
    let mut query = typo3_php::url::http_build_query(&arguments, true);
    if !query.is_empty() {
        query.insert(0, b'&');
    }
    let exclude: Array = [("exclude", Value::from("paginate"))].into_iter().collect();
    let configuration: Array = [
        ("parameter", Value::from("current")),
        ("additionalParams", Value::String(query)),
        ("section", Value::from(text(this, "section")?)),
        ("addQueryString", Value::from("1")),
        ("addQueryString.", Value::Array(exclude)),
    ]
    .into_iter()
    .collect();
    let services = Services::of(&this.rendering_context())?;
    let Some(links) = &services.link_factory else {
        return Err(unsupported("bk2k:link.paginate without links"));
    };
    let link = links.create("", &configuration, &request)?;
    let content = value_to_bytes(&this.render_children()?)?;
    match link {
        Some(link) if !php_trim(&link.url).is_empty() => {
            let mut tag = tag.tag();
            tag.add_attribute("href", &Value::from(link.url), true)?;
            tag.set_content(Some(content));
            tag.force_closing_tag(true);
            Ok(Value::String(tag.render()))
        }
        _ => Ok(Value::String(content)),
    }
}

fn lightbox(this: &Invocation, tag: &TagBased) -> Result<Value> {
    let codes = [1622197950, 1622197951, 1622197952, 1622197953];
    let class = "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\Exception";
    render_lightbox(this, tag).map_err(|error| with_code(error, class, codes))
}

fn render_lightbox(this: &Invocation, tag: &TagBased) -> Result<Value> {
    let context = this.rendering_context();
    let files = files_of(&context)?;
    let fal = files.fal();
    let image = get_image(&fal, "", &this.argument("image"), false).map_err(fluid_error)?;
    let mut crop = this.argument("crop");
    if crop.is_null() && image.has_property(&fal, "crop").map_err(fluid_error)? {
        crop = image.property(&fal, "crop").map_err(fluid_error)?;
    }
    let collection = CropVariantCollection::create(&value_to_string(&crop)?, &Array::new());
    let variant = optional_text(this, "cropVariant")?.unwrap_or_else(|| "default".into());
    let area = collection.crop_area(&variant);
    let mut instructions = Array::new();
    for name in [
        "width",
        "height",
        "minWidth",
        "minHeight",
        "maxWidth",
        "maxHeight",
    ] {
        instructions.insert(name, this.argument(name));
    }
    let property = |name: &str| image.property(&fal, name).map_err(fluid_error);
    let crop = match area.is_empty() {
        true => Value::Null,
        false => area
            .make_absolute(&property("width")?, &property("height")?)
            .map_err(fluid_error)?
            .to_value(),
    };
    instructions.insert("crop", crop);
    let processed = apply_processing_instructions(this, &fal, &image, &instructions)?;
    let request = request_of(&context);
    let is_absolute = this.argument("absolute").to_bool();
    let uri = image_uri(&fal, &processed, is_absolute, request.as_deref())?;
    let size = |name: &str| -> Result<Value> {
        let size = processed.property(&fal, name).map_err(fluid_error)?;
        match size {
            Value::Null => Ok(Value::Null),
            size => value_to_bytes(&size).map(Value::String),
        }
    };
    let attributes = [
        ("href", Value::from(uri)),
        ("data-lightbox-width", size("width")?),
        ("data-lightbox-height", size("height")?),
        ("data-lightbox-title", this.argument("lightbox-title")),
        ("data-lightbox-alt", this.argument("lightbox-alt")),
        ("data-lightbox-caption", this.argument("lightbox-caption")),
    ];
    for (name, value) in attributes {
        tag.tag().add_attribute(name, &value, true)?;
    }
    let content = value_to_bytes(&this.render_children()?)?;
    let mut tag = tag.tag();
    tag.set_content(Some(content));
    tag.force_closing_tag(true);
    Ok(Value::String(tag.render()))
}

/// `trim($value)`, or `default` when nothing is left.
fn or_default(value: &Value, default: &str) -> Result<String> {
    let value = value_to_string(value)?;
    let value = php_trim(&value);
    Ok(match value.is_empty() {
        true => default.to_string(),
        false => value.to_string(),
    })
}

fn frame(this: &Invocation) -> Result<Value> {
    let mut configuration = this.arguments();
    let mut classes = vec!["frame".to_string()];
    let settings = [
        ("frameClass", "frame", "default"),
        ("type", "frame-type", "default"),
        ("layout", "frame-layout", "default"),
        ("size", "frame-size", "default"),
        ("height", "frame-height", "default"),
        ("backgroundColor", "frame-background", "none"),
        ("spaceBefore", "frame-space-before", "none"),
        ("spaceAfter", "frame-space-after", "none"),
    ];
    for (name, class, default) in settings {
        let value = or_default(&this.argument(name), default)?;
        classes.push(format!("{class}-{value}"));
        configuration.insert(name, value);
    }
    let is_displayed = !classes.iter().any(|class| class == "frame-none");
    configuration.insert("displayFrame", is_displayed);
    let variants = image_variants(optional_array(this, "variants"), Options::default());
    configuration.insert("variants", variants.clone());
    let id = this.argument("id");
    let options = match this.argument("options") {
        Value::Array(options) => Some(options),
        Value::String(options) => {
            let options = value_to_string(&Value::String(options))?;
            let options = trim_explode(",", &options, false);
            Some(options.into_iter().map(Value::from).collect())
        }
        _ => Option::None,
    };
    if let Some(options) = options {
        for option in options.values() {
            let option = value_to_string(option)?;
            if !php_trim(&option).is_empty() {
                classes.push(format!("frame-option-{}", php_trim(&option)));
            }
        }
        configuration.insert("options", options);
    }

    let image = this.argument("backgroundImage");
    let file = match &image {
        Value::String(path) => static_file(this, &value_to_string(&Value::String(path.clone()))?)?,
        image => match resource::of_value(image) {
            Some((Resource::File(_) | Resource::Reference(_), _)) => image.clone(),
            _ => Value::Null,
        },
    };
    classes.push(match file.is_null() {
        true => "frame-no-backgroundimage".into(),
        false => "frame-has-backgroundimage".into(),
    });
    let given = optional_array(this, "backgroundImageOptions").unwrap_or_default();
    let option = |name: &str| get(&given, name).filter(|value| !value.is_null());
    let is_on = |name: &str| option(name).is_some_and(Value::to_bool);
    let behaviour = option("behaviour").cloned().unwrap_or("cover".into());
    let filter = option("filter").map(value_to_string).transpose()?;
    let filter = filter.filter(|filter| !php_trim(filter).is_empty());
    let mut image_classes = vec![
        "frame-backgroundimage".to_string(),
        format!(
            "frame-backgroundimage-behaviour-{}",
            value_to_string(&behaviour)?
        ),
    ];
    for name in ["parallax", "fade"] {
        if is_on(name) {
            image_classes.push(format!("frame-backgroundimage-{name}"));
        }
    }
    if let Some(filter) = &filter {
        image_classes.push(format!("frame-backgroundimage-{filter}"));
    }
    let image_options: Array = [
        ("behaviour", behaviour),
        ("parallax", Value::Bool(is_on("parallax"))),
        ("fade", Value::Bool(is_on("fade"))),
        ("filter", filter.map_or(Value::Null, Value::from)),
    ]
    .into_iter()
    .collect();

    let list = |names: &[String]| {
        names
            .iter()
            .map(String::as_str)
            .map(Value::from)
            .collect::<Array>()
    };
    let mut attributes = optional_array(this, "frameAttributes").unwrap_or_default();
    attributes.insert("id", id.clone());
    let own_class = match get(&attributes, "class") {
        Some(Value::String(class)) => value_to_string(&Value::String(class.clone()))?,
        _ => String::new(),
    };
    let mut all_classes = trim_explode(" ", &own_class, false);
    all_classes.extend(classes.iter().cloned());
    attributes.insert("class", all_classes.join(" "));
    let pairs = attributes.iter().map(|(name, value)| {
        let name = typo3_frontend::extension::key_string(name).to_string();
        Ok((name, value_to_string(value)?))
    });
    let pairs = pairs.collect::<Result<Vec<(String, String)>>>()?;
    let pairs: Vec<(&str, String)> = pairs
        .iter()
        .map(|(name, value)| (name.as_str(), value.clone()))
        .collect();
    let attributes_html = implode_attributes(&pairs, true);
    configuration.insert("frameAttributes", attributes);

    let image_id = format!("frame-backgroundimage-{}", value_to_string(&id)?);
    let background: Array = [
        ("id", Value::from(image_id)),
        ("file", file),
        ("options", Value::Array(image_options)),
        ("classes", Value::Array(list(&image_classes))),
    ]
    .into_iter()
    .collect();
    let view = view_of(&this.rendering_context(), &template_paths(&*request(this)?))?;
    view.assign("id", id)?;
    view.assign("configuration", configuration)?;
    view.assign("classes", list(&classes))?;
    view.assign("backgroundImage", background)?;
    view.assign("variants", variants)?;
    view.assign("content", this.render_children()?)?;
    view.assign("frameAttributes", attributes_html)?;
    view.render(Some("Frame/Index"))
}

/// The file of a path, null when there is none.
fn static_file(this: &Invocation, path: &str) -> Result<Value> {
    let services = Services::of(&this.rendering_context())?;
    if !file_exists(&services.environment, &services.packages, path) {
        return Ok(Value::Null);
    }
    let files = files_of(&this.rendering_context())?;
    let image = get_image(&files.fal(), path, &Value::Null, false).map_err(fluid_error)?;
    Ok(resource::value(image, files))
}
