//! Port of `TYPO3\CMS\Core\TypoScript\IncludeTree`: which TypoScript sources make up a
//! tree (`SysTemplateTreeBuilder`), how `@import` and conditions split them
//! (`TreeFromLineStreamBuilder`), and the visitors the frontend runs over the tree.

use std::collections::HashMap;

use indexmap::IndexMap;
use typo3_core::path::{FileNameValidator, get_file_abs_file_name};
use typo3_core::php::{
    basename, compare_regular, dirname, empty, rtrim, trim, trim_explode, trim_explode_limit,
};
use typo3_core::{Environment, PackageManager};

use crate::Error;
use crate::ast::Ast;
use crate::tokenizer::{self, Line, SourceLine, Tokenize, tokenize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncludeKind {
    Root,
    SysTemplate,
    SiteTemplate,
    Site,
    File,
    AtImport,
    Segment,
    Condition,
    ConditionElse,
    ConditionStop,
    IncludeStaticFileDatabase,
    IncludeStaticFileFile,
    ExtensionStatic,
    DefaultTypoScript,
    DefaultTypoScriptMagicKey,
    TsConfig,
}

impl IncludeKind {
    /// `IncludeInterface::getType()`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Root => "Root",
            Self::SysTemplate => "SysTemplate",
            Self::SiteTemplate => "SiteTemplate",
            Self::Site => "Site",
            Self::File => "File",
            Self::AtImport => "AtImport",
            Self::Segment => "Segment",
            Self::Condition => "Condition",
            Self::ConditionElse => "ConditionElse",
            Self::ConditionStop => "ConditionStop",
            Self::IncludeStaticFileDatabase => "IncludeStaticFileDatabase",
            Self::IncludeStaticFileFile => "IncludeStaticFileFile",
            Self::ExtensionStatic => "ExtensionStatic",
            Self::DefaultTypoScript => "DefaultTypoScript",
            Self::DefaultTypoScriptMagicKey => "DefaultTypoScriptMagicKey",
            Self::TsConfig => "TsConfig",
        }
    }
}

pub type IncludeId = usize;

#[derive(Debug, Clone)]
pub struct Include {
    pub kind: IncludeKind,
    pub name: String,
    pub path: String,
    pub lines: Option<Vec<SourceLine>>,
    /// The `@import` that included this source.
    pub original_line: Option<SourceLine>,
    pub children: Vec<IncludeId>,
    /// The source is represented by the children (conditions or imports inside).
    pub split: bool,
    pub root: bool,
    pub clear: bool,
    pub pid: Option<i64>,
    pub condition: Option<String>,
    /// The condition before constants were substituted in it.
    pub original_condition: Option<String>,
    /// The line of the condition; that of the `[else]` branch is the same.
    pub condition_line: usize,
    pub verdict: bool,
}

#[derive(Debug, Clone)]
pub struct IncludeTree {
    pub nodes: Vec<Include>,
}

pub const ROOT_INCLUDE: IncludeId = 0;

impl IncludeTree {
    fn new() -> Self {
        let mut tree = Self { nodes: Vec::new() };
        tree.add(IncludeKind::Root, String::new(), String::new());
        tree
    }

    fn add(&mut self, kind: IncludeKind, name: String, path: String) -> IncludeId {
        self.nodes.push(Include {
            kind,
            name,
            path,
            lines: None,
            original_line: None,
            children: Vec::new(),
            split: false,
            root: false,
            clear: false,
            pid: None,
            condition: None,
            original_condition: None,
            condition_line: 0,
            verdict: false,
        });
        self.nodes.len() - 1
    }

    /// A tree of one source (`SiteInclude` of the site settings in the TSconfig modules), or an
    /// empty one.
    pub fn of_source(kind: IncludeKind, name: &str, source: Option<&str>) -> Result<Self, Error> {
        let mut tree = Self::new();
        if let Some(source) = source {
            tree.add_source(kind, name, source)?;
        }
        Ok(tree)
    }

    /// Adds a source whose conditions and imports are not followed.
    pub fn add_source(&mut self, kind: IncludeKind, name: &str, source: &str) -> Result<(), Error> {
        let node = self.add(kind, name.to_string(), String::new());
        self.nodes[node].lines = Some(crate::lossless::tokenize(source)?);
        self.add_child(ROOT_INCLUDE, node);
        Ok(())
    }

    /// `setIdentifier()`: the identifiers of the tree by include.
    pub fn identifiers(&self, identifier: &str) -> Vec<String> {
        let mut identifiers = vec![String::new(); self.nodes.len()];
        self.add_identifiers(ROOT_INCLUDE, identifier, &mut identifiers);
        identifiers
    }

    fn add_identifiers(&self, id: IncludeId, name: &str, identifiers: &mut [String]) {
        let identifier = crate::xxh3(name);
        for (index, &child) in self.nodes[id].children.iter().enumerate() {
            self.add_identifiers(child, &format!("{identifier}{index}"), identifiers);
        }
        identifiers[id] = identifier;
    }

    /// `IncludeTreeConditionAggregatorVisitor`: the conditions as they are and as they were
    /// before constants were substituted.
    pub fn conditions(&self) -> Vec<(String, Option<String>)> {
        let mut conditions: Vec<(String, Option<String>)> = Vec::new();
        for id in self.visited() {
            let include = &self.nodes[id];
            if let Some(condition) = &include.condition
                && !conditions
                    .iter()
                    .any(|(known, _)| loose_equal(known, condition))
            {
                conditions.push((condition.clone(), include.original_condition.clone()));
            }
        }
        conditions
    }

    /// The includes in the order visitors get them after their children.
    fn visited(&self) -> Vec<IncludeId> {
        fn collect(tree: &IncludeTree, id: IncludeId, visited: &mut Vec<IncludeId>) {
            for &child in &tree.nodes[id].children {
                collect(tree, child, visited);
                visited.push(child);
            }
        }
        let mut visited = Vec::new();
        collect(self, ROOT_INCLUDE, &mut visited);
        visited
    }

