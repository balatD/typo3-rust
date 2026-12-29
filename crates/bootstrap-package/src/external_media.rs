//! `ExternalMediaUtility`: the player for the address of a video.

use std::sync::LazyLock;

use regex::Regex;
use typo3_fluid_typo3::php::{implode_attributes, php_trim, trim_explode};

/// `getEmbedCode()`.
pub fn embed_code(
    url: &str,
    class: Option<&str>,
    title: Option<&str>,
    referrer_policy: Option<&str>,
) -> Option<String> {
    if url.is_empty() {
        return None;
    }
    let url = with_https(url);
    let host = typo3_php::url::parse_url(url.as_bytes())?.host?;
    let host = trim_explode(".", &String::from_utf8_lossy(&host), true);
    let is_host = |name: &str| host.iter().any(|part| part == name);
    let source = if is_host("youtube") || is_host("youtu") {
        youtube(&url)?
    } else if is_host("vimeo") {
        vimeo(&url)?
    } else {
        return None;
    };
    let mut attributes = vec![("src", source), ("frameborder", "0".to_string())];
    let optional = [
        ("title", title),
        ("class", class),
        ("referrerpolicy", referrer_policy),
    ];
    for (name, value) in optional {
        let value = value.map(php_trim).filter(|value| !value.is_empty());
        attributes.extend(value.map(|value| (name, value.to_string())));
    }
    let attributes = implode_attributes(&attributes, true);
    Some(format!("<iframe {attributes} allowfullscreen></iframe>"))
}

fn with_https(url: &str) -> String {
    let trimmed = php_trim(url);
    // The original looks at the start before it trims
    let rest = match url.starts_with("http://") {
        true => trimmed.get(7..).unwrap_or(""),
        false => trimmed
            .strip_prefix("https://")
            .or_else(|| trimmed.strip_prefix("//"))
            .unwrap_or(trimmed),
    };
    format!("https://{rest}")
}

fn youtube(url: &str) -> Option<String> {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?s)^(?:https?://)?(?:www\.)?(?:youtu\.be/|youtube\.com/(?:[^/]+/.+/|(?:v|e(?:mbed)?)/|.*[?&]v=))([^"&?/ ]{11})(.+)?$"#,
        )
        .expect("valid pattern")
    });
    let found = ADDRESS.captures(url)?;
    let mut video = found[1].to_string();
    if let Some(parameters) = found.get(2) {
        // Without the first byte, which may be part of a character
        let parameters = &parameters.as_str().as_bytes()[1..];
        video += &format!("?{}", String::from_utf8_lossy(parameters));
    }
    Some(format!("https://www.youtube-nocookie.com/embed/{video}"))
}

fn vimeo(url: &str) -> Option<String> {
    let url = url.strip_suffix('\n').unwrap_or(url);
    let (_, number) = url.rsplit_once(['/', '#'])?;
    let is_number = !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
    is_number.then(|| format!("https://player.vimeo.com/video/{number}"))
}
