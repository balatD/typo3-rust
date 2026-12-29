//! Finds the files of classes by PSR-4, for their constants.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::parser::ClassDeclaration;

/// The classes of some extensions.
#[derive(Default)]
pub struct Classes {
    /// Prefixes of names with their directories
    prefixes: Vec<(String, PathBuf)>,
    found: RefCell<HashMap<String, Option<Rc<ClassDeclaration>>>>,
}

impl Classes {
    /// Adds the classes of a package, as its `composer.json` names them. The first directory with a
    /// class wins.
    pub fn add(&mut self, package: &Path) {
        let Ok(root) = package.canonicalize() else {
            return;
        };
        let composer = std::fs::read(root.join("composer.json")).unwrap_or_default();
        let composer: serde_json::Value = serde_json::from_slice(&composer).unwrap_or_default();
        let prefixes = composer["autoload"]["psr-4"].as_object();
        for (prefix, directories) in prefixes.into_iter().flatten() {
            let directories = match directories {
                serde_json::Value::Array(directories) => directories.iter().collect(),
                directory => vec![directory],
            };
            for directory in directories
                .into_iter()
                .filter_map(serde_json::Value::as_str)
            {
                // Only what lies in the package
                let directory = root.join(directory).canonicalize();
                if let Some(directory) = directory.ok().filter(|path| path.starts_with(&root)) {
                    self.prefixes.push((prefix.clone(), directory));
                }
            }
        }
    }

    /// Adds the packages in a directory.
    pub fn add_all(&mut self, directory: &Path) {
        let entries = std::fs::read_dir(directory).into_iter().flatten().flatten();
        let mut packages: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
        packages.sort();
        for package in packages {
            self.add(&package);
        }
    }

    /// The directories with classes.
    pub fn directories(&self) -> impl Iterator<Item = &Path> {
        self.prefixes
            .iter()
            .map(|(_, directory)| directory.as_path())
    }

    pub fn find(&self, name: &str) -> Option<Rc<ClassDeclaration>> {
        if let Some(class) = self.found.borrow().get(name) {
            return class.clone();
        }
        let class = self.read(name).map(Rc::new);
        self.found
            .borrow_mut()
            .insert(name.to_string(), class.clone());
        class
    }

    fn read(&self, name: &str) -> Option<ClassDeclaration> {
        let is_name =
            |part: &str| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '_');
        if !name.split('\\').all(is_name) {
            return None;
        }
        self.prefixes.iter().find_map(|(prefix, directory)| {
            let path = name.strip_prefix(prefix.as_str())?.replace('\\', "/");
            let path = directory.join(format!("{path}.php")).canonicalize().ok()?;
            let bytes = path.starts_with(directory).then(|| std::fs::read(path))?;
            let classes = super::declarations(&bytes.ok()?).ok()?;
            classes.into_iter().find(|class| class.name == name)
        })
    }
}
