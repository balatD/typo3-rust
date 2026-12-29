//! SCSS to CSS with `grass`, which reads only SCSS and CSS files of the active extensions.

use std::cell::{Cell, RefCell};
use std::io;
use std::path::{Component, Path, PathBuf};

use regex::{Captures, Regex};
use std::sync::LazyLock;

use grass_compiler::{self as grass, Fs, Options, OutputStyle};
use serde::{Deserialize, Serialize};

use crate::compatibility::VENDOR;

/// The import path with all extensions, `Environment::getExtensionsPath()`.
const EXTENSIONS: &str = "/typo3conf/ext";
const MAXIMUM_SOURCE: u64 = 16 * 1024 * 1024;
const MAXIMUM_CSS: usize = 16 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub struct Job {
    pub file: PathBuf,
    /// The directories of the active extensions by key.
    pub packages: Vec<(String, PathBuf)>,
    pub variables: Vec<(String, String)>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Output {
    /// The CSS, or what is wrong.
    pub css: Result<String, String>,
    /// The files that were read.
    pub files: Vec<PathBuf>,
}

/// scssphp leaves out null among the arguments of `transition()`, so that the default of the mixin applies.
const FORM_CHECK: (&str, &str) = ("form-check-transition", "$transition-base");

/// `report` gets each file before its content is compiled.
pub fn compile(job: &Job, report: fn(&Path)) -> Output {
    let mut variables = job.variables.clone();
    if !variables.iter().any(|(name, _)| name == FORM_CHECK.0) {
        variables.push((FORM_CHECK.0.into(), FORM_CHECK.1.into()));
    }
    let files = Files {
        report,
        lazy: variables
            .iter()
            .filter(|(name, value)| is_name(name) && is_lazy(value))
            .collect(),
        packages: &job.packages,
        roots: job
            .packages
            .iter()
            .filter_map(|(_, directory)| directory.canonicalize().ok())
            .collect(),
        read: RefCell::default(),
        size: Cell::new(0),
        refused: RefCell::default(),
    };
    let directory = job.file.parent().unwrap_or(Path::new("/"));
    let options = Options::default()
        .fs(&files)
        .style(OutputStyle::Compressed)
        .allows_charset(true)
        .quiet(true)
        .load_path(directory)
        .load_path(EXTENSIONS);
    let mut source: String = variables.iter().filter_map(declaration).collect();
    source += &format!("@import {};", quoted(&job.file.to_string_lossy()));
    let css = grass::from_string(source, &options).map_err(|error| {
        let refused = files.refused.borrow();
        match refused.is_empty() {
            true => error.to_string() + hint(&error.to_string()),
            false => format!("{error}\n{}", refused.join("\n")),
        }
    });
    let css = css.and_then(|css| match css.len() > MAXIMUM_CSS {
        true => Err("the CSS is larger than 16 MB".to_string()),
        false => Ok(css.trim_end().to_string()),
    });
    Output {
        css,
        files: files.read.into_inner(),
    }
}

fn hint(error: &str) -> &'static str {
    let is_missing = error.contains("Can't find stylesheet") && error.contains("vendor/");
    if is_missing { VENDOR } else { "" }
}

/// `injectVariables()`: the variables that are set before the stylesheet starts.
fn declaration((name, value): &(String, String)) -> Option<String> {
    if !is_name(name) || is_lazy(value) {
        return None;
    }
    let value = match is_value(value) {
        true => value.clone(),
        false if value.is_empty() => "\"\"".into(),
        false => format!("unquote({})", quoted(value)),
    };
    Some(format!("${name}: {value};\n"))
}

fn is_name(name: &str) -> bool {
    let is_part = |byte: u8| byte.is_ascii_alphanumeric() || b"_-".contains(&byte);
    !name.is_empty() && name.bytes().all(is_part) && !name.starts_with(|c: char| c.is_ascii_digit())
}

