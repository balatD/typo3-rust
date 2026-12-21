//! Unit tests of `Unit\Resource`: file name validation and filters, identifier canonicalization.

use serde_json::Value as Json;
use typo3_core::path::{DEFAULT_FILE_DENY_PATTERN, FileNameValidator};
use typo3_php::Value;
use typo3_resource::driver::{Driver, LocalDriver};
use typo3_resource::filter::{FileExtensionFilter, FilterResult, NameFilter};

use super::common::local_driver;
use crate::oracle::{Instance, Outcome, TestFn};
use crate::{check, check_eq};

pub fn file_name_validator() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "verifyNulCharacterFilesAgainstPatternWithoutFileDenyPattern",
            nul_character_files,
        ),
        ("isValidDetectsNotAllowedFiles", detects_not_allowed_files),
        (
            "isValidAcceptsNotAllowedFilesDueToInsecureSetting",
            accepts_due_to_insecure_setting,
        ),
        ("isValidAcceptAllowedFiles", accepts_allowed_files),
        (
            "isCustomDenyPatternConfigured",
            custom_deny_pattern_configured,
        ),
        (
            "customFileDenyPatternFindsMissingImportantParts",
            missing_important_parts,
        ),
        (
            "defaultFileDenyPatternMatchesPhpExtension",
            default_pattern_matches_php,
        ),
        ("invalidPhpExtensionIsDetected", invalid_php_extension),
    ]
}

pub fn file_name_filter() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "filterHiddenFilesAndFoldersFiltersHiddenFilesAndFolders",
            filters_hidden,
        ),
        (
            "filterHiddenFilesAndFoldersAllowsHiddenFilesAndFolders",
            allows_hidden,
        ),
    ]
}

pub fn file_extension_filter() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "areInlineChildrenFilteredWithInvalidParameters",
            inline_children_with_invalid_parameters,
        ),
        (
            "extensionFilterIgnoresCaseInAllowedExtensionCheck",
            ignores_case,
        ),
    ]
}

pub fn abstract_hierarchical_filesystem_driver() -> Vec<(&'static str, TestFn)> {
    vec![
        (
            "canonicalizeAndCheckFileIdentifierCanonicalizesPath",
            canonicalizes_file_identifier,
        ),
        (
            "canonicalizeAndCheckFolderIdentifierCanonicalizesFolderIdentifier",
            canonicalizes_folder_identifier,
        ),
    ]
}

pub fn abstract_driver() -> Vec<(&'static str, TestFn)> {
    vec![(
        "isCaseSensitiveFileSystemReturnsTrueIfNothingIsConfigured",
        case_sensitive_by_default,
    )]
}

fn argument(arguments: &[Json], index: usize) -> &str {
    arguments
        .get(index)
        .and_then(Json::as_str)
        .unwrap_or_default()
}

fn nul_character_files(_: &Instance, arguments: &[Json]) -> Outcome {
    let file = argument(arguments, 0);
    check!(!FileNameValidator::default().is_valid(file));
    check!(!FileNameValidator::new("").is_valid(file));
    Ok(())
}

fn detects_not_allowed_files(_: &Instance, arguments: &[Json]) -> Outcome {
    check!(!FileNameValidator::default().is_valid(argument(arguments, 0)));
    Ok(())
}

fn accepts_due_to_insecure_setting(_: &Instance, arguments: &[Json]) -> Outcome {
    check!(FileNameValidator::new("\\.phc$").is_valid(argument(arguments, 0)));
    Ok(())
}

fn accepts_allowed_files(_: &Instance, arguments: &[Json]) -> Outcome {
    check!(FileNameValidator::default().is_valid(argument(arguments, 0)));
    Ok(())
}

fn custom_deny_pattern_configured(_: &Instance, _: &[Json]) -> Outcome {
    check!(!FileNameValidator::default().custom_file_deny_pattern_configured());
    check!(FileNameValidator::new("something-else").custom_file_deny_pattern_configured());
    check!(
        !FileNameValidator::new(DEFAULT_FILE_DENY_PATTERN).custom_file_deny_pattern_configured()
    );
    Ok(())
}

fn missing_important_parts(_: &Instance, _: &[Json]) -> Outcome {
    check!(!FileNameValidator::default().missing_important_patterns());
    check!(FileNameValidator::new("\\.php$|.php8$").missing_important_patterns());
    Ok(())
}

fn default_pattern_matches_php(_: &Instance, arguments: &[Json]) -> Outcome {
    let file = argument(arguments, 0);
    let pattern = regex::Regex::new(DEFAULT_FILE_DENY_PATTERN).expect("pattern");
    check!(pattern.is_match(file), "{file}");
    Ok(())
}

fn invalid_php_extension(_: &Instance, arguments: &[Json]) -> Outcome {
    check!(!FileNameValidator::default().is_valid(argument(arguments, 0)));
    Ok(())
}

fn hidden_filter(t: &Instance, arguments: &[Json], show: bool) -> Outcome {
    let fal = t.fal();
    fal.set_show_hidden_files_and_folders(show);
    let driver = LocalDriver::new(Default::default());
    let result = NameFilter::HiddenFilesAndFolders.apply(
        &fal,
        argument(arguments, 0),
        argument(arguments, 1),
        "",
        &driver,
    )?;
    let expected = match &arguments[2] {
        Json::Bool(true) => FilterResult::Keep,
        Json::Number(n) if n.as_i64() == Some(-1) => FilterResult::Exclude,
        other => {
            return Err(crate::oracle::Failure::Assertion(format!(
                "unexpected expectation {other}"
            )));
        }
    };
    check_eq!(result, expected);
    Ok(())
}

fn filters_hidden(t: &Instance, arguments: &[Json]) -> Outcome {
    hidden_filter(t, arguments, false)
}

fn allows_hidden(t: &Instance, arguments: &[Json]) -> Outcome {
    hidden_filter(t, arguments, true)
}

fn inline_children_with_invalid_parameters(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let references = [
        Value::Int(0),
        Value::from(""),
        Value::Null,
        Value::Bool(false),
    ];
    check!(
        FileExtensionFilter::default()
            .filter(&fal, &references, "", "")?
            .is_empty()
    );
    Ok(())
}

fn ignores_case(_: &Instance, arguments: &[Json]) -> Outcome {
    let mut filter = FileExtensionFilter::default();
    filter.set_allowed_file_extensions(argument(arguments, 1));
    filter.set_disallowed_file_extensions(argument(arguments, 2));
    check_eq!(
        filter.is_allowed(argument(arguments, 0)),
        arguments[3].as_bool().unwrap_or(false)
    );
    Ok(())
}

fn canonicalizes_file_identifier(_: &Instance, arguments: &[Json]) -> Outcome {
    let driver = LocalDriver::new(Default::default());
    check_eq!(
        driver.canonicalize_and_check_file_identifier(argument(arguments, 1))?,
        argument(arguments, 0)
    );
    Ok(())
}

fn canonicalizes_folder_identifier(_: &Instance, arguments: &[Json]) -> Outcome {
    let driver = LocalDriver::new(Default::default());
    check_eq!(
        driver.canonicalize_and_check_folder_identifier(argument(arguments, 1))?,
        argument(arguments, 0)
    );
    Ok(())
}

fn case_sensitive_by_default(_: &Instance, _: &[Json]) -> Outcome {
    check!(local_driver("").is_case_sensitive_file_system());
    Ok(())
}
