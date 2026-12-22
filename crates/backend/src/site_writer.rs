//! `SiteWriter::createNewBasicSite()` of `typo3/cms-core` for the root pages the DataHandler
//! creates: writes the site configuration and makes the site available to the running instance.

use typo3_fluid_typo3::messaging::{FlashMessage, Severity};

use crate::Error;
use crate::shell::Shell;

/// Writes the configuration of a site with one language; `false` with a warning for the user if
/// the file cannot be written.
pub(crate) fn create_basic_site(
    shell: &Shell<'_, '_>,
    identifier: &str,
    root_page_id: i64,
    entry_point: &str,
) -> Result<bool, Error> {
    let scope = shell.scope;
    let instance = scope.instance;
    let environment = &instance.environment;
    let folder = format!(
        "{}/sites/{identifier}",
        typo3_frontend::config_path(environment)
    );
    let file = format!("{folder}/config.yaml");
    let configuration = crate::fal::configuration(shell);
    let fal = crate::fal::fal(shell)?;
    let file_system = fal.fal.fs();
    if !environment.file_exists(&folder) {
        file_system
            .mkdir_deep(&configuration, &folder)
            .map_err(crate::fal::fal_error)?;
    } else if environment.file_exists(&file) {
        return Err(Error::unsupported(
            "merging into an existing site configuration",
        ));
    }
    let params = &shell.request.normalized_params;
    let prefix = if scope.backend.configuration.cli {
        &params.site_path
    } else {
        &params.site_url
    };
    let base = yaml_string(&format!("{prefix}{entry_point}"));
    let content = format!(
        "base: {base}
dependencies: {{  }}
errorHandling: {{  }}
languages:
  -
    title: English
    enabled: true
    languageId: 0
    base: /
    locale: en_US.UTF-8
    navigationTitle: English
    flag: us
rootPageId: {root_page_id}
routes: {{  }}
"
    );
    if file_system.write(&file, content.as_bytes()).is_err() {
        crate::data_handler::enqueue_in_session(
            shell,
            crate::data_handler::FLASH_MESSAGES,
            FlashMessage {
                message: format!(
                    "Unable to write site configuration in sites/{identifier}/config.yaml"
                ),
                title: String::new(),
                severity: Severity::Warning,
                store_in_session: true,
            },
        )?;
        return Ok(false);
    }
    file_system.fix_permissions(&configuration, &file, false);
    instance
        .reload_sites(scope.globals.exec_time)
        .map_err(|error| Error::engine(error.to_string()))?;
    Ok(true)
}

/// A URL or path as `Yaml::dump()` writes it: quoted with characters YAML gives a meaning.
fn yaml_string(text: &str) -> String {
    let special = |character: char| " \t'\":{}[],&*#?".contains(character);
    let special_start = |character: char| "-?|<>=!%@`".contains(character);
    if text.contains(special) || text.starts_with(special_start) {
        format!("'{}'", text.replace('\'', "''"))
    } else {
        text.to_string()
    }
}
