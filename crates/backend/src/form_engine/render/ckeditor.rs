//! `CKEditor5Migrator` of `typo3/cms-rte-ckeditor`, which its listener of
//! `AfterRichtextConfigurationPreparedEvent` applies to every rich text configuration: CKEditor 4
//! options become CKEditor 5 ones, the toolbar, alignment and word count get their defaults and
//! `editor.config` is sorted by key.

use typo3_php::array::ArrayPath;
use typo3_php::standard::array_unique;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::php::to_string;

const TOOLBAR_MAIN_GROUPS_MAP: &[(&str, &[&str])] = &[
    ("document", &["mode", "document", "doctools"]),
    ("clipboard", &["clipboard", "undo"]),
    ("editing", &["find", "selection", "spellchecker", "editing"]),
    ("forms", &["forms"]),
    ("basicstyles", &["basicstyles", "cleanup"]),
    (
        "paragraph",
        &["list", "indent", "blocks", "align", "bidi", "paragraph"],
    ),
    ("links", &["links"]),
    ("insert", &["insert"]),
    ("styles", &["styles"]),
    ("colors", &["colors"]),
    ("tools", &["tools"]),
    ("others", &["others"]),
    ("about", &["about"]),
    ("blocks", &["blocks"]),
    ("table", &["table"]),
    ("tabletools", &[]),
];

const TOOLBAR_GROUPS_MAP: &[(&str, &[&str])] = &[
    ("mode", &["Source"]),
    ("document", &["Save", "NewPage", "Preview", "Print"]),
    ("doctools", &["Templates"]),
    (
        "clipboard",
        &["Cut", "Copy", "Paste", "PasteText", "PasteFromWord"],
    ),
    ("undo", &["Undo", "Redo"]),
    ("find", &["Find", "Replace"]),
    ("selection", &["SelectAll"]),
    ("spellchecker", &["Scayt"]),
    (
        "forms",
        &[
            "Form",
            "Checkbox",
            "Radio",
            "TextField",
            "Textarea",
            "Select",
            "Button",
            "ImageButton",
            "HiddenField",
        ],
    ),
    (
        "basicstyles",
        &[
            "Bold",
            "Italic",
            "Underline",
            "Strike",
            "Subscript",
            "Superscript",
            "SoftHyphen",
        ],
    ),
    ("cleanup", &["CopyFormatting", "RemoveFormat"]),
    ("list", &["NumberedList", "BulletedList"]),
    ("indent", &["Indent", "Outdent"]),
    ("blocks", &["Blockquote", "CreateDiv"]),
    (
        "align",
        &[
            "JustifyLeft",
            "JustifyCenter",
            "JustifyRight",
            "JustifyBlock",
        ],
    ),
    ("bidi", &["BidiLtr", "BidiRtl", "Language"]),
    ("links", &["Link", "Unlink", "Anchor"]),
    (
        "insert",
        &[
            "Image",
            "Flash",
            "Table",
            "HorizontalRule",
            "Smiley",
            "SpecialChar",
            "PageBreak",
            "Iframe",
        ],
    ),
    ("styles", &["Styles", "Format", "Font", "FontSize"]),
    ("format", &["Format"]),
    ("table", &["Table"]),
    ("specialchar", &["SpecialChar"]),
    ("colors", &["TextColor", "BGColor"]),
    ("tools", &["Maximize", "ShowBlocks"]),
    ("about", &["About"]),
    ("others", &[]),
];