    /// `IncludeTreeSourceAggregatorVisitor`: the source of an include with everything it
    /// includes, or of the whole tree.
    pub fn source_with_includes(&self, start: Option<IncludeId>) -> String {
        let mut aggregator = SourceAggregator {
            start,
            start_depth: None,
            within: start.is_none(),
            source: String::new(),
        };
        aggregator.traverse(self, ROOT_INCLUDE, 0);
        aggregator.source
    }

    /// `IncludeTreeSyntaxScannerVisitor`: invalid lines, braces without counterpart and imports
    /// without files, by line.
    pub fn syntax_errors(&self) -> Vec<SyntaxError> {
        let mut errors = Vec::new();
        for id in self.visited() {
            if self.nodes[id].split {
                self.empty_imports(id, &mut errors);
            } else {
                self.broken_lines_and_braces(id, &mut errors);
            }
            // sorted after every include, as upstream: the sort is stable
            errors.sort_by_key(|error: &SyntaxError| error.line);
        }
        errors
    }

    fn broken_lines_and_braces(&self, id: IncludeId, errors: &mut Vec<SyntaxError>) {
        let Some(lines) = &self.nodes[id].lines else {
            return;
        };
        let mut braces = 0;
        for line in lines {
            match line.line {
                Line::Invalid => errors.push(SyntaxError::new("line.invalid", id, line)),
                Line::BlockOpen(_) => braces += 1,
                Line::BlockClose if braces == 0 => {
                    errors.push(SyntaxError::new("brace.excess", id, line));
                }
                Line::BlockClose => braces -= 1,
                _ => {}
            }
        }
        if let Some(last) = lines.last().filter(|_| braces > 0) {
            errors.push(SyntaxError::new("brace.missing", id, last));
        }
    }

    fn empty_imports(&self, id: IncludeId, errors: &mut Vec<SyntaxError>) {
        let include = &self.nodes[id];
        // conditions hold their own line only, the parent has those of their bodies
        let mut found: Vec<Option<(usize, usize)>> = Vec::new();
        let position =
            |line: &SourceLine| line.value_token().map(|token| (token.line, token.column));
        for &child in &include.children {
            let child = &self.nodes[child];
            found.extend(child.original_line.as_ref().map(position));
            if child.condition.is_some() {
                let imports = child.children.iter().map(|&import| &self.nodes[import]);
                found.extend(
                    imports.filter_map(|import| import.original_line.as_ref().map(position)),
                );
            }
        }
        for line in include.lines.iter().flatten() {
            if matches!(line.line, Line::Import(_)) && !found.contains(&position(line)) {
                errors.push(SyntaxError::new("import.empty", id, line));
            }
        }
    }

    fn add_child(&mut self, parent: IncludeId, child: IncludeId) {
        self.nodes[parent].children.push(child);
    }

    /// Runs `visitor.before()` on every node and `visitor.visit()` on every child once its
    /// subtree is done (`IncludeTreeTraverser`). With `respect_verdicts`, children of
    /// conditions that did not match are skipped (`ConditionVerdictAwareIncludeTreeTraverser`).
    pub fn traverse(
        &mut self,
        respect_verdicts: bool,
        visitor: &mut Visitors<'_>,
    ) -> Result<(), Error> {
        self.traverse_node(ROOT_INCLUDE, respect_verdicts, visitor)
    }

    fn traverse_node(
        &mut self,
        id: IncludeId,
        respect_verdicts: bool,
        visitor: &mut Visitors<'_>,
    ) -> Result<(), Error> {
        visitor.before(self, id)?;
        let node = &self.nodes[id];
        if respect_verdicts && node.condition.is_some() && !node.verdict {
            return Ok(());
        }
        for child in node.children.clone() {
            self.traverse_node(child, respect_verdicts, visitor)?;
            visitor.visit(self, child)?;
        }
        Ok(())
    }
}

struct SourceAggregator {
    start: Option<IncludeId>,
    start_depth: Option<usize>,
    within: bool,
    source: String,
}

impl SourceAggregator {
    fn traverse(&mut self, tree: &IncludeTree, id: IncludeId, depth: usize) {
        // Only the next include ends the start node: if it is the last child, the content of its
        // parents follows, as upstream.
        if self.start_depth.is_some_and(|start| depth <= start) {
            self.within = false;
        }
        if self.start == Some(id) {
            self.start_depth = Some(depth);
            self.within = true;
        }
        let include = &tree.nodes[id];
        if self.within {
            if include.condition.is_some()
                && let Some(lines) = &include.lines
            {
                self.source.push_str(&format!(
                    "\n#\n# Condition from '{}' Line {}\n#\n{}",
                    include.name,
                    include.condition_line,
                    tokenizer::source_of_lines(lines)
                ));
            }
            if let Some(line) = &include.original_line {
                self.source.push_str(&format!(
                    "\n#\n# Include from definition '{}'\n#\n",
                    trim(&tokenizer::source_of(&line.tokens))
                ));
            }
        }
        for &child in &include.children {
            self.traverse(tree, child, depth + 1);
            self.add_content(&tree.nodes[child]);
        }
    }

    fn add_content(&mut self, include: &Include) {
        if let Some(lines) = include.lines.as_ref().filter(|lines| !lines.is_empty())
            && self.within
            && !include.split
        {
            self.source.push_str(&format!(
                "\n#\n# Content from '{}'\n#\n{}",
                include.name,
                tokenizer::source_of_lines(lines)
            ));
        }
    }
}

/// An error of [`IncludeTree::syntax_errors()`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub kind: &'static str,
    pub include: IncludeId,
    /// Counted from 0.
    pub line: usize,
}

impl SyntaxError {
    fn new(kind: &'static str, include: IncludeId, line: &SourceLine) -> Self {
        let line = line.tokens.first().map_or(0, |token| token.line);
        Self {
            kind,
            include,
            line,
        }
    }
}

