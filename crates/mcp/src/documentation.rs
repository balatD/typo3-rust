//! The documentation of TYPO3 Rust and of TYPO3, which are files of the checkout.

use std::path::Path;

use serde_json::{Value as Json, json};
use typo3_make::below;
use typo3_project::Error;
use typo3_project::project::read;

use crate::arguments::{Arguments, page};

/// The pages of TYPO3 Rust with their first line.
pub fn pages(repository: &Path) -> Vec<(String, String)> {
    let mut pages: Vec<(String, String)> = std::fs::read_dir(repository.join("docs"))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".md"))
        .filter_map(|name| {
            let content = read(&repository.join("docs").join(&name)).ok()?;
            let title = content.lines().next()?.trim_start_matches('#').trim();
            Some((format!("docs/{name}"), title.to_string()))
        })
        .collect();
    pages.sort();
    pages
}

fn is_page(path: &str) -> bool {
    let is_own = path.starts_with("docs/") && path.ends_with(".md");
    let is_typo3 = path.starts_with("typo3/sysext/")
        && path.contains("/Documentation/")
        && path.ends_with(".rst");
    is_own || is_typo3
}

/// A page of the documentation in parts of 300 lines.
pub fn read_page(repository: &Path, arguments: &Arguments) -> Result<Json, Error> {
    let path = arguments.required("path");
    let unknown = || {
        Error::new(format!("There is no page \"{path}\" in the documentation."))
            .next("docs_search finds pages.")
    };
    if !is_page(path) {
        return Err(unknown());
    }
    let file = below(repository, path).map_err(|_| unknown())?;
    let content = read(&file).map_err(|_| unknown())?;
    let lines: Vec<&str> = content.lines().collect();
    let mut part = page(lines, arguments, 300);
    let text: Vec<&str> = part["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .collect();
    part["text"] = text.join("\n").into();
    if let Some(part) = part.as_object_mut() {
        part.remove("items");
    }
    Ok(part)
}

/// The sections that have all words, those of TYPO3 Rust first.
pub fn search(repository: &Path, arguments: &Arguments) -> Result<Json, Error> {
    let query = arguments.required("query").to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return Err(Error::new("The query is empty."));
    }
    let mut files: Vec<String> = pages(repository)
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    if arguments.text("in") != Some("rust") {
        let extensions = repository.join("typo3/sysext");
        for extension in std::fs::read_dir(&extensions)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = extension.file_name().to_string_lossy().into_owned();
            collect(
                repository,
                &format!("typo3/sysext/{name}/Documentation"),
                &mut files,
            );
        }
        let start = files.partition_point(|path| path.starts_with("docs/"));
        files[start..].sort();
    }
    let mut found = Vec::new();
    for path in files {
        let content = std::fs::read_to_string(repository.join(&path)).unwrap_or_default();
        let lower = content.to_lowercase();
        if !words.iter().all(|word| lower.contains(word)) {
            continue;
        }
        let lines: Vec<&str> = content.lines().collect();
        let best = (0..lines.len()).max_by_key(|&start| {
            let window = lines[start..lines.len().min(start + 6)]
                .join("\n")
                .to_lowercase();
            let count = words.iter().filter(|word| window.contains(**word)).count();
            (count, std::cmp::Reverse(start))
        });
        let start = best.unwrap_or(0);
        let excerpt = lines[start..lines.len().min(start + 6)].join("\n");
        let title = lines.iter().find(|line| {
            line.starts_with("# ") || line.chars().next().is_some_and(char::is_alphabetic)
        });
        let title = title.map_or("", |line| line.trim_start_matches('#').trim());
        let excerpt = crate::redact::cut(&excerpt, 600);
        found.push(json!({"path": path, "title": title, "line": start + 1, "excerpt": excerpt}));
    }
    Ok(page(found, arguments, 10))
}

fn collect(repository: &Path, directory: &str, files: &mut Vec<String>) {
    for entry in std::fs::read_dir(repository.join(directory))
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = format!("{directory}/{}", entry.file_name().to_string_lossy());
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => collect(repository, &path, files),
            Ok(kind) if kind.is_file() && is_page(&path) => files.push(path),
            _ => {}
        }
    }
}
