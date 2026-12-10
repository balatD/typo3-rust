//! `Loader\XliffLoader` (XLIFF 1.2 and 2.x into one message catalogue domain) and the parsing
//! part of the deprecated `Parser\XliffParser`.

use indexmap::IndexMap;
use typo3_core::Environment;
use typo3_php::standard::substr;
use typo3_php::{Value, Warning, Warnings, operators, pcre, string};

use crate::Error;
use crate::xml::{self, Element, XmlError};

/// The messages one file contributes to a domain: id → text (plurals in ICU syntax).
pub type Messages = IndexMap<String, String>;

const XLIFF_2_NAMESPACE: &str = "urn:oasis:names:tc:xliff:document:2.0";
const NULL_FOREACH: &str = "foreach() argument must be of type array|object, null given";

fn invalid_xml(code: i64, message: String) -> Error {
    Error::exception(
        "TYPO3\\CMS\\Core\\Localization\\Exception\\InvalidXmlFileException",
        code,
        message,
    )
}

/// `XliffLoader::load($resource, $locale, $domain)->all($domain)`. `resource` is a path or XML
/// content starting with "<?xml".
pub fn load(
    environment: &Environment,
    resource: &str,
    require_approved: bool,
    warnings: &mut Vec<Warning>,
) -> Result<Messages, Error> {
    let is_xml = resource.starts_with("<?xml");
    let content = if is_xml {
        resource.as_bytes().to_vec()
    } else {
        if !environment.file_exists(resource) {
            return Err(invalid_xml(
                1757588429,
                format!("File \"{resource}\" not found."),
            ));
        }
        if !environment.is_file(resource) {
            return Err(Error::exception(
                "Symfony\\Component\\Translation\\Exception\\InvalidResourceException",
                1757588430,
                format!("The given resource is neither a file nor an XLIFF string \"{resource}\"."),
            ));
        }
        std::fs::read(environment.real_path(resource)).map_err(|_| {
            invalid_xml(
                1757537341,
                "The path provided does not point to an existing and accessible file.".into(),
            )
        })?
    };
    let mut w = Warnings(warnings);
    if content.is_empty() {
        // libxml2 2.9 reports no error for empty input, so `libxml_get_last_error()` is false.
        w.warning("Attempt to read property \"message\" on false");
        w.warning("Attempt to read property \"line\" on false");
    }
    let root = parse_root(&content, resource, 1757537342)?;
    let mut messages = Messages::new();
    if is_xliff_2(&root) {
        parse_xliff_2(&root, require_approved, &mut messages, &mut w)?;
    } else {
        parse_xliff_1(&root, require_approved, &mut messages, &mut w);
    }
    Ok(messages)
}

fn parse_root(content: &[u8], resource: &str, code: i64) -> Result<Element, Error> {
    xml::parse(content).map_err(|error| match error {
        XmlError::Fatal(reason) => invalid_xml(
            code,
            format!(
                "The path provided does not point to an existing and accessible well-formed XML file. Reason: {reason} in {resource}"
            ),
        ),
        XmlError::Unsupported(what) => Error::Unsupported(format!("XML with {what}")),
    })
}

fn is_xliff_2(root: &Element) -> bool {
    root.used_namespaces()
        .iter()
        .any(|ns| ns.uri.starts_with("urn:oasis:names:tc:xliff:document:2."))
        || root.attribute("version").unwrap_or("").starts_with("2.")
}

/// `$root->file->body`: `None` without a file, `Some(None)` for a file without body (whose
/// `children()` PHP iterates as `null`, with a warning).
fn body(root: &Element) -> Option<Option<&Element>> {
    root.child("file").map(|file| file.child("body"))
}

/// `extractText()`: whitespace is collapsed unless `xml:space="preserve"` is set on the element
/// or its parent.
fn extract_text(element: Option<&Element>, parent: &Element) -> String {
    let text = element.map(Element::text).unwrap_or_default();
    let space = element
        .and_then(|element| element.prefixed_attribute("xml", "space"))
        .or_else(|| parent.prefixed_attribute("xml", "space"))
        .unwrap_or("default");
    if space == "preserve" {
        return text;
    }
    let collapsed = pcre::preg_replace(b"/\\s+/", b" ", text.as_bytes(), -1).expect("valid regex");
    String::from_utf8_lossy(string::trim(&collapsed)).into_owned()
}