/// `in_array()` compares conditions like PHP's `==`.
fn loose_equal(a: &str, b: &str) -> bool {
    a == b || compare_regular(a, b).is_eq()
}

/// Decides a condition expression with the request's variables (`Resolver::evaluate()`).
pub type ConditionEvaluator<'a> = &'a mut dyn FnMut(&str) -> Result<bool, Error>;

/// The frontend's include tree visitors, applied in upstream order: constant substitution
/// in conditions, condition matching, AST building.
#[derive(Default)]
pub struct Visitors<'a> {
    /// `IncludeTreeSetupConditionConstantSubstitutionVisitor`.
    pub substitute_constants: Option<&'a IndexMap<String, String>>,
    /// `IncludeTreeConditionMatcherVisitor`: decides a condition expression.
    pub evaluate: Option<ConditionEvaluator<'a>>,
    /// `IncludeTreeConditionEnforcerVisitor`: the conditions that match.
    pub enabled_conditions: Option<&'a [String]>,
    pub verdicts: IndexMap<String, bool>,
    /// `IncludeTreeAstBuilderVisitor` with its flat constants.
    pub ast: Option<Ast>,
    pub ast_constants: HashMap<String, String>,
}

impl Visitors<'_> {
    fn before(&mut self, tree: &mut IncludeTree, id: IncludeId) -> Result<(), Error> {
        let include = &mut tree.nodes[id];
        if let Some(flat_constants) = self.substitute_constants {
            conditions::substitute_constants(include, flat_constants);
        }
        if let Some(evaluate) = self.evaluate.as_deref_mut() {
            conditions::match_condition(include, evaluate, &mut self.verdicts)?;
        }
        if let (Some(enabled), Some(condition)) = (self.enabled_conditions, &include.condition) {
            let is_enabled = enabled
                .iter()
                .any(|enabled| loose_equal(enabled, condition));
            include.verdict = is_enabled != (include.kind == IncludeKind::ConditionElse);
        }
        if let Some(ast) = &mut self.ast
            && include.kind == IncludeKind::SysTemplate
            && include.clear
        {
            *ast = Ast::default();
        }
        Ok(())
    }

    fn visit(&mut self, tree: &IncludeTree, id: IncludeId) -> Result<(), Error> {
        let include = &tree.nodes[id];
        if let Some(ast) = &mut self.ast
            && let Some(lines) = &include.lines
            && !include.split
        {
            ast.build_into(lines, &self.ast_constants)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeType {
    Constants,
    Setup,
    Tsconfig,
    Other,
}

impl TreeType {
    fn name(self) -> &'static str {
        match self {
            TreeType::Constants => "constants",
            TreeType::Setup => "setup",
            TreeType::Tsconfig => "tsconfig",
            TreeType::Other => "other",
        }
    }

    fn import_suffixes(self) -> &'static [&'static str] {
        match self {
            TreeType::Tsconfig => &["typoscript", "tsconfig"],
            _ => &["typoscript"],
        }
    }
}

/// `$GLOBALS['TYPO3_CONF_VARS']['FE']` keys the include tree reads.
#[derive(Debug, Clone, Default)]
pub struct FrontendConfiguration {
    pub default_typoscript_constants: String,
    pub default_typoscript_setup: String,
    /// `defaultTypoScript_constants.`: scoped additions like `defaultContentRendering`.
    pub default_typoscript_constants_scoped: IndexMap<String, String>,
    pub default_typoscript_setup_scoped: IndexMap<String, String>,
    pub content_rendering_templates: Vec<String>,
}

impl FrontendConfiguration {
    fn default_typoscript(&self, tree_type: TreeType) -> &str {
        match tree_type {
            TreeType::Constants => &self.default_typoscript_constants,
            _ => &self.default_typoscript_setup,
        }
    }

    fn scoped(&self, tree_type: TreeType, identifier: &str) -> Option<&str> {
        let scoped = match tree_type {
            TreeType::Constants => &self.default_typoscript_constants_scoped,
            TreeType::Setup => &self.default_typoscript_setup_scoped,
            _ => return None,
        };
        scoped.get(identifier).map(String::as_str)
    }
}

/// What the include tree reads from the running instance.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub environment: Environment,
    pub packages: PackageManager,
    pub file_name_validator: FileNameValidator,
    pub frontend: FrontendConfiguration,
}

/// `TreeFromLineStreamBuilder`.
struct LineStreamTreeBuilder<'a> {
    context: &'a Context,
    tree_type: TreeType,
    tokenize: Tokenize,
    enable_magic_includes: bool,
}

