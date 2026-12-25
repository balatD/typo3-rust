//! The files of the skeletons, from `template/`.

use std::path::Path;

use serde_json::Value as Json;

use typo3_project::files::failed;
use typo3_project::project::{Package, read};
use typo3_project::requests;
use typo3_project::update::{self, SIMPLE_PAGE, defines_page};

use crate::plan::{self, Made, Plan};
use crate::{
    Answers, Skeleton, camel_case, check_new_key, directory_key, list_extension, packages,
    title_of, words,
};

macro_rules! template {
    ($path:literal) => {
        include_str!(concat!("template/", $path))
    };
}

const SVG: &str = template!("Extension.svg");
const CARGO: &str = template!("plugin/Cargo.toml");

/// The extension with a plugin that lists and shows records, and a listener that denies access.
const SAMPLE: [(&str, &str); 14] = [
    ("composer.json", template!("composer.json")),
    ("Cargo.toml", template!("Cargo.toml")),
    ("ext_localconf.yaml", template!("ext_localconf.yaml")),
    (
        "Configuration/TCA/Overrides/pages.yaml",
        template!("pages.yaml"),
    ),
    (
        "Configuration/TCA/Overrides/tt_content.yaml",
        template!("tt_content.yaml"),
    ),
    (
        "Configuration/TCA/tx___name___domain_model_item.yaml",
        template!("item.yaml"),
    ),
    (LABELS, template!("locallang.xlf")),
    (
        "Resources/Private/Templates/Item/List.html",
        template!("List.html"),
    ),
    (
        "Resources/Private/Templates/Item/Show.html",
        template!("Show.html"),
    ),
    ("Resources/Public/Icons/Extension.svg", SVG),
    ("src/access.rs", template!("access.rs")),
    ("src/lib.rs", template!("lib.rs")),
    ("tests/access.rs", template!("access_test.rs")),
    ("tests/plugin.rs", template!("plugin.rs")),
];

const EXTENSION: [(&str, &str); 8] = [
    ("composer.json", template!("extension/composer.json")),
    ("Cargo.toml", CARGO),
    (
        "ext_localconf.yaml",
        template!("extension/ext_localconf.yaml"),
    ),
    (
        "Configuration/Icons.yaml",
        template!("extension/Icons.yaml"),
    ),
    (LABELS, template!("extension/locallang.xlf")),
    ("Resources/Public/Icons/Extension.svg", SVG),
    ("src/lib.rs", template!("extension/lib.rs")),
    ("tests/boot.rs", template!("extension/boot.rs")),
];

const SITEPACKAGE: [(&str, &str); 28] = [
    ("composer.json", template!("sitepackage/composer.json")),
    (
        "ext_localconf.yaml",
        template!("sitepackage/ext_localconf.yaml"),
    ),
    (
        "Configuration/Sets/__Name__/config.yaml",
        template!("sitepackage/config.yaml"),
    ),
    (
        "Configuration/Sets/__Name__/settings.definitions.yaml",
        template!("sitepackage/settings.definitions.yaml"),
    ),
    (
        "Configuration/Sets/__Name__/setup.typoscript",
        template!("sitepackage/setup.typoscript"),
    ),
    (
        "Configuration/Sets/__Name__/page.tsconfig",
        template!("sitepackage/page.tsconfig"),
    ),
    (
        "Configuration/BackendLayouts/Start.tsconfig",
        template!("sitepackage/LayoutStart.tsconfig"),
    ),
    (
        "Configuration/BackendLayouts/Page.tsconfig",
        template!("sitepackage/LayoutPage.tsconfig"),
    ),
    (
        "Configuration/BackendLayouts/Sidebar.tsconfig",
        template!("sitepackage/LayoutSidebar.tsconfig"),
    ),
    (
        "Configuration/RTE/Default.yaml",
        template!("sitepackage/rte.yaml"),
    ),
    (LABELS, template!("extension/locallang.xlf")),
    (
        "Resources/Private/Templates/Layouts/Site.fluid.html",
        template!("sitepackage/Layout.html"),
    ),
    (
        "Resources/Private/Templates/Pages/Default.fluid.html",
        template!("sitepackage/Default.html"),
    ),
    (
        "Resources/Private/Templates/Pages/__Name__Page.fluid.html",
        template!("sitepackage/Default.html"),
    ),
    (
        "Resources/Private/Templates/Pages/__Name__Start.fluid.html",
        template!("sitepackage/PageStart.html"),
    ),
    (
        "Resources/Private/Templates/Pages/__Name__Sidebar.fluid.html",
        template!("sitepackage/PageSidebar.html"),
    ),
    (
        "Resources/Private/Templates/Partials/Header.fluid.html",
        template!("sitepackage/Header.html"),
    ),
    (
        "Resources/Private/Templates/Partials/Menu.fluid.html",
        template!("sitepackage/Menu.html"),
    ),
    (
        "Resources/Private/Templates/Partials/Breadcrumb.fluid.html",
        template!("sitepackage/Breadcrumb.html"),
    ),
    (
        "Resources/Private/Templates/Partials/Footer.fluid.html",
        template!("sitepackage/Footer.html"),
    ),
    (
        "Resources/Public/Css/site.css",
        template!("sitepackage/site.css"),
    ),
    (
        "Resources/Public/Css/rte.css",
        template!("sitepackage/rte.css"),
    ),
    ("Resources/Public/Icons/Extension.svg", SVG),
    (
        "Resources/Public/Icons/Favicon.svg",
        template!("sitepackage/Favicon.svg"),
    ),
    (
        "Configuration/Icons.yaml",
        template!("extension/Icons.yaml"),
    ),
    (requests::FILE, template!("sitepackage/requests.yaml")),
    (update::CONTENT, template!("sitepackage/content.yaml")),
    (
        "Resources/Private/Templates/Partials/Picture.fluid.html",
        template!("sitepackage/Picture.html"),
    ),
];

