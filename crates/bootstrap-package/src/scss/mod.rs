//! `PreProcessHook`, `CompileService` and `ScssParser`: SCSS files of a page become CSS files in
//! `typo3temp/assets/bootstrappackage/css/`.

mod compiler;
mod process;
mod urls;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use typo3_core::path::get_file_abs_file_name;
use typo3_frontend::extension::{PageAssets, typoscript_to_php};
use typo3_frontend::{ContentObjectRenderer, Error, LEFT_OUT, Services};
use typo3_page_renderer::CssEntry;
use typo3_php::{Array, Value};
use typo3_site::Site;

pub use process::main;

use crate::settings::flatten;
use crate::{as_array, class};
use compiler::Job;

pub const HOOK: &str = class!("Hooks\\PageRenderer\\PreProcessHook->execute");
const DIRECTORY: &str = "typo3temp/assets/bootstrappackage/css/";
const THEME: &str = "EXT:bootstrap_package/Resources/Public/Scss/Theme";
const VARIABLES: &str = "plugin.bootstrap_package.settings.scss.";
/// Changes when the same source becomes other CSS.
const REVISION: &str = concat!("1 ", env!("CARGO_PKG_VERSION"));

/// What belongs to a compiled file.
#[derive(Serialize, Deserialize)]
struct Meta {
    /// The files it consists of with their states.
    files: Vec<(PathBuf, String)>,
}

/// A stylesheet with an error is not compiled for every visitor again.
struct Failure {
    message: String,
    files: Vec<(PathBuf, String)>,
    until: Instant,
}

thread_local! {
    static FAILURES: RefCell<HashMap<String, Failure>> = RefCell::default();
}

pub fn pre_process(
    renderer: &mut ContentObjectRenderer<'_>,
    assets: &mut PageAssets<'_>,
) -> Result<(), Error> {
    for list in [&mut *assets.css_libs, &mut *assets.css_files] {
        let mut files: IndexMap<String, CssEntry> = IndexMap::new();
        for (name, mut entry) in std::mem::take(list) {
            let name = match compiled_file(renderer, &name)? {
                Some(file) => {
                    entry.file.clone_from(&file);
                    file
                }
                None => name,
            };
            files.insert(name, entry);
        }
        *list = files;
    }
    Ok(())
}

/// `getCompiledFile()`: `None` for other files than SCSS.
fn compiled_file(
    renderer: &ContentObjectRenderer<'_>,
    file: &str,
) -> Result<Option<String>, Error> {
    if Path::new(file)
        .extension()
        .is_none_or(|extension| extension != "scss")
    {
        return Ok(None);
    }
    let services = renderer.services()?;
    let absolute = get_file_abs_file_name(&services.environment, &services.packages, file);
    let settings = settings(renderer);
    let is_on = |name: &str| {
        let value = typo3_fluid_typo3::php::get(&settings, name);
        value.is_some_and(Value::to_bool)
    };
    if is_on("cssSourceMapping") {
        renderer.report(format!("{LEFT_OUT}the source map of {file}"));
    }
    let variables = match is_on("overrideParserVariables") {
        true => variables(renderer, services.site.as_deref()),
        false => Vec::new(),
    };
    let packages = services.packages.active.iter();
    let job = Job {
        file: services.environment.real_path(&absolute),
        packages: packages
            .map(|package| {
                (
                    package.key.clone(),
                    services.environment.real_path(&package.path),
                )
            })
            .collect(),
        variables,
    };
    compile(&services, file, job).map(Some)
}

/// `plugin.tx_bootstrappackage.settings`
fn settings(renderer: &ContentObjectRenderer<'_>) -> Array {
    let setup = renderer.request().setup.as_ref().map(typoscript_to_php);
    let mut array = setup.unwrap_or_default();
    for name in ["plugin.", "tx_bootstrappackage.", "settings."] {
        let nested = typo3_fluid_typo3::php::get(&array, name).and_then(as_array);
        array = nested.cloned().unwrap_or_default();
    }
    array
}