impl LineStreamTreeBuilder<'_> {
    fn build(&self, tree: &mut IncludeTree, start: IncludeId) -> Result<(), Error> {
        let given = tree.nodes[start].lines.take().unwrap_or_default();
        let mut parent = start;
        let mut node = start;
        let mut lines = Vec::new();
        let segment = |tree: &mut IncludeTree, of: IncludeId| {
            let (name, path) = (tree.nodes[of].name.clone(), tree.nodes[of].path.clone());
            tree.add(IncludeKind::Segment, name, path)
        };
        let mut child = segment(tree, node);

        for source in &given {
            let line = &source.line;
            if matches!(line, Line::Condition(_)) && tree.nodes[node].kind == IncludeKind::Condition
            {
                tree.nodes[node].split = true;
                if !lines.is_empty() {
                    tree.nodes[child].lines = Some(std::mem::take(&mut lines));
                    tree.add_child(node, child);
                }
                node = parent;
            }

            if let Line::Condition(expression) = line {
                tree.nodes[node].split = true;
                if !lines.is_empty() {
                    tree.nodes[child].lines = Some(std::mem::take(&mut lines));
                    tree.add_child(node, child);
                }
                let (name, path) = (tree.nodes[node].name.clone(), tree.nodes[node].path.clone());
                let condition = tree.add(IncludeKind::Condition, name, path);
                tree.nodes[condition].split = true;
                tree.nodes[condition].condition = Some(expression.clone());
                tree.nodes[condition].condition_line =
                    source.value_token().map_or(0, |token| token.line);
                tree.nodes[condition].lines = Some(vec![source.clone()]);
                tree.add_child(node, condition);
                parent = node;
                node = condition;
                child = segment(tree, node);
                continue;
            }

            let in_condition = matches!(
                tree.nodes[node].kind,
                IncludeKind::Condition | IncludeKind::ConditionElse
            );
            if *line == Line::ConditionStop {
                tree.nodes[node].split = true;
                if in_condition || !lines.is_empty() {
                    tree.nodes[child].lines = Some(std::mem::take(&mut lines));
                    tree.add_child(node, child);
                }
                if in_condition {
                    node = parent;
                }
                let stop = tree.add(
                    IncludeKind::ConditionStop,
                    tree.nodes[node].name.clone(),
                    String::new(),
                );
                tree.nodes[stop].lines = Some(vec![source.clone()]);
                tree.add_child(node, stop);
                child = segment(tree, node);
                lines.clear();
                continue;
            }

            if *line == Line::ConditionElse && tree.nodes[node].kind == IncludeKind::Condition {
                tree.nodes[node].split = true;
                if !lines.is_empty() {
                    tree.nodes[child].lines = Some(std::mem::take(&mut lines));
                    tree.add_child(node, child);
                }
                let condition = tree.nodes[node].condition.clone();
                let condition_line = tree.nodes[node].condition_line;
                node = parent;
                let (name, path) = (tree.nodes[node].name.clone(), tree.nodes[node].path.clone());
                let otherwise = tree.add(IncludeKind::ConditionElse, name, path);
                tree.nodes[otherwise].split = true;
                tree.nodes[otherwise].condition = condition;
                tree.nodes[otherwise].condition_line = condition_line;
                tree.nodes[otherwise].lines = Some(vec![source.clone()]);
                tree.add_child(node, otherwise);
                parent = node;
                node = otherwise;
                child = segment(tree, node);
                lines.clear();
                continue;
            }

            if let Line::Import(_) = line {
                tree.nodes[node].split = true;
                if !lines.is_empty() {
                    tree.nodes[child].lines = Some(std::mem::take(&mut lines));
                    tree.add_child(node, child);
                }
                child = segment(tree, node);
                for suffix in self.tree_type.import_suffixes() {
                    self.process_at_import(tree, suffix, node, source, false)?;
                }
                continue;
            }

            lines.push(source.clone());
        }

        if tree.nodes[node].split && !lines.is_empty() {
            tree.nodes[child].lines = Some(lines);
            tree.add_child(node, child);
        }
        tree.nodes[start].lines = Some(given);
        Ok(())
    }

    fn valid(&self, path: &str) -> bool {
        self.context.file_name_validator.is_valid(path)
    }

    fn process_at_import(
        &self,
        tree: &mut IncludeTree,
        suffix: &str,
        node: IncludeId,
        line: &SourceLine,
        try_relative: bool,
    ) -> Result<(), Error> {
        let Line::Import(import) = &line.line else {
            return Ok(());
        };
        let environment = &self.context.environment;
        let mut value = import.to_string();
        let mut name = import.to_string();
        if try_relative {
            let node_path = &tree.nodes[node].path;
            if node_path.is_empty() {
                return Ok(());
            }
            let parent_path = format!("{}/", dirname(node_path).trim_end_matches('/'));
            value = import.trim_start_matches(['.', '/']).to_string();
            name = format!("{}{value}", strip_last_name_segment(&tree.nodes[node].name));
            value = format!("{parent_path}{value}");
        }
        let absolute = get_file_abs_file_name(environment, &self.context.packages, &value);
        let absolute = absolute.trim_end_matches('/');
        if absolute.is_empty() {
            return Ok(());
        }
        let dotted_suffix = format!(".{suffix}");
        if absolute.ends_with(&dotted_suffix) && environment.is_file(absolute) {
            if self.valid(absolute) {
                self.add_import_file(tree, node, absolute, &value, &name, line)?;
                self.add_static_magic_from_globals(tree, node, &value)?;
            }
        } else if environment.is_dir(absolute) {
            for entry in environment.scandir(absolute) {
                let file = format!("{absolute}/{entry}");
                if !entry.ends_with(&dotted_suffix)
                    || environment.is_dir(&file)
                    || !self.valid(&file)
                {
                    continue;
                }
                let identifier = format!("{}/{entry}", value.trim_end_matches('/'));
                self.add_import_file(tree, node, &file, &identifier, &identifier, line)?;
                self.add_static_magic_from_globals(tree, node, &identifier)?;
            }
        } else if environment.is_file(&format!("{absolute}{dotted_suffix}")) {
            let file = format!("{absolute}{dotted_suffix}");
            if self.valid(&file) {
                let identifier = format!("{value}{dotted_suffix}");
                self.add_import_file(tree, node, &file, &identifier, &identifier, line)?;
                self.add_static_magic_from_globals(tree, node, &identifier)?;
            }
        } else if absolute.contains('*') {
            let directory = format!("{}/", dirname(absolute));
            let directory_exists = environment.is_dir(&directory);
            if !directory_exists && value.starts_with("./") && !try_relative {
                return self.process_at_import(tree, suffix, node, line, true);
            }
            if !directory_exists {
                return Ok(());
            }
            let mut pattern = basename(absolute).to_string();
            if pattern.matches('*').count() != 1 {
                return Ok(());
            }
            if pattern.ends_with(suffix) {
                pattern.truncate(pattern.len() - suffix.len());
                pattern.truncate(pattern.trim_end_matches('.').len());
            }
            pattern.push_str(&dotted_suffix);
            let (left, right) = pattern.split_once('*').expect("exactly one wildcard");
            for entry in environment.scandir(&directory) {
                let file = format!("{directory}{entry}");
                if entry == "."
                    || entry == ".."
                    || !entry.starts_with(left)
                    || !entry.ends_with(right)
                    || environment.is_dir(&file)
                    || !self.valid(&file)
                {
                    continue;
                }
                let identifier = format!("{}/{entry}", dirname(&value).trim_end_matches('/'));
                self.add_import_file(tree, node, &file, &identifier, &identifier, line)?;
                self.add_static_magic_from_globals(tree, node, &identifier)?;
            }
        } else if !try_relative {
            return self.process_at_import(tree, suffix, node, line, true);
        }
        Ok(())
    }

    fn add_import_file(
        &self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        absolute: &str,
        path: &str,
        name: &str,
        line: &SourceLine,
    ) -> Result<(), Error> {
        let content = self.context.environment.read(absolute).unwrap_or_default();
        let node = tree.add(IncludeKind::AtImport, name.to_string(), path.to_string());
        tree.nodes[node].lines = Some((self.tokenize)(&content)?);
        tree.nodes[node].original_line = Some(line.clone());
        self.build(tree, node)?;
        tree.add_child(parent, node);
        Ok(())
    }

    fn add_static_magic_from_globals(
        &self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        path: &str,
    ) -> Result<(), Error> {
        if !matches!(self.tree_type, TreeType::Constants | TreeType::Setup)
            || !path.starts_with("EXT:")
        {
            return Ok(());
        }
        let key_and_path = trim_explode_limit("/", &path[4..], true, 2);
        let key = key_and_path.first().map_or("", String::as_str);
        let key_without_underscores = key.replace('_', "");
        if empty(Some(&key_without_underscores)) || !self.context.packages.is_active(key) {
            return Ok(());
        }
        let segment = format!(
            "{}/",
            rtrim(&dirname(key_and_path.get(1).map_or("", String::as_str)))
        );
        let file_type = trim_explode_limit(".", basename(path), false, 2).swap_remove(0);
        if file_type != self.tree_type.name() || !self.enable_magic_includes {
            return Ok(());
        }
        let lookup = format!("{key_without_underscores}/{segment}");
        if !self
            .context
            .frontend
            .content_rendering_templates
            .contains(&lookup)
        {
            return Ok(());
        }
        let source = self
            .context
            .frontend
            .scoped(self.tree_type, "defaultContentRendering");
        if !empty(source) {
            let node = tree.add(
                IncludeKind::DefaultTypoScriptMagicKey,
                format!("TYPO3_CONF_VARS defaultContentRendering for {path}"),
                String::new(),
            );
            tree.nodes[node].lines = Some((self.tokenize)(source.unwrap_or_default())?);
            self.build(tree, node)?;
            tree.add_child(parent, node);
        }
        Ok(())
    }
}

