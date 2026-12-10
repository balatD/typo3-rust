//! `TYPO3\CMS\Core\Resource\RelativeCssPathFixer`: rewrites relative `url()` and `@import`
//! paths of CSS that is inlined into the page.

use typo3_php::pcre::{preg_match, preg_match_all};

use crate::error::Result;
use crate::resource::{Request, SystemResources, UriGenerationOptions};

/// `fixRelativeUrlPaths()`: `new_dir` is the resource identifier of the folder with "/".
pub fn fix_relative_url_paths(
    resources: &SystemResources,
    contents: &str,
    new_dir: &str,
    request: &Request,
) -> Result<String> {
    let mut contents = contents.to_string();
    let lower = contents.to_ascii_lowercase();
    if lower.contains("url") {
        contents = replace(
            resources,
            &contents,
            r#"/url(\(\s*["']?(?!\/)([^"']+)["']?\s*\))/iU"#,
            new_dir,
            ("('", "')"),
            request,
        )?;
    }
    if contents.to_ascii_lowercase().contains("@import") {
        contents = replace(
            resources,
            &contents,
            r#"/@import\s*(["']?(?!\/)([^"']+)["']?)/i"#,
            new_dir,
            ("\"", "\""),
            request,
        )?;
    }
    Ok(contents)
}

fn replace(
    resources: &SystemResources,
    contents: &str,
    regex: &str,
    new_dir: &str,
    wrap: (&str, &str),
    request: &Request,
) -> Result<String> {
    let matches = preg_match_all(regex.as_bytes(), contents.as_bytes()).unwrap_or_default();
    let mut replacements: Vec<(String, String)> = Vec::new();
    for captures in matches {
        let text =
            |i: usize| String::from_utf8_lossy(captures.get(i).unwrap_or_default()).into_owned();
        let found = text(2);
        let path = found.trim_matches(['\'', '"', ' ']);
        let nested_url = preg_match(br"/url\s*\(/i", path.as_bytes())
            .ok()
            .flatten()
            .is_some();
        if path.starts_with('#') || path.contains(':') || nested_url {
            continue;
        }
        let resource =
            resources.create_public_resource(&resolve_back_path(&format!("{new_dir}{path}")))?;
        let uri =
            resources.generate_uri(&resource, Some(request), &UriGenerationOptions::default())?;
        let key = text(1);
        let value = format!("{}{uri}{}", wrap.0, wrap.1);
        match replacements
            .iter_mut()
            .find(|(existing, _)| *existing == key)
        {
            Some(entry) => entry.1 = value,
            None => replacements.push((key, value)),
        }
    }
    let mut contents = contents.to_string();
    for (search, replacement) in replacements {
        contents = contents.replace(&search, &replacement);
    }
    Ok(contents)
}

/// `resolveBackPath()`.
fn resolve_back_path(path: &str) -> String {
    if !path.contains("..") {
        return path.to_string();
    }
    let mut output: Vec<&str> = Vec::new();
    let mut depth = 0;
    for part in path.split('/') {
        if part == ".." {
            if depth > 0 {
                output.pop();
                depth -= 1;
            } else {
                output.push(part);
            }
        } else {
            depth += 1;
            output.push(part);
        }
    }
    output.join("/")
}