/// The CKEditor 4 buttons and their CKEditor 5 replacement (`None`: dropped).
const BUTTON_MAP: &[(&str, Option<&str>)] = &[
    ("Source", Some("sourceEditing")),
    ("Save", None),
    ("NewPage", None),
    ("Preview", None),
    ("Print", None),
    ("Templates", None),
    ("Cut", None),
    ("Copy", None),
    ("Paste", None),
    ("PasteText", None),
    ("PasteFromWord", None),
    ("Undo", Some("undo")),
    ("Redo", Some("redo")),
    ("Find", None),
    ("Replace", Some("findAndReplace")),
    ("SelectAll", Some("selectAll")),
    ("Scayt", None),
    ("Form", None),
    ("Checkbox", None),
    ("Radio", None),
    ("TextField", None),
    ("Textarea", None),
    ("Select", None),
    ("Button", None),
    ("ImageButton", None),
    ("HiddenField", None),
    ("Bold", Some("bold")),
    ("Italic", Some("italic")),
    ("Underline", Some("underline")),
    ("Strike", Some("strikethrough")),
    ("Subscript", Some("subscript")),
    ("Superscript", Some("superscript")),
    ("CopyFormatting", None),
    ("RemoveFormat", Some("removeFormat")),
    ("NumberedList", Some("numberedList")),
    ("BulletedList", Some("bulletedList")),
    ("Outdent", Some("outdent")),
    ("Indent", Some("indent")),
    ("Blockquote", Some("blockQuote")),
    ("CreateDiv", None),
    ("JustifyLeft", Some("alignment:left")),
    ("JustifyCenter", Some("alignment:center")),
    ("JustifyRight", Some("alignment:right")),
    ("JustifyBlock", Some("alignment:justify")),
    ("BidiLtr", None),
    ("BidiRtl", None),
    ("Language", Some("textPartLanguage")),
    ("Link", Some("link")),
    ("Unlink", None),
    ("Anchor", None),
    ("Image", Some("insertImage")),
    ("Flash", None),
    ("Table", Some("insertTable")),
    ("HorizontalRule", Some("horizontalLine")),
    ("Smiley", None),
    ("SpecialChar", Some("specialCharacters")),
    ("PageBreak", Some("pageBreak")),
    ("Iframe", None),
    ("Styles", Some("style")),
    ("Format", Some("heading")),
    ("Font", Some("fontFamily")),
    ("FontSize", Some("fontSize")),
    ("TextColor", Some("fontColor")),
    ("BGColor", Some("fontBackgroundColor")),
    ("Maximize", None),
    ("ShowBlocks", None),
    ("About", None),
    ("SoftHyphen", Some("softhyphen")),
];

const IMAGE: (&str, &[&str]) = (
    "@ckeditor/ckeditor5-image",
    &[
        "Image",
        "ImageCaption",
        "ImageStyle",
        "ImageToolbar",
        "ImageUpload",
        "PictureEditing",
    ],
);
const ALIGNMENT: (&str, &[&str]) = ("@ckeditor/ckeditor5-alignment", &["Alignment"]);
const AUTOLINK: (&str, &[&str]) = ("@ckeditor/ckeditor5-link", &["AutoLink"]);
const FONT: (&str, &[&str]) = ("@ckeditor/ckeditor5-font", &["Font"]);
const SHOW_BLOCKS: (&str, &[&str]) = ("@ckeditor/ckeditor5-show-blocks", &["ShowBlocks"]);
const WHITESPACE: (&str, &[&str]) = ("@typo3/rte-ckeditor/plugin/whitespace.js", &["Whitespace"]);
const WORD_COUNT: (&str, &[&str]) = ("@ckeditor/ckeditor5-word-count", &["WordCount"]);

const PLUGIN_MAP: &[(&str, (&str, &[&str]))] = &[
    ("image", IMAGE),
    ("Image", IMAGE),
    ("alignment", ALIGNMENT),
    ("Alignment", ALIGNMENT),
    ("autolink", AUTOLINK),
    ("AutoLink", AUTOLINK),
    ("font", FONT),
    ("Font", FONT),
    ("justify", ALIGNMENT),
    ("showblocks", SHOW_BLOCKS),
    ("ShowBlocks", SHOW_BLOCKS),
    ("softhyphen", WHITESPACE),
    ("whitespace", WHITESPACE),
    ("Whitespace", WHITESPACE),
    ("wordcount", WORD_COUNT),
    ("WordCount", WORD_COUNT),
];

fn plugin(name: &Value) -> Option<Value> {
    let Value::String(name) = name else {
        return None;
    };
    PLUGIN_MAP
        .iter()
        .find(|(key, _)| key.as_bytes() == name.as_slice())
        .map(|(_, (module, exports))| {
            let exports: Array = exports.iter().map(|export| Value::from(*export)).collect();
            Value::Array(
                [
                    ("module", Value::from(*module)),
                    ("exports", Value::Array(exports)),
                ]
                .into_iter()
                .collect(),
            )
        })
}

/// `isset()` of a path.
fn isset(array: &Array, keys: &[&str]) -> bool {
    array.at(keys).is_some_and(|value| !value.is_null())
}

fn list(values: impl IntoIterator<Item = Value>) -> Array {
    values.into_iter().collect()
}

/// `array_values(array_unique($array))`.
fn unique_values(array: &Array) -> Array {
    list(array_unique(array).values().cloned())
}