/// Whether the value needs variables or functions of the stylesheet. scssphp evaluates it where it is
/// used; here it takes the place of the default value, which stands after what it needs.
fn is_lazy(value: &str) -> bool {
    static CALL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"([A-Za-z_-][\w-]*)\(").expect("valid pattern"));
    let is_own = |call: Captures<'_>| !CSS_FUNCTIONS.contains(&&call[1]);
    is_value(value) && (value.contains('$') || CALL.captures_iter(value).any(is_own))
}

const CSS_FUNCTIONS: [&str; 10] = [
    "calc",
    "cubic-bezier",
    "hsl",
    "hsla",
    "linear-gradient",
    "radial-gradient",
    "rgb",
    "rgba",
    "url",
    "var",
];

/// Whether the text cannot end the declaration it is written into.
fn is_value(text: &str) -> bool {
    // What ends the open quotes, brackets and interpolations
    let mut open: Vec<char> = Vec::new();
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        let quote = open.last().copied().filter(|end| "\"'".contains(*end));
        match character {
            '\n' | '\r' | '\x0c' | '\0' => return false,
            '\\' if characters.next().is_none() => return false,
            '\\' => {}
            '#' if characters.next_if_eq(&'{').is_some() => open.push('}'),
            _ if quote == Some(character) => {
                open.pop();
            }
            _ if quote.is_some() => {}
            '"' | '\'' => open.push(character),
            '(' => open.push(')'),
            '[' => open.push(']'),
            ')' | ']' | '}' if open.pop() != Some(character) => return false,
            ';' | '{' | '@' => return false,
            '/' if matches!(characters.peek(), Some('/' | '*')) => return false,
            _ => {}
        }
    }
    open.is_empty() && !text.trim().is_empty()
}

fn quoted(text: &str) -> String {
    let mut result = String::from("\"");
    for character in text.chars() {
        match character {
            '"' | '\\' | '#' => result.extend(['\\', character]),
            character if character.is_control() => {
                result += &format!("\\{:x} ", character as u32);
            }
            character => result.push(character),
        }
    }
    result + "\""
}

#[derive(Debug)]
struct Files<'j> {
    report: fn(&Path),
    lazy: Vec<&'j (String, String)>,
    packages: &'j [(String, PathBuf)],
    /// Their directories without links.
    roots: Vec<PathBuf>,
    read: RefCell<Vec<PathBuf>>,
    size: Cell<u64>,
    /// Files that are there and may not be read.
    refused: RefCell<Vec<String>>,
}

impl Files<'_> {
    /// The path of a name with "EXT:" or below the import path with all extensions.
    fn resolve(&self, path: &Path) -> Option<PathBuf> {
        let text = path.to_str()?;
        let of_extension = text
            .rfind("/EXT:")
            .map(|at| &text[at + "/EXT:".len()..])
            .or_else(|| text.strip_prefix(EXTENSIONS)?.strip_prefix('/'));
        let Some(name) = of_extension else {
            return Some(path.to_path_buf());
        };
        let (key, rest) = name.split_once('/')?;
        let (_, directory) = self.packages.iter().find(|(known, _)| known == key)?;
        Some(directory.join(rest))
    }

    /// The file without links, `None` when it is not there or may not be read.
    fn allowed(&self, path: &Path) -> Option<PathBuf> {
        let path = without_dots(&self.resolve(path)?);
        let extension = path.extension()?;
        if extension != "scss" && extension != "css" {
            return None;
        }
        let file = path.canonicalize().ok().filter(|file| file.is_file())?;
        let is_allowed = file.extension() == Some(extension)
            && self.roots.iter().any(|root| file.starts_with(root));
        if !is_allowed {
            let text = format!("{} is outside of the active extensions", path.display());
            let mut refused = self.refused.borrow_mut();
            if !refused.contains(&text) {
                refused.push(text);
            }
            return None;
        }
        Some(file)
    }
}

