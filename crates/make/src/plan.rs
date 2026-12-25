//! The files a skeleton adds. Everything is checked before the first one is written. A file that
//! exists only gets additions, and only if the result still has all it had before; otherwise the
//! addition is a text for the author.

use std::io::Write;
use std::path::{Component, Path, PathBuf};

use typo3_configuration::{Array, Value};
use typo3_project::files::failed;
use typo3_site::yaml::parse;

/// An addition the author has to make.
#[derive(Debug, Clone, PartialEq)]
pub struct ByHand {
    pub file: PathBuf,
    pub reason: String,
    pub text: String,
}

/// What a skeleton did.
#[derive(Debug, Default)]
pub struct Made {
    pub created: Vec<PathBuf>,
    pub changed: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
    pub by_hand: Vec<ByHand>,
    /// What to do next, one sentence each.
    pub next: Vec<String>,
}

#[derive(Default)]
pub struct Plan {
    create: Vec<(PathBuf, String)>,
    change: Vec<(PathBuf, String)>,
    remove: Vec<PathBuf>,
    by_hand: Vec<ByHand>,
}

/// `root` with a path below it that no symbolic link leads out of.
pub fn below(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let path = Path::new(relative);
    let is_plain = path
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    if relative.is_empty() || !is_plain {
        return Err(format!("{relative}: not a path below {}", root.display()));
    }
    let root = root.canonicalize().map_err(failed(root))?;
    let target = root.join(path);
    let existing = target
        .ancestors()
        .find(|path| path.symlink_metadata().is_ok())
        .unwrap_or(&root);
    match existing.canonicalize() {
        Ok(real) if real.starts_with(&root) => Ok(target),
        _ => Err(format!(
            "{}: leads out of {}",
            existing.display(),
            root.display()
        )),
    }
}

impl Plan {
    /// A file that must not exist.
    pub fn create(&mut self, root: &Path, relative: &str, content: String) -> Result<(), String> {
        let path = below(root, relative)?;
        if path.symlink_metadata().is_ok() {
            return Err(format!("{} exists, choose another name", path.display()));
        }
        self.create.push((path, content));
        Ok(())
    }

    pub fn remove(&mut self, path: PathBuf) {
        self.remove.push(path);
    }

    pub fn by_hand(&mut self, file: PathBuf, reason: &str, text: &str) {
        self.by_hand.push(ByHand {
            file,
            reason: reason.into(),
            text: text.into(),
        });
    }

    /// Adds `addition` to a file, which is `start` without additions if it does not exist. `add`
    /// returns the new content, or why it does not know where the addition belongs.
    pub fn extend(
        &mut self,
        root: &Path,
        relative: &str,
        start: &str,
        addition: &str,
        add: impl Fn(&str, &str) -> Result<String, String>,
    ) -> Result<(), String> {
        let path = below(root, relative)?;
        let exists = path.symlink_metadata().is_ok();
        let content = match exists {
            true => std::fs::read_to_string(&path).map_err(failed(&path))?,
            false => start.to_string(),
        };
        match add(&content, addition) {
            Ok(new) if exists && new == content => {}
            Ok(new) if exists => self.change.push((path, new)),
            Ok(new) => self.create.push((path, new)),
            Err(reason) => self.by_hand(path, &reason, addition),
        }
        Ok(())
    }

    /// Writes everything.
    pub fn write(self) -> Result<Made, String> {
        let mut made = Made {
            by_hand: self.by_hand,
            ..Made::default()
        };
        for (path, content) in self.create {
            if let Some(directory) = path.parent() {
                std::fs::create_dir_all(directory).map_err(failed(directory))?;
            }
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .and_then(|mut file| file.write_all(content.as_bytes()))
                .map_err(failed(&path))?;
            made.created.push(path);
        }
        for (path, content) in self.change {
            std::fs::write(&path, content).map_err(failed(&path))?;
            made.changed.push(path);
        }
        for path in self.remove {
            std::fs::remove_file(&path).map_err(failed(&path))?;
            made.removed.push(path);
        }
        Ok(made)
    }
}

fn joined(content: &str, addition: &str) -> String {
    let separator = match content.is_empty() || content.ends_with('\n') {
        true => "",
        false => "\n",
    };
    format!("{content}{separator}{addition}")
}