fn php_int(s: &str) -> i64 {
    operators::to_int(
        &Value::String(s.as_bytes().to_vec()),
        &mut Warnings(&mut Vec::new()),
    )
}

/// The form index of a plural id like "1[0]": `substr($id, strpos($id, '[') + 1, -1)`.
fn form_index(id: &str) -> i64 {
    let start = id.find('[').map_or(1, |p| p as i64 + 1);
    php_int(&String::from_utf8_lossy(substr(
        id.as_bytes(),
        start,
        Some(-1),
    )))
}

/// The id of a plural group without "id": the first form's id up to "[".
fn group_id(group: &Element) -> String {
    let id = group
        .child("trans-unit")
        .and_then(|unit| unit.attribute("id"))
        .unwrap_or("");
    let end = id.find('[').unwrap_or(0) as i64;
    String::from_utf8_lossy(substr(id.as_bytes(), 0, Some(end))).into_owned()
}

fn icu_plural(values: Vec<String>) -> String {
    if values.len() == 1 {
        return values.into_iter().next().unwrap_or_default();
    }
    format!(
        "{{0, plural, one {{{}}} other {{{}}}}}",
        values[0], values[1]
    )
}

fn unused(id: &str, deprecated: bool) -> String {
    if deprecated {
        format!("{id}.x-unused")
    } else {
        id.to_string()
    }
}

fn parse_xliff_1(
    root: &Element,
    require_approved: bool,
    messages: &mut Messages,
    w: &mut Warnings,
) {
    let is_default = root
        .child("file")
        .is_none_or(|file| file.attribute("target-language").is_none());
    let body = match body(root) {
        None => return,
        Some(None) => {
            w.warning(NULL_FOREACH);
            return;
        }
        Some(Some(body)) => body,
    };
    for element in body.children() {
        if element.name == "trans-unit" && element.attribute("restype").is_none() {
            let id = element.attribute("id").unwrap_or("");
            let key = unused(id, element.attribute("x-unused-since").is_some());
            if is_default {
                messages.insert(key, extract_text(element.child("source"), element));
            } else if !require_approved || element.attribute("approved").unwrap_or("yes") == "yes" {
                messages.insert(key, extract_text(element.child("target"), element));
            }
        } else if element.name == "group"
            && element.attribute("restype") == Some("x-gettext-plurals")
        {
            let mut forms: IndexMap<i64, String> = IndexMap::new();
            let mut deprecated = false;
            for form in element.children().filter(|form| form.name == "trans-unit") {
                deprecated = form.attribute("x-unused-since").is_some();
                let index = form_index(form.attribute("id").unwrap_or(""));
                if is_default {
                    forms.insert(index, extract_text(form.child("source"), form));
                } else if !require_approved || form.attribute("approved").unwrap_or("yes") == "yes"
                {
                    forms.insert(index, extract_text(form.child("target"), form));
                }
            }
            if !forms.is_empty() {
                let id = element
                    .attribute("id")
                    .map_or_else(|| group_id(element), str::to_string);
                messages.insert(
                    unused(&id, deprecated),
                    icu_plural(forms.into_values().collect()),
                );
            }
        }
    }
}

fn is_approved(segment: &Element) -> bool {
    !matches!(segment.attribute("state"), Some("initial" | "translated"))
}

fn extract_source(
    source: &[&Element],
    segment: &Element,
    w: &mut Warnings,
) -> Result<String, Error> {
    match source.first() {
        Some(source) => Ok(extract_text(Some(source), segment)),
        None => {
            w.warning("Undefined array key 0");
            Err(Error::Php(typo3_php::Error::type_error(
                "TYPO3\\CMS\\Core\\Localization\\Loader\\XliffLoader::extractText(): Argument #1 ($element) must be of type SimpleXMLElement, null given",
            )))
        }
    }
}