/// The tree of `TsConfigTreeBuilder::getPagesTsConfigTree()` for the collected sources: name,
/// path of the file (empty for database fields) and content.
pub fn ts_config_tree(
    context: &Context,
    sources: &[(String, String, String)],
    tokenize: Tokenize,
) -> Result<IncludeTree, Error> {
    let lines = LineStreamTreeBuilder {
        context,
        tree_type: TreeType::Tsconfig,
        tokenize,
        enable_magic_includes: true,
    };
    let mut tree = IncludeTree::new();
    for (name, path, content) in sources {
        let node = tree.add(IncludeKind::TsConfig, name.clone(), path.clone());
        tree.nodes[node].lines = Some(tokenize(content)?);
        lines.build(&mut tree, node)?;
        tree.add_child(ROOT_INCLUDE, node);
    }
    Ok(tree)
}

/// `preg_replace('#([:/])[^:/]+$#', '$1', $name)`.
fn strip_last_name_segment(name: &str) -> &str {
    match name.rfind([':', '/']) {
        Some(index) if index + 1 < name.len() => &name[..=index],
        _ => name,
    }
}

/// A `sys_template` row; only the fields the include tree reads.
#[derive(Debug, Clone, Default)]
pub struct SysTemplateRow {
    pub uid: i64,
    pub pid: i64,
    pub title: String,
    pub root: bool,
    pub clear: i64,
    pub constants: Option<String>,
    pub config: Option<String>,
    pub include_static_file: String,
    pub based_on: String,
    pub include_static_after_based_on: bool,
    pub static_file_mode: i64,
}

/// A site set that ships TypoScript.
#[derive(Debug, Clone)]
pub struct SiteSet {
    pub name: String,
    /// Directory of the set's `constants.typoscript` / `setup.typoscript`.
    pub typoscript: Option<String>,
}

/// What the include tree needs from a `Site`.
#[derive(Debug, Clone, Default)]
pub struct SiteTypoScript {
    pub identifier: String,
    pub website_title: String,
    pub is_typoscript_root: bool,
    /// The site's sets with their dependencies, in loading order.
    pub sets: Vec<SiteSet>,
    /// `$site->getSettings()->getAllFlat()` with values converted to strings.
    pub settings: Vec<(String, String)>,
    /// `constants.typoscript` / `setup.typoscript` next to the site config.
    pub constants: Option<String>,
    pub setup: Option<String>,
}

/// `SysTemplateTreeBuilder`. `based_on` holds the enabled `sys_template` rows by uid.
pub struct SysTemplateTreeBuilder<'a> {
    pub context: &'a Context,
    pub based_on: &'a HashMap<i64, SysTemplateRow>,
}

struct SysTemplateBuild<'a> {
    context: &'a Context,
    based_on: &'a HashMap<i64, SysTemplateRow>,
    tree_type: TreeType,
    tokenize: Tokenize,
    enable_static_magic_includes: bool,
    included_uids: Vec<i64>,
}