fn yaml(text: &str) -> Result<Value, String> {
    parse(text, false).map_err(|error| format!("the file is no valid YAML: {}", error.message))
}

/// Adds entries at the end of a YAML list.
pub fn yaml_list(content: &str, addition: &str) -> Result<String, String> {
    let entries = |value: Value| match value {
        Value::Null => Some(Vec::new()),
        Value::Array(list) if list.is_list() => Some(list.values().cloned().collect::<Vec<_>>()),
        _ => None,
    };
    let not_a_list = "the file is no list of entries";
    let mut expected = entries(yaml(content)?).ok_or(not_a_list)?;
    expected.extend(entries(yaml(addition)?).ok_or(not_a_list)?);
    let new = joined(content, addition);
    match yaml(&new).ok().and_then(entries) {
        Some(found) if found == expected => Ok(new),
        _ => Err("the list is written in a form that cannot be continued at its end".into()),
    }
}

/// Adds keys at the end of a YAML mapping.
pub fn yaml_mapping(content: &str, addition: &str) -> Result<String, String> {
    let entries = |value: Value| match value {
        Value::Null => Some(Array::new()),
        Value::Array(mapping) => Some(mapping),
        _ => None,
    };
    let mut expected = entries(yaml(content)?).ok_or("the file is no mapping")?;
    for (key, value) in entries(yaml(addition)?).ok_or("the file is no mapping")? {
        if expected.get(key.clone()).is_some() {
            return Err(format!("{} exists in this file", key.to_php_string()));
        }
        expected.insert(key, value);
    }
    let new = joined(content, addition);
    match yaml(&new).ok().and_then(entries) {
        Some(found) if found == expected => Ok(new),
        _ => Err("the mapping is written in a form that cannot be continued at its end".into()),
    }
}

/// Adds a site set to the dependencies of a site configuration.
pub fn site_set(content: &str, set: &str) -> Result<String, String> {
    let Value::Array(mut expected) = yaml(content)? else {
        return Err("the file is no site configuration".into());
    };
    let mut sets: Vec<Value> = match expected.get("dependencies") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(sets)) => sets.values().cloned().collect(),
        Some(_) => return Err("dependencies is no list".into()),
    };
    if sets.contains(&Value::from(set)) {
        return Ok(content.into());
    }
    sets.push(set.into());
    expected.insert("dependencies", Value::Array(Array::list(sets)));
    let expected = Value::Array(expected);

    let mut candidates = vec![joined(content, &format!("dependencies:\n  - {set}\n"))];
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    if let Some(start) = lines
        .iter()
        .position(|line| line.starts_with("dependencies:"))
    {
        let items = lines[start + 1..]
            .iter()
            .take_while(|line| line.trim_start().starts_with("- "))
            .count();
        let end = start + 1 + items;
        let indent = lines[end - 1]
            .find('-')
            .filter(|_| items > 0)
            .map_or("  ".into(), |width| " ".repeat(width));
        let before: String = lines[..end].concat();
        let head = match items {
            0 => lines[..start].concat() + "dependencies:\n",
            _ => before,
        };
        candidates.push(joined(&head, &format!("{indent}- {set}\n")) + &lines[end..].concat());
    }
    candidates
        .into_iter()
        .find(|new| yaml(new).as_ref() == Ok(&expected))
        .ok_or_else(|| "the list of site sets is written in an unusual form".into())
}

/// Adds labels, one line with identifier, tab and text each.
pub fn labels(content: &str, addition: &str) -> Result<String, String> {
    let end = "</body>";
    if content.matches(end).count() != 1 || !content.contains("<trans-unit") {
        return Err("the file is no XLIFF 1.2 with one list of labels".into());
    }
    let at = content.find(end).unwrap_or_default();
    let line = content[..at].rfind('\n').map_or(0, |position| position + 1);
    let base = &content[line..at];
    if !base.trim().is_empty() {
        return Err("</body> has no line of its own".into());
    }
    let step = if base.contains(' ') { "  " } else { "\t" };
    let mut units = String::new();
    for (identifier, text) in addition.lines().filter_map(|line| line.split_once('\t')) {
        if content.contains(&format!("id=\"{identifier}\"")) {
            return Err(format!("the label {identifier} exists"));
        }
        units += &format!(
            "{base}{step}<trans-unit id=\"{identifier}\">\n{base}{step}{step}<source>{text}</source>\n{base}{step}</trans-unit>\n"
        );
    }
    Ok(format!("{}{units}{}", &content[..line], &content[line..]))
}

