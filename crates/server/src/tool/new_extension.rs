//! `typo3-rust new-extension`: an extension with a plugin that lists and shows records, a
//! backend module and a listener that denies access.

use std::path::Path;

use serde_json::{Value as Json, json};

use super::project::{PROJECT_FILE, extension_paths, is_extension_key};
use super::{canonical, failed};

macro_rules! template {
    ($path:literal, $file:literal) => {
        ($path, include_str!(concat!("template/", $file)))
    };
}

const FILES: [(&str, &str); 17] = [
    template!("composer.json", "composer.json"),
    template!("Cargo.toml", "Cargo.toml"),
    template!("ext_localconf.yaml", "ext_localconf.yaml"),
    template!("Configuration/Backend/Modules.yaml", "Modules.yaml"),
    template!("Configuration/TCA/Overrides/pages.yaml", "pages.yaml"),
    template!(
        "Configuration/TCA/Overrides/tt_content.yaml",
        "tt_content.yaml"
    ),
    template!(
        "Configuration/TCA/tx___name___domain_model_item.yaml",
        "item.yaml"
    ),
    template!("Resources/Private/Language/locallang.xlf", "locallang.xlf"),
    template!(
        "Resources/Private/Language/locallang_overview.xlf",
        "locallang_overview.xlf"
    ),
    template!("Resources/Private/Templates/Item/List.html", "List.html"),
    template!("Resources/Private/Templates/Item/Show.html", "Show.html"),
    template!(
        "Resources/Private/Templates/Overview/Index.html",
        "Index.html"
    ),
    template!("Resources/Public/Icons/Extension.svg", "Extension.svg"),
    template!("src/backend.rs", "backend.rs"),
    template!("src/lib.rs", "lib.rs"),
    template!("tests/backend.rs", "backend_test.rs"),
    template!("tests/plugin.rs", "plugin.rs"),
];

/// Creates the extension; the last part of `target` is its key.
pub fn create(target: &Path, project: &Path, repository: &Path) -> Result<(), String> {
    let key = target.file_name().and_then(|name| name.to_str());
    let key = key.filter(|key| is_extension_key(key)).ok_or(
        "The name of the directory becomes the extension key: lower case letters, digits and underscores, starting with a letter, such as book_list.",
    )?;
    if target.exists() {
        return Err(format!("{} exists", target.display()));
    }
    if repository.join("typo3/sysext").join(key).exists() {
        return Err(format!("TYPO3 has an extension {key}, choose another key."));
    }
    let project_file = project.join(PROJECT_FILE);
    let mut extensions = if project_file.exists() {
        extension_paths(project)?
    } else {
        Vec::new()
    };

    let camel_case: String = key
        .split('_')
        .filter_map(|part| Some(part.get(..1)?.to_uppercase() + &part[1..]))
        .collect();
    let fill = |text: &str| {
        text.replace("__key__", key)
            .replace("__ident__", key)
            .replace("__crate__", &key.replace('_', "-"))
            .replace("__Name__", &camel_case)
            .replace("__name__", &camel_case.to_lowercase())
    };
    for (path, content) in FILES {
        let path = target.join(fill(path));
        let directory = path.parent().unwrap_or(target);
        std::fs::create_dir_all(directory).map_err(failed(directory))?;
        std::fs::write(&path, fill(content)).map_err(failed(&path))?;
    }

    // Relative if it is below the project, so that the project can move
    let (directory, root) = (canonical(target)?, canonical(project)?);
    let listed = directory.strip_prefix(&root).unwrap_or(&directory);
    extensions.push(listed.to_string_lossy().into_owned());
    let content: Json = json!({"extensions": extensions});
    std::fs::write(&project_file, format!("{content:#}\n")).map_err(failed(&project_file))?;
    eprintln!(
        "Created {} and listed it in {}.\nNext: typo3-rust dev",
        target.display(),
        project_file.display()
    );
    Ok(())
}
