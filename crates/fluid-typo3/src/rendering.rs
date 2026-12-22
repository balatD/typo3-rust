//! `RendererRegistry` of `core/Classes/Resource/Rendering` with the renderers of the core:
//! `<audio>` and `<video>` tags and the YouTube and Vimeo iframes (from the media id stored in
//! the file, no network).

use typo3_php::string::{ENT_HTML5, ENT_QUOTES};
use typo3_php::{Array, Key, Value};
use typo3_resource::Fal;

use crate::context::Request;
use crate::resource::Resource;

type FalResult<T> = std::result::Result<T, typo3_resource::Error>;

/// A file renderer of the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renderer {
    Vimeo,
    YouTube,
    Video,
    Audio,
}

const VIDEO_MIME_TYPES: [&str; 5] = [
    "video/mp4",
    "video/webm",
    "video/ogg",
    "video/x-m4v",
    "application/ogg",
];
const AUDIO_MIME_TYPES: [&str; 4] = ["audio/mpeg", "audio/wav", "audio/x-wav", "audio/ogg"];

/// `RendererRegistry::getRenderer()`: the renderers in the order of the registry (registered
/// audio, video, YouTube, Vimeo; reversed, then sorted by their equal priority).
pub fn renderer(fal: &Fal, file: &Resource) -> FalResult<Option<Renderer>> {
    for renderer in [
        Renderer::Vimeo,
        Renderer::YouTube,
        Renderer::Video,
        Renderer::Audio,
    ] {
        if renderer.can_render(fal, file)? {
            return Ok(Some(renderer));
        }
    }
    Ok(None)
}

/// `OnlineMediaHelperRegistry::getOnlineMediaHelper() !== false` for the original file.
fn has_online_media_helper(file: &Resource) -> bool {
    file.original_file()
        .is_some_and(|file| matches!(file.extension().as_str(), "youtube" | "vimeo"))
}

/// The MIME type without parameters, lower case.
fn plain_mime_type(fal: &Fal, file: &Resource) -> FalResult<String> {
    let mime_type = file.mime_type(fal)?;
    let main = mime_type.split(';').next().unwrap_or_default();
    Ok(String::from_utf8_lossy(typo3_php::string::trim(main.as_bytes())).to_ascii_lowercase())
}

/// `empty()`.
fn empty(value: Option<&Value>) -> bool {
    match value {
        None => true,
        Some(Value::Object(_)) => false,
        Some(value) => !value.to_bool(),
    }
}

/// `isset()`.
fn isset(options: &Array, key: &str) -> bool {
    options
        .get(&Key::from(key))
        .is_some_and(|value| !value.is_null())
}

fn option<'a>(options: &'a Array, key: &str) -> Option<&'a Value> {
    options.get(&Key::from(key))
}

fn to_string(value: &Value) -> String {
    crate::php::value_to_string(value).unwrap_or_default()
}

fn hsc(value: &str) -> String {
    crate::php::hsc(value)
}

fn hsc_html5(value: &str) -> String {
    String::from_utf8_lossy(&crate::php::htmlspecialchars(
        value.as_bytes(),
        ENT_QUOTES | ENT_HTML5,
        true,
    ))
    .into_owned()
}