impl SysTemplateTreeBuilder<'_> {
    pub fn build(
        &self,
        tree_type: TreeType,
        rows: &[SysTemplateRow],
        site: Option<&SiteTypoScript>,
    ) -> Result<IncludeTree, Error> {
        self.build_with(tokenize, tree_type, rows, site)
    }

    /// [`Self::build()`] with a given tokenizer.
    pub fn build_with(
        &self,
        tokenize: Tokenize,
        tree_type: TreeType,
        rows: &[SysTemplateRow],
        site: Option<&SiteTypoScript>,
    ) -> Result<IncludeTree, Error> {
        let mut build = SysTemplateBuild {
            context: self.context,
            based_on: self.based_on,
            tree_type,
            tokenize,
            enable_static_magic_includes: false,
            included_uids: Vec::new(),
        };
        build.tree(rows, site)
    }
}

impl SysTemplateBuild<'_> {
    fn lines(&self, enable_magic_includes: bool) -> LineStreamTreeBuilder<'_> {
        LineStreamTreeBuilder {
            context: self.context,
            tree_type: self.tree_type,
            tokenize: self.tokenize,
            enable_magic_includes,
        }
    }

    fn add_with_source(
        &self,
        tree: &mut IncludeTree,
        kind: IncludeKind,
        name: String,
        path: String,
        source: &str,
    ) -> Result<IncludeId, Error> {
        let node = tree.add(kind, name, path);
        tree.nodes[node].lines = Some((self.tokenize)(source)?);
        Ok(node)
    }

    fn tree(
        &mut self,
        rows: &[SysTemplateRow],
        site: Option<&SiteTypoScript>,
    ) -> Result<IncludeTree, Error> {
        let mut tree = IncludeTree::new();
        let site_is_root = site.is_some_and(|site| site.is_typoscript_root);
        if let Some(site) = site.filter(|site| site.is_typoscript_root) {
            self.enable_static_magic_includes = false;
            let node = self.site_template(&mut tree, site)?;
            tree.add_child(ROOT_INCLUDE, node);
        }
        if rows.is_empty() {
            return Ok(tree);
        }
        self.enable_static_magic_includes = true;
        let clear_bit = if self.tree_type == TreeType::Constants {
            1
        } else {
            2
        };
        let mut rows = rows.to_vec();
        if !site_is_root {
            rows[0].clear = clear_bit;
        }
        for row in &rows {
            let node = self.add_with_source(
                &mut tree,
                IncludeKind::SysTemplate,
                format!("[sys_template:{}] {}", row.uid, row.title),
                String::new(),
                self.row_source(row),
            )?;
            tree.nodes[node].pid = Some(row.pid);
            tree.nodes[node].root = row.root;
            tree.nodes[node].clear = row.clear & clear_bit != 0;
            self.record_include(&mut tree, node, row, site)?;
            self.lines(true).build(&mut tree, node)?;
            tree.add_child(ROOT_INCLUDE, node);
        }
        Ok(tree)
    }

    fn row_source<'r>(&self, row: &'r SysTemplateRow) -> &'r str {
        let source = if self.tree_type == TreeType::Constants {
            &row.constants
        } else {
            &row.config
        };
        source.as_deref().unwrap_or("")
    }

    fn site_template(
        &mut self,
        tree: &mut IncludeTree,
        site: &SiteTypoScript,
    ) -> Result<IncludeId, Error> {
        let node = tree.add(IncludeKind::SiteTemplate, String::new(), String::new());
        tree.nodes[node].root = true;
        tree.nodes[node].clear = true;
        self.scoped_statics_from_globals(tree, node, "siteSets")?;
        self.content_rendering_from_globals(tree, node, "TYPO3_CONF_VARS defaultContentRendering")?;
        if !site.sets.is_empty() {
            let sets = tree.add(
                IncludeKind::IncludeStaticFileFile,
                format!("site:{}:sets", site.identifier),
                format!("site:{}/", site.identifier),
            );
            for set in &site.sets {
                if let Some(typoscript) = &set.typoscript {
                    self.set_include(
                        tree,
                        sets,
                        &format!("{}/", typoscript.trim_end_matches('/')),
                        &format!("set:{}", set.name),
                    )?;
                }
            }
            tree.add_child(node, sets);
        }
        if self.tree_type == TreeType::Constants {
            self.site_constants(tree, node, Some(site))?;
        }
        let content = if self.tree_type == TreeType::Constants {
            &site.constants
        } else {
            &site.setup
        };
        if let Some(content) = content {
            tree.nodes[node].lines = Some((self.tokenize)(content)?);
            self.lines(false).build(tree, node)?;
        }
        tree.nodes[node].name = format!(
            "[site:{}{}] {}",
            site.identifier,
            if content.is_none() {
                String::new()
            } else {
                format!("/{}.typoscript", self.tree_type.name())
            },
            site.website_title
        );
        Ok(node)
    }

    fn set_include(
        &self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        path: &str,
        label: &str,
    ) -> Result<(), Error> {
        let environment = &self.context.environment;
        let path = get_file_abs_file_name(environment, &self.context.packages, path);
        let include_static_file = format!("{path}include_static_file.txt");
        if environment.file_exists(&include_static_file) {
            let node = tree.add(
                IncludeKind::IncludeStaticFileFile,
                format!("{label}:include_static_file.txt"),
                include_static_file.clone(),
            );
            tree.add_child(parent, node);
            let content = environment.read(&include_static_file).unwrap_or_default();
            for include in unique(trim_explode(",", &content, true)) {
                self.single_include_static_file(tree, node, include)?;
            }
        }
        let file = format!("{path}{}.typoscript", self.tree_type.name());
        if environment.file_exists(&file) {
            let content = environment.read(&file).unwrap_or_default();
            let node = self.add_with_source(
                tree,
                IncludeKind::File,
                format!("{label}:{}.typoscript", self.tree_type.name()),
                file,
                &content,
            )?;
            self.lines(false).build(tree, node)?;
            tree.add_child(parent, node);
        }
        Ok(())
    }

    fn record_include(
        &mut self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        row: &SysTemplateRow,
        site: Option<&SiteTypoScript>,
    ) -> Result<(), Error> {
        self.included_uids.push(row.uid);
        if self.tree_type == TreeType::Constants && row.clear & 1 != 0 {
            self.default_typoscript_from_globals(tree, parent)?;
            self.site_constants(tree, parent, site)?;
        }
        if self.tree_type == TreeType::Setup && row.clear & 2 != 0 {
            self.default_typoscript_from_globals(tree, parent)?;
        }
        if row.static_file_mode == 3 && row.root {
            self.extension_statics(tree, parent)?;
        }
        if !row.include_static_after_based_on {
            self.include_static_files(tree, parent, &row.include_static_file)?;
        }
        if !row.based_on.is_empty() {
            self.based_on_templates(tree, parent, &row.based_on, site)?;
        }
        if row.include_static_after_based_on {
            self.include_static_files(tree, parent, &row.include_static_file)?;
        }
        if row.static_file_mode == 1 || (row.static_file_mode == 0 && row.root) {
            self.extension_statics(tree, parent)?;
        }
        Ok(())
    }

    fn include_static_files(
        &self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        list: &str,
    ) -> Result<(), Error> {
        for include in trim_explode(",", list, true) {
            let node = tree.add(
                IncludeKind::IncludeStaticFileDatabase,
                include.to_string(),
                String::new(),
            );
            self.single_include_static_file(tree, node, include)?;
            tree.add_child(parent, node);
        }
        Ok(())
    }

    fn based_on_templates(
        &mut self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        list: &str,
        site: Option<&SiteTypoScript>,
    ) -> Result<(), Error> {
        let uids: Vec<i64> = int_explode(list)
            .into_iter()
            .filter(|uid| !self.included_uids.contains(uid))
            .collect();
        for uid in uids {
            let Some(row) = self.based_on.get(&uid) else {
                continue;
            };
            self.included_uids.push(row.uid);
            let node = self.add_with_source(
                tree,
                IncludeKind::SysTemplate,
                format!("[sys_template:{}] {}", row.uid, row.title),
                String::new(),
                self.row_source(row),
            )?;
            tree.nodes[node].pid = Some(row.pid);
            self.lines(true).build(tree, node)?;
            tree.nodes[node].root = row.root;
            tree.nodes[node].clear = row.clear
                & if self.tree_type == TreeType::Constants {
                    1
                } else {
                    2
                }
                != 0;
            tree.add_child(parent, node);
            self.record_include(tree, node, row, site)?;
        }
        Ok(())
    }

    fn single_include_static_file(
        &self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        include: &str,
    ) -> Result<(), Error> {
        let Some(without_ext) = include.strip_prefix("EXT:") else {
            return Err(Error::new(
                1651137904,
                "Single include_static_file does not start with \"EXT:\"",
            ));
        };
        let key_and_path = trim_explode_limit("/", without_ext, true, 2);
        let (Some(key), Some(path)) = (key_and_path.first(), key_and_path.get(1)) else {
            return Err(Error::new(
                1651138603,
                "Syntax of static includes is \"EXT:extension_key/Path\"",
            ));
        };
        if empty(Some(key)) || empty(Some(path)) {
            return Err(Error::new(
                1651138603,
                "Syntax of static includes is \"EXT:extension_key/Path\"",
            ));
        }
        let packages = &self.context.packages;
        let Some(package) = packages.get(key) else {
            return Ok(());
        };
        let environment = &self.context.environment;
        let segment = format!("{}/", rtrim(path));
        let directory = format!("{}{segment}", package.path);
        let include_static_file = format!("{directory}include_static_file.txt");
        if environment.file_exists(&include_static_file) {
            let node = tree.add(
                IncludeKind::IncludeStaticFileFile,
                format!("EXT:{key}/{segment}include_static_file.txt"),
                include.to_string(),
            );
            tree.add_child(parent, node);
            let content = environment.read(&include_static_file).unwrap_or_default();
            for nested in unique(trim_explode(",", &content, true)) {
                self.single_include_static_file(tree, node, nested)?;
            }
        }
        for extension in [".typoscript", ".ts", ".txt"] {
            let file = format!("{directory}{}{extension}", self.tree_type.name());
            if environment.file_exists(&file) {
                let content = environment.read(&file).unwrap_or_default();
                let name = format!("EXT:{key}/{segment}{}{extension}", self.tree_type.name());
                let node =
                    self.add_with_source(tree, IncludeKind::File, name.clone(), name, &content)?;
                self.lines(true).build(tree, node)?;
                tree.add_child(parent, node);
            }
        }
        if self.enable_static_magic_includes {
            self.static_magic_from_globals(
                tree,
                parent,
                &format!("{}/{segment}", key.replace('_', "")),
            )?;
        }
        Ok(())
    }

    fn extension_statics(&self, tree: &mut IncludeTree, parent: IncludeId) -> Result<(), Error> {
        let type_name = self.tree_type.name();
        for package in &self.context.packages.active {
            let file = format!("{}ext_typoscript_{type_name}.typoscript", package.path);
            if !self.context.environment.file_exists(&file) {
                continue;
            }
            let content = self.context.environment.read(&file).unwrap_or_default();
            self.static_magic_from_globals(tree, parent, &package.key.replace('_', ""))?;
            let name = format!("EXT:{}/ext_typoscript_{type_name}.typoscript", package.key);
            let node = self.add_with_source(
                tree,
                IncludeKind::ExtensionStatic,
                name.clone(),
                name,
                &content,
            )?;
            self.lines(true).build(tree, node)?;
            tree.add_child(parent, node);
        }
        Ok(())
    }

    fn default_typoscript_from_globals(
        &self,
        tree: &mut IncludeTree,
        parent: IncludeId,
    ) -> Result<(), Error> {
        let source = self.context.frontend.default_typoscript(self.tree_type);
        if !empty(Some(source)) {
            let node = self.add_with_source(
                tree,
                IncludeKind::DefaultTypoScript,
                format!(
                    "TYPO3_CONF_VARS['FE']['defaultTypoScript_{}']",
                    self.tree_type.name()
                ),
                String::new(),
                source,
            )?;
            self.lines(true).build(tree, node)?;
            tree.add_child(parent, node);
        }
        Ok(())
    }

    fn site_constants(
        &self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        site: Option<&SiteTypoScript>,
    ) -> Result<(), Error> {
        let Some(site) = site.filter(|site| !site.settings.is_empty()) else {
            return Ok(());
        };
        let source: String = site
            .settings
            .iter()
            .map(|(name, value)| format!("{name} = {value}\n"))
            .collect();
        let node = self.add_with_source(
            tree,
            IncludeKind::Site,
            format!("Site constants settings of site \"{}\"", site.identifier),
            String::new(),
            &source,
        )?;
        tree.add_child(parent, node);
        Ok(())
    }

    fn scoped_statics_from_globals(
        &self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        identifier: &str,
    ) -> Result<(), Error> {
        let source = self.context.frontend.scoped(self.tree_type, identifier);
        if !empty(source) {
            let node = self.add_with_source(
                tree,
                IncludeKind::DefaultTypoScriptMagicKey,
                format!(
                    "TYPO3_CONF_VARS globals_defaultTypoScript_{}.{identifier}",
                    self.tree_type.name()
                ),
                String::new(),
                source.unwrap_or_default(),
            )?;
            self.lines(true).build(tree, node)?;
            tree.add_child(parent, node);
        }
        Ok(())
    }

    fn content_rendering_from_globals(
        &self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        name: &str,
    ) -> Result<(), Error> {
        let source = self
            .context
            .frontend
            .scoped(self.tree_type, "defaultContentRendering");
        if !empty(source) {
            let node = self.add_with_source(
                tree,
                IncludeKind::DefaultTypoScriptMagicKey,
                name.to_string(),
                String::new(),
                source.unwrap_or_default(),
            )?;
            self.lines(true).build(tree, node)?;
            tree.add_child(parent, node);
        }
        Ok(())
    }

    fn static_magic_from_globals(
        &self,
        tree: &mut IncludeTree,
        parent: IncludeId,
        identifier: &str,
    ) -> Result<(), Error> {
        self.scoped_statics_from_globals(tree, parent, identifier)?;
        if self
            .context
            .frontend
            .content_rendering_templates
            .iter()
            .any(|template| template == identifier)
        {
            self.content_rendering_from_globals(
                tree,
                parent,
                &format!(
                    "TYPO3_CONF_VARS defaultContentRendering {} for {identifier}",
                    self.tree_type.name()
                ),
            )?;
        }
        Ok(())
    }
}