/// `getVariablesFromConstants()`.
fn variables(renderer: &ContentObjectRenderer<'_>, site: Option<&Site>) -> Vec<(String, String)> {
    let settings = renderer.request().settings.as_ref().map(typoscript_to_php);
    let constants: IndexMap<String, String> = flatten(&settings.unwrap_or_default())
        .into_iter()
        .map(|(name, value)| (name, typo3_frontend::extension::php_string(&value)))
        .collect();
    let constant = |name: &str| constants.get(name).map_or("", String::as_str);
    let is_on = !matches!(constant("page.theme.googleFont.enable"), "" | "0");
    let font =
        Some(constant("page.theme.googleFont.font")).filter(|font| is_on && !font.is_empty());
    let mut variables: IndexMap<String, String> = IndexMap::new();
    variables.insert("google-webfont".into(), font.unwrap_or("sans-serif").into());
    for (name, value) in &constants {
        let Some(variable) = name.strip_prefix(VARIABLES) else {
            continue;
        };
        let setting = site.and_then(|site| site.settings.get(name));
        // normalizeVariable()
        let value = match setting {
            Some(typo3_site::Value::Bool(_)) => boolean(value).to_string(),
            _ => value.clone(),
        };
        variables.insert(variable.to_string(), value);
    }
    variables.into_iter().collect()
}

fn boolean(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    !["", "0", "false"].contains(&value.as_str())
}

/// `ScssParser::compile()`: the path of the CSS file, which is only made when something changed.
fn compile(services: &Services, name: &str, job: Job) -> Result<String, Error> {
    let error = |message: String| Error::Exception {
        code: 0,
        message: format!("{name}: {message}"),
    };
    let stem = Path::new(name)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&(REVISION, name, &job)).unwrap_or_default());
    let hash: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let file = format!("{DIRECTORY}{stem}-{hash}.css");
    let public = services
        .environment
        .real_path(&services.environment.public_path);
    let target = public.join(&file);
    let meta_file = public.join(format!("{file}.meta"));
    if target.is_file()
        && let Ok(meta) = std::fs::read(&meta_file)
        && let Ok(meta) = serde_json::from_slice::<Meta>(&meta)
        && is_unchanged(&meta.files)
    {
        return Ok(file);
    }
    let known = FAILURES.with_borrow(|failures| {
        let failure = failures.get(&file)?;
        let is_valid = Instant::now() < failure.until && is_unchanged(&failure.files);
        is_valid.then(|| failure.message.clone())
    });
    if let Some(message) = known {
        return Err(error(message));
    }

    let directory = job.file.parent().map(Path::to_path_buf).unwrap_or_default();
    let packages = job.packages.clone();
    let start = Instant::now();
    let output = process::run(job);
    let files = output.files.into_iter().map(|file| {
        let state = state(&file);
        (file, state)
    });
    let files: Vec<(PathBuf, String)> = files.collect();
    let css = match output.css {
        Ok(css) => css,
        Err(message) => {
            let failure = Failure {
                message: message.clone(),
                files,
                until: Instant::now() + (start.elapsed() * 20).max(Duration::from_secs(5)),
            };
            FAILURES.with_borrow_mut(|failures| {
                failures.retain(|_, failure| Instant::now() < failure.until);
                failures.insert(file, failure);
            });
            return Err(error(message));
        }
    };
    let theme = get_file_abs_file_name(&services.environment, &services.packages, THEME);
    let url = typo3_frontend::extension_url(services.resources.clone());
    let css = urls::replace(
        &css,
        &[&directory, &services.environment.real_path(&theme)],
        &packages,
        &*url,
    );
    let meta = serde_json::to_vec(&Meta { files }).unwrap_or_default();
    write(&target, css.as_bytes())
        .and_then(|()| write(&meta_file, &meta))
        .map_err(|failure| error(format!("cannot write {}: {failure}", target.display())))?;
    services.flush_page_cache();
    Ok(file)
}

fn state(file: &Path) -> String {
    let Ok(data) = file.metadata() else {
        return String::new();
    };
    let time = data.modified().ok();
    let time = time.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    format!("{} {}", time.unwrap_or_default().as_nanos(), data.len())
}

fn is_unchanged(files: &[(PathBuf, String)]) -> bool {
    files.iter().all(|(file, before)| state(file) == *before)
}

/// Other processes never see half of the file.
fn write(file: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(directory) = file.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let mut name = file.as_os_str().to_owned();
    name.push(format!(".{}", std::process::id()));
    std::fs::write(&name, content)?;
    std::fs::rename(&name, file)
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_become_booleans_of_sass() {
        let on = ["1", "true", "True", "x"].map(super::boolean);
        let off = ["", " ", "0", "false", "FALSE "].map(super::boolean);
        assert_eq!((on, off), ([true; 4], [false; 5]));
    }
}
