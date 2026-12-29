//! The extensions of the project: they are copied with their configuration in YAML. PHP code stays
//! behind, and every part of it that TYPO3 would call is a finding.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Value as Json, json};
use typo3_configuration::listeners;
use typo3_configuration::php::scan::Purpose;
use typo3_configuration::uncalled::MAY_HOLD;
use typo3_configuration::{Array, Value, yaml_has_value};
use typo3_core::Environment;
use typo3_csp::PackageMutations;
use typo3_server::bootstrap_package::{self, Support};
use typo3_server::environment::{
    assemble_parts, environment_packages, extension_keys, to_json, write_extension_keys,
};
use typo3_site::{yaml, yaml_dump};

use super::{Area, Finding, Findings, Found, FoundPackage, PackageKind, Severity, Target};
use crate::convert::{Conversion, convert, table, write_file};
use crate::files::{copy_directory, failed};
use crate::project::{PROJECT_FILE, is_extension_key};
use crate::update::text;
use crate::{Error, Notes, Project};

/// System extensions whose own functions are not ported, with what is missing.
const MISSING: [(&str, &str); 15] = [
    ("adminpanel", "the admin panel"),
    ("dashboard", "the dashboard"),
    ("extensionmanager", "the extension manager"),
    ("impexp", "export and import of pages"),
    ("indexed_search", "the search with its index"),
    ("install", "the install tool"),
    ("linkvalidator", "the check of links"),
    (
        "lowlevel",
        "the modules for the configuration and the database",
    ),
    ("opendocs", "the list of open documents"),
    ("reactions", "incoming webhooks"),
    ("recycler", "the recycler"),
    ("styleguide", "the styleguide"),
    ("sys_note", "notes on pages"),
    ("webhooks", "outgoing webhooks"),
    (
        "workspaces",
        "workspaces: drafts are not published and not shown",
    ),
];

/// How many names a finding has.
const NAMES: usize = 8;
/// What restricts editors in the TCA of a column or table.
const RESTRICTIONS: [&str; 25] = [
    "exclude",
    "readOnly",
    "adminOnly",
    "displayCond",
    "eval",
    "required",
    "range",
    "min",
    "max",
    "minitems",
    "maxitems",
    "allowed",
    "disallowed",
    "authMode",
    "foreign_table_where",
    "foreign_match_fields",
    "MM_match_fields",
    "itemsProcFunc",
    "rootLevel",
    "editlock",
    "security",
    "hideTable",
    "enablecolumns",
    "delete",
    "authenticationContext",
];
/// The policies of an extension, without suffix.
const POLICIES: &str = "Configuration/ContentSecurityPolicies";
/// How often a file that cannot be loaded is taken out before the extension is.
const ATTEMPTS: usize = 40;

/// Without a target nothing is written.
pub fn extensions(
    found: &Found,
    target: Option<&Target>,
    repository: &Path,
    findings: &mut Findings,
    notes: Notes<'_>,
) -> Result<(), Error> {
    let active = found.packages.iter().filter(|package| package.is_active);
    let mut paths = Vec::new();
    for package in active
        .clone()
        .filter(|package| package.kind == PackageKind::Extension)
    {
        paths.extend(package.path.clone());
    }
    let mut taken = Vec::new();
    for package in active {
        match package.kind {
            PackageKind::System => system(package, repository, findings),
            PackageKind::Library => {}
            PackageKind::Extension => {
                let Some(path) = &package.path else {
                    // `find` has a finding for it
                    continue;
                };
                notes(&format!("The extension {}", package.key));
                let others: Vec<PathBuf> = paths
                    .iter()
                    .filter(|other| *other != path)
                    .cloned()
                    .collect();
                match convert(path, &others, repository, true) {
                    Ok(conversion) => {
                        report(found, package, path, &conversion, findings);
                        if let Some(target) = target {
                            let is_taken = take(package, path, &conversion, target, findings);
                            match is_taken {
                                Ok(()) => taken.push(package.key.clone()),
                                Err(error) => findings.push(failure(package, &error)),
                            }
                        }
                    }
                    Err(error) => findings.push(failure(package, &error)),
                }
            }
        }
    }
    libraries(found, findings);
    if let Some(target) = target {
        activate(target, taken, findings)?;
        remove_missing_sets(target, findings)?;
    }
    Ok(())
}

fn finding(severity: Severity, package: &FoundPackage, detail: impl Into<String>) -> Finding {
    Finding::new(Area::Extensions, severity, &package.key, detail)
}

fn failure(package: &FoundPackage, error: &str) -> Finding {
    finding(
        Severity::Unsupported,
        package,
        format!("is not taken over: {error}"),
    )
}