/// `array_unique()` keeping the first occurrence.
fn unique(items: Vec<&str>) -> Vec<&str> {
    let mut result: Vec<&str> = Vec::new();
    for item in items {
        if !result.contains(&item) {
            result.push(item);
        }
    }
    result
}

/// `GeneralUtility::intExplode(',', $list, true)`: only blank items are dropped, not zeros.
fn int_explode(list: &str) -> Vec<i64> {
    list.split(',')
        .filter(|item| !typo3_core::php::trim(item).is_empty())
        .map(|item| {
            parse_int_prefix(item.trim_start_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']))
        })
        .collect()
}

/// PHP `(int)` of a string: the leading integer, 0 if there is none.
fn parse_int_prefix(s: &str) -> i64 {
    let end = s
        .char_indices()
        .take_while(|&(i, c)| c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+')))
        .map(|(i, c)| i + c.len_utf8())
        .last()
        .unwrap_or(0);
    s[..end].parse().unwrap_or(0)
}

/// Condition handling shared by the frontend and TSconfig factories.
pub mod conditions {
    use super::*;

    /// `IncludeTreeSetupConditionConstantSubstitutionVisitor`: replaces `{$name}` in
    /// condition expressions with existing flat constants.
    pub fn substitute_constants(include: &mut Include, flat_constants: &IndexMap<String, String>) {
        let Some(expression) = &include.condition else {
            return;
        };
        let mut result = String::new();
        let mut rest = expression.as_str();
        let mut changed = false;
        while let Some(start) = rest.find("{$") {
            let after = &rest[start + 2..];
            // /{\$(.[^}]*)}/: at least one character, which may itself be "}".
            let Some(first) = after.chars().next() else {
                break;
            };
            let Some(close) = after[first.len_utf8()..].find('}') else {
                break;
            };
            let name_end = first.len_utf8() + close;
            let name = &after[..name_end];
            result.push_str(&rest[..start]);
            match flat_constants.get(name) {
                Some(value) => {
                    result.push_str(value);
                    changed = true;
                }
                None => result.push_str(&rest[start..start + 2 + name_end + 1]),
            }
            rest = &after[name_end + 1..];
        }
        if changed {
            result.push_str(rest);
            include.original_condition = include.condition.replace(result);
        }
    }

    /// `IncludeTreeConditionMatcherVisitor::visitBeforeChildren()`. `evaluate` decides an
    /// expression; the verdict is recorded per expression, negated for `[else]`.
    pub fn match_condition(
        include: &mut Include,
        evaluate: &mut dyn FnMut(&str) -> Result<bool, Error>,
        verdicts: &mut IndexMap<String, bool>,
    ) -> Result<(), Error> {
        let Some(expression) = include.condition.clone() else {
            return Ok(());
        };
        let negated = include.kind == IncludeKind::ConditionElse;
        let verdict = if has_constant(&expression) {
            negated
        } else {
            evaluate(&expression)? != negated
        };
        verdicts.insert(expression, verdict);
        include.verdict = verdict;
        Ok(())
    }

    fn has_constant(expression: &str) -> bool {
        expression.match_indices("{$").any(|(start, _)| {
            let after = &expression[start + 2..];
            after
                .chars()
                .next()
                .is_some_and(|first| after[first.len_utf8()..].contains('}'))
        })
    }
}