/// `GeneralUtility::trimExplode(',', $value, true)` as list.
fn trim_explode_list(value: &Value) -> Value {
    Value::Array(list(
        typo3_backend_utility::php::trim_explode(",", &to_string(value), true)
            .into_iter()
            .map(Value::from),
    ))
}

fn array(value: Option<&Value>) -> Result<Array, Error> {
    match value {
        None | Some(Value::Null) => Ok(Array::new()),
        Some(Value::Array(array)) => Ok(array.clone()),
        Some(_) => Err(Error::unsupported(
            "rich text editor options of an unexpected type (CKEditor5Migrator)",
        )),
    }
}

/// `new CKEditor5Migrator($configuration)->get()`.
pub(crate) fn migrate(configuration: Array) -> Result<Array, Error> {
    let mut migrator = Migrator { configuration };
    if isset(&migrator.configuration, &["editor", "config"]) {
        if !matches!(
            migrator.configuration.at(&["editor", "config"]),
            Some(Value::Array(_))
        ) {
            return Err(Error::unsupported(
                "an editor configuration that is not an array (CKEditor5Migrator)",
            ));
        }
        migrator.migrate_extra_plugins()?;
        migrator.migrate_remove_plugins()?;
        migrator.migrate_toolbar()?;
        migrator.migrate_remove_buttons_from_toolbar()?;
        migrator.migrate_format_tags_to_headings();
        migrator.migrate_styles_set_to_style_definitions()?;
        migrator.migrate_contents_css_to_array();
        migrator.migrate_typo3_link_additional_attributes();
        migrator.migrate_allowed_content()?;
        migrator.handle_alignment_plugin()?;
        migrator.handle_whitespace_plugin()?;
        migrator.handle_word_count_plugin()?;
        migrator.handle_style_definitions();
        let config = migrator.config();
        migrator.set(&[], typo3_php::sort::ksort(&config));
    }
    if isset(&migrator.configuration, &["buttons", "link"]) {
        migrator.add_link_classes_to_style_sets()?;
    }
    Ok(migrator.configuration)
}

struct Migrator {
    configuration: Array,
}

impl Migrator {
    fn config(&self) -> Array {
        self.configuration
            .array_at(&["editor", "config"])
            .cloned()
            .unwrap_or_default()
    }

    fn at(&self, keys: &[&str]) -> Option<&Value> {
        let mut path = vec!["editor", "config"];
        path.extend_from_slice(keys);
        self.configuration.at(&path)
    }

    fn has(&self, keys: &[&str]) -> bool {
        self.at(keys).is_some_and(|value| !value.is_null())
    }

    fn set(&mut self, keys: &[&str], value: impl Into<Value>) {
        let mut path = vec!["editor", "config"];
        path.extend_from_slice(keys);
        self.configuration.set_at(&path, value);
    }

    fn unset(&mut self, keys: &[&str]) {
        let mut path = vec!["editor", "config"];
        path.extend_from_slice(keys);
        self.configuration.unset_at(&path);
    }

    fn push(&mut self, keys: &[&str], value: Value) -> Result<(), Error> {
        let mut items = array(self.at(keys))?;
        items.push(value);
        self.set(keys, items);
        Ok(())
    }

    fn migrate_extra_plugins(&mut self) -> Result<(), Error> {
        if !self.has(&["extraPlugins"]) {
            return Ok(());
        }
        if let Some(Value::String(_)) = self.at(&["extraPlugins"]) {
            let plugins = trim_explode_list(self.at(&["extraPlugins"]).expect("plugins"));
            self.set(&["extraPlugins"], plugins);
        }
        for entry in array(self.at(&["extraPlugins"]))?.values() {
            let Some(module) = plugin(entry) else {
                continue;
            };
            self.push(&["importModules"], module)?;
            self.remove_extra_plugin(&to_string(entry))?;
        }
        Ok(())
    }

    fn migrate_remove_plugins(&mut self) -> Result<(), Error> {
        if !self.has(&["removePlugins"]) {
            return Ok(());
        }
        if let Some(Value::String(_)) = self.at(&["removePlugins"]) {
            let plugins = trim_explode_list(self.at(&["removePlugins"]).expect("plugins"));
            self.set(&["removePlugins"], plugins);
        }
        let plugins = array(self.at(&["removePlugins"]))?;
        let mut remaining = plugins.clone();
        for (key, entry) in plugins.iter() {
            if let Some(module) = plugin(entry) {
                remaining.remove(key);
                self.set(&["removePlugins"], remaining.clone());
                self.push(&["removeImportModules"], module)?;
            }
        }
        let plugins = array(self.at(&["removePlugins"]))?;
        if plugins.is_empty() {
            self.unset(&["removePlugins"]);
        } else {
            self.set(&["removePlugins"], unique_values(&plugins));
        }
        Ok(())
    }