fn system(package: &FoundPackage, repository: &Path, findings: &mut Findings) {
    let missing = MISSING.iter().find(|(key, _)| *key == package.key);
    if let Some((_, what)) = missing {
        findings.push(finding(
            Severity::Unsupported,
            package,
            format!("TYPO3 Rust does not have {what} yet"),
        ));
    } else if !is_extension_key(&package.key)
        || !repository.join("typo3/sysext").join(&package.key).is_dir()
    {
        findings.push(finding(
            Severity::Unsupported,
            package,
            "this system extension is not part of TYPO3 14",
        ));
    }
}

/// A list of names in a sentence, cut after some of them.
fn names<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let mut names: Vec<&str> = names.into_iter().collect();
    names.dedup();
    let more = names.len().saturating_sub(NAMES);
    names.truncate(NAMES);
    match more {
        0 => names.join(", "),
        more => format!("{} and {more} more", names.join(", ")),
    }
}

/// "Vendor\Shop\Controller\CartController" is "CartController".
fn short(class: &str) -> &str {
    class.rsplit('\\').next().unwrap_or(class)
}

fn count(count: usize, one: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {one}s"),
    }
}

/// The place of a file of an extension in the project.
fn place(found: &Found, directory: &Path, file: &str) -> String {
    let directory = directory.strip_prefix(&found.root).unwrap_or(directory);
    directory.join(file).display().to_string()
}

/// The Rust code of this program for an extension of others.
fn counterpart(package: &FoundPackage, directory: &Path) -> Option<Support> {
    let name = package.composer_name.as_deref();
    let version = package.version.as_deref().unwrap_or_default();
    (name == Some(bootstrap_package::COMPOSER_NAME))
        .then(|| bootstrap_package::support(version, directory))
}

