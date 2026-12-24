//! `SiteWriter` of `typo3/cms-core` for the running instance: writes, renames and deletes site
//! configurations and settings, which the next request sees, and reads them as they are stored.

use typo3_fluid_typo3::messaging::{FlashMessage, Severity};
use typo3_php::{Array, Value};
use typo3_site::writer::{SITE_CONFIGURATION_WRITE_EXCEPTION, settings_file_content};
use typo3_site::yaml_loader::process_env_placeholders;

use crate::Error;
use crate::php::{to_int, to_string};
use crate::routing::site_to_php;
use crate::shell::Shell;

const SITE_NOT_FOUND_EXCEPTION: &str = "TYPO3\\CMS\\Core\\Exception\\SiteNotFoundException";

pub(crate) fn site_error(error: typo3_site::Error) -> Error {
    Error::exception(error.class, error.code, error.message)
}

fn write_error(code: i64, message: String) -> Error {
    Error::exception(SITE_CONFIGURATION_WRITE_EXCEPTION, code, message)
}

pub(crate) fn is_site_not_found(error: &Error) -> bool {
    matches!(error, Error::Exception { class, .. } if class == SITE_NOT_FOUND_EXCEPTION)
}

/// The message of a `SiteConfigurationWriteException`, other errors stay errors.
pub(crate) fn write_failure(result: Result<(), Error>) -> Result<Option<String>, Error> {
    match result {
        Ok(()) => Ok(None),
        Err(Error::Exception { class, message, .. })
            if class == SITE_CONFIGURATION_WRITE_EXCEPTION =>
        {
            Ok(Some(message))
        }
        Err(error) => Err(error),
    }
}

/// `SiteConfiguration::load()`: the configuration as it is stored, with its imports.
pub(crate) fn load(shell: &Shell<'_, '_>, identifier: &str) -> Result<Array, Error> {
    let scope = shell.scope;
    scope
        .instance
        .with_site_configuration(scope.globals.exec_time, |configuration, _| {
            configuration.load(identifier)
        })
        .map(|configuration| site_to_php(&configuration))
        .map_err(site_error)
}

/// The id of a root page that may be an environment placeholder.
pub(crate) fn processed_page_id(shell: &Shell<'_, '_>, value: &Value) -> Result<i64, Error> {
    Ok(to_int(&Value::from(processed_placeholder(shell, value)?)))
}

/// `EnvPlaceholderProcessor::process()`, the value itself when it is no placeholder.
pub(crate) fn processed_placeholder(shell: &Shell<'_, '_>, value: &Value) -> Result<String, Error> {
    let text = typo3_site::Value::String(to_string(value));
    let scope = shell.scope;
    scope
        .instance
        .with_site_configuration(scope.globals.exec_time, |configuration, _| {
            process_env_placeholders(configuration.context, &text)
        })
        .map(|value| value.to_php_string())
        .map_err(site_error)
}

fn folder(shell: &Shell<'_, '_>, identifier: &str) -> String {
    format!(
        "{}/sites/{identifier}",
        typo3_frontend::config_path(&shell.scope.instance.environment)
    )
}

/// `SiteConfigurationChangedEvent`: the sites are read again.
pub(crate) fn reload(shell: &Shell<'_, '_>) -> Result<(), Error> {
    let scope = shell.scope;
    scope
        .instance
        .reload_sites(scope.globals.exec_time)
        .map_err(|error| Error::engine(error.to_string()))
}

/// `GeneralUtility::writeFile($file, $content, true)`.
fn write_file(shell: &Shell<'_, '_>, file: &str, content: &str) -> Result<bool, Error> {
    let fal = crate::fal::fal(shell)?;
    let file_system = fal.fal.fs();
    if file_system.write(file, content.as_bytes()).is_err() {
        return Ok(false);
    }
    file_system.fix_permissions(&crate::fal::configuration(shell), file, false);
    Ok(true)
}

/// `write()`; `protect` refuses placeholders that are not in the file yet.
pub(crate) fn write(
    shell: &Shell<'_, '_>,
    identifier: &str,
    configuration: &typo3_site::Array,
    protect: bool,
) -> Result<(), Error> {
    let scope = shell.scope;
    let folder = folder(shell, identifier);
    let content = scope
        .instance
        .with_site_configuration(scope.globals.exec_time, |sites, _| {
            sites.config_file_content(identifier, configuration, protect)
        });
    // there is a folder even when a placeholder is refused, as upstream
    if !scope.instance.environment.file_exists(&folder) {
        crate::fal::fal(shell)?
            .fal
            .fs()
            .mkdir_deep(&crate::fal::configuration(shell), &folder)
            .map_err(crate::fal::fal_error)?;
    }
    let content = content.map_err(site_error)?;
    if !write_file(shell, &format!("{folder}/config.yaml"), &content)? {
        return Err(write_error(
            1590487011,
            format!("Unable to write site configuration in sites/{identifier}/config.yaml"),
        ));
    }
    reload(shell)
}