/// `GeneralUtility::implodeAttributes($attributes, true, true)`.
fn implode_attributes_keep_blank(attributes: &Array) -> String {
    let mut unique: Vec<(String, String)> = Vec::new();
    for (name, value) in attributes.iter() {
        let name = typo3_resource::values::key_string(name).to_ascii_lowercase();
        if unique.iter().any(|(existing, _)| *existing == name) {
            continue;
        }
        unique.push((name, hsc(&to_string(value))));
    }
    unique
        .into_iter()
        .map(|(name, value)| format!("{name}=\"{value}\""))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `additionalAttributes` and `data` of the tag renderers.
fn tag_attributes(options: &Array, attributes: &mut Vec<String>) {
    if let Some(Value::Array(additional)) = option(options, "additionalAttributes") {
        let filtered: Array = additional
            .iter()
            .filter(|(_, value)| !matches!(value, Value::Null | Value::Bool(false)))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        attributes.push(implode_attributes_keep_blank(&filtered));
    }
    if let Some(Value::Array(data)) = option(options, "data") {
        let items: Vec<String> = data
            .iter()
            .map(|(key, value)| {
                format!(
                    "data-{}=\"{}\"",
                    hsc(&typo3_resource::values::key_string(key)),
                    hsc(&to_string(value))
                )
            })
            .collect();
        attributes.push(items.join(" "));
    }
}

/// The `autoplay` property of a file reference unless set in the options.
fn autoplay_from_reference(fal: &Fal, file: &Resource, options: &mut Array) -> FalResult<()> {
    if !isset(options, "autoplay")
        && let Resource::Reference(reference) = file
    {
        let autoplay = reference.property(fal, "autoplay")?;
        if !autoplay.is_null() {
            options.insert("autoplay", autoplay);
        }
    }
    Ok(())
}

/// `NormalizedParams::getRequestHost()`.
fn request_host(request: Option<&Request>) -> String {
    let Some(request) = request else {
        return String::new();
    };
    let params = &request.normalized_params;
    params
        .site_url
        .strip_suffix(params.site_path.as_str())
        .unwrap_or(&params.site_url)
        .to_string()
}

/// `DocType::createFromRequest()->shouldIncludeFrameBorderAttribute()`.
fn include_frame_border(request: Option<&Request>) -> bool {
    let doctype = request
        .and_then(|request| request.typoscript.as_ref())
        .and_then(|typoscript| typoscript.config.get(&Key::from("doctype")))
        .map(to_string)
        .unwrap_or_default();
    typo3_page_renderer::DocType::from_configuration_key(&doctype)
        != typo3_page_renderer::DocType::Html5
}

impl Renderer {
    /// `canRender()`.
    pub fn can_render(self, fal: &Fal, file: &Resource) -> FalResult<bool> {
        Ok(match self {
            Renderer::Vimeo => {
                (file.mime_type(fal)? == "video/vimeo" || file.extension() == "vimeo")
                    && has_online_media_helper(file)
            }
            Renderer::YouTube => {
                (file.mime_type(fal)? == "video/youtube" || file.extension() == "youtube")
                    && has_online_media_helper(file)
            }
            Renderer::Video => VIDEO_MIME_TYPES.contains(&plain_mime_type(fal, file)?.as_str()),
            Renderer::Audio => AUDIO_MIME_TYPES.contains(&plain_mime_type(fal, file)?.as_str()),
        })
    }

    /// `render($file, $width, $height, $options)`.
    pub fn render(
        self,
        fal: &Fal,
        file: &Resource,
        width: &Value,
        height: &Value,
        mut options: Array,
        request: Option<&Request>,
    ) -> FalResult<String> {
        match self {
            Renderer::Video => video(fal, file, width, height, options),
            Renderer::Audio => audio(fal, file, options),
            Renderer::YouTube => {
                autoplay_from_reference(fal, file, &mut options)?;
                youtube(fal, file, width, height, options, request)
            }
            Renderer::Vimeo => {
                autoplay_from_reference(fal, file, &mut options)?;
                vimeo(fal, file, width, height, options, request)
            }
        }
    }
}

/// `VideoTagRenderer::render()`.
fn video(
    fal: &Fal,
    file: &Resource,
    width: &Value,
    height: &Value,
    mut options: Array,
) -> FalResult<String> {
    autoplay_from_reference(fal, file, &mut options)?;
    let mut attributes = Vec::new();
    tag_attributes(&options, &mut attributes);
    let width = crate::php::to_int(width);
    if width > 0 {
        attributes.push(format!("width=\"{width}\""));
    }
    let height = crate::php::to_int(height);
    if height > 0 {
        attributes.push(format!("height=\"{height}\""));
    }
    if !isset(&options, "controls") || !empty(option(&options, "controls")) {
        attributes.push("controls".into());
    }
    if !empty(option(&options, "autoplay")) {
        attributes.push("autoplay".into());
        attributes.push("muted".into());
    }
    if !empty(option(&options, "muted")) {
        attributes.push("muted".into());
    }
    if !empty(option(&options, "loop")) {
        attributes.push("loop".into());
    }
    if let Some(Value::Array(config)) = option(&options, "additionalConfig").cloned() {
        for (key, value) in config.iter() {
            let name = typo3_resource::values::key_string(key);
            if value.to_bool() && !["api", "no-cookie"].contains(&name.as_str()) {
                if crate::php::to_int(value) != 1 {
                    attributes.push(format!("{}=\"{}\"", hsc(&name), hsc(&to_string(value))));
                } else {
                    attributes.push(hsc(&name));
                }
                options.insert(key.clone(), false);
            }
        }
    }
    for key in [
        "class",
        "dir",
        "id",
        "lang",
        "style",
        "title",
        "accesskey",
        "tabindex",
        "onclick",
        "controlsList",
        "preload",
    ] {
        if !empty(option(&options, key)) {
            attributes.push(format!(
                "{key}=\"{}\"",
                hsc(&to_string(option(&options, key).unwrap_or(&Value::Null)))
            ));
        }
    }
    let mut unique: Vec<String> = Vec::new();
    for attribute in attributes {
        if !unique.contains(&attribute) {
            unique.push(attribute);
        }
    }
    Ok(format!(
        "<video{}><source src=\"{}\" type=\"{}\"></video>",
        if unique.is_empty() {
            String::new()
        } else {
            format!(" {}", unique.join(" "))
        },
        hsc(&file.public_url(fal)?.unwrap_or_default()),
        file.mime_type(fal)?
    ))
}

/// `AudioTagRenderer::render()`.
fn audio(fal: &Fal, file: &Resource, mut options: Array) -> FalResult<String> {
    autoplay_from_reference(fal, file, &mut options)?;
    let mut attributes = Vec::new();
    tag_attributes(&options, &mut attributes);
    if !isset(&options, "controls") || !empty(option(&options, "controls")) {
        attributes.push("controls".into());
    }
    for (key, attribute) in [
        ("autoplay", "autoplay"),
        ("muted", "muted"),
        ("loop", "loop"),
    ] {
        if !empty(option(&options, key)) {
            attributes.push(attribute.into());
        }
    }
    for key in [
        "class",
        "dir",
        "id",
        "lang",
        "style",
        "title",
        "accesskey",
        "tabindex",
        "onclick",
        "preload",
        "controlsList",
    ] {
        if !empty(option(&options, key)) {
            attributes.push(format!(
                "{key}=\"{}\"",
                hsc(&to_string(option(&options, key).unwrap_or(&Value::Null)))
            ));
        }
    }
    Ok(format!(
        "<audio{}><source src=\"{}\" type=\"{}\"></audio>",
        if attributes.is_empty() {
            String::new()
        } else {
            format!(" {}", attributes.join(" "))
        },
        hsc(&file.public_url(fal)?.unwrap_or_default()),
        file.mime_type(fal)?
    ))
}

/// `AbstractOnlineMediaHelper::getOnlineMediaId()`: the trimmed contents of the file.
fn online_media_id(fal: &Fal, file: &Resource) -> FalResult<String> {
    let Some(original) = file.original_file() else {
        return Ok(String::new());
    };
    if original.size(fal)? > 2048 {
        return Ok(String::new());
    }
    let contents = match original.contents(fal) {
        Ok(contents) => contents,
        Err(error)
            if error.is(typo3_resource::class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS)
                || error.is(typo3_resource::class::ILLEGAL_FILE_EXTENSION) =>
        {
            return Ok(String::new());
        }
        Err(error) => return Err(error),
    };
    Ok(String::from_utf8_lossy(typo3_php::string::trim(&contents)).into_owned())
}

/// `implodeAttributes()` of the iframe renderers.
fn implode_iframe_attributes(attributes: &Array) -> String {
    let mut list = Vec::new();
    for (name, value) in attributes.iter() {
        if matches!(value, Value::Null | Value::Bool(false)) {
            continue;
        }
        let name: String = typo3_resource::values::key_string(name)
            .chars()
            .filter(|c| c.is_alphabetic() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'))
            .collect();
        if matches!(value, Value::Bool(true)) {
            list.push(name);
        } else {
            list.push(format!("{name}=\"{}\"", hsc_html5(&to_string(value))));
        }
    }
    list.join(" ")
}

/// `collectIframeAttributes()` of YouTube and Vimeo.
fn iframe_attributes(
    width: &Value,
    height: &Value,
    options: &Array,
    request: Option<&Request>,
    keys: &[&str],
) -> Array {
    let mut attributes = Array::new();
    attributes.insert("allowfullscreen", true);
    if let Some(Value::Array(additional)) = option(options, "additionalAttributes") {
        attributes = typo3_php::array::array_merge(&[&attributes, additional]);
    }
    if let Some(Value::Array(data)) = option(options, "data") {
        for (key, value) in data.iter() {
            attributes.insert(
                format!("data-{}", typo3_resource::values::key_string(key)).as_str(),
                value.clone(),
            );
        }
    }
    let width = crate::php::to_int(width);
    if width > 0 {
        attributes.insert("width", width);
    }
    let height = crate::php::to_int(height);
    if height > 0 {
        attributes.insert("height", height);
    }
    if include_frame_border(request) {
        attributes.insert("frameborder", 0);
    }
    for key in keys {
        if !empty(option(options, key)) {
            attributes.insert(*key, option(options, key).cloned().unwrap_or(Value::Null));
        }
    }
    attributes
}

/// The `allow` option of the iframe renderers.
fn allow_option(options: &mut Array) {
    if !isset(options, "allow") {
        let allow = if empty(option(options, "autoplay")) {
            "fullscreen"
        } else {
            "autoplay; fullscreen"
        };
        options.insert("allow", allow);
    }
}

fn iframe(src: &str, attributes: &Array, options: &Array) -> String {
    let attributes = implode_iframe_attributes(attributes);
    format!(
        "<iframe {}=\"{}\"{}></iframe>",
        option(options, "srcAttribute").map_or_else(|| "src".to_string(), to_string),
        hsc_html5(src),
        if attributes.is_empty() {
            String::new()
        } else {
            format!(" {attributes}")
        }
    )
}

fn rawurlencode(value: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::rawurlencode(value.as_bytes())).into_owned()
}

/// `YouTubeRenderer::render()`.
fn youtube(
    fal: &Fal,
    file: &Resource,
    width: &Value,
    height: &Value,
    mut options: Array,
    request: Option<&Request>,
) -> FalResult<String> {
    let controls = option(&options, "controls")
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or(Value::Int(1));
    options.insert("controls", i64::from(!empty(Some(&controls))));
    allow_option(&mut options);
    let video_id = online_media_id(fal, file)?;
    if video_id.is_empty() || video_id == "0" {
        return Ok(String::new());
    }
    let mut parameters = vec![
        "autohide=1".to_string(),
        format!(
            "controls={}",
            to_string(option(&options, "controls").unwrap_or(&Value::Null))
        ),
    ];
    if !empty(option(&options, "autoplay")) {
        parameters.push("autoplay=1".into());
        parameters.push("mute=1".into());
    }
    if !empty(option(&options, "modestbranding")) {
        parameters.push("modestbranding=1".into());
    }
    if !empty(option(&options, "loop")) {
        parameters.push(format!("loop=1&playlist={}", rawurlencode(&video_id)));
    }
    if isset(&options, "relatedVideos") {
        parameters.push(format!(
            "rel={}",
            i64::from(option(&options, "relatedVideos").is_some_and(Value::to_bool))
        ));
    }
    if !isset(&options, "enablejsapi") || !empty(option(&options, "enablejsapi")) {
        parameters.push(format!(
            "enablejsapi=1&origin={}",
            rawurlencode(&request_host(request))
        ));
    }
    let no_cookie = !isset(&options, "no-cookie") || !empty(option(&options, "no-cookie"));
    let src = format!(
        "https://www.youtube{}.com/embed/{}?{}",
        if no_cookie { "-nocookie" } else { "" },
        rawurlencode(&video_id),
        parameters.join("&")
    );
    let attributes = iframe_attributes(
        width,
        height,
        &options,
        request,
        &[
            "class",
            "dir",
            "id",
            "lang",
            "style",
            "title",
            "accesskey",
            "tabindex",
            "onclick",
            "poster",
            "preload",
            "allow",
        ],
    );
    Ok(iframe(&src, &attributes, &options))
}

/// `VimeoRenderer::render()`.
fn vimeo(
    fal: &Fal,
    file: &Resource,
    width: &Value,
    height: &Value,
    mut options: Array,
    request: Option<&Request>,
) -> FalResult<String> {
    allow_option(&mut options);
    let raw = online_media_id(fal, file)?;
    let parts = crate::php::trim_explode("/", &raw, true);
    let video_id = parts.first().cloned().unwrap_or_default();
    if video_id.is_empty() || video_id == "0" {
        return Ok(String::new());
    }
    let mut parameters = Vec::new();
    if let Some(hash) = parts.get(1).filter(|hash| !crate::php::php_empty(hash)) {
        parameters.push(format!("h={hash}"));
    }
    if !empty(option(&options, "autoplay")) {
        parameters.push("autoplay=1".to_string());
        parameters.push("muted=1".to_string());
    }
    if !empty(option(&options, "loop")) {
        parameters.push("loop=1".into());
    }
    if !empty(option(&options, "background")) {
        parameters.push("background=1".into());
    }
    if isset(&options, "api")
        && crate::php::to_int(option(&options, "api").unwrap_or(&Value::Null)) == 1
    {
        parameters.push("api=1".into());
    }
    if !isset(&options, "no-cookie") || !empty(option(&options, "no-cookie")) {
        parameters.push("dnt=1".into());
    }
    let show_info = i64::from(!empty(option(&options, "showinfo")));
    parameters.push(format!("title={show_info}"));
    parameters.push(format!("byline={show_info}"));
    parameters.push("portrait=0".into());
    let src = format!(
        "https://player.vimeo.com/video/{video_id}?{}",
        parameters.join("&")
    );
    let attributes = iframe_attributes(
        width,
        height,
        &options,
        request,
        &[
            "class",
            "dir",
            "id",
            "lang",
            "style",
            "title",
            "accesskey",
            "tabindex",
            "onclick",
            "allow",
        ],
    );
    Ok(iframe(&src, &attributes, &options))
}
