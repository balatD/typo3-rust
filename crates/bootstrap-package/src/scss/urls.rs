//! The paths in `url()`, which are relative to the SCSS file or to the theme of the extension.

use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::{Captures, Regex};

/// From the directory of the CSS files to the root.
const ROOT: &str = "../../../../";

/// `url` returns the address of a public file with "EXT:".
pub fn replace(
    css: &str,
    directories: &[&Path],
    packages: &[(String, PathBuf)],
    url: &dyn Fn(&str) -> Result<String, String>,
) -> String {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"url\s*\(\s*["']?([^\\'")]+)["']?\s*\)"#).expect("valid pattern")
    });
    let replaced = ADDRESS.replace_all(css, |found: &Captures<'_>| {
        let path = found[1].trim_end();
        let is_data = path
            .get(..5)
            .is_some_and(|start| start.eq_ignore_ascii_case("data:"));
        let is_external = ["//", "http://", "https://"]
            .iter()
            .any(|start| path.starts_with(start));
        if is_data || is_external {
            return found[0].to_string();
        }
        let address = directories
            .iter()
            .find_map(|directory| public_address(&directory.join(path), packages, url));
        let address = address.unwrap_or_else(|| path.to_string());
        format!(
            "url(\"{ROOT}{}\")",
            address.strip_prefix('/').unwrap_or(&address)
        )
    });
    replaced.into_owned()
}

fn public_address(
    file: &Path,
    packages: &[(String, PathBuf)],
    url: &dyn Fn(&str) -> Result<String, String>,
) -> Option<String> {
    let mut path = PathBuf::new();
    for component in file.components() {
        match component {
            Component::ParentDir => {
                path.pop();
            }
            component => path.push(component),
        }
    }
    let (key, rest) = packages.iter().find_map(|(key, directory)| {
        let rest = path.strip_prefix(directory).ok()?;
        Some((key, rest.to_str()?))
    })?;
    path.is_file()
        .then(|| url(&format!("EXT:{key}/{rest}")).ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_lead_to_the_files_of_the_extension() {
        let directory = tempfile::tempdir().unwrap();
        let package = directory.path().join("one");
        for name in ["scss/a.png", "img/b.svg", "Theme/c.png"] {
            let file = package.join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        std::fs::write(directory.path().join("out.png"), "").unwrap();
        let (scss, theme) = (package.join("scss"), package.join("Theme"));
        let packages = [("one".to_string(), package)];
        let replaced = |css: &str| {
            replace(css, &[&scss, &theme], &packages, &|name| {
                Ok(name.replace("EXT:one", "/ext"))
            })
        };
        for (before, after) in [
            ("url(a.png)", "url(\"../../../../ext/scss/a.png\")"),
            (
                "url( '../img/b.svg' )",
                "url(\"../../../../ext/img/b.svg\")",
            ),
            ("url(\"c.png\")", "url(\"../../../../ext/Theme/c.png\")"),
            (
                "url(fileadmin/d.png)",
                "url(\"../../../../fileadmin/d.png\")",
            ),
            (
                "url(/fileadmin/d.png)",
                "url(\"../../../../fileadmin/d.png\")",
            ),
            ("url(../../out.png)", "url(\"../../../../../../out.png\")"),
            (
                "url(https://example.com/a.png)",
                "url(https://example.com/a.png)",
            ),
            ("url(//example.com/a.png)", "url(//example.com/a.png)"),
            (
                "url(data:image/png;base64,AA)",
                "url(data:image/png;base64,AA)",
            ),
        ] {
            assert_eq!(replaced(before), after);
        }
        let image = "url(\"data:image/svg+xml,%3csvg xmlns='http://www.w3.org/2000/svg'%3e\")";
        assert_eq!(replaced(image), image);
    }
}