/// `writeSettings()`.
pub(crate) fn write_settings(
    shell: &Shell<'_, '_>,
    identifier: &str,
    settings: &typo3_site::Array,
) -> Result<(), Error> {
    let file = format!("{}/settings.yaml", folder(shell, identifier));
    if settings.is_empty() && !shell.scope.instance.environment.is_file(&file) {
        return Ok(());
    }
    if !write_file(shell, &file, &settings_file_content(settings))? {
        return Err(write_error(
            1590487411,
            format!("Unable to write site settings in sites/{identifier}/settings.yaml"),
        ));
    }
    reload(shell)
}

/// `rename()`: the folder of the site.
pub(crate) fn rename(shell: &Shell<'_, '_>, current: &str, new: &str) -> Result<(), Error> {
    let fal = crate::fal::fal(shell)?;
    // without a name the target is the folder of all sites
    let renamed = !new.is_empty()
        && fal
            .fal
            .fs()
            .rename(&folder(shell, current), &folder(shell, new));
    if !renamed {
        return Err(write_error(
            1522491300,
            format!("Unable to rename folder sites/{current}"),
        ));
    }
    reload(shell)
}

/// `delete()`: the `config.yaml` of the site. Unlike upstream, an identifier is the name of a
/// folder and never a path that leads out of the folder of the sites.
pub(crate) fn delete(shell: &Shell<'_, '_>, identifier: &str) -> Result<(), Error> {
    let fal = crate::fal::fal(shell)?;
    let file_system = fal.fal.fs();
    let file = format!("{}/config.yaml", folder(shell, identifier));
    let is_name = !identifier.contains(['/', '\\', '\0']) && ![".", ".."].contains(&identifier);
    if !is_name || !file_system.file_exists(&file) {
        return Err(Error::exception(
            SITE_NOT_FOUND_EXCEPTION,
            1522866184,
            format!("Site configuration file config.yaml within the site {identifier} not found."),
        ));
    }
    if !file_system.unlink(&file) {
        return Err(write_error(
            1596462020,
            format!("Unable to delete folder sites/{identifier}"),
        ));
    }
    reload(shell)
}

/// `createNewBasicSite()` for the root pages the DataHandler creates; `false` with a warning for
/// the user if the file cannot be written.
pub(crate) fn create_basic_site(
    shell: &Shell<'_, '_>,
    identifier: &str,
    root_page_id: i64,
    entry_point: &str,
) -> Result<bool, Error> {
    use typo3_site::{Array as SiteArray, Value as SiteValue};
    let params = &shell.request.normalized_params;
    let prefix = if shell.scope.backend.configuration.cli {
        &params.site_path
    } else {
        &params.site_url
    };
    let array = |entries: Vec<(&str, SiteValue)>| -> SiteArray {
        entries
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect()
    };
    let language = array(vec![
        ("title", "English".into()),
        ("enabled", SiteValue::Bool(true)),
        ("languageId", SiteValue::Int(0)),
        ("base", "/".into()),
        ("locale", "en_US.UTF-8".into()),
        ("navigationTitle", "English".into()),
        ("flag", "us".into()),
    ]);
    let empty = || SiteValue::Array(SiteArray::new());
    let configuration = array(vec![
        ("rootPageId", SiteValue::Int(root_page_id)),
        ("base", format!("{prefix}{entry_point}").into()),
        (
            "languages",
            SiteArray::list([SiteValue::Array(language)]).into(),
        ),
        ("errorHandling", empty()),
        ("routes", empty()),
        ("dependencies", empty()),
    ]);
    let Some(message) = write_failure(write(shell, identifier, &configuration, false))? else {
        return Ok(true);
    };
    crate::data_handler::enqueue_in_session(
        shell,
        crate::data_handler::FLASH_MESSAGES,
        FlashMessage {
            message,
            title: String::new(),
            severity: Severity::Warning,
            store_in_session: true,
        },
    )?;
    Ok(false)
}