/// Adds lines at the end of TSconfig.
pub fn tsconfig(content: &str, addition: &str) -> Result<String, String> {
    let lines = || content.lines().map(str::trim);
    let opened = lines().filter(|line| line.ends_with('{')).count();
    let closed = lines().filter(|line| line.starts_with('}')).count();
    let is_multiline = lines().filter(|line| line.ends_with('(')).count()
        != lines().filter(|line| line.starts_with(')')).count();
    let is_commented = lines().filter(|line| line.starts_with("/*")).count()
        != lines().filter(|line| line.ends_with("*/")).count();
    let last_condition = lines()
        .rfind(|line| line.starts_with('[') && line.ends_with(']'))
        .unwrap_or("[end]")
        .to_ascii_lowercase();
    let is_open = !["[end]", "[global]"].contains(&last_condition.as_str());
    match opened != closed || is_multiline || is_commented || is_open {
        true => Err("a block, value, comment or condition may be open at its end".into()),
        false => Ok(joined(content, addition)),
    }
}

/// Has `register()` of a library call the function `register()` of the new module `addition`.
pub fn library(content: &str, addition: &str) -> Result<String, String> {
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    let mut functions = lines.iter().enumerate().filter_map(|(index, line)| {
        let rest = line.strip_prefix("pub fn register(")?;
        let (name, rest) = rest.split_once(':')?;
        let is_known = rest.trim_end().ends_with("Registration) {");
        (is_known && !name.contains(' ')).then_some((index, name))
    });
    let unknown = "there is no `pub fn register(registration: &mut Registration) {` in one line";
    let (Some((function, parameter)), None) = (functions.next(), functions.next()) else {
        return Err(unknown.into());
    };
    let declaration = format!("mod {addition};");
    if lines.iter().any(|line| line.trim() == declaration) {
        return Err(format!("`{declaration}` exists"));
    }
    // Before the comments and attributes of the function
    let start = lines[..function]
        .iter()
        .rposition(|line| !line.starts_with("///") && !line.starts_with("#["))
        .map_or(0, |index| index + 1);
    let modules = lines[..start]
        .iter()
        .rposition(|line| line.starts_with("mod ") && line.trim_end().ends_with(';'));
    let mut new = String::new();
    match modules {
        Some(last) => {
            new += &lines[..=last].concat();
            new += &format!("{declaration}\n");
            new += &lines[last + 1..=function].concat();
        }
        None => {
            new += &lines[..start].concat();
            new += &format!("{declaration}\n\n");
            new += &lines[start..=function].concat();
        }
    }
    new += &format!("    {addition}::register({parameter});\n");
    new += &lines[function + 1..].concat();
    Ok(new)
}