impl Files<'_> {
    /// The source with the lazy values instead of the defaults of their variables.
    fn with_values(&self, source: String) -> String {
        static DEFAULT: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r#"\$([\w-]+)(\s*:)(?:"[^"\n]*"|'[^'\n]*'|#\{[^{}]*\}|[^;{}])*?!default\s*;"#,
            )
            .expect("valid pattern")
        });
        if self.lazy.is_empty() {
            return source;
        }
        // For Sass "-" and "_" in names are the same
        let is_same = |a: &str, b: &str| a.replace('_', "-") == b.replace('_', "-");
        let replaced = DEFAULT.replace_all(&source, |found: &Captures<'_>| {
            match self.lazy.iter().find(|(name, _)| is_same(name, &found[1])) {
                Some((name, value)) => {
                    format!("${name}{}{value} !default;", &found[2])
                }
                None => found[0].to_string(),
            }
        });
        replaced.into_owned()
    }
}

/// `PathUtility::getCanonicalPath()`: the directory before ".." need not exist.
fn without_dots(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                result.pop();
            }
            Component::CurDir => {}
            component => result.push(component),
        }
    }
    result
}

impl Fs for Files<'_> {
    fn is_dir(&self, path: &Path) -> bool {
        let path = self.resolve(path).map(|path| without_dots(&path));
        path.is_some_and(|path| path.is_dir())
    }

    fn is_file(&self, path: &Path) -> bool {
        self.allowed(path).is_some()
    }

    /// The compiler cannot report an error of this function, so that the source has it.
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        let source = self.source(path).unwrap_or_else(|error| {
            let error = quoted(&format!("{}: {error}", path.display()));
            format!("@error {error};")
        });
        Ok(source.into_bytes())
    }
}

