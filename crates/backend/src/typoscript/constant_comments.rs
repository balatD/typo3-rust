//! `AstConstantCommentVisitor`: the constants the constant editor shows, declared in comments like
//! `# cat=basic/color/10; type=color; label=Color of links: Also in menus`.

use indexmap::IndexMap;
use typo3_backend_utility::php::trim_explode;
use typo3_core::php::trim;
use typo3_php::{Array, Key, Value};
use typo3_typoscript::tokenizer::{Token, TokenType, source_of};
use typo3_typoscript::{Ast, NodeId};

use crate::Error;
use crate::php::to_int;
use crate::shell::Shell;

const CATEGORIES: [(&str, &str); 6] = [
    ("basic", "Basic"),
    ("menu", "Menu"),
    ("content", "Content"),
    ("page", "Page"),
    ("advanced", "Advanced"),
    ("all", "All"),
];

/// Name, label and sorting.
const SUB_CATEGORIES: [(&str, &str, &str); 24] = [
    ("enable", "Enable features", "a"),
    ("dims", "Dimensions, widths, heights, pixels", "b"),
    ("file", "Files", "c"),
    ("typo", "Typography", "d"),
    ("color", "Colors", "e"),
    ("links", "Links and targets", "f"),
    ("language", "Language specific constants", "g"),
    ("cheader", "Content: 'Header'", "ma"),
    ("cheader_g", "Content: 'Header', Graphical", "ma"),
    ("ctext", "Content: 'Text'", "mb"),
    ("cimage", "Content: 'Image'", "md"),
    ("ctextmedia", "Content: 'Textmedia'", "ml"),
    ("cbullets", "Content: 'Bullet list'", "me"),
    ("ctable", "Content: 'Table'", "mf"),
    ("cuploads", "Content: 'Filelinks'", "mg"),
    ("cmultimedia", "Content: 'Multimedia'", "mh"),
    ("cmedia", "Content: 'Media'", "mr"),
    ("cmailform", "Content: 'Form'", "mi"),
    ("csearch", "Content: 'Search'", "mj"),
    ("clogin", "Content: 'Login'", "mk"),
    ("cmenu", "Content: 'Menu/Sitemap'", "mm"),
    ("cshortcut", "Content: 'Insert records'", "mn"),
    ("clist", "Content: 'List of records'", "mo"),
    ("chtml", "Content: 'HTML'", "mq"),
];

pub(super) struct Constants<'c, 's, 'a> {
    shell: &'c Shell<'s, 'a>,
    /// The constants the current template sets itself.
    template: &'c IndexMap<String, String>,
    /// Label and number of constants by key.
    pub categories: Array,
    /// Label and sorting.
    sub_categories: IndexMap<String, (String, Value)>,
    /// Orders constants without own order in their sub category.
    counter: i64,
    /// The constants by path.
    pub constants: Array,
}

/// The text of a comment after `#` and `/`, `None` if it is empty or a multi-line one.
fn comment_text(tokens: &[Token]) -> Option<String> {
    if !matches!(
        tokens.first()?.kind,
        TokenType::CommentHash | TokenType::CommentDoubleSlash
    ) {
        return None;
    }
    let source = source_of(tokens);
    let text = trim(trim(&source).trim_start_matches(['#', '/']));
    is_filled(text).then(|| text.to_string())
}

/// `!empty()`.
fn is_filled(text: &str) -> bool {
    !text.is_empty() && text != "0"
}

/// The first group of `/<name>\s*\[(.*)\]/is`; blanks only if `spaces` is set.
fn brackets<'t>(text: &'t str, name: &str, spaces: bool) -> Option<&'t str> {
    let lower = text.to_ascii_lowercase();
    let end = text.rfind(']')?;
    lower
        .match_indices(name)
        .find_map(|(index, _)| {
            let mut start = index + name.len();
            if spaces {
                let blanks = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C');
                start += text[start..].len() - text[start..].trim_start_matches(blanks).len();
            }
            (text[start..].starts_with('[') && start < end).then(|| &text[start + 1..end])
        })
        .filter(|group| is_filled(group))
}

fn array<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Array(entries.into_iter().collect())
}

impl<'c, 's, 'a> Constants<'c, 's, 'a> {
    /// Reads the comments of the constants.
    pub(super) fn collect(
        shell: &'c Shell<'s, 'a>,
        ast: &Ast,
        template: &'c IndexMap<String, String>,
    ) -> Result<Self, Error> {
        let mut constants = Self {
            shell,
            template,
            categories: CATEGORIES
                .into_iter()
                .map(|(name, label)| {
                    let category = [("label", Value::from(label)), ("usageCount", Value::Int(0))];
                    (name, array(category))
                })
                .collect(),
            sub_categories: SUB_CATEGORIES
                .into_iter()
                .map(|(name, label, sorting)| {
                    (name.to_string(), (label.to_string(), Value::from(sorting)))
                })
                .collect(),
            counter: 0,
            constants: Array::new(),
        };
        for comment in ast.comments(ast.root()) {
            constants.counter += 1;
            constants.custom_category(comment)?;
        }
        constants.children(ast, ast.root(), "")?;
        Ok(constants)
    }