    fn migrate_toolbar(&mut self) -> Result<(), Error> {
        let toolbar_array = match self.at(&["toolbar"]) {
            Some(Value::Array(toolbar)) => Some(toolbar.clone()),
            _ => None,
        };
        let remove_items = toolbar_array
            .as_ref()
            .and_then(|toolbar| toolbar.get(&Key::from("removeItems")))
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| Value::Array(Array::new()));
        let should_not_group = toolbar_array
            .as_ref()
            .and_then(|toolbar| toolbar.get(&Key::from("shouldNotGroupWhenFull")))
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(Value::Bool(true));
        let mut items = Value::Array(Array::new());
        if let Some(Value::Array(groups)) = self.at(&["toolbarGroups"]) {
            items = Value::Array(groups.clone());
            self.unset(&["toolbar"]);
            self.unset(&["toolbarGroups"]);
        }
        if let Some(Value::String(name)) = self.at(&["toolbar"]) {
            let name = format!("toolbar_{}", String::from_utf8_lossy(name).trim());
            if let Some(Value::Array(template)) = self.at(&[&name]) {
                items = Value::Array(template.clone());
                self.unset(&["toolbar"]);
                self.unset(&[&name]);
            }
        }
        if let Some(Value::Array(toolbar)) = self.at(&["toolbar"]) {
            items = toolbar
                .get(&Key::from("items"))
                .filter(|v| !v.is_null())
                .cloned()
                .unwrap_or_else(|| Value::Array(toolbar.clone()));
        }
        let Value::Array(items) = items else {
            return Err(Error::unsupported(
                "toolbar items that are not an array (CKEditor5Migrator)",
            ));
        };
        let items = migrate_toolbar_items(&items)?;
        let toolbar: Array = [
            ("items", Value::Array(items)),
            ("removeItems", remove_items),
            ("shouldNotGroupWhenFull", should_not_group),
        ]
        .into_iter()
        .collect();
        self.set(&["toolbar"], toolbar);
        Ok(())
    }

    fn migrate_remove_buttons_from_toolbar(&mut self) -> Result<(), Error> {
        if !self.has(&["removeButtons"]) {
            return Ok(());
        }
        if let Some(Value::String(_)) = self.at(&["removeButtons"]) {
            let buttons = trim_explode_list(self.at(&["removeButtons"]).expect("buttons"));
            self.set(&["removeButtons"], buttons);
        }
        let mut remove = Vec::new();
        for name in array(self.at(&["removeButtons"]))?.values() {
            let name = to_string(name);
            match BUTTON_MAP.iter().find(|(button, _)| *button == name) {
                Some((_, Some(replacement))) => remove.push(replacement.to_string()),
                Some((_, None)) => {}
                None => remove.push(name),
            }
        }
        for name in remove {
            self.remove_toolbar_item(&name)?;
        }
        self.unset(&["removeButtons"]);
        Ok(())
    }

    fn migrate_format_tags_to_headings(&mut self) {
        if self.has(&["heading", "options"]) {
            self.unset(&["format_tags"]);
            return;
        }
        if !self.has(&["format_tags"]) {
            return;
        }
        let tags = to_string(self.at(&["format_tags"]).expect("format tags"));
        let mut headings = Array::new();
        for tag in tags.split(';') {
            let entry: Option<Array> = match tag.to_lowercase().as_str() {
                "p" => Some(
                    [("model", "paragraph"), ("title", "Paragraph")]
                        .into_iter()
                        .collect(),
                ),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    let number = &tag[tag.len() - 1..];
                    Some(
                        [
                            ("model", format!("heading{number}")),
                            ("view", format!("h{number}")),
                            ("title", format!("Heading {number}")),
                        ]
                        .into_iter()
                        .collect(),
                    )
                }
                "pre" => Some(
                    [
                        ("model", "formatted"),
                        ("view", "pre"),
                        ("title", "Formatted"),
                    ]
                    .into_iter()
                    .collect(),
                ),
                _ => None,
            };
            if let Some(entry) = entry {
                headings.push(Value::Array(entry));
            }
        }
        self.unset(&["format_tags"]);
        self.set(&["heading", "options"], headings);
    }

    fn migrate_styles_set_to_style_definitions(&mut self) -> Result<(), Error> {
        if self.has(&["style", "definitions"]) {
            self.unset(&["stylesSet"]);
            return Ok(());
        }
        if !self.has(&["stylesSet"]) {
            return Ok(());
        }
        let mut definitions = Array::new();
        for set in array(self.at(&["stylesSet"]))?.values() {
            let Value::Array(set) = set else {
                continue;
            };
            if !isset(set, &["name"]) || !isset(set, &["element"]) {
                continue;
            }
            let class = set
                .at(&["attributes", "class"])
                .filter(|v| v.to_bool())
                .map(to_string);
            let classes: Array = match class {
                Some(class) => list(class.split(' ').map(Value::from)),
                None => list([Value::from("")]),
            };
            let definition: Array = [
                (
                    "name",
                    set.get(&Key::from("name")).cloned().unwrap_or(Value::Null),
                ),
                (
                    "element",
                    set.get(&Key::from("element"))
                        .cloned()
                        .unwrap_or(Value::Null),
                ),
                ("classes", Value::Array(classes)),
            ]
            .into_iter()
            .collect();
            definitions.push(Value::Array(definition));
        }
        self.unset(&["stylesSet"]);
        self.set(&["style", "definitions"], definitions);
        Ok(())
    }

    fn migrate_contents_css_to_array(&mut self) {
        if !self.has(&["contentsCss"]) {
            return;
        }
        let value = self.at(&["contentsCss"]).cloned().expect("contentsCss");
        let entries = match value {
            Value::Array(entries) => entries,
            other => {
                if !other.to_bool() {
                    self.unset(&["contentsCss"]);
                    return;
                }
                list([other])
            }
        };
        let filtered = list(entries.values().filter_map(|entry| match entry {
            Value::String(s) => {
                let trimmed = String::from_utf8_lossy(s).trim().to_string();
                (!trimmed.is_empty()).then(|| Value::from(trimmed))
            }
            _ => None,
        }));
        self.set(&["contentsCss"], filtered);
    }

    fn migrate_typo3_link_additional_attributes(&mut self) {
        if !self.has(&["typo3link", "additionalAttributes"]) {
            return;
        }
        let attributes = self
            .at(&["typo3link", "additionalAttributes"])
            .cloned()
            .expect("attributes");
        self.unset(&["typo3link", "additionalAttributes"]);
        if matches!(self.at(&["typo3link"]), Some(Value::Array(link)) if link.is_empty()) {
            self.unset(&["typo3link"]);
        }
        let Value::Array(attributes) = attributes else {
            return;
        };
        if attributes.is_empty() {
            return;
        }
        let entry: Array = [
            ("name", Value::from("a")),
            (
                "attributes",
                Value::Array(list(attributes.values().cloned())),
            ),
        ]
        .into_iter()
        .collect();
        let mut allow = match self.at(&["htmlSupport", "allow"]) {
            Some(Value::Array(allow)) => allow.clone(),
            _ => Array::new(),
        };
        allow.push(Value::Array(entry));
        self.set(&["htmlSupport", "allow"], allow);
    }

    fn migrate_allowed_content(&mut self) -> Result<(), Error> {
        for (option4, option5) in [
            ("allowedContent", "allow"),
            ("extraAllowedContent", "allow"),
            ("disallowedContent", "disallow"),
        ] {
            if !self.has(&[option4]) {
                continue;
            }
            let value = self.at(&[option4]).cloned().expect("option");
            if option4 == "allowedContent"
                && (matches!(value, Value::Bool(true))
                    || matches!(&value, Value::String(s) if s == b"1"))
            {
                let any: Array = [
                    (
                        "name",
                        Value::Array([("pattern", ".+")].into_iter().collect()),
                    ),
                    ("attributes", Value::Bool(true)),
                    ("classes", Value::Bool(true)),
                    ("styles", Value::Bool(true)),
                ]
                .into_iter()
                .collect();
                self.push(&["htmlSupport", "allow"], Value::Array(any))?;
                self.unset(&["allowedContent"]);
                continue;
            }
            Err::<(), _>(Error::unsupported(format!(
                "the CKEditor 4 option {option4} (CKEditor5Migrator::migrateAllowedContent())"
            )))?;
            let _ = option5;
        }
        Ok(())
    }

    fn import_module_removed(&self, module: &str) -> Result<bool, Error> {
        Ok(array(self.at(&["removeImportModules"]))?
            .values()
            .any(|entry| {
                matches!(entry, Value::Array(entry) if matches!(entry.get(&Key::from("module")), Some(Value::String(s)) if s == module.as_bytes()))
            }))
    }

    fn handle_alignment_plugin(&mut self) -> Result<(), Error> {
        if self.has(&["justifyClasses"]) {
            if !self.has(&["alignment"]) {
                let names = ["left", "center", "right", "justify"];
                for (index, class) in array(self.at(&["justifyClasses"]))?.iter() {
                    let mut item = Array::new();
                    if let Key::Int(index) = index
                        && (0..4).contains(index)
                    {
                        item.insert("name", names[*index as usize]);
                    }
                    item.insert("className", class.clone());
                    self.push(&["alignment", "options"], Value::Array(item))?;
                }
            }
            self.unset(&["justifyClasses"]);
        }
        self.remove_extra_plugin("justify")?;
        if self.import_module_removed("@ckeditor/ckeditor5-alignment")? {
            for name in [
                "alignment",
                "alignment:left",
                "alignment:right",
                "alignment:center",
                "alignment:justify",
            ] {
                self.remove_toolbar_item(name)?;
            }
            if self.has(&["alignment"]) {
                self.unset(&["alignment"]);
            }
            return Ok(());
        }
        let mut classes: Vec<(String, String)> = Vec::new();
        if let Some(Value::Array(options)) = self.at(&["alignment", "options"]) {
            for option in options.values() {
                let Value::Array(option) = option else {
                    continue;
                };
                if let (Some(Value::String(name)), Some(Value::String(class))) = (
                    option.get(&Key::from("name")),
                    option.get(&Key::from("className")),
                ) {
                    let name = String::from_utf8_lossy(name).into_owned();
                    if ["left", "center", "right", "justify"].contains(&name.as_str()) {
                        let class = String::from_utf8_lossy(class).into_owned();
                        match classes.iter_mut().find(|(existing, _)| *existing == name) {
                            Some(entry) => entry.1 = class,
                            None => classes.push((name, class)),
                        }
                    }
                }
            }
        }
        let class_of = |name: &str, default: &str| {
            classes
                .iter()
                .find(|(existing, _)| existing == name)
                .map(|(_, class)| class.clone())
                .unwrap_or_else(|| default.to_string())
        };
        let options = list(
            [
                ("left", "text-start"),
                ("center", "text-center"),
                ("right", "text-end"),
                ("justify", "text-justify"),
            ]
            .into_iter()
            .map(|(name, default)| {
                Value::Array(
                    [
                        ("name", name.to_string()),
                        ("className", class_of(name, default)),
                    ]
                    .into_iter()
                    .collect(),
                )
            }),
        );
        let alignment: Array = [("options", Value::Array(options))].into_iter().collect();
        self.set(&["alignment"], alignment);
        Ok(())
    }

    fn handle_whitespace_plugin(&mut self) -> Result<(), Error> {
        if self.import_module_removed("@typo3/rte-ckeditor/plugin/whitespace.js")? {
            self.remove_toolbar_item("softhyphen")?;
        }
        Ok(())
    }

    fn handle_word_count_plugin(&mut self) -> Result<(), Error> {
        if self.has(&["wordcount"]) {
            if !self.has(&["wordCount"]) {
                let legacy = array(self.at(&["wordcount"]))?;
                if isset(&legacy, &["showCharCount"]) {
                    let value = legacy
                        .get(&Key::from("showCharCount"))
                        .is_some_and(Value::to_bool);
                    self.set(&["wordCount", "displayCharacters"], value);
                }
                if isset(&legacy, &["showWordCount"]) {
                    let value = legacy
                        .get(&Key::from("showWordCount"))
                        .is_some_and(Value::to_bool);
                    self.set(&["wordCount", "displayWords"], value);
                }
            }
            self.unset(&["wordcount"]);
        }
        if self.import_module_removed("@ckeditor/ckeditor5-word-count")? {
            if self.has(&["wordCount"]) {
                self.unset(&["wordCount"]);
            }
            return Ok(());
        }
        let characters = self
            .at(&["wordCount", "displayCharacters"])
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(Value::Bool(true));
        let words = self
            .at(&["wordCount", "displayWords"])
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or(Value::Bool(true));
        let count: Array = [("displayCharacters", characters), ("displayWords", words)]
            .into_iter()
            .collect();
        self.set(&["wordCount"], count);
        Ok(())
    }

    fn handle_style_definitions(&mut self) {
        let Some(Value::Array(definitions)) = self.at(&["style", "definitions"]).cloned() else {
            return;
        };
        for (index, definition) in definitions.iter() {
            let empty = match definition {
                Value::Array(definition) => match definition.get(&Key::from("classes")) {
                    None | Some(Value::Null) => true,
                    Some(Value::Array(classes)) => classes.is_empty(),
                    Some(_) => false,
                },
                _ => false,
            };
            if empty {
                let index = crate::php::key_string(index);
                self.set(
                    &["style", "definitions", &index, "classes"],
                    list([Value::from("")]),
                );
            }
        }
    }

    fn add_link_classes_to_style_sets(&mut self) -> Result<(), Error> {
        let Some(allowed) = self
            .configuration
            .at(&["buttons", "link", "properties", "class", "allowedClasses"])
            .filter(|v| !v.is_null())
            .cloned()
        else {
            return Ok(());
        };
        let allowed = match allowed {
            Value::Array(classes) => classes,
            classes => array(Some(&trim_explode_list(&classes)))?,
        };
        let is_link = |definition: &Value| match definition {
            Value::Array(definition) => definition
                .get(&Key::from("element"))
                .is_some_and(|element| matches!(element, Value::String(s) if s == b"a")),
            _ => false,
        };
        let definitions = array(self.at(&["style", "definitions"]))?;
        // link classes follow the styles of links, else all styles
        let mut position = definitions
            .iter()
            .filter(|(_, definition)| is_link(definition))
            .last()
            .or_else(|| definitions.iter().last())
            .map_or(1, |(index, _)| crate::php::to_int(&index.to_value()) + 1)
            .max(0) as usize;
        let mut definitions: Vec<Value> = definitions.values().cloned().collect();
        for class_set in allowed.values() {
            let classes =
                typo3_backend_utility::php::trim_explode(" ", &to_string(class_set), false);
            let is_configured =
                definitions.iter().any(|definition| match definition {
                    Value::Array(link) if is_link(definition) => {
                        match link.get(&Key::from("classes")) {
                        Some(Value::Array(configured)) => {
                            configured.len() == classes.len()
                                && configured.values().zip(&classes).all(|(configured, class)| {
                                    matches!(configured, Value::String(s) if s == class.as_bytes())
                                })
                        }
                        _ => false,
                    }
                    }
                    _ => false,
                });
            if is_configured {
                continue;
            }
            let name = classes.join(" ");
            let classes = list(classes.into_iter().map(Value::from));
            let definition: Array = [
                ("classes", Value::Array(classes)),
                ("element", Value::from("a")),
                ("name", Value::from(name)),
            ]
            .into_iter()
            .collect();
            definitions.insert(position.min(definitions.len()), Value::Array(definition));
            position += 1;
        }
        self.set(&["style", "definitions"], list(definitions));
        Ok(())
    }

    fn remove_toolbar_item(&mut self, name: &str) -> Result<(), Error> {
        let mut items = array(self.at(&["toolbar", "removeItems"]))?;
        items.push(Value::from(name));
        self.set(&["toolbar", "removeItems"], unique_values(&items));
        Ok(())
    }

    fn remove_extra_plugin(&mut self, name: &str) -> Result<(), Error> {
        if !self.has(&["extraPlugins"]) {
            return Ok(());
        }
        let plugins = array(self.at(&["extraPlugins"]))?;
        let mut filtered = Array::new();
        for (key, value) in plugins.iter() {
            if to_string(value) != name {
                filtered.insert(key.clone(), value.clone());
            }
        }
        if filtered.is_empty() {
            self.unset(&["extraPlugins"]);
            return Ok(());
        }
        self.set(&["extraPlugins"], unique_values(&filtered));
        Ok(())
    }
}