fn report(
    found: &Found,
    package: &FoundPackage,
    directory: &Path,
    conversion: &Conversion,
    findings: &mut Findings,
) {
    let rust = "Write it in Rust, see docs/Extensions.md.";
    let mut code = Vec::new();
    let counterpart = counterpart(package, directory);
    let is_active = matches!(counterpart, Some(Support::Compared | Support::Similar(_)));
    let left_out = |class: &str| {
        let mut classes = bootstrap_package::OMITTED.iter();
        classes.find(|(name, _)| *name == class.trim_start_matches('\\'))
    };
    // Classes without Rust code; what the program leaves out has its own finding
    let is_missing =
        |class: &str| !is_active || !bootstrap_package::covers(class) && left_out(class).is_none();
    let plugins = plugins(conversion);
    if !plugins.is_empty() {
        let controllers = plugins.iter().map(|(name, controllers)| match controllers {
            controllers if controllers.is_empty() => name.clone(),
            controllers => format!("{name} ({})", controllers.join(", ")),
        });
        let controllers: Vec<String> = controllers.collect();
        code.push((
            format!(
                "{}: {}",
                count(plugins.len(), "plugin"),
                names(controllers.iter().map(String::as_str))
            ),
            "Visitors do not see their content elements until the controllers are written in Rust, see docs/Extensions.md.",
            false,
        ));
    }
    let mut classes: BTreeMap<Purpose, Vec<&str>> = BTreeMap::new();
    let missing = conversion.code.classes.iter();
    for class in missing.filter(|class| is_missing(&class.name)) {
        classes.entry(class.purpose).or_default().push(&class.name);
    }
    for (purpose, classes) in classes {
        let action = match purpose {
            // Those of plugins are named above; upgrades are over
            Purpose::Controller if !plugins.is_empty() => continue,
            Purpose::UpgradeWizard | Purpose::Middleware => continue,
            Purpose::ViewHelper => {
                "Pages whose templates use one of them do not work until it is written in Rust or replaced."
            }
            _ => rust,
        };
        let list = names(classes.iter().map(|class| short(class)));
        code.push((
            format!("{}: {list}", count(classes.len(), &purpose.to_string())),
            action,
            false,
        ));
    }
    let mut kinds: BTreeMap<(bool, bool, String), Vec<String>> = BTreeMap::new();
    let registrations = conversion.registrations().into_iter();
    for registration in registrations.filter(|registration| is_missing(&registration.class)) {
        let key = (
            !registration.is_check,
            registration.may_hold(),
            registration.kind,
        );
        kinds.entry(key).or_default().push(registration.class);
    }
    for ((is_harmless, may_hold, kind), classes) in kinds {
        let list = names(classes.iter().map(|class| short(class)));
        let mut text = format!("{kind}: {list}");
        if !is_harmless {
            text += ". It can refuse something: this check does not take place";
        }
        if may_hold {
            text += &format!(". It protects data: {MAY_HOLD}");
        }
        code.push((text, rust, !is_harmless));
    }
    let mut events = conversion.code.listeners.clone();
    events.retain(|listener| is_missing(&listener.class));
    listeners::sort(&mut events);
    for (is_check, text) in [
        (
            true,
            "of events that decide about access, these checks do not take place",
        ),
        (false, "of other events"),
    ] {
        let events = events
            .iter()
            .filter(|listener| listener.is_check() == is_check);
        let events: Vec<&str> = events.map(|listener| short(&listener.event)).collect();
        if !events.is_empty() {
            let count = count(events.len(), "event listener");
            let text = format!("{count} {text}: {}", names(events));
            code.push((text, rust, is_check));
        }
    }
    let blocks = content_blocks(directory);
    if !blocks.is_empty() {
        code.push((
            format!(
                "{}: {}",
                count(blocks.len(), "Content Block"),
                names(blocks.iter().map(String::as_str))
            ),
            "TYPO3 Rust cannot read Content Blocks yet. Their elements need TCA and a template.",
            false,
        ));
    }

    let version = package.version.as_deref().unwrap_or("without version");
    let files = count(conversion.files.len(), "file");
    let summary = match code.is_empty() {
        true if is_active => format!(
            "{version}: templates, assets and configuration ({files} of PHP read). This program has Rust code for its PHP code"
        ),
        true => format!("{version}: templates, assets and configuration ({files} of PHP read)"),
        false => format!(
            "{version}: templates, assets and configuration ({files} of PHP read). Its PHP code is not taken over: \"Does not work\" lists what is missing"
        ),
    };
    findings.push(finding(Severity::Taken, package, summary));
    if is_active {
        for (_, reason) in bootstrap_package::OMITTED {
            findings.push(finding(Severity::Unsupported, package, reason));
        }
    }
    match counterpart {
        Some(Support::Similar(why)) => {
            findings.push(finding(Severity::Decision, package, why).action(
                "`typo3-rust check --compare https://…` compares the pages with the original.",
            ))
        }
        Some(Support::None(why)) => findings.push(finding(Severity::Unsupported, package, why)),
        Some(Support::Compared) | None => {}
    }
    for (text, action, is_protection) in code {
        let mut finding = finding(Severity::Unsupported, package, text).action(action);
        finding.is_protection = is_protection;
        findings.push(finding);
    }
    for file in &conversion.files {
        let path = place(found, directory, &format!("{}.php", file.name));
        if let Some(first) = file.unfinished.first().filter(|_| file.name == POLICIES) {
            let finding = no_policies(&package.key, &first.reason);
            findings.push(finding.place(&path, first.line));
            continue;
        }
        let is_tca = file.name.starts_with(TCA);
        let mut lost = Vec::new();
        find_lost(
            file.partial.as_ref().unwrap_or(&file.value),
            &mut Vec::new(),
            &mut lost,
        );
        let is_gone = table(&file.name).is_some();
        let is_gone = is_gone && lost.iter().any(|lost| hides_records(&lost.path));
        for entry in &file.unfinished {
            let same = |lost: &Lost| lost.line == entry.line && lost.reason == entry.message();
            let lost = lost.iter().position(same).map(|index| lost.remove(index));
            // One reason is enough for a table that is left out
            if is_gone && !lost.as_ref().is_some_and(|lost| hides_records(&lost.path)) {
                continue;
            }
            if let Some(lost) = lost.filter(|lost| is_tca && !lost.path.is_empty()) {
                findings.push(lost_part(package, &file.name, &lost).place(&path, entry.line));
                continue;
            }
            if is_tca && let Some(restriction) = restriction_set(&entry.source) {
                let detail = format!(
                    "`{restriction}` is left out: {}. {LESS_RESTRICTED}",
                    entry.reason
                );
                let finding = finding(Severity::Unsupported, package, detail)
                    .action("Write it into the YAML file before editors work.");
                findings.push(finding.protection().place(&path, entry.line));
                continue;
            }
            if entry.source.contains("processCmdmapClass") {
                let detail = format!(
                    "hooks for copying, moving and deleting are left out. The server does not know them: {MAY_HOLD}"
                );
                let finding = finding(Severity::Unsupported, package, detail)
                    .action("Register them in ext_localconf.yaml, see docs/Extensions.md.");
                findings.push(finding.protection().place(&path, entry.line));
                continue;
            }
            // Such as the features that switch the policy on
            if entry
                .source
                .to_lowercase()
                .contains("contentsecuritypolicy")
            {
                let detail = "a statement about the Content Security Policy is left out: the site can be less protected than before";
                let finding = finding(Severity::Unsupported, package, detail)
                    .action("Write what it does into the YAML file before the site goes online.");
                findings.push(finding.protection().place(&path, entry.line));
                continue;
            }
            findings.push(
                finding(
                    Severity::Decision,
                    package,
                    format!("a statement is left out: {}", entry.reason),
                )
                .action("Add what it does to the YAML file, see docs/Configuration.md.")
                .place(&path, entry.line),
            );
        }
    }
    let mut files: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (file, message) in &conversion.outdated {
        files.entry(file).or_default().push(message);
    }
    for (file, messages) in files {
        findings.push(
            finding(
                Severity::Decision,
                package,
                format!("outdated TCA in {file}.yaml: {}", names(messages)),
            )
            .action("Change it in the YAML file, nothing reports it later."),
        );
    }
    let is_needed = |note: &&String| !note.starts_with("ext_emconf.php");
    for note in conversion.notes.iter().filter(is_needed) {
        findings.push(finding(Severity::Decision, package, note));
    }
    if let Some(error) = &conversion.container_error {
        findings.push(
            finding(
                Severity::Decision,
                package,
                format!("PHP could not help with the statements above: {error}"),
            )
            .action("Repair it and run `typo3-rust convert` for the extension."),
        );
    }
}

