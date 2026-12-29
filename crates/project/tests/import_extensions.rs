//! The extensions of an imported project, without Docker: a sitepackage in the common style, what
//! nobody understands, and hostile files.

use std::path::{Path, PathBuf};

use tempfile::TempDir;
use typo3_configuration::Array;
use typo3_project::Project;
use typo3_project::import::extensions::extensions;
use typo3_project::import::report::{markdown, text};
use typo3_project::import::{Findings, Found, FoundPackage, Mode, PackageKind, Severity, Target};
use typo3_server::environment::extension_keys;

fn repository() -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    path.canonicalize().unwrap()
}

struct Case {
    root: TempDir,
    packages: Vec<FoundPackage>,
}

impl Case {
    fn new() -> Self {
        static HOME: std::sync::OnceLock<TempDir> = std::sync::OnceLock::new();
        let home = HOME.get_or_init(|| TempDir::new().unwrap());
        // SAFETY: every test sets the same value before it does anything else
        unsafe {
            std::env::set_var("TYPO3_RUST_HOME", home.path());
            std::env::set_var("DOCKER", "/nonexistent/docker");
        }
        let case = Self {
            root: TempDir::new().unwrap(),
            packages: Vec::new(),
        };
        case.write("new/typo3-rust.json", "{\"extensions\": []}");
        case.write(
            "new/instance/typo3conf/system/extensions.yaml",
            "- fluid_styled_content\n",
        );
        case.write(
            "new/instance/typo3conf/system/settings.yaml",
            "SYS: {encryptionKey: 'a-key-only-for-this-test-with-more-than-forty-characters'}\n",
        );
        case.write(
            "new/instance/typo3conf/sites/main/config.yaml",
            "rootPageId: 1\nbase: /\ndependencies: [typo3/fluid-styled-content, acme/there, acme/missing]\nlanguages: []\n",
        );
        std::fs::create_dir_all(case.root.path().join("new/packages")).unwrap();
        case
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().canonicalize().unwrap().join(path)
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.path(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.path(path)).ok()
    }

    /// An extension with these files.
    fn extension(&mut self, key: &str, requires: &str, files: &[(&str, &str)]) {
        let name = key.replace('_', "-");
        let composer = format!(
            r#"{{"name": "acme/{name}", "type": "typo3-cms-extension", "require": {{{requires}}}, "extra": {{"typo3/cms": {{"extension-key": "{key}"}}}}, "autoload": {{"psr-4": {{"Acme\\{key}\\": "Classes/"}}}}}}"#
        );
        self.write(&format!("old/packages/{key}/composer.json"), &composer);
        for (path, content) in files {
            self.write(&format!("old/packages/{key}/{path}"), content);
        }
        self.packages.push(FoundPackage {
            key: key.into(),
            composer_name: Some(format!("acme/{name}")),
            version: Some("1.2.3".into()),
            path: Some(self.path(&format!("old/packages/{key}"))),
            kind: PackageKind::Extension,
            is_active: true,
        });
    }

    fn found(&self) -> Found {
        Found {
            root: self.path("old"),
            mode: Mode::Composer,
            version: "14.3.13".into(),
            web: self.path("old/public"),
            vendor: None,
            config: self.path("old/config"),
            packages: self.packages.clone(),
            sites: Vec::new(),
            settings: Array::new(),
        }
    }

    fn import(&self, is_check: bool) -> Findings {
        let target = Target {
            directory: self.path("new"),
            instance: self.path("new/instance"),
            packages: self.path("new/packages"),
            repository: repository(),
        };
        let mut findings = Findings::default();
        let target = (!is_check).then_some(&target);
        extensions(&self.found(), target, &repository(), &mut findings, &|_| {}).unwrap();
        findings
    }

    fn active(&self) -> Vec<String> {
        extension_keys(&self.path("new/instance")).unwrap().unwrap()
    }

    /// The server can load what was written.
    fn boots(&self) {
        let project = Project::load(&self.path("new"), None, repository()).unwrap();
        project.link_extensions().unwrap();
        typo3_server::environment::load_environment(&project.config()).unwrap();
    }
}

fn details(findings: &Findings, key: &str, severity: Severity) -> Vec<String> {
    let of = findings.0.iter();
    of.filter(|finding| finding.subject == key && finding.severity == severity)
        .map(|finding| finding.detail.clone())
        .collect()
}