    fn children(&mut self, ast: &Ast, parent: NodeId, path: &str) -> Result<(), Error> {
        for id in ast.children(parent) {
            let name = ast.name(id).replace('.', "\\.");
            let path = if path.is_empty() {
                name
            } else {
                format!("{path}.{name}")
            };
            for comment in ast.comments(id) {
                self.counter += 1;
                let Some(mut constant) = self.constant(comment, ast.value(id))? else {
                    continue;
                };
                // the first definition counts
                if self.constants.contains_key(&Key::from(path.as_str())) {
                    continue;
                }
                let default = ast
                    .previous_value(id)
                    .or(ast.value(id))
                    .unwrap_or("[Empty]");
                constant.insert("name", path.as_str());
                constant.insert("idName", path.replace('.', "-"));
                constant.insert("value", ast.value(id));
                constant.insert("default_value", default);
                constant.insert("isInCurrentTemplate", self.template.contains_key(&path));
                self.constants.insert(path.as_str(), constant);
            }
            self.children(ast, id, &path)?;
        }
        Ok(())
    }

    /// `parseNodeComment()`.
    fn constant(
        &mut self,
        comment: &[Token],
        current: Option<&str>,
    ) -> Result<Option<Array>, Error> {
        let tokens: Vec<Token> = comment
            .iter()
            .filter(|token| token.kind != TokenType::Blank)
            .cloned()
            .collect();
        let Some(text) = comment_text(&tokens) else {
            return Ok(None);
        };
        let mut constant = Array::new();
        for part in text.split(';') {
            let Some((name, value)) = part.split_once('=') else {
                continue;
            };
            let name = trim(name).to_ascii_lowercase();
            let value = trim(value);
            if !is_filled(&name) || !is_filled(value) {
                continue;
            }
            match name.as_str() {
                "type" => self.add_type(&mut constant, value, current)?,
                "cat" => {
                    if !self.add_category(&mut constant, value)? {
                        return Ok(None);
                    }
                }
                "label" => {
                    let label = self.shell.sl(value)?;
                    let (label, description) = label.split_once(':').unwrap_or((&label, ""));
                    constant.insert("label", label);
                    constant.insert("description", description);
                }
                _ => {}
            }
        }
        if !constant.contains_key(&Key::from("cat")) {
            return Ok(None);
        }
        if !constant.contains_key(&Key::from("type")) {
            constant.insert("type", "string");
        }
        Ok(Some(constant))
    }

    fn add_type(
        &self,
        constant: &mut Array,
        definition: &str,
        current: Option<&str>,
    ) -> Result<(), Error> {
        let value_or_null = current;
        let current = current.unwrap_or_default();
        if definition.starts_with("int+") {
            constant.insert("type", "int+");
            constant.insert("typeIntPlusMin", 0);
            let range = brackets(definition, "int+", false).filter(|range| range.contains('-'));
            if let Some(range) = range {
                let range: Vec<i64> = range
                    .split('-')
                    .map(|limit| to_int(&Value::from(limit)))
                    .collect();
                constant.insert("typeIntPlusMin", range[0]);
                constant.insert("typeHint", format!("Greater than {}", range[0]));
                if range[1] > 0 {
                    constant.insert("typeIntPlusMax", range[1]);
                    constant.insert("typeHint", format!("Range {} - {}", range[0], range[1]));
                }
            }
        } else if definition.starts_with("int") {
            constant.insert("type", "int");
            if let Some(range) = brackets(definition, "int", false) {
                add_integer_range(constant, range);
            }
        } else if definition == "wrap" {
            constant.insert("type", "wrap");
            let mut parts = current.split('|');
            constant.insert("wrapStart", parts.next().unwrap_or_default());
            constant.insert("wrapEnd", parts.next().unwrap_or_default());
        } else if definition.starts_with("offset") {
            constant.insert("type", "offset");
            let labels: Vec<&str> = brackets(definition, "offset", false)
                .unwrap_or_default()
                .split(',')
                .collect();
            let values: Vec<&str> = current.split(',').collect();
            let first = |list: &[&str], default: &str| {
                let first = list[0];
                Value::from(if is_filled(first) { first } else { default })
            };
            let value = |index: usize| Value::from(values.get(index).copied().unwrap_or_default());
            let mut fields = Array::new();
            fields.push(array([
                ("label", first(&labels, "x")),
                ("value", first(&values, "")),
            ]));
            let label = labels.get(1).copied().unwrap_or("y");
            fields.push(array([("label", Value::from(label)), ("value", value(1))]));
            for index in 2..=5 {
                let Some(label) = labels.get(index).filter(|label| is_filled(label)) else {
                    break;
                };
                fields.push(array([
                    ("label", Value::from(*label)),
                    ("value", value(index)),
                ]));
            }
            constant.insert("labelValueArray", fields);
        } else if definition.starts_with("options") {
            if let Some(options) = brackets(definition, "options", true) {
                constant.insert("type", "options");
                let mut list = Array::new();
                for option in trim_explode(",", options, true) {
                    let (label, value) = option.split_once('=').unwrap_or((&option, &option));
                    list.push(array([
                        ("label", Value::from(self.shell.sl(label)?)),
                        ("value", Value::from(value)),
                        ("selected", Value::Bool(value_or_null == Some(value))),
                    ]));
                }
                if !list.is_empty() {
                    constant.insert("labelValueArray", list);
                }
            }
        } else if definition.starts_with("boolean") {
            constant.insert("type", "boolean");
            let value = brackets(definition, "boolean", true).unwrap_or("1");
            constant.insert("trueValue", value);
        } else if definition.starts_with("user") {
            if brackets(definition, "user", true).is_some() {
                return Err(Error::unsupported(
                    "user functions of constants in the constant editor",
                ));
            }
        } else if definition == "comment" || definition == "color" {
            constant.insert("type", definition);
        } else {
            constant.insert("type", "string");
        }
        Ok(())
    }