const TCA: &str = "Configuration/TCA/";
const LESS_RESTRICTED: &str =
    "It restricts what editors see or may enter, so they can do more than before";

/// A part of the TCA that is not understood.
struct Lost {
    line: usize,
    reason: String,
    /// Empty for a complete statement.
    path: Vec<String>,
}

fn find_lost(value: &Value, path: &mut Vec<String>, found: &mut Vec<Lost>) {
    let Value::Array(array) = value else {
        return;
    };
    if let Some(mark) = array.get("$unfinished").filter(|mark| !is_list(mark)) {
        found.push(Lost {
            line: mark.get("line").map_or(0, Value::to_int) as usize,
            reason: mark
                .get("reason")
                .map_or(String::new(), Value::to_php_string),
            path: path.clone(),
        });
        return;
    }
    // The operations of a file that changes tables
    if path.is_empty() && array.is_list() {
        for operation in array.values() {
            let nested = ["operations", "else"].iter();
            for nested in nested.filter_map(|name| operation.get(*name)) {
                find_lost(nested, path, found);
            }
            let entries = operation.as_array().into_iter().flat_map(Array::iter);
            for (_, argument) in entries {
                let names = |name: &str| argument.get(name).and_then(Value::as_array);
                let (mut start, value) = match (names("path"), argument.get("table")) {
                    (Some(names), _) => {
                        let names = names.values().map(Value::to_php_string);
                        (names.collect::<Vec<_>>(), argument.get("value"))
                    }
                    (None, Some(table)) => (
                        vec![table.to_php_string(), "columns".into()],
                        argument.get("columnArray"),
                    ),
                    _ => continue,
                };
                if let Some(value) = value {
                    find_lost(value, &mut start, found);
                }
            }
            if operation.get("$unfinished").is_some() {
                find_lost(operation, path, found);
            }
        }
        return;
    }
    for (key, value) in array.iter() {
        path.push(key.to_php_string());
        find_lost(value, path, found);
        path.pop();
    }
}

fn is_list(value: &Value) -> bool {
    value.as_array().is_some_and(Array::is_list)
}

/// A finding about a part that is left out, while the rest is taken over.
fn lost_part(package: &FoundPackage, file: &str, lost: &Lost) -> Finding {
    let (name, reason) = (lost.path.join("."), &lost.reason);
    // Not the name of a column
    let is_restriction = |(index, key): (usize, &String)| {
        RESTRICTIONS.contains(&key.as_str()) && (index == 0 || lost.path[index - 1] != "columns")
    };
    if table(file).is_some() && hides_records(&lost.path) {
        let detail = format!(
            "the table is left out, because `{name}` is not understood: {reason}. Without it, hidden or deleted records would be visible"
        );
        return finding(Severity::Unsupported, package, detail)
            .action("Write the YAML file by hand, see docs/Configuration.md.");
    }
    if lost.path.iter().enumerate().any(is_restriction) {
        return finding(
            Severity::Unsupported,
            package,
            format!("`{name}` is left out: {reason}. {LESS_RESTRICTED}"),
        )
        .action("Write it into the YAML file before editors work.")
        .protection();
    }
    let what = match is_essential(&lost.path) {
        true => format!("the column of `{name}` is left out"),
        false => format!("`{name}` is left out, the rest is taken over"),
    };
    finding(Severity::Decision, package, format!("{what}: {reason}"))
        .action("Write it into the YAML file, see docs/Configuration.md.")
}