#[test]
fn a_sitepackage_is_taken_over_without_docker() {
    let mut case = Case::new();
    case.extension(
        "there",
        "\"acme/base\": \"*\"",
        &[
            ("Configuration/Sets/There/config.yaml", "name: acme/there\nlabel: There\n"),
            ("Configuration/TCA/Overrides/tt_content.php", "<?php\nuse TYPO3\\CMS\\Core\\Utility\\ExtensionManagementUtility;\nExtensionManagementUtility::addRecordType(['label' => 'Teaser', 'value' => 'there_teaser'], 'header');\n"),
            ("Configuration/Icons.php", "<?php return ['a' => ['source' => 'EXT:there/a.svg']];"),
            ("Resources/Private/Templates/A.html", "<p>x</p>"),
            ("Resources/Public/a.css", "a {}"),
            (".env", "SECRET=1"),
            ("Resources/Private/server.key", "SECRET"),
            ("node_modules/a.js", "x"),
            ("vendor/acme/a.php", "x"),
            ("Resources/Public/scss/vendor/_a.scss", "a {}"),
            ("ext_emconf.php", "<?php $EM_CONF[$_EXTKEY] = ['version' => '1.2.3'];"),
        ],
    );
    // Found after the one that needs it
    case.extension("base", "", &[("Configuration/TCA/tx_base.php", "<?php return ['ctrl' => ['title' => 'Base', 'label' => 'title'], 'columns' => ['title' => ['label' => 'x', 'config' => ['type' => 'input']]], 'types' => [['showitem' => 'title']]];")]);
    let findings = case.import(false);
    for key in ["there", "base"] {
        assert!(
            details(&findings, key, Severity::Unsupported).is_empty(),
            "{findings:#?}"
        );
        assert!(
            details(&findings, key, Severity::Decision).is_empty(),
            "{findings:#?}"
        );
    }
    assert_eq!(case.active(), ["fluid_styled_content", "there", "base"]);
    let new = "new/packages/there";
    let overrides = case.read(&format!(
        "{new}/Configuration/TCA/Overrides/tt_content.yaml"
    ));
    assert!(overrides.unwrap().starts_with("- addRecordType:\n"));
    for taken in ["a.css", "scss/vendor/_a.scss"] {
        let file = format!("{new}/Resources/Public/{taken}");
        assert!(case.read(&file).is_some(), "{taken}");
    }
    for left_out in [
        ".env",
        "Resources/Private/server.key",
        "node_modules/a.js",
        "vendor/acme/a.php",
        "ext_emconf.php",
    ] {
        assert_eq!(case.read(&format!("{new}/{left_out}")), None, "{left_out}");
    }
    assert!(
        case.read(&format!("{new}/composer.json"))
            .unwrap()
            .contains("\"version\": \"1.2.3\"")
    );
    case.boots();
    // The site would not answer with a set that is not there
    let site = case
        .read("new/instance/typo3conf/sites/main/config.yaml")
        .unwrap();
    assert!(
        site.contains("acme/there") && !site.contains("acme/missing"),
        "{site}"
    );
    assert!(details(&findings, "Site \"main\"", Severity::Unsupported)[0].contains("acme/missing"));
}

