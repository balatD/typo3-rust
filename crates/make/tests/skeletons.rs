//! Creates every skeleton in a project. `crates/cli/tests/tools.rs` builds and requests them.

use std::path::{Path, PathBuf};

use tempfile::TempDir;
use typo3_make::{Answers, Made, Skeleton};
use typo3_project::Project;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn make(project: &TempDir, skeleton: Skeleton, answers: &[(&str, &str)]) -> Result<Made, String> {
    let answers: Answers = answers
        .iter()
        .map(|(name, answer)| (name.to_string(), answer.to_string()))
        .collect();
    let made = typo3_make::make(skeleton, project.path(), &repository(), &answers);
    made.map_err(|error| error.to_string())
}

fn read(project: &TempDir, file: &str) -> String {
    std::fs::read_to_string(project.path().join(file)).unwrap_or_else(|_| panic!("no {file}"))
}

/// All files with their content.
fn files(directory: &Path) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        match path.is_dir() {
            true => files.extend(self::files(&path)),
            false => files.push((path.clone(), std::fs::read_to_string(&path).unwrap())),
        }
    }
    files.sort();
    files
}

#[test]
fn every_part_can_be_added_to_an_extension_without_rust_code() {
    let project = TempDir::new().unwrap();
    make(
        &project,
        Skeleton::Sitepackage,
        &[("title", "Our Club"), ("vendor", "AcmeWeb")],
    )
    .unwrap();
    make(
        &project,
        Skeleton::Plugin,
        &[("name", "book list"), ("record", "Book")],
    )
    .unwrap();
    make(&project, Skeleton::Module, &[("name", "Statistics")]).unwrap();
    make(&project, Skeleton::Content, &[("name", "Teaser")]).unwrap();
    make(&project, Skeleton::Content, &[("name", "Card")]).unwrap();
    for (path, content) in files(project.path()) {
        assert!(
            !content.contains("__") || content.contains("pagets__"),
            "{path:?}"
        );
        assert!(!path.to_string_lossy().contains("__"), "{path:?}");
    }
    assert!(read(&project, "packages/our_club/composer.json").contains("\"acme-web/our-club\""));
    // The vendor of the package is that of the classes
    let plugin = read(&project, "packages/our_club/src/book_list.rs");
    assert!(
        plugin.contains("AcmeWeb\\\\OurClub\\\\Domain\\\\Model\\\\Book"),
        "{plugin}"
    );
    let library = read(&project, "packages/our_club/src/lib.rs");
    for line in [
        "mod book_list;",
        "book_list::register(registration);",
        "mod statistics;",
        "statistics::register(registration);",
    ] {
        assert!(library.contains(line), "{library}");
    }
    let loaded = Project::load(project.path(), None, repository()).unwrap();
    assert_eq!(loaded.packages[0].crate_name.as_deref(), Some("our-club"));
    let labels = read(
        &project,
        "packages/our_club/Resources/Private/Language/locallang.xlf",
    );
    for label in ["skip", "plugin.book_list", "content.teaser", "content.card"] {
        assert!(labels.contains(&format!("id=\"{label}\"")), "{labels}");
    }

    // A second one with the same name changes nothing
    let before = files(project.path());
    for (skeleton, answers) in [
        (Skeleton::Content, &[("name", "Teaser")][..]),
        (Skeleton::Module, &[("name", "statistics")]),
        (
            Skeleton::Plugin,
            &[("name", "BookList"), ("record", "Other")],
        ),
        (Skeleton::Plugin, &[("name", "Other"), ("record", "Book")]),
        (Skeleton::Sitepackage, &[("title", "Our Club")]),
        (Skeleton::Extension, &[("directory", "packages/felogin")]),
    ] {
        let error = make(&project, skeleton, answers).unwrap_err();
        assert!(
            error.contains("exists") || error.contains("has an extension"),
            "{error}"
        );
        assert!(files(project.path()) == before, "{error}");
    }
}

#[test]
fn what_cannot_be_added_is_told() {
    let project = TempDir::new().unwrap();
    make(
        &project,
        Skeleton::Extension,
        &[("directory", "packages/shop")],
    )
    .unwrap();
    let extension = project.path().join("packages/shop");
    let write = |file: &str, content: &str| {
        let file = extension.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    };
    let mine = [
        (
            "ext_localconf.yaml",
            "[{set: {path: [a], value: 1}}] # mine\n",
        ),
        (
            "src/lib.rs",
            "pub fn register(\n    registration: &mut typo3_server::Registration,\n) {\n}\n",
        ),
        (
            "Configuration/TCA/Overrides/tt_content.yaml",
            "# mine\n- set: {path: [a], value: 1}\n",
        ),
    ];
    for (file, content) in mine {
        write(file, content);
    }
    let made = make(&project, Skeleton::Plugin, &[("name", "Books")]).unwrap();
    let by_hand: Vec<_> = made
        .by_hand
        .iter()
        .map(|entry| entry.file.file_name().unwrap())
        .collect();
    assert_eq!(by_hand, ["lib.rs", "ext_localconf.yaml"]);
    assert!(made.by_hand[1].text.contains("configurePlugin"));
    assert_eq!(
        read(&project, "packages/shop/ext_localconf.yaml"),
        mine[0].1
    );
    assert_eq!(read(&project, "packages/shop/src/lib.rs"), mine[1].1);
    assert!(
        read(
            &project,
            "packages/shop/Configuration/TCA/Overrides/tt_content.yaml"
        )
        .starts_with(mine[2].1)
    );
}

#[test]
fn a_site_uses_the_new_theme() {
    let project = TempDir::new().unwrap();
    let site = project.path().join("instance/typo3conf/sites/main");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(
        site.join("config.yaml"),
        "base: / # mine\ndependencies:\n  - typo3/fluid-styled-content\n",
    )
    .unwrap();
    let page = typo3_project::update::SIMPLE_PAGE;
    std::fs::write(site.join("setup.typoscript"), page).unwrap();
    let made = make(&project, Skeleton::Sitepackage, &[("title", "Our Club")]).unwrap();
    assert_eq!(
        read(&project, "instance/typo3conf/sites/main/config.yaml"),
        "base: / # mine\ndependencies:\n  - typo3/fluid-styled-content\n  - vendor/our-club\n"
    );
    assert_eq!(made.removed.len(), 1);
    assert!(!site.join("setup.typoscript").exists());

    // A page of the author stays
    let mine = "page = PAGE\npage.10 = TEXT\n";
    std::fs::write(site.join("setup.typoscript"), mine).unwrap();
    let made = make(&project, Skeleton::Sitepackage, &[("title", "Other")]).unwrap();
    assert_eq!(
        read(&project, "instance/typo3conf/sites/main/setup.typoscript"),
        mine
    );
    assert_eq!(made.by_hand.len(), 1);
}