/// Whether a table without this part of `ctrl` would show records nobody should see.
fn hides_records(path: &[String]) -> bool {
    let mut path = path.iter().map(String::as_str);
    path.next() == Some("ctrl") && matches!(path.next(), Some("enablecolumns" | "delete"))
}

/// Whether a column is nothing without this part: `config` and its `type`.
fn is_essential(path: &[String]) -> bool {
    let ends_with = |names: &[&str]| {
        let end = path.len().checked_sub(names.len());
        end.is_some_and(|start| path[start..].iter().eq(names))
    };
    ends_with(&["config"]) || ends_with(&["config", "type"])
}

/// The restriction a statement sets that is not understood, such as
/// `$GLOBALS['TCA']['pages']['columns']['title']['displayCond'] = …`.
fn restriction_set(source: &str) -> Option<&str> {
    let target = source.trim_start().strip_prefix("$GLOBALS['TCA']")?;
    let target = target.split('=').next()?;
    let mut keys = target.split(['[', ']', '\'', '"', ' ']);
    let last = keys.rfind(|key| !key.is_empty())?;
    RESTRICTIONS.contains(&last).then_some(last)
}

fn no_policies(key: &str, reason: &str) -> Finding {
    let detail = format!(
        "its Content Security Policy is not taken over ({reason}): the site is less protected than before. Rules of this extension that forbid scripts, styles or frames are missing, and what only this extension allows is blocked"
    );
    Finding::new(Area::Extensions, Severity::Unsupported, key, detail)
        .action("Write Configuration/ContentSecurityPolicies.yaml of the extension before the site goes online, with `mutations` as in the csp.yaml of a site.")
        .protection()
}

/// The plugins of `configurePlugin()` with their controllers.
fn plugins(conversion: &Conversion) -> Vec<(String, Vec<String>)> {
    fn collect(operations: &Value, plugins: &mut BTreeMap<String, Vec<String>>) {
        for operation in operations.as_array().into_iter().flat_map(Array::values) {
            for nested in ["operations", "else"] {
                if let Some(nested) = operation.get(nested) {
                    collect(nested, plugins);
                }
            }
            let Some(plugin) = operation.get("configurePlugin") else {
                continue;
            };
            let name = plugin
                .get("pluginName")
                .map_or(String::new(), Value::to_php_string);
            let controllers = plugin.get("controllerActions").and_then(Value::as_array);
            let controllers = controllers.into_iter().flat_map(Array::keys);
            let controllers = controllers.map(|class| short(&class.to_php_string()).to_string());
            plugins.entry(name).or_default().extend(controllers);
        }
    }
    let mut plugins = BTreeMap::new();
    for file in conversion
        .files
        .iter()
        .filter(|file| file.name == "ext_localconf")
    {
        collect(&file.value, &mut plugins);
    }
    plugins.into_iter().collect()
}