#[test]
fn code_is_named_and_the_project_starts() {
    let mut case = Case::new();
    case.extension(
        "code",
        "",
        &[
            ("ext_localconf.php", r"<?php
use TYPO3\CMS\Extbase\Utility\ExtensionUtility;
ExtensionUtility::configurePlugin('Code', 'List', [\Acme\code\Controller\ListController::class => 'list']);
$GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processDatamapClass'][] = \Acme\code\Guard::class;
\Acme\code\Client::start('my-api-key-1234');
"),
            ("Configuration/TCA/tx_code.php", r"<?php
$settings = \Acme\code\Settings::all();
return [
    'ctrl' => ['title' => 'Code', 'label' => 'title', 'hideTable' => $settings['hidden']],
    'columns' => [
        'title' => ['label' => 'x', 'config' => ['type' => 'input', 'size' => $settings['size']]],
        'other' => ['label' => 'x', 'config' => $settings['config']],
    ],
    'types' => [['showitem' => 'title']],
];"),
            ("Configuration/TCA/Overrides/pages.php", r"<?php
\TYPO3\CMS\Core\Utility\ExtensionManagementUtility::addFieldsToPalette('missing_table', 'x', 'y');
$GLOBALS['TCA']['pages']['ctrl']['label'] .= [];
"),
            ("Classes/ViewHelpers/PriceViewHelper.php", "<?php\nnamespace Acme\\code\\ViewHelpers;\nclass PriceViewHelper extends \\TYPO3Fluid\\Fluid\\Core\\ViewHelper\\AbstractViewHelper {}"),
            ("Classes/Processor.php", "<?php\nnamespace Acme\\code;\nuse TYPO3\\CMS\\Frontend\\ContentObject\\DataProcessorInterface;\nfinal class Processor implements DataProcessorInterface {}"),
            ("Classes/Listener.php", "<?php\nnamespace Acme\\code;\n#[\\TYPO3\\CMS\\Core\\Attribute\\AsEventListener]\nclass Listener { public function __invoke(\\TYPO3\\CMS\\Core\\Domain\\Access\\RecordAccessGrantedEvent $event): void {} }"),
            (
                "Configuration/ContentSecurityPolicies.php",
                "<?php\nreturn new Map();",
            ),
            ("ContentBlocks/ContentElements/teaser/config.yaml", "name: acme/teaser"),
        ],
    );
    let findings = case.import(false);
    let missing = details(&findings, "code", Severity::Unsupported).join("\n");
    for expected in [
        "1 plugin: List (ListController)",
        "1 ViewHelper: PriceViewHelper",
        "1 data processor: Processor",
        "hook processDatamapClass (t3lib/class.t3lib_tcemain.php): Guard. It can refuse something: this check does not take place",
        "1 event listener of events that decide about access, these checks do not take place: RecordAccessGrantedEvent",
        "1 Content Block: teaser",
        "its Content Security Policy is not taken over",
    ] {
        assert!(missing.contains(expected), "{expected}\n{missing}");
    }
    let places: Vec<&str> = findings
        .0
        .iter()
        .filter_map(|finding| finding.place.as_deref())
        .collect();
    for expected in [
        "packages/code/ext_localconf.php:5",
        "packages/code/Configuration/TCA/tx_code.php:2",
        "packages/code/Configuration/TCA/tx_code.php:7",
    ] {
        assert!(places.contains(&expected), "{expected} {places:?}");
    }
    // Neither the code nor its values are in a report
    for report in [
        text(&case.found(), &findings),
        markdown(&case.found(), &findings),
        serde_json::to_string(&findings).unwrap(),
    ] {
        assert!(!report.contains("my-api-key"), "{report}");
    }
    assert_eq!(case.active(), ["fluid_styled_content", "code"]);
    case.boots();
    let table = case
        .read("new/packages/code/Configuration/TCA/tx_code.yaml")
        .unwrap();
    assert!(
        table.contains("title: Code") && table.contains("type: input"),
        "{table}"
    );
    assert!(
        !table.contains("size") && !table.contains("other") && !table.contains("unfinished"),
        "{table}"
    );
}

/// A file the server cannot load is left out, not the extension; an extension that cannot be loaded
/// at all does not keep the others from working.
#[test]
fn a_broken_extension_does_not_stop_the_others() {
    let mut case = Case::new();
    // It needs one that comes later
    case.extension("early", "\"acme/good\": \"*\"", &[]);
    case.extension(
        "good",
        "",
        &[("Configuration/Icons.php", "<?php return [];")],
    );
    case.extension(
        "needy",
        "\"acme/nowhere\": \"*\", \"typo3/cms-core\": \"^14\"",
        &[],
    );
    case.extension(
        "wrong",
        "",
        &[
            (
                "Configuration/TCA/Overrides/a.php",
                "<?php\n$GLOBALS['TCA']['pages']['ctrl']['title']['x'] = 1;",
            ),
            ("Configuration/Backend/Modules.yaml", "a: [\n"),
        ],
    );
    let findings = case.import(false);
    let active = case.active();
    assert!(
        active.contains(&"good".to_string()) && active.contains(&"wrong".to_string()),
        "{active:?} {findings:#?}"
    );
    assert!(
        active.contains(&"early".to_string()),
        "{active:?} {findings:#?}"
    );
    let wrong = details(&findings, "wrong", Severity::Unsupported).join("\n");
    assert!(
        wrong.contains("Configuration/TCA/Overrides/a.yaml is left out"),
        "{wrong}"
    );
    if !active.contains(&"needy".to_string()) {
        assert!(!details(&findings, "needy", Severity::Unsupported).is_empty());
        assert!(!case.path("new/packages/needy").exists());
    }
    case.boots();
}

#[test]
fn links_do_not_lead_out_of_an_extension() {
    let mut case = Case::new();
    case.write("secret/data.php", "<?php return ['secret' => 'TOPSECRET'];");
    let statement = "<?php $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['x'] = 'TOPSECRET';";
    case.write("secret/localconf.php", statement);
    case.extension(
        "evil",
        "",
        &[("Configuration/Services.yaml", "services: {}")],
    );
    let extension = case.path("old/packages/evil");
    let link = |to: &str, from: &str| {
        let from = extension.join(from);
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(case.path(to), from).unwrap();
    };
    link("secret/data.php", "Configuration/Icons.php");
    link("secret/localconf.php", "ext_localconf.php");
    link("secret", "Configuration/TCA");
    link("secret", "Resources");
    let findings = case.import(false);
    let all = std::process::Command::new("grep")
        .args(["-r", "TOPSECRET"])
        .arg(case.path("new"))
        .output()
        .unwrap();
    assert!(
        all.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&all.stdout)
    );
    assert!(!format!("{findings:?}").contains("TOPSECRET"));
    assert!(!findings.0.is_empty());
}

#[test]
fn a_check_writes_nothing() {
    let mut case = Case::new();
    case.extension(
        "good",
        "",
        &[("Configuration/Icons.php", "<?php return [];")],
    );
    let findings = case.import(true);
    assert_eq!(details(&findings, "good", Severity::Taken).len(), 1);
    assert!(!case.path("new/packages/good").exists());
    assert_eq!(case.active(), ["fluid_styled_content"]);
}

#[test]
fn system_extensions_and_libraries_are_named() {
    let mut case = Case::new();
    case.extension(
        "site",
        "",
        &[
            (
                "Configuration/setup.typoscript",
                "a = b\npage.10 = vendor/acme/icons/a.svg\n",
            ),
            ("Resources/Private/A.html", "no library"),
        ],
    );
    for (key, name, kind) in [
        ("workspaces", "typo3/cms-workspaces", PackageKind::System),
        ("seo", "typo3/cms-seo", PackageKind::System),
        ("", "acme/icons", PackageKind::Library),
        ("", "acme/unused", PackageKind::Library),
    ] {
        case.packages.push(FoundPackage {
            key: key.into(),
            composer_name: Some(name.into()),
            version: None,
            path: None,
            kind,
            is_active: true,
        });
    }
    let findings = case.import(true);
    assert_eq!(
        details(&findings, "workspaces", Severity::Unsupported).len(),
        1
    );
    assert!(details(&findings, "seo", Severity::Unsupported).is_empty());
    let library = findings
        .0
        .iter()
        .find(|finding| finding.subject == "acme/icons")
        .unwrap();
    assert_eq!(
        library.place.as_deref(),
        Some("packages/site/Configuration/setup.typoscript:2")
    );
    assert!(
        !findings
            .0
            .iter()
            .any(|finding| finding.subject == "acme/unused")
    );
}

const POLICY: &str = r"<?php
use TYPO3\CMS\Core\Security\ContentSecurityPolicy\{Directive, Mutation, MutationCollection, MutationMode, Scope, SourceKeyword, UriValue};
return \TYPO3\CMS\Core\Type\Map::fromEntries([Scope::frontend(), new MutationCollection(
    new Mutation(MutationMode::Set, Directive::ScriptSrc, SourceKeyword::self, new UriValue(HOST)),
)]);";

/// The policy comes along as a whole, or the report says that the site is less protected.
#[test]
fn a_missing_policy_is_a_missing_protection() {
    let mut case = Case::new();
    let good = POLICY.replace("HOST", "'https://a.example'");
    let calculated = POLICY.replace("HOST", "\\Acme\\Host::name()");
    let file = "Configuration/ContentSecurityPolicies.php";
    case.extension("good", "", &[(file, &good)]);
    case.extension("calculated", "", &[(file, &calculated)]);
    let invalid = "frontend: {mutations: [{mode: nothing, directive: script-src, sources: []}]}\n";
    let yaml = "Configuration/ContentSecurityPolicies.yaml";
    case.extension("invalid", "", &[(yaml, invalid)]);
    case.extension(
        "switch",
        "",
        &[("ext_localconf.php", "<?php\n$GLOBALS['TYPO3_CONF_VARS']['SYS']['features']['security.frontend.enforceContentSecurityPolicy'] = \\Acme\\Settings::isStrict();")],
    );
    // They need each other, so that none can be loaded
    case.extension("circle", "\"acme/round\": \"*\"", &[(file, &good)]);
    case.extension("round", "\"acme/circle\": \"*\"", &[]);
    let findings = case.import(false);
    let policy = case.read(&format!("new/packages/good/{yaml}")).unwrap();
    assert!(
        policy.contains("https://a.example") && policy.contains("mode: set"),
        "{policy}"
    );
    for key in ["calculated", "invalid"] {
        assert_eq!(
            case.read(&format!("new/packages/{key}/{yaml}")),
            None,
            "{key}"
        );
        assert!(case.active().contains(&key.to_string()), "{key}");
    }
    let protections: Vec<&str> = findings
        .0
        .iter()
        .filter(|finding| finding.is_protection)
        .map(|finding| {
            assert!(
                finding.detail.contains("less protected than before"),
                "{finding:?}"
            );
            finding.subject.as_str()
        })
        .collect();
    assert_eq!(protections, ["calculated", "switch", "invalid", "circle"]);
    case.boots();
}

/// A hook of the command map can keep records together; the report says what editors cannot do.
#[test]
fn a_hook_that_keeps_records_together_is_named() {
    let mut case = Case::new();
    let hook = |class: &str| {
        format!(
            "<?php\n$GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processCmdmapClass'][] = \\Acme\\{class}::class;"
        )
    };
    let column = "<?php
\\TYPO3\\CMS\\Core\\Utility\\ExtensionManagementUtility::addTCAcolumns('tt_content', ['tx_mybox_parent' => ['config' => ['type' => 'select', 'renderType' => 'selectSingle', 'foreign_table' => 'tt_content']]]);";
    let (known, other) = (hook("Holds"), hook("Other"));
    case.extension(
        "my_box",
        "",
        &[
            ("ext_localconf.php", &known),
            ("Configuration/TCA/Overrides/tt_content.php", column),
        ],
    );
    case.extension("other", "", &[("ext_localconf.php", &other)]);
    let list = "$GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processCmdmapClass']";
    let unread = format!("<?php\n{list} = \\Acme\\Hooks::all();");
    let column = column.replace("tx_mybox_", "tx_unread_");
    case.extension(
        "unread",
        "",
        &[
            ("ext_localconf.php", &unread),
            ("Configuration/TCA/Overrides/tt_content.php", &column),
        ],
    );
    let findings = case.import(false);
    let unread = details(&findings, "unread", Severity::Unsupported).join("\n");
    assert!(unread.contains("The server does not know them"), "{unread}");
    for key in ["my_box", "other"] {
        let details = details(&findings, key, Severity::Unsupported).join("\n");
        assert!(
            details.contains("It protects data: it may keep"),
            "{details}"
        );
        let is_known = details.contains("it keeps records of tt_content together");
        assert_eq!(is_known, key == "my_box", "{details}");
    }
}

/// An unknown value costs only its key, and a restriction that is lost is a missing protection.
#[test]
fn unknown_values_cost_only_their_key() {
    let mut case = Case::new();
    let table = "<?php
return [
    'ctrl' => ['title' => 'Item', 'label' => 'title', 'sortby' => \\Acme\\A::sort(), 'delete' => 'deleted'],
    'columns' => [
        'title' => ['label' => 'Title', 'exclude' => \\Acme\\A::isExcluded(), 'config' => ['type' => 'input', 'size' => \\Acme\\A::size(), 'eval' => 'trim']],
        'until' => ['label' => 'Until', 'config' => ['type' => 'datetime', 'range' => ['upper' => mktime(0, 0, 0, 1, 1, 2038)]]],
        'max' => ['label' => 'Max', 'config' => ['type' => 'number', 'default' => \\Acme\\A::max()]],
        'other' => ['label' => 'Other', 'config' => ['type' => \\Acme\\A::type()]],
    ],
    'types' => ['0' => ['showitem' => 'title, until, max, other']],
];";
    let hidden = table.replace("'delete' => 'deleted'", "'delete' => \\Acme\\A::field()");
    let overrides = "<?php
$columns = [
    'tx_acme_one' => ['label' => 'One', 'config' => ['type' => 'input', 'max' => \\Acme\\A::max()]],
    'tx_acme_two' => ['label' => 'Two', 'config' => ['type' => 'check']],
    'tx_acme_three' => ['label' => 'Three', 'config' => \\Acme\\A::config()],
];
\\TYPO3\\CMS\\Core\\Utility\\ExtensionManagementUtility::addTCAcolumns('pages', $columns);
$GLOBALS['TCA']['pages']['columns']['title']['displayCond'] = \\Acme\\A::condition();
$GLOBALS['TCA']['pages']['types']['7'] = ['showitem' => \\Acme\\A::fields()];";
    case.extension(
        "acme",
        "",
        &[
            ("Configuration/TCA/tx_acme_item.php", table),
            ("Configuration/TCA/tx_acme_hidden.php", &hidden),
            ("Configuration/TCA/Overrides/pages.php", overrides),
        ],
    );
    let findings = case.import(false);
    let file = |name: &str| case.read(&format!("new/packages/acme/Configuration/TCA/{name}.yaml"));
    assert_eq!(file("tx_acme_hidden"), None);
    let table = typo3_site::yaml::parse(&file("tx_acme_item").unwrap(), false).unwrap();
    let column = |table: &typo3_configuration::Value, name: &str| {
        table
            .get("columns")
            .unwrap()
            .get(name)
            .map(typo3_server::environment::to_json)
    };
    let expected =
        serde_json::json!({"label": "Title", "config": {"type": "input", "eval": "trim"}});
    assert_eq!(column(&table, "title").unwrap(), expected);
    let upper = &column(&table, "until").unwrap()["config"]["range"]["upper"];
    assert_eq!(upper["$mktime"], serde_json::json!([0, 0, 0, 1, 1, 2038]));
    assert_eq!(
        column(&table, "max").unwrap()["config"],
        serde_json::json!({"type": "number"})
    );
    assert_eq!(column(&table, "other"), None);
    let pages = file("Overrides/pages").unwrap();
    assert!(
        pages.contains("tx_acme_one") && pages.contains("tx_acme_two"),
        "{pages}"
    );
    assert!(
        !pages.contains("tx_acme_three") && !pages.contains("displayCond"),
        "{pages}"
    );

    let of = |is_protection: bool| -> Vec<&str> {
        let findings = findings.0.iter().filter(|finding| finding.place.is_some());
        let findings = findings.filter(|finding| finding.is_protection == is_protection);
        findings.map(|finding| finding.detail.as_str()).collect()
    };
    let has = |list: &[&str], start: &str| {
        assert!(
            list.iter().any(|detail| detail.starts_with(start)),
            "{start}: {list:#?}"
        );
    };
    let (lost, protection) = (of(false), of(true));
    has(&lost, "`ctrl.sortby` is left out, the rest is taken over: ");
    has(
        &lost,
        "`columns.title.config.size` is left out, the rest is taken over: ",
    );
    has(
        &lost,
        "`columns.max.config.default` is left out, the rest is taken over: ",
    );
    has(
        &lost,
        "the column of `columns.other.config.type` is left out: ",
    );
    has(
        &lost,
        "the table is left out, because `ctrl.delete` is not understood: ",
    );
    has(
        &lost,
        "the column of `pages.columns.tx_acme_three.config` is left out: ",
    );
    has(&lost, "a statement is left out: ");
    has(&protection, "`columns.title.exclude` is left out: ");
    has(
        &protection,
        "`pages.columns.tx_acme_one.config.max` is left out: ",
    );
    has(&protection, "`displayCond` is left out: ");
    assert_eq!(protection.len(), 3, "{protection:#?}");
    case.boots();
}

#[test]
fn code_that_this_program_has_in_rust_is_not_missing() {
    let view_helper = "<?php\nnamespace BK2K\\BootstrapPackage\\ViewHelpers;\nclass IconViewHelper extends \\TYPO3Fluid\\Fluid\\Core\\ViewHelper\\AbstractViewHelper {}";
    let own = view_helper.replace("IconViewHelper", "OwnViewHelper");
    let hooks = r"<?php
$GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_pagerenderer.php']['render-preProcess'][] = \BK2K\BootstrapPackage\Hooks\PageRenderer\PreProcessHook::class . '->execute';
$GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_pagerenderer.php']['render-preProcess'][] = \BK2K\BootstrapPackage\Hooks\PageRenderer\GoogleFontHook::class . '->execute';
";
    let import = |version: &str| {
        let mut case = Case::new();
        case.extension(
            "bootstrap_package",
            "",
            &[
                ("Classes/ViewHelpers/IconViewHelper.php", view_helper),
                ("Classes/ViewHelpers/OwnViewHelper.php", &own),
                ("ext_localconf.php", hooks),
            ],
        );
        case.packages[0].composer_name = Some("bk2k/bootstrap-package".into());
        case.packages[0].version = Some(version.into());
        case.extension(
            "other",
            "",
            &[("ext_localconf.php", r"<?php
$GLOBALS['TYPO3_CONF_VARS']['SYS']['Objects'][\BK2K\BootstrapPackage\Service\CompileService::class] = ['className' => \Acme\other\CompileService::class];
")],
        );
        case.import(true)
    };
    // A changed class of a known version, and another version
    for (version, why) in [
        ("16.0.1", "its PHP code is not that of version 16.0.1"),
        (
            "v16.4.0",
            "was compared with version 16.0.1, this is 16.4.0",
        ),
    ] {
        let findings = import(version);
        let missing = details(&findings, "bootstrap_package", Severity::Unsupported).join("\n");
        assert!(missing.contains("1 ViewHelper: OwnViewHelper"), "{missing}");
        assert!(missing.contains("Google Fonts"), "{missing}");
        for known in ["IconViewHelper", "PreProcessHook", "GoogleFontHook"] {
            assert!(!missing.contains(known), "{known}\n{missing}");
        }
        let decisions = details(&findings, "bootstrap_package", Severity::Decision).join("\n");
        assert!(decisions.contains(why), "{decisions}");
        let other = details(&findings, "other", Severity::Unsupported).join("\n");
        let replaced = "replacement of a class (XCLASS): CompileService";
        assert!(other.contains(replaced), "{other}");
    }
    let missing = details(
        &import("15.0.5"),
        "bootstrap_package",
        Severity::Unsupported,
    );
    let missing = missing.join("\n");
    for expected in [
        "for version 16.0.1, this is 15.0.5",
        "2 ViewHelpers: IconViewHelper, OwnViewHelper",
        "PreProcessHook, GoogleFontHook",
    ] {
        assert!(missing.contains(expected), "{expected}\n{missing}");
    }
}

#[test]
fn the_only_data_structure_of_a_flex_form_takes_the_place_of_the_list() {
    let mut case = Case::new();
    case.extension(
        "flex",
        "",
        &[
            ("Configuration/FlexForms/A.xml", "<T3DataStructure><ROOT><type>array</type><el></el></ROOT></T3DataStructure>"),
            ("Configuration/TCA/Overrides/tt_content.php", r"<?php
$GLOBALS['TCA']['tt_content']['columns']['one'] = ['label' => 'x', 'config' => ['type' => 'flex', 'ds' => ['default' => 'FILE:EXT:flex/Configuration/FlexForms/A.xml']]];
$GLOBALS['TCA']['tt_content']['columns']['two'] = ['label' => 'x', 'config' => ['type' => 'flex', 'ds' => ['a' => 'FILE:EXT:flex/a', 'b' => 'FILE:EXT:flex/b']]];
"),
        ],
    );
    let findings = case.import(false);
    let written = case
        .read("new/packages/flex/Configuration/TCA/Overrides/tt_content.yaml")
        .unwrap();
    assert!(
        written.contains("ds: 'FILE:EXT:flex/Configuration/FlexForms/A.xml'"),
        "{written}"
    );
    assert!(written.contains("a: 'FILE:EXT:flex/a'"), "{written}");
    let decisions = details(&findings, "flex", Severity::Decision).join("\n");
    assert!(
        decisions.contains("two: ds as array") && !decisions.contains("one: ds"),
        "{decisions}"
    );
}

#[test]
fn templates_know_the_fluid_namespaces_of_an_extension() {
    let mut case = Case::new();
    let namespaces = "<?php return ['acme' => ['Acme\\\\names\\\\ViewHelpers']];";
    case.extension(
        "names",
        "",
        &[("Configuration/Fluid/Namespaces.php", namespaces)],
    );
    case.import(false);
    let project = Project::load(&case.path("new"), None, repository()).unwrap();
    project.link_extensions().unwrap();
    let environment = typo3_server::environment::load_environment(&project.config()).unwrap();
    // Those of the core are known without a file
    assert_eq!(
        environment["confVars"]["SYS"]["fluid"]["namespaces"],
        serde_json::json!({"acme": ["Acme\\names\\ViewHelpers"]})
    );
}