fn parse_xliff_2(
    root: &Element,
    require_approved: bool,
    messages: &mut Messages,
    w: &mut Warnings,
) -> Result<(), Error> {
    let ns = root
        .namespace_declarations
        .first()
        .map(|ns| ns.uri.as_str())
        .filter(|uri| !uri.is_empty())
        .unwrap_or(XLIFF_2_NAMESPACE);
    let is_default = root.attribute("trgLang").is_none();
    let is_file = |element: &Element| {
        element.name == "file" && element.namespace.as_ref().is_some_and(|n| n.uri == ns)
    };
    let mut files: Vec<&Element> = Vec::new();
    if is_file(root) {
        files.push(root);
    }
    files.extend(root.descendants_named(ns, "file"));
    for file in files {
        for unit in file.descendants_named(ns, "unit") {
            let unit_id = unit.attribute("id").unwrap_or("");
            let segments = unit.descendants_named(ns, "segment");
            if segments.len() == 1 {
                let segment = segments[0];
                let source = segment.descendants_named(ns, "source");
                let target = segment.descendants_named(ns, "target");
                let key = unused(unit_id, segment.attribute("subState") == Some("deprecated"));
                if is_default {
                    messages.insert(key, extract_source(&source, segment, w)?);
                } else if (!require_approved || is_approved(segment))
                    && let Some(target) = target.first()
                {
                    messages.insert(key, extract_text(Some(target), segment));
                }
            } else {
                let mut forms = Vec::new();
                let mut deprecated = false;
                for segment in segments {
                    let source = segment.descendants_named(ns, "source");
                    let target = segment.descendants_named(ns, "target");
                    deprecated = deprecated || segment.attribute("subState") == Some("deprecated");
                    if is_default {
                        forms.push(extract_source(&source, segment, w)?);
                    } else if (!require_approved || is_approved(segment))
                        && let Some(target) = target.first()
                    {
                        forms.push(extract_text(Some(target), segment));
                    }
                }
                if !forms.is_empty() {
                    messages.insert(unused(unit_id, deprecated), icu_plural(forms));
                }
            }
        }
    }
    Ok(())
}

/// One entry of the deprecated `XliffParser`: form index → (source, target).
pub type LegacyEntry = IndexMap<i64, (String, String)>;

/// `XliffParser::doParsingFromRoot()` on XML content: raw `(string)` values, no whitespace
/// handling and no XLIFF 2 support.
pub fn parse_legacy(
    content: &[u8],
    language_key: &str,
    require_approved: bool,
    warnings: &mut Vec<Warning>,
) -> Result<IndexMap<String, LegacyEntry>, Error> {
    let root = parse_root(content, "", 1278155988)?;
    let mut parsed: IndexMap<String, LegacyEntry> = IndexMap::new();
    let body = match body(&root) {
        None => return Ok(parsed),
        Some(None) => {
            Warnings(warnings).warning(NULL_FOREACH);
            return Ok(parsed);
        }
        Some(Some(body)) => body,
    };
    let text = |element: Option<&Element>| element.map(Element::text).unwrap_or_default();
    for element in body.children() {
        if element.name == "trans-unit" && element.attribute("restype").is_none() {
            let id = element.attribute("id").unwrap_or("").to_string();
            let source = text(element.child("source"));
            if language_key == "default" {
                parsed
                    .entry(id)
                    .or_default()
                    .insert(0, (source.clone(), source));
            } else if !require_approved || element.attribute("approved").unwrap_or("yes") == "yes" {
                parsed
                    .entry(id)
                    .or_default()
                    .insert(0, (source, text(element.child("target"))));
            }
        } else if element.name == "group"
            && element.attribute("restype") == Some("x-gettext-plurals")
        {
            let mut forms = LegacyEntry::new();
            for form in element.children().filter(|form| form.name == "trans-unit") {
                let index = form_index(form.attribute("id").unwrap_or(""));
                let source = text(form.child("source"));
                if language_key == "default" {
                    forms.insert(index, (source.clone(), source));
                } else if !require_approved || form.attribute("approved").unwrap_or("yes") == "yes"
                {
                    forms.insert(index, (source, text(form.child("target"))));
                }
            }
            if !forms.is_empty() {
                let id = element
                    .attribute("id")
                    .map_or_else(|| group_id(element), str::to_string);
                parsed.insert(id, forms);
            }
        }
    }
    Ok(parsed)
}