/// The names of the Content Blocks of an extension.
fn content_blocks(directory: &Path) -> Vec<String> {
    let mut blocks = Vec::new();
    for kind in ["ContentElements", "PageTypes", "RecordTypes", "Basics"] {
        let entries = std::fs::read_dir(directory.join("ContentBlocks").join(kind));
        for entry in entries.into_iter().flatten().flatten() {
            blocks.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    blocks.sort();
    blocks
}

/// Libraries of Composer that templates or TypoScript name by their path.
fn libraries(found: &Found, findings: &mut Findings) {
    let libraries: Vec<&str> = found
        .packages
        .iter()
        .filter(|package| package.kind == PackageKind::Library)
        .filter_map(|package| package.composer_name.as_deref())
        .collect();
    let mut named: BTreeMap<&str, String> = BTreeMap::new();
    let extensions = found.packages.iter();
    let extensions =
        extensions.filter(|package| package.kind == PackageKind::Extension && package.is_active);
    for directory in extensions.filter_map(|package| package.path.as_deref()) {
        search(directory, 0, &mut |path, content| {
            for library in &libraries {
                let is_named = [format!("vendor/{library}/"), format!("PKG:{library}:")];
                let line = content
                    .lines()
                    .position(|line| is_named.iter().any(|name| line.contains(name)));
                if let Some(line) = line {
                    let path = path.strip_prefix(&found.root).unwrap_or(path);
                    named
                        .entry(library)
                        .or_insert_with(|| format!("{}:{}", path.display(), line + 1));
                }
            }
        });
    }
    for (library, place) in named {
        let mut finding = Finding::new(
            Area::Extensions,
            Severity::Decision,
            library,
            "a template or TypoScript uses files of this library, which are not taken over",
        )
        .action("Copy the files into Resources/ of your extension and change the path.");
        finding.place = Some(place);
        findings.push(finding);
    }
}

/// Reads the templates, TypoScript and YAML files below a directory.
fn search(directory: &Path, depth: usize, read: &mut dyn FnMut(&Path, &str)) {
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let (path, name) = (entry.path(), entry.file_name());
        let name = name.to_string_lossy();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && depth < 20 && !is_left_out(&name) && !(depth == 0 && name == VENDOR) {
            search(&path, depth + 1, read);
        }
        let suffixes = [".typoscript", ".tsconfig", ".html", ".yaml", ".txt"];
        let is_small = || entry.metadata().is_ok_and(|data| data.len() < 1024 * 1024);
        if kind.is_file()
            && !is_left_out(&name)
            && suffixes.iter().any(|suffix| name.ends_with(suffix))
            && is_small()
            && let Ok(content) = std::fs::read_to_string(&path)
        {
            read(&path, &content);
        }
    }
}

/// The packages of Composer in an extension. Deeper it is a directory of its assets.
const VENDOR: &str = "vendor";

/// Whether a file or directory has nothing for the new project, or may have secrets.
fn is_left_out(name: &str) -> bool {
    let suffixes = [".pem", ".key", ".p12", ".pfx"];
    name.starts_with('.')
        || name == "node_modules"
        || suffixes.iter().any(|suffix| name.ends_with(suffix))
}

/// Copies an extension and writes its YAML files.
fn take(
    package: &FoundPackage,
    directory: &Path,
    conversion: &Conversion,
    target: &Target,
    findings: &mut Findings,
) -> Result<(), String> {
    if !is_extension_key(&package.key) {
        return Err("its key is not valid".into());
    }
    let new = target.packages.join(&package.key);
    if new.symlink_metadata().is_ok() {
        return Err("there are two extensions with this key".into());
    }
    let left_out = std::cell::RefCell::new(0);
    let skip = |path: &Path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        is_left_out(&name) || path == Path::new(VENDOR)
    };
    let copied = copy_directory(directory, &new, &skip, &|_| *left_out.borrow_mut() += 1);
    let written = copied.and_then(|()| {
        manifest(package, &new)?;
        for file in &conversion.files {
            write_configuration(
                &new,
                &file.name,
                file.partial.as_ref().unwrap_or(&file.value),
            )?;
        }
        // Without a YAML file, a PHP file would be an error of the new project
        remove(&new.join("ext_emconf.php"))
    });
    if let Err(error) = written {
        let _ = std::fs::remove_dir_all(&new);
        return Err(error);
    }
    let links = left_out.into_inner();
    if links > 0 {
        findings.push(finding(
            Severity::Decision,
            package,
            format!("{} out of the extension left out", count(links, "link")),
        ));
    }
    Ok(())
}

fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(failed(path)(error)),
        _ => Ok(()),
    }
}

/// Writes a YAML file without what is not understood. If nothing is left, there is no file, and the
/// PHP file goes, too.
fn write_configuration(directory: &Path, name: &str, value: &Value) -> Result<(), String> {
    let php = directory.join(format!("{name}.php"));
    let yaml = directory.join(format!("{name}.yaml"));
    let mut lost = Vec::new();
    find_lost(value, &mut Vec::new(), &mut lost);
    let is_unsafe = table(name).is_some() && lost.iter().any(|lost| hides_records(&lost.path));
    let value = without_unfinished(value, name.starts_with(TCA)).filter(|_| !is_unsafe);
    let value = value.and_then(|value| match table(name) {
        Some(_) => usable_table(value),
        None => Some(value),
    });
    let Some(value) = value else {
        return remove(&php);
    };
    let file = crate::convert::ConvertedFile {
        name: name.to_string(),
        value,
        partial: None,
        unfinished: Vec::new(),
        is_from_php: false,
    };
    let content = file.yaml();
    if !yaml_has_value(&content, &to_json(&file.value)) {
        return Err(format!("{name}.yaml would have another value"));
    }
    // An own YAML file of the extension comes first
    write_file(&yaml, &content, false).map(|_| ())
}

/// A table without the columns whose type is not understood, `None` if there is no `ctrl` or no
/// column.
fn usable_table(value: Value) -> Option<Value> {
    let Value::Array(mut table) = value else {
        return None;
    };
    table.get("ctrl")?;
    let columns = table.get("columns")?.as_array()?.iter();
    let has_type = |column: &Value| {
        column
            .get("config")
            .is_some_and(|config| config.get("type").is_some())
    };
    let columns: Array = columns
        .filter(|(_, column)| has_type(column))
        .map(|(name, column)| (name.clone(), column.clone()))
        .collect();
    table.insert("columns", columns.into());
    Some(table.into())
}