impl Files<'_> {
    fn source(&self, path: &Path) -> io::Result<String> {
        let file = self.allowed(path).ok_or(io::ErrorKind::NotFound)?;
        self.size.set(self.size.get() + file.metadata()?.len());
        if self.size.get() > MAXIMUM_SOURCE {
            return Err(io::Error::other("the files have more than 16 MB"));
        }
        let source = std::fs::read_to_string(&file)?;
        let mut read = self.read.borrow_mut();
        if !read.contains(&file) {
            (self.report)(&file);
            read.push(file);
        }
        Ok(self.with_values(source))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Case(tempfile::TempDir);

    impl Case {
        fn new(files: &[(&str, &str)]) -> Self {
            let case = Self(tempfile::tempdir().unwrap());
            for (name, content) in files {
                let file = case.0.path().join(name);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, content).unwrap();
            }
            case
        }

        /// Compiles "one/main.scss" with the extensions "one" and "two".
        fn compile(&self, variables: &[(&str, &str)]) -> Output {
            let directory = |key: &str| (key.to_string(), self.0.path().join(key));
            let variables = variables.iter();
            let job = Job {
                file: self.0.path().join("one/main.scss"),
                packages: vec![directory("one"), directory("two")],
                variables: variables
                    .map(|(name, value)| (name.to_string(), value.to_string()))
                    .collect(),
            };
            compile(&job, |_| {})
        }
    }

    fn css(source: &str, variables: &[(&str, &str)]) -> String {
        let output = Case::new(&[("one/main.scss", source)]).compile(variables);
        output.css.unwrap()
    }

    #[test]
    fn variables_replace_defaults() {
        let source = "$a: red !default; $b: blue !default; b { c: $a; d: $b }";
        assert_eq!(css(source, &[("a", "green")]), "b{c:green;d:blue}");
        // Values that need what the stylesheet has
        let source = "@function twice($x) { @return $x * 2 } $a: 2px !default; $c_d: 1px !default; b { c: $c-d }";
        let variables = [("c-d", "twice($a) + 1px"), ("a", "3px")];
        assert_eq!(css(source, &variables), "b{c:7px}");
        let font = [("font", "\"#{$own}\", serif"), ("own", "Source Sans")];
        let source = "$own: x !default; $font: y !default; b { c: $font }";
        assert_eq!(css(source, &font), "b{c:\"Source Sans\",serif}");
    }

    #[test]
    fn variables_are_no_code() {
        let text = Regex::new("\"[^\"]*\"|'[^']*'").unwrap();
        for value in [
            "red; } x { y: z",
            "red}x{y:z",
            "red\n}x{y:z}",
            "\"red",
            "red) + (",
            "red /* ",
            "red // ",
            "@import 'x'",
            "a\\",
        ] {
            let css = css("$a: 1 !default; b { c: \"#{$a}\" }", &[("a", value)]);
            // Without the text in quotes
            let code = text.replace_all(&css, "");
            assert_eq!(code, "b{c:}", "{value}: {css}");
        }
        // Neither are their names
        assert_eq!(
            css(
                "b { c: d }",
                &[("a: 1; x{y:z} $b", "1"), ("", "1"), ("1a", "1")]
            ),
            "b{c:d}"
        );
        assert_eq!(
            css("$a: x !default; b { c: $a }", &[("a", "")]),
            "b{c:\"\"}"
        );
    }

    #[test]
    fn imports_stay_in_the_extensions() {
        let files = [
            (
                "one/main.scss",
                "@import \"part\"; @import \"EXT:two/a\"; @import \"two/sub/b\"; @import \"../two/c.scss\";",
            ),
            ("one/_part.scss", "part { a: b }"),
            ("two/_a.scss", "a { a: b }"),
            ("two/sub/b.scss", "@import \"../c\";"),
            ("two/c.scss", "c { a: b }"),
        ];
        let case = Case::new(&files);
        let output = case.compile(&[]);
        assert_eq!(output.css.unwrap(), "part{a:b}a{a:b}c{a:b}c{a:b}");
        assert_eq!(output.files.len(), 5);

        for (name, content) in [
            ("secret.scss", "$secret: 1;"),
            ("one/secret.txt", "secret"),
            ("one/config.sass", "a\n  b: c"),
        ] {
            std::fs::write(case.0.path().join(name), content).unwrap();
        }
        #[cfg(unix)]
        for (target, link) in [
            ("secret.scss", "one/link.scss"),
            ("one/secret.txt", "one/text.scss"),
        ] {
            let path = |name: &str| case.0.path().join(name);
            std::os::unix::fs::symlink(path(target), path(link)).unwrap();
        }
        let absolute = case.0.path().join("secret").display().to_string();
        for name in [
            "../secret",
            "../secret.scss",
            "EXT:two/../secret",
            "EXT:three/a",
            "two/../../secret",
            "link",
            "text",
            "secret.txt",
            "config",
            &absolute,
        ] {
            let source = format!("@import \"{name}\";");
            std::fs::write(case.0.path().join("one/main.scss"), source).unwrap();
            let error = case.compile(&[]).css.unwrap_err();
            assert!(
                error.contains("Can't find stylesheet to import"),
                "{name}: {error}"
            );
            assert!(!error.contains("$secret"), "{error}");
            let is_there = name.contains("secret") && !name.ends_with("txt")
                || ["link", "text"].contains(&name);
            assert_eq!(
                error.contains("is outside of the active extensions"),
                is_there,
                "{name}: {error}"
            );
        }
    }

    #[test]
    fn errors_name_the_file_and_the_line() {
        let case = Case::new(&[
            ("one/main.scss", "@import \"part\";"),
            ("one/_part.scss", "a { b: c }\nd { e: $missing }"),
        ]);
        let output = case.compile(&[]);
        let error = output.css.unwrap_err();
        assert!(
            error.contains("Undefined variable") && error.contains("_part.scss:2:"),
            "{error}"
        );
        // To compile again when one of them changes
        assert_eq!(output.files.len(), 2);
    }

    #[test]
    fn large_sources_are_refused() {
        let case = Case::new(&[("one/main.scss", "@import \"part\";")]);
        let part = format!("/*{}*/", " ".repeat(MAXIMUM_SOURCE as usize));
        std::fs::write(case.0.path().join("one/part.scss"), part).unwrap();
        assert!(case.compile(&[]).css.unwrap_err().contains("16 MB"));
        std::fs::write(case.0.path().join("one/part.scss"), b"a { b: '\xff' }").unwrap();
        assert!(case.compile(&[]).css.unwrap_err().contains("UTF-8"));
    }
}