/// Adds crates of TYPO3 Rust to the dependencies of a manifest, one name in a line each.
pub fn dependencies(content: &str, addition: &str) -> Result<String, String> {
    let lines: Vec<&str> = content.split_inclusive('\n').collect();
    let start = lines
        .iter()
        .position(|line| line.trim() == "[dependencies]")
        .ok_or("there is no line [dependencies]")?;
    let section = lines[start + 1..]
        .iter()
        .take_while(|line| !line.starts_with('['));
    let present: Vec<&str> = section
        .filter_map(|line| line.split(['.', ' ', '=']).next())
        .collect();
    let new: String = addition
        .lines()
        .filter(|name| !present.contains(name))
        .map(|name| format!("{name}.workspace = true\n"))
        .collect();
    Ok(lines[..=start].concat() + &new + &lines[start + 1..].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_mappings_keep_what_they_have() {
        let entry = "- b: 2\n";
        assert_eq!(
            yaml_list("# mine\n- a: 1", entry).unwrap(),
            "# mine\n- a: 1\n- b: 2\n"
        );
        assert_eq!(yaml_list("# mine\n", entry).unwrap(), "# mine\n- b: 2\n");
        for unusual in ["[a, b]\n", "a: 1\n", "  - a: 1\n", "[]\n", "- a: [\n"] {
            assert!(yaml_list(unusual, entry).is_err(), "{unusual}");
        }
        assert_eq!(yaml_mapping("a: 1\n", "b: 2\n").unwrap(), "a: 1\nb: 2\n");
        for unusual in ["{a: 1}\n", "b: 1\n", "text\n"] {
            assert!(yaml_mapping(unusual, "b: 2\n").is_err(), "{unusual}");
        }
    }

    #[test]
    fn site_sets() {
        for (before, after) in [
            ("base: /\n", "base: /\ndependencies:\n  - x/y\n"),
            (
                "dependencies:\n    - a/b # mine\nbase: /\n",
                "dependencies:\n    - a/b # mine\n    - x/y\nbase: /\n",
            ),
            (
                "dependencies: []\nbase: /\n",
                "dependencies:\n  - x/y\nbase: /\n",
            ),
            (
                "dependencies:\n- a/b\nbase: /\n",
                "dependencies:\n- a/b\n- x/y\nbase: /\n",
            ),
            (
                "dependencies:\n  - x/y\nbase: /\n",
                "dependencies:\n  - x/y\nbase: /\n",
            ),
        ] {
            assert_eq!(site_set(before, "x/y").unwrap(), after);
        }
        assert!(site_set("dependencies: [a/b]\n", "x/y").is_err());
    }

    #[test]
    fn libraries() {
        let library_of = |head: &str| {
            format!(
                "//! A\n\nuse b::Registration;\n{head}\n/// Called.\npub fn register(r: &mut Registration) {{\n    a();\n}}\n"
            )
        };
        assert_eq!(
            library(&library_of(""), "shop").unwrap(),
            "//! A\n\nuse b::Registration;\n\nmod shop;\n\n/// Called.\npub fn register(r: &mut Registration) {\n    shop::register(r);\n    a();\n}\n"
        );
        let second = library(&library_of("mod a;\n"), "shop").unwrap();
        assert!(
            second.contains("mod a;\nmod shop;\n\n/// Called."),
            "{second}"
        );
        assert!(library(&library_of("mod shop;\n"), "shop").is_err());
        assert!(library("pub fn register(\n    a: b,\n) {}\n", "shop").is_err());
    }

    #[test]
    fn other_files() {
        let xliff = "<body>\n  <trans-unit id=\"a\"/>\n</body>\n";
        assert!(
            labels(xliff, "b\tText\n")
                .unwrap()
                .contains("<trans-unit id=\"b\">")
        );
        assert!(labels(xliff, "a\tText\n").is_err());
        assert!(labels("<file id=\"b\"><unit/></file>", "b\tText\n").is_err());
        assert_eq!(
            tsconfig("a {\n  b = 1\n}", "c = 1\n").unwrap(),
            "a {\n  b = 1\n}\nc = 1\n"
        );
        for open in ["a {\n", "[a]\nb = 1\n", "a (\n", "/*\n"] {
            assert!(tsconfig(open, "c = 1\n").is_err(), "{open}");
        }
        assert_eq!(
            dependencies(
                "[dependencies]\na = \"1\"\n\n[dev-dependencies]\nb = \"1\"\n",
                "a\nb\n"
            )
            .unwrap(),
            "[dependencies]\nb.workspace = true\na = \"1\"\n\n[dev-dependencies]\nb = \"1\"\n"
        );
    }

    #[test]
    fn nothing_is_written_outside_or_over_a_file() {
        let directory = tempfile::TempDir::new().unwrap();
        let outside = tempfile::TempDir::new().unwrap();
        let root = directory.path();
        std::fs::write(root.join("a"), "mine").unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("new"), root.join("dangling")).unwrap();
        let mut plan = Plan::default();
        for path in ["a", "../b", "/b", "link/b", "dangling", ""] {
            assert!(plan.create(root, path, String::new()).is_err(), "{path}");
        }
        let add = |content: &str, addition: &str| Ok(joined(content, addition));
        assert!(plan.extend(root, "link/b", "", "x", add).is_err());
        plan.create(root, "c/d", "new".into()).unwrap();
        plan.write().unwrap();
        assert_eq!(std::fs::read_to_string(root.join("c/d")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(root.join("a")).unwrap(), "mine");
        assert_eq!(outside.path().read_dir().unwrap().count(), 0);
    }
}