/// The value without the parts that are marked, `None` if it is such a mark. Columns of the TCA go with
/// their `config` or its `type`.
fn without_unfinished(value: &Value, is_tca: bool) -> Option<Value> {
    let Value::Array(array) = value else {
        return Some(value.clone());
    };
    if array.contains_key("$unfinished") {
        return None;
    }
    let is_list = array.is_list();
    let entries = array.iter();
    let entries =
        entries.filter_map(|(key, value)| Some((key.clone(), without_unfinished(value, is_tca)?)));
    let rest: Array = entries.collect();
    // An operation without its value, or a condition without one
    let lost = |name: &str| array.contains_key(name) && !rest.contains_key(name);
    let is_reference = ["conf", "tca", "env", "extensionConfiguration", "rust"]
        .iter()
        .any(|name| array.contains_key(*name));
    if ["when", "path", "value", "then"]
        .iter()
        .any(|name| lost(name))
        || is_reference && lost("default")
        || is_tca && (lost("config") || lost("type"))
    {
        return None;
    }
    Some(Value::Array(match is_list {
        true => rest.to_list(),
        false => rest,
    }))
}

/// The version Composer knows, and what an extension with `ext_emconf.php` needs.
fn manifest(package: &FoundPackage, directory: &Path) -> Result<(), String> {
    let path = directory.join("composer.json");
    let content = std::fs::read(&path).map_err(|_| "it has no composer.json".to_string())?;
    let mut manifest: Json =
        serde_json::from_slice(&content).map_err(|error| format!("composer.json: {error}"))?;
    let Some(entries) = manifest.as_object_mut() else {
        return Err("composer.json is not valid".into());
    };
    let version = package.version.as_deref().unwrap_or_default();
    let version = version.trim_start_matches('v');
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !entries.contains_key("version") && version.split('.').all(is_number) {
        entries.insert("version".into(), version.into());
    }
    let key = &mut manifest["extra"]["typo3/cms"]["extension-key"];
    if key.is_null() {
        *key = package.key.as_str().into();
    }
    let content = serde_json::to_string_pretty(&manifest).map_err(text)?;
    std::fs::write(&path, content + "\n").map_err(failed(&path))
}

/// Adds the extensions to the project. A file the server cannot load is taken out and named, so
/// that the project starts.
fn activate(target: &Target, taken: Vec<String>, findings: &mut Findings) -> Result<(), Error> {
    let system = extension_keys(&target.instance)
        .map_err(text)?
        .unwrap_or_default();
    let mut active: Vec<String> = Vec::new();
    let mut waiting = vec![taken];
    let mut delayed: Vec<String> = Vec::new();
    let mut attempts = 0;
    let mut environment = Json::Null;
    while let Some(next) = waiting.pop() {
        let mut keys = active.clone();
        keys.extend(next.iter().cloned());
        let error = match load(target, &system, &keys) {
            Ok(loaded) => {
                active = keys;
                environment = loaded;
                continue;
            }
            Err(error) => error,
        };
        if attempts < ATTEMPTS
            && let Some((key, file)) = broken_file(&error, &next, &target.packages)
        {
            attempts += 1;
            remove(&target.packages.join(&key).join(format!("{file}.yaml")))?;
            remove(&target.packages.join(&key).join(format!("{file}.php")))?;
            findings.push(match file.as_str() {
                POLICIES => no_policies(&key, "a rule is not valid"),
                _ => {
                    let detail = format!("{file}.yaml is left out: {error}");
                    Finding::new(Area::Extensions, Severity::Unsupported, key, detail)
                        .action("Write the file anew, see docs/Configuration.md.")
                }
            });
            waiting.push(next);
            continue;
        }
        if let [key] = next.as_slice() {
            if !waiting.is_empty() && !delayed.contains(key) {
                delayed.push(key.clone());
                waiting.insert(0, next);
                continue;
            }
            let directory = target.packages.join(key);
            if directory.join(format!("{POLICIES}.yaml")).is_file() {
                findings.push(no_policies(key, "the extension is missing"));
            }
            std::fs::remove_dir_all(&directory).map_err(failed(&directory))?;
            let detail = format!("is not taken over: {error}");
            findings.push(Finding::new(
                Area::Extensions,
                Severity::Unsupported,
                key,
                detail,
            ));
            continue;
        }
        // One after the other. One that needs another waits for it.
        waiting.extend(next.into_iter().rev().map(|key| vec![key]));
    }
    for (extension, columns) in typo3_backend::snapshot::holders(&environment) {
        let tables: BTreeSet<&str> = columns.iter().map(|(table, _)| table.as_str()).collect();
        let tables = tables.into_iter().collect::<Vec<_>>().join(", ");
        let detail = format!(
            "it keeps records of {tables} together. Editors can change them, but not copy, move, delete or translate those that belong together. Whole pages can be copied, moved and deleted"
        );
        findings.push(Finding::new(
            Area::Extensions,
            Severity::Unsupported,
            extension,
            detail,
        ));
    }
    write_project(target, &active)?;
    let keys = [system, active].concat();
    Ok(write_extension_keys(&target.instance, &keys).map_err(text)?)
}