const DEV: &str = "`typo3-rust dev` starts the project.";
const TEST: &str = "`typo3-rust test` runs the tests.";
const LABELS: &str = "Resources/Private/Language/locallang.xlf";

/// The names of an extension in the templates.
struct Names(Vec<(&'static str, String)>);

impl Names {
    fn new(key: &str, vendor: &str, title: &str) -> Self {
        let words = words(key);
        let name = camel_case(&words);
        let lower = name.to_lowercase();
        Self(vec![
            ("__key__", key.into()),
            ("__ident__", key.into()),
            ("__crate__", key.replace('_', "-")),
            ("__Name__", name.clone()),
            ("__name__", lower),
            ("__camel__", words[0].clone() + &name[words[0].len()..]),
            ("__Vendor__", vendor.into()),
            ("__vendor__", self::words(vendor).join("-")),
            ("__title__", title.into()),
        ])
    }

    fn fill(&self, text: &str) -> String {
        self.0.iter().fold(text.to_string(), |text, (name, value)| {
            text.replace(name, value)
        })
    }
}

fn add_labels(plan: &mut Plan, root: &Path, names: &Names, labels: &str) -> Result<(), String> {
    let start = names.fill(template!("extension/locallang.xlf"));
    plan.extend(root, LABELS, &start, &names.fill(labels), plan::labels)
}

/// Creates a new extension, then lists it in the project.
fn create(
    project: &Path,
    target: &Path,
    files: &[(&str, &str)],
    names: &Names,
) -> Result<Made, String> {
    if target.symlink_metadata().is_ok() {
        return Err(format!("{} exists", target.display()));
    }
    std::fs::create_dir_all(target).map_err(failed(target))?;
    let mut plan = Plan::default();
    for (path, content) in files {
        plan.create(target, &names.fill(path), names.fill(content))?;
    }
    let made = plan.write()?;
    list_extension(project, target)?;
    Ok(made)
}

pub fn extension(project: &Path, repository: &Path, answers: &Answers) -> Result<Made, String> {
    let target = project.join(&answers["directory"]);
    let key = &directory_key(&answers["directory"]);
    check_new_key(key, project, repository)?;
    let mut names = Names::new(key, &answers["vendor"], &answers["title"]);
    let is_sample = answers["sample"] == "yes";
    let mut made = if is_sample {
        // The sample has a fixed vendor
        names
            .0
            .push(("Vendor\\", format!("{}\\", answers["vendor"])));
        names
            .0
            .push(("\"vendor/", format!("\"{}/", names.fill("__vendor__"))));
        create(project, &target, &SAMPLE, &names)?
    } else {
        create(project, &target, &EXTENSION, &names)?
    };
    made.next = vec![DEV.into(), TEST.into()];
    if !is_sample {
        made.next
            .push("`typo3-rust make plugin`, `make module` and `make content` add parts to the extension.".into());
    }
    Ok(made)
}

pub fn sitepackage(project: &Path, repository: &Path, answers: &Answers) -> Result<Made, String> {
    let target = project.join(&answers["directory"]);
    let key = &directory_key(&answers["directory"]);
    check_new_key(key, project, repository)?;
    let names = Names::new(key, &answers["vendor"], &answers["title"]);
    let labels = plan::labels(
        &names.fill(template!("extension/locallang.xlf")),
        template!("sitepackage/labels.txt"),
    )?;
    let files: Vec<(&str, &str)> = SITEPACKAGE
        .iter()
        .map(|(path, content)| {
            (
                *path,
                if *path == LABELS {
                    labels.as_str()
                } else {
                    *content
                },
            )
        })
        .collect();
    // Before the first file is written, so that an error leaves nothing behind
    let mut site = Plan::default();
    if let Some(name) = answers.get("site").filter(|site| *site != "none") {
        use_set(
            &mut site,
            project,
            name,
            &names.fill("__vendor__/__crate__"),
        )?;
    }
    let mut made = create(project, &target, &files, &names)?;
    let used = site.write()?;
    made.changed = used.changed;
    made.removed = used.removed;
    made.by_hand = used.by_hand;
    made.next = vec![DEV.into()];
    // A new project starts with pages that have their layout
    if project.join("instance").exists() {
        made.next.push("Choose \"Start page\" as backend layout of the start page and \"Page\" for its subpages, in the page properties below Appearance.".into());
    }
    made.next
        .push("Change name and colors of the site in the module Setup, below Settings.".into());
    Ok(made)
}

/// Has a site use a site set, and removes the page the tool wrote for a site without theme.
fn use_set(plan: &mut Plan, project: &Path, site: &str, set: &str) -> Result<(), String> {
    let directory = format!("instance/typo3conf/sites/{site}");
    plan.extend(
        project,
        &format!("{directory}/config.yaml"),
        "",
        set,
        plan::site_set,
    )?;
    let page = plan::below(project, &format!("{directory}/setup.typoscript"))?;
    if page.is_file() {
        let content = read(&page)?;
        if content == SIMPLE_PAGE {
            plan.remove(page);
        } else if defines_page(&content) {
            plan.by_hand(
                page,
                "the site has a PAGE of its own, which comes after that of the theme",
                "Remove `page = PAGE` and what belongs to it.",
            );
        }
    }
    Ok(())
}

/// The vendor in the name of the package, e.g. "Acme" of "acme/book-list".
fn vendor(package: &Package) -> String {
    let composer = read(&package.directory.join("composer.json")).unwrap_or_default();
    let composer: Json = serde_json::from_str(&composer).unwrap_or_default();
    let name = composer["name"].as_str().unwrap_or_default();
    let vendor = camel_case(&words(name.split('/').next().unwrap_or_default()));
    match vendor.starts_with(|c: char| c.is_ascii_uppercase()) {
        true => vendor,
        false => "Vendor".into(),
    }
}

/// A plugin, module or content element in an extension of the project.
pub fn element(skeleton: Skeleton, project: &Path, answers: &Answers) -> Result<Made, String> {
    let packages = packages(project)?;
    let package = packages
        .iter()
        .find(|package| package.key == answers["extension"])
        .ok_or("The extension is gone.")?;
    let root = &package.directory;
    let words = words(&answers["name"]);
    let element = camel_case(&words);
    let mut names = Names::new(&package.key, &vendor(package), &answers["title"]);
    let signature = names.fill("__name___") + &element.to_lowercase();
    names.0.extend([
        ("__signature__", signature),
        ("__Element__", element),
        ("__element__", words.join("_")),
        ("__dashed__", words.join("-")),
    ]);
    let mut plan = Plan::default();
    let next = match skeleton {
        Skeleton::Plugin => plugin(&mut plan, root, answers, &mut names)?,
        Skeleton::Module => module(&mut plan, root, answers, &mut names)?,
        _ => content(&mut plan, root, &names)?,
    };
    let mut made = plan.write()?;
    made.next = next;
    Ok(made)
}

/// Adds a Rust module to the crate of the extension, which it creates if there is none.
fn rust(
    plan: &mut Plan,
    root: &Path,
    names: &Names,
    code: &str,
    test: &str,
    dependencies: &str,
) -> Result<(), String> {
    let module = names.fill("__element__");
    plan.create(root, &format!("src/{module}.rs"), names.fill(code))?;
    plan.create(root, &format!("tests/{module}.rs"), names.fill(test))?;
    let library = names.fill(template!("plugin/lib.rs"));
    plan.extend(root, "src/lib.rs", &library, &module, plan::library)?;
    let manifest = names.fill(CARGO);
    plan.extend(
        root,
        "Cargo.toml",
        &manifest,
        dependencies,
        plan::dependencies,
    )
}

fn plugin(
    plan: &mut Plan,
    root: &Path,
    answers: &Answers,
    names: &mut Names,
) -> Result<Vec<String>, String> {
    let record = words(&answers["record"]);
    names.0.extend([
        ("__Record__", camel_case(&record)),
        ("__record__", record.join("")),
        ("__recordtitle__", title_of(&answers["record"])),
    ]);
    for (path, content) in [
        (
            "Configuration/TCA/tx___name___domain_model___record__.yaml",
            template!("plugin/table.yaml"),
        ),
        (
            "Resources/Private/Templates/__Record__/List.fluid.html",
            template!("plugin/List.html"),
        ),
        (
            "Resources/Private/Templates/__Record__/Show.fluid.html",
            template!("plugin/Show.html"),
        ),
    ] {
        plan.create(root, &names.fill(path), names.fill(content))?;
    }
    rust(
        plan,
        root,
        names,
        template!("plugin/plugin.rs"),
        template!("plugin/test.rs"),
        "typo3-extbase\ntypo3-server\n",
    )?;
    let localconf = names.fill(template!("plugin/ext_localconf.yaml"));
    plan.extend(root, "ext_localconf.yaml", "", &localconf, plan::yaml_list)?;
    let overrides = names.fill(template!("plugin/tt_content.yaml"));
    let path = "Configuration/TCA/Overrides/tt_content.yaml";
    plan.extend(root, path, "", &overrides, plan::yaml_list)?;
    add_labels(plan, root, names, template!("plugin/labels.txt"))?;
    Ok(vec![
        TEST.into(),
        names.fill("Add the plugin \"__title__\" to a page in the module Layout, and create records in the module Records."),
    ])
}

fn module(
    plan: &mut Plan,
    root: &Path,
    answers: &Answers,
    names: &mut Names,
) -> Result<Vec<String>, String> {
    names.0.extend([
        ("__parent__", answers["parent"].clone()),
        ("__access__", answers["access"].clone()),
    ]);
    for (path, content) in [
        (
            "Resources/Private/Language/module___element__.xlf",
            template!("module/module.xlf"),
        ),
        (
            "Resources/Private/Templates/__Element__/Index.fluid.html",
            template!("module/Index.html"),
        ),
        (
            "Resources/Public/Icons/Module__Element__.svg",
            template!("module/Module.svg"),
        ),
    ] {
        plan.create(root, &names.fill(path), names.fill(content))?;
    }
    rust(
        plan,
        root,
        names,
        template!("module/module.rs"),
        template!("module/test.rs"),
        "typo3-backend-utility\ntypo3-extbase\ntypo3-php\ntypo3-server\n",
    )?;
    for (path, addition) in [
        (
            "Configuration/Backend/Modules.yaml",
            template!("module/Modules.yaml"),
        ),
        ("Configuration/Icons.yaml", template!("module/Icons.yaml")),
    ] {
        plan.extend(root, path, "", &names.fill(addition), plan::yaml_mapping)?;
    }
    Ok(vec![
        TEST.into(),
        names.fill("Open the module \"__title__\" in the backend; editors need it in the access list of their group."),
    ])
}

fn content(plan: &mut Plan, root: &Path, names: &Names) -> Result<Vec<String>, String> {
    for (path, content) in [
        (
            "Configuration/TypoScript/__Element__.typoscript",
            template!("content/content.typoscript"),
        ),
        (
            "Resources/Private/Templates/Content/__Element__.fluid.html",
            template!("content/Content.html"),
        ),
        (
            "Resources/Private/Templates/Preview/__Element__.fluid.html",
            template!("content/Preview.html"),
        ),
        (
            "Resources/Public/Icons/Content__Element__.svg",
            template!("content/Content.svg"),
        ),
    ] {
        plan.create(root, &names.fill(path), names.fill(content))?;
    }
    for (path, addition) in [
        (
            "ext_localconf.yaml",
            template!("content/ext_localconf.yaml"),
        ),
        (
            "Configuration/TCA/Overrides/tt_content.yaml",
            template!("content/tt_content.yaml"),
        ),
        (requests::FILE, template!("content/requests.yaml")),
    ] {
        plan.extend(root, path, "", &names.fill(addition), plan::yaml_list)?;
    }
    let icons = names.fill(template!("content/Icons.yaml"));
    plan.extend(
        root,
        "Configuration/Icons.yaml",
        "",
        &icons,
        plan::yaml_mapping,
    )?;
    let tsconfig = names.fill(template!("content/page.tsconfig"));
    plan.extend(
        root,
        "Configuration/page.tsconfig",
        "",
        &tsconfig,
        plan::tsconfig,
    )?;
    add_labels(plan, root, names, template!("content/labels.txt"))?;
    Ok(vec![
        TEST.into(),
        names.fill("Add the content element \"__title__\" to a page in the module Layout."),
    ])
}