fn button(name: &str) -> Value {
    match BUTTON_MAP.iter().find(|(button, _)| *button == name) {
        Some((_, Some(replacement))) => Value::from(*replacement),
        Some((_, None)) => Value::Null,
        None => Value::from(name),
    }
}

fn group<'m>(map: &'m [(&str, &[&str])], name: &str) -> Option<&'m [&'m str]> {
    map.iter()
        .find(|(group, _)| *group == name)
        .map(|(_, items)| *items)
}

/// `migrateToolbarButtons()` with `migrateToolbarSpacers()`.
fn buttons_and_spacers(items: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for item in items {
        match item {
            Value::String(name) => {
                let mapped = button(&String::from_utf8_lossy(name));
                if !mapped.is_null() {
                    let mapped = button(&to_string(&mapped));
                    out.push(mapped);
                }
            }
            other => out.push(other.clone()),
        }
    }
    out.into_iter()
        .map(|item| match item {
            Value::String(s) => Value::from(String::from_utf8_lossy(&s).replace('-', "|")),
            other => other,
        })
        .collect()
}

/// `migrateToolbarItems()`.
fn migrate_toolbar_items(items: &Array) -> Result<Array, Error> {
    let mut toolbar: Vec<Value> = Vec::new();
    for item in items.values() {
        match item {
            Value::String(name) => toolbar.push(button(&String::from_utf8_lossy(name))),
            Value::Array(item) => {
                let mut item = item.clone();
                if let Some(Value::String(name)) = item.get(&Key::from("name")).cloned()
                    && item.len() == 1
                    && let Some(groups) =
                        group(TOOLBAR_MAIN_GROUPS_MAP, &String::from_utf8_lossy(&name))
                {
                    item.insert(
                        "groups",
                        list(groups.iter().map(|group| Value::from(*group))),
                    );
                }
                if item.values().all(|value| matches!(value, Value::String(_))) {
                    let values: Vec<Value> = item.values().cloned().collect();
                    toolbar.extend(buttons_and_spacers(&values));
                    toolbar.push(Value::from("|"));
                    continue;
                }
                let named = matches!(item.get(&Key::from("name")), Some(Value::String(_)));
                if named && let Some(Value::Array(entries)) = item.get(&Key::from("items")) {
                    let values: Vec<Value> = entries.values().cloned().collect();
                    toolbar.extend(buttons_and_spacers(&values));
                    toolbar.push(Value::from("|"));
                    continue;
                }
                if named && let Some(Value::Array(groups)) = item.get(&Key::from("groups")) {
                    let mut grouped: Vec<Value> = Vec::new();
                    for group_name in groups.values() {
                        let Value::String(group_name) = group_name else {
                            continue;
                        };
                        let group_name = String::from_utf8_lossy(group_name).into_owned();
                        match group(TOOLBAR_GROUPS_MAP, &group_name) {
                            Some(buttons) => {
                                grouped.extend(buttons.iter().map(|button| Value::from(*button)));
                                grouped.push(Value::from("|"));
                            }
                            None => grouped.push(Value::from(group_name)),
                        }
                    }
                    toolbar.extend(buttons_and_spacers(&grouped));
                    toolbar.push(Value::from("|"));
                    continue;
                }
                toolbar.push(Value::Array(item));
            }
            _ => {}
        }
    }
    // migrateToolbarLinebreaks()
    let toolbar: Vec<Value> = toolbar
        .into_iter()
        .map(|item| match item {
            Value::String(s) => Value::from(String::from_utf8_lossy(&s).replace('/', "-")),
            other => other,
        })
        .collect();
    // migrateToolbarCleanup()
    let mut entries: Vec<Option<Value>> = Vec::new();
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for item in toolbar {
        if let Value::String(s) = &item
            && s != b"|"
            && s != b"-"
        {
            if seen.contains(s) {
                entries.push(None);
                continue;
            }
            seen.push(s.clone());
        }
        entries.push(Some(item));
    }
    let is_separator = |item: &Value| matches!(item, Value::String(s) if s == b"|" || s == b"-");
    let snapshot = entries.clone();
    let mut previous: Option<(usize, Value)> = None;
    for (index, item) in snapshot.iter().enumerate() {
        let Some(item) = item else {
            continue;
        };
        let previous_is_null = previous.as_ref().is_none_or(|(_, value)| value.is_null());
        if previous_is_null && is_separator(item) {
            entries[index] = None;
            continue;
        }
        if let Some((previous_index, previous_value)) = &previous
            && matches!(previous_value, Value::String(s) if s == b"|")
            && is_separator(item)
        {
            entries[*previous_index] = None;
        }
        previous = Some((index, item.clone()));
    }
    let mut result: Vec<Value> = entries.into_iter().flatten().collect();
    if result.last().is_some_and(is_separator) {
        result.pop();
    }
    Ok(list(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Array {
        list(values.iter().map(|value| Value::from(*value)))
    }

    #[test]
    fn cleans_up_the_toolbar() {
        let items = strings(&["|", "bold", "|", "|", "Bold", "italic", "-", "|"]);
        let migrated = migrate_toolbar_items(&items).unwrap();
        let values: Vec<String> = migrated.values().map(to_string).collect();
        // a "-" before the final "|" stays, as upstream
        assert_eq!(values, ["bold", "|", "italic", "-"]);
    }
}