/// A site that depends on a set of an extension that is not here would answer nothing: it goes on
/// without the set.
fn remove_missing_sets(target: &Target, findings: &mut Findings) -> Result<(), Error> {
    let project = Project::load(&target.directory, None, target.repository.clone())?;
    let mut names = Vec::new();
    let own = project
        .packages
        .iter()
        .map(|package| package.directory.clone());
    let system = std::fs::read_dir(target.repository.join("typo3/sysext"));
    let system = system
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path());
    for package in own.chain(system) {
        let sets = std::fs::read_dir(package.join("Configuration/Sets"));
        for set in sets.into_iter().flatten().flatten() {
            let content = std::fs::read_to_string(set.path().join("config.yaml"));
            let set = content
                .ok()
                .and_then(|content| yaml::parse(&content, false).ok());
            names.extend(set.and_then(|set| Some(set.get("name")?.to_php_string())));
        }
    }
    let sites = std::fs::read_dir(target.instance.join("typo3conf/sites"));
    for site in sites.into_iter().flatten().flatten() {
        let path = site.path().join("config.yaml");
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        // A broken file is an error of the site, which the check of the pages names
        let Ok(Value::Array(mut configuration)) = yaml::parse(&content, false) else {
            continue;
        };
        let Some(Value::Array(sets)) = configuration.get("dependencies").cloned() else {
            continue;
        };
        let (there, missing): (Vec<Value>, Vec<Value>) = sets
            .values()
            .cloned()
            .partition(|set| names.contains(&set.to_php_string()));
        if missing.is_empty() {
            continue;
        }
        configuration.insert("dependencies", Array::list(there).into());
        let content = yaml_dump::dump(&configuration.into(), true);
        std::fs::write(&path, content).map_err(failed(&path))?;
        let missing: Vec<String> = missing.iter().map(Value::to_php_string).collect();
        let identifier = site.file_name();
        findings.push(
            Finding::new(
                Area::Sites,
                Severity::Unsupported,
                format!("Site \"{}\"", identifier.to_string_lossy()),
                format!(
                    "goes on without these site sets, whose extension is missing: {}",
                    missing.join(", ")
                ),
            )
            .action("Add them to `dependencies` of the site when the extension is there."),
        );
    }
    Ok(())
}

/// The file of one of the extensions an error of the configuration names.
fn broken_file(error: &str, keys: &[String], packages: &Path) -> Option<(String, String)> {
    let mut places = error.split("EXT:").skip(1).filter_map(|rest| {
        let (path, _) = rest.split_once(".yaml")?;
        let (key, file) = path.split_once('/')?;
        let is_known = keys.iter().any(|known| known == key)
            && packages.join(key).join(format!("{file}.yaml")).is_file()
            && !file.contains("..");
        is_known.then(|| (key.to_string(), file.to_string()))
    });
    places.next()
}

fn write_project(target: &Target, keys: &[String]) -> Result<(), String> {
    let path = target.directory.join(PROJECT_FILE);
    let extensions: Vec<String> = keys.iter().map(|key| format!("packages/{key}")).collect();
    let content = serde_json::to_string_pretty(&json!({"extensions": extensions})).map_err(text)?;
    std::fs::write(&path, content + "\n").map_err(failed(&path))
}

/// Computes the configuration as the server does at its start.
fn load(target: &Target, system: &[String], keys: &[String]) -> Result<Json, String> {
    write_project(target, keys)?;
    let project = Project::load(&target.directory, None, target.repository.clone())?;
    project.link_extensions()?;
    let keys = [system, keys].concat();
    let (environment, _) = assemble_parts(&project.config(), &keys).map_err(text)?;
    // The server reads them when it starts
    let packages = environment_packages(&environment).active;
    PackageMutations::load(&Environment::default(), &packages).map_err(text)?;
    Ok(environment)
}