    /// Whether there is a category at all.
    fn add_category(&mut self, constant: &mut Array, definition: &str) -> Result<bool, Error> {
        let definition = definition.to_ascii_lowercase();
        let mut parts = definition.split('/').map(trim);
        let category = parts.next().unwrap_or_default();
        let sub_category = parts.next().unwrap_or_default();
        let order = parts.next().unwrap_or_default();
        if !is_filled(category) {
            return Ok(false);
        }
        let key = Key::from(category);
        match self.categories.get_mut(&key) {
            Some(Value::Array(known)) => {
                let count = known.get(&Key::from("usageCount")).map_or(0, to_int);
                known.insert("usageCount", count + 1);
            }
            _ => {
                let new = [
                    ("usageCount", Value::Int(1)),
                    ("label", Value::from(category)),
                ];
                self.categories.insert(key, array(new));
            }
        }
        constant.insert("cat", category);
        let known = self
            .sub_categories
            .get(sub_category)
            .filter(|_| is_filled(sub_category));
        let (name, label, first) = match known {
            Some((label, sorting)) => (sub_category, self.shell.sl(label)?, sorting.clone()),
            None => ("other", "Other".to_string(), Value::from("o")),
        };
        // "0" is an order only without a known sub category
        let has_order = if known.is_some() {
            is_filled(order)
        } else {
            !order.is_empty()
        };
        let second = if has_order {
            format!("{order}z")
        } else {
            format!("{}z", self.counter)
        };
        constant.insert("subcat_name", name);
        constant.insert("subcat_label", label);
        constant.insert("subcat_sorting_first", first);
        constant.insert("subcat_sorting_second", second);
        Ok(true)
    }

    /// `parseCustomCategoryAndSubCategories()`.
    fn custom_category(&mut self, comment: &[Token]) -> Result<(), Error> {
        let Some(text) = comment_text(comment) else {
            return Ok(());
        };
        let parts: Vec<&str> = text.splitn(3, '=').collect();
        if parts.len() < 2 {
            return Ok(());
        }
        let kind = trim(parts[0]).to_ascii_lowercase();
        let is_category = text.to_ascii_lowercase().starts_with("customcategory");
        if kind != "customcategory" && kind != "customsubcategory" || !is_filled(trim(parts[1])) {
            return Ok(());
        }
        let Some(label) = parts.get(2) else {
            return Err(Error::engine(
                "trim(): Argument #1 ($string) must be of type string, null given",
            ));
        };
        if !is_filled(trim(label)) {
            return Ok(());
        }
        let key = parts[1].to_ascii_lowercase();
        let label = self.shell.sl(label)?;
        if is_category {
            let key = Key::from(key);
            if !self.categories.contains_key(&key) {
                let new = [("usageCount", Value::Int(0)), ("label", Value::from(label))];
                self.categories.insert(key, array(new));
            }
        } else if !self.sub_categories.contains_key(&key) {
            let sorting = Value::Int(self.counter);
            self.sub_categories.insert(key, (label, sorting));
        }
        Ok(())
    }
}

/// The limits of `int[-5-10]`.
fn add_integer_range(constant: &mut Array, range: &str) {
    if !range.contains('-') {
        return;
    }
    let (negative_start, range) = match range.strip_prefix('-') {
        Some(range) => (true, range),
        None => (false, range),
    };
    let limit = |text: &str, negative: bool| {
        if negative {
            (-to_int(&Value::from(text))).to_string()
        } else {
            text.to_string()
        }
    };
    let (start, stop) = range.split_once('-').unwrap_or((range, ""));
    let mut from = String::new();
    if !start.is_empty() {
        from = limit(start, negative_start);
        constant.insert("typeIntMin", from.as_str());
        constant.insert("typeHint", format!("Greater than {from}"));
    }
    // each dash before the first digit makes the maximum negative
    let digits = stop.trim_start_matches('-');
    if !digits.is_empty() {
        let to = limit(digits, digits.len() < stop.len());
        constant.insert("typeIntMax", to.as_str());
        constant.insert("typeHint", format!("Range {from} - {to}"));
    }
}
