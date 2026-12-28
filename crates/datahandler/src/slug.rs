//! `DataHandling\SlugHelper`: generates, sanitizes and makes slugs unique, with what it needs of
//! `Slug\SlugNormalizer`, `CharsetConverter::utf8_char_mapping()`, `\Normalizer` (NFC) and the
//! record state model of `DataHandling\Model` (`RecordStateFactory`, `RecordState`,
//! `EntityContext`, `EntityUidPointer`, `EntityPointerLink`).
//!
//! Post modifiers (`generatorOptions.postModifiers`) are user functions and end with
//! [`Error::Unsupported`], as do uniqueness checks of versioned tables and root line or
//! translation lookups in a workspace.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use typo3_database::{QueryBuilder, Restriction};
use typo3_php::pcre::{preg_quote, preg_replace};
use typo3_php::string::{mb_strtolower, str_replace, strip_tags, trim_with};
use typo3_php::{Array, Key, Value, Warnings};

use crate::Error;
use crate::context::Ctx;
use crate::php::{self, get};
use crate::records::version_state;
use crate::schema::Schema;

const RUNTIME: &str = "RuntimeException";
const INVALID_ARGUMENT: &str = "InvalidArgumentException";
const TYPE_ERROR: &str = "TypeError";
const UNDEFINED_SCHEMA: &str = "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException";

const DOKTYPE_SPACER: i64 = 199;
const DOKTYPE_SYSFOLDER: i64 = 254;

/// The fields of `BackendUtility::BEgetRootLine()` with the `nav_title` the slug helper adds.
const ROOT_LINE_FIELDS: [&str; 23] = [
    "uid",
    "pid",
    "title",
    "doktype",
    "slug",
    "tsconfig_includes",
    "TSconfig",
    "is_siteroot",
    "t3ver_oid",
    "t3ver_wsid",
    "t3ver_state",
    "t3ver_stage",
    "backend_layout",
    "backend_layout_next_level",
    "hidden",
    "starttime",
    "endtime",
    "fe_group",
    "nav_hide",
    "content_from_pid",
    "module",
    "extendToSubpages",
    "nav_title",
];

/// `EntityUidPointer`: a record of a table by its uid or `NEW…` id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityUidPointer {
    pub name: String,
    pub identifier: String,
}

impl EntityUidPointer {
    /// `isNode()`: whether the record is a page.
    pub fn is_node(&self) -> bool {
        self.name == "pages"
    }
}

/// `EntityPointerLink`: a pointer with the link to its ancestor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityPointerLink {
    pub subject: EntityUidPointer,
    pub ancestor: Option<Box<EntityPointerLink>>,
}

impl EntityPointerLink {
    /// `getHead()`: the outermost ancestor, the link itself if it has none.
    pub fn head(&self) -> &EntityPointerLink {
        let mut head = self;
        while let Some(ancestor) = &head.ancestor {
            head = ancestor;
        }
        head
    }
}

/// `EntityContext`: the workspace and language variant of a record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntityContext {
    pub workspace_id: i64,
    pub language_id: i64,
}

/// `RecordState`: a record with its variant, the page it is stored on (the node) and the links
/// to the records it is a translation or version of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordState {
    pub context: EntityContext,
    pub node: EntityUidPointer,
    pub subject: EntityUidPointer,
    pub language_link: Option<EntityPointerLink>,
    pub version_link: Option<EntityPointerLink>,
}

impl RecordState {
    /// `RecordStateFactory::forName($table)->fromArray($record, $pid, $uid)`; pid and uid default
    /// to those of the record. Where upstream throws, for a missing pid or uid (`LogicException`
    /// 1536407967) or a table without schema, the identifier is empty and the table is taken as
    /// not language aware.
    pub fn from_array(
        ctx: &Ctx<'_>,
        table: &str,
        record: &Array,
        pid: Option<i64>,
        uid: Option<&Value>,
    ) -> Self {
        let language = ctx.db.schema(table).and_then(|schema| schema.language());
        let aspect = |field: Option<&str>| get(record, field.unwrap_or("")).map_or(0, php::int);
        let workspace_id = aspect(Some("t3ver_wsid"));
        let version_parent = aspect(Some("t3ver_oid"));
        let language_id = aspect(language.as_ref().map(|l| l.language_field.as_str()));
        let language_parent = aspect(
            language
                .as_ref()
                .map(|l| l.translation_origin_pointer_field.as_str()),
        );
        let language_source = aspect(
            language
                .as_ref()
                .and_then(|l| l.translation_source_field.as_deref()),
        );

        let page_id = match pid {
            Some(pid) => pid.to_string(),
            None => non_null(get(record, "pid"))
                .map(php::string)
                .unwrap_or_default(),
        };
        let record_id = non_null(uid)
            .or_else(|| non_null(get(record, "uid")))
            .map(php::string)
            .unwrap_or_default();

        let link = |identifier: i64| EntityPointerLink {
            subject: EntityUidPointer {
                name: table.to_string(),
                identifier: identifier.to_string(),
            },
            ancestor: None,
        };
        let source_link = (language_source != 0).then(|| link(language_source));
        let parent_link = (language_parent != 0).then(|| link(language_parent));
        let language_link = match (source_link, parent_link) {
            (Some(source), Some(parent)) if source.subject != parent.subject => {
                Some(EntityPointerLink {
                    ancestor: Some(Box::new(parent)),
                    ..source
                })
            }
            (source, parent) => source.or(parent),
        };
        Self {
            context: EntityContext {
                workspace_id,
                language_id,
            },
            node: EntityUidPointer {
                name: "pages".to_string(),
                identifier: page_id,
            },
            subject: EntityUidPointer {
                name: table.to_string(),
                identifier: record_id,
            },
            language_link,
            version_link: (version_parent != 0).then(|| link(version_parent)),
        }
    }

    /// `isNew()`: the record has no integer uid yet.
    pub fn is_new(&self) -> bool {
        !php::is_integer_string(&self.subject.identifier)
    }

    /// `resolveNodeIdentifier()`: the page the record is stored on; for translated pages the
    /// uid of the outermost language parent.
    pub fn resolve_node_identifier(&self) -> &str {
        match self.translated_page_link() {
            Some(link) => &link.head().subject.identifier,
            None => &self.node.identifier,
        }
    }

    /// `resolveNodeAggregateIdentifier()`: for pages the page itself (its language parent or live
    /// version), for other records the page they are stored on.
    pub fn resolve_node_aggregate_identifier(&self) -> &str {
        if let Some(link) = self.translated_page_link() {
            return &link.head().subject.identifier;
        }
        if self.subject.is_node() {
            return match &self.version_link {
                Some(link) => &link.head().subject.identifier,
                None => &self.subject.identifier,
            };
        }
        &self.node.identifier
    }

    fn translated_page_link(&self) -> Option<&EntityPointerLink> {
        self.language_link
            .as_ref()
            .filter(|_| self.subject.is_node() && self.context.language_id > 0)
    }
}

fn non_null(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| !value.is_null())
}

/// `TcaSchemaFactory::get()`.
fn schema_of<'s>(ctx: &'s Ctx<'_>, table: &str) -> Result<&'s Rc<Schema>, Error> {
    ctx.db.schema(table).ok_or_else(|| {
        Error::exception(
            UNDEFINED_SCHEMA,
            1661540376,
            format!("No TCA schema exists for the name \"{table}\"."),
        )
    })
}

/// `SlugHelper` of a field of a table.
pub struct SlugHelper<'c, 'a> {
    ctx: &'c Ctx<'a>,
    table: String,
    field: String,
    configuration: Array,
    workspace: i64,
    workspace_enabled: bool,
    prepend_slash: bool,
}

impl<'c, 'a> SlugHelper<'c, 'a> {
    /// `new SlugHelper($table, $field, $config, $workspace)` with the TCA configuration of the
    /// field.
    pub fn new(ctx: &'c Ctx<'a>, table: &str, field: &str, config: &Array, workspace: i64) -> Self {
        let prepend_slash = if table == "pages" && field == "slug" {
            true
        } else {
            php::bool_at(config, "prependSlash")
        };
        Self {
            ctx,
            table: table.to_string(),
            field: field.to_string(),
            configuration: config.clone(),
            workspace,
            workspace_enabled: ctx
                .db
                .schema(table)
                .is_some_and(|schema| schema.is_workspace_aware()),
            prepend_slash,
        }
    }

    /// `sanitize()`: the slug cleaned up to be used as path of a URL.
    pub fn sanitize(&self, slug: &str) -> String {
        lossy(self.sanitize_bytes(slug.as_bytes()))
    }

    /// `extract()`: the slug without wrapping fallback characters and slashes.
    pub fn extract(&self, slug: &str) -> String {
        let mut characters = self.fallback_character();
        characters.push(b'/');
        lossy(trim_with(
            slug.as_bytes(),
            &characters,
            3,
            &mut Warnings(&mut Vec::new()),
        ))
    }

    /// `generate()`: a slug from the fields of the record, for a record without one.
    pub fn generate(&self, record: &Array, pid: i64) -> Result<String, Error> {
        self.generate_bytes(record, pid).map(lossy)
    }

    /// `buildSlugForUniqueInSite()`: the slug, with a suffix if another record of the site has it.
    pub fn build_slug_for_unique_in_site(
        &self,
        slug: &str,
        state: &RecordState,
    ) -> Result<String, Error> {
        self.build_slug(slug, state, |slug, state| {
            self.is_unique_in_site(slug, state)
        })
    }

    /// `buildSlugForUniqueInPid()`: the slug, with a suffix if another record of the page has it.
    pub fn build_slug_for_unique_in_pid(
        &self,
        slug: &str,
        state: &RecordState,
    ) -> Result<String, Error> {
        self.build_slug(slug, state, |slug, state| {
            self.is_unique_in_pid(slug, state)
        })
    }

    /// `buildSlugForUniqueInTable()`: the slug, with a suffix if another record of the table has
    /// it.
    pub fn build_slug_for_unique_in_table(
        &self,
        slug: &str,
        state: &RecordState,
    ) -> Result<String, Error> {
        self.build_slug(slug, state, |slug, state| {
            self.is_unique_in_table(slug, state)
        })
    }

    /// `isUniqueInPid()`: no other record on the same page has the slug.
    pub fn is_unique_in_pid(&self, slug: &str, state: &RecordState) -> Result<bool, Error> {
        self.ensure_live()?;
        let page_id = php::int(&Value::from(state.resolve_node_identifier()));
        let mut query = self.prepared_query()?;
        self.apply_slug_constraint(&mut query, slug);
        apply_page_id_constraint(&mut query, page_id)?;
        apply_record_constraint(&mut query, &state.subject.identifier);
        self.apply_language_constraint(&mut query, state.context.language_id)?;
        self.apply_workspace_constraint(&mut query, state);
        Ok(self.fetch_without_delete_placeholders(&query)?.is_empty())
    }

    /// `isUniqueInSite()`: no other record of the same site has the slug.
    pub fn is_unique_in_site(&self, slug: &str, state: &RecordState) -> Result<bool, Error> {
        self.ensure_live()?;
        let mut page_id = state.resolve_node_aggregate_identifier();
        if !php::is_integer_string(page_id) {
            page_id = state.node.identifier.as_str();
        }
        let page_id = php::int(&Value::from(page_id));

        let mut query = self.prepared_query()?;
        self.apply_slug_constraint(&mut query, slug);
        apply_record_constraint(&mut query, &state.subject.identifier);
        self.apply_language_constraint(&mut query, state.context.language_id)?;
        self.apply_workspace_constraint(&mut query, state);
        let records = self.fetch_without_delete_placeholders(&query)?;
        if records.is_empty() {
            return Ok(true);
        }

        let Some(site_of_current_record) = self.ctx.site_by_page_id(page_id)? else {
            return Ok(true);
        };
        for record in &records {
            let record_state = RecordState::from_array(self.ctx, &self.table, record, None, None);
            let page_of_existing_record = php::int(&Value::from(
                record_state.resolve_node_aggregate_identifier(),
            ));
            let Some(site_of_existing_record) =
                self.ctx.site_by_page_id(page_of_existing_record)?
            else {
                continue;
            };
            if site_of_existing_record.root_page_id == site_of_current_record.root_page_id {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `isUniqueInTable()`: no other record of the table has the slug.
    pub fn is_unique_in_table(&self, slug: &str, state: &RecordState) -> Result<bool, Error> {
        self.ensure_live()?;
        let mut query = self.prepared_query()?;
        self.apply_slug_constraint(&mut query, slug);
        apply_record_constraint(&mut query, &state.subject.identifier);
        self.apply_language_constraint(&mut query, state.context.language_id)?;
        self.apply_workspace_constraint(&mut query, state);
        Ok(self.fetch_without_delete_placeholders(&query)?.is_empty())
    }

    fn fallback_character(&self) -> Vec<u8> {
        non_null(get(&self.configuration, "fallbackCharacter"))
            .map_or_else(|| b"-".to_vec(), php::bytes)
    }

    fn sanitize_bytes(&self, slug: &[u8]) -> Vec<u8> {
        let mut value = normalize(slug, &self.fallback_character());
        if value.first() != Some(&b'/') && self.prepend_slash {
            value.insert(0, b'/');
        }
        value
    }

    fn generator_option(&self, name: &str) -> Option<&Value> {
        non_null(php::path(&self.configuration, &["generatorOptions", name]))
    }

    fn generate_bytes(&self, record: &Array, pid: i64) -> Result<Vec<u8>, Error> {
        if self.table == "pages" && (pid == 0 || !php::empty(get(record, "is_siteroot"))) {
            return Ok(b"/".to_vec());
        }
        let mut prefix = Vec::new();
        if self.table == "pages"
            && self
                .generator_option("prefixParentPageSlug")
                .is_some_and(Value::to_bool)
        {
            let language_field = schema_of(self.ctx, &self.table)?.language_field();
            let language_id =
                get(record, language_field.as_deref().unwrap_or("")).map_or(0, php::int);
            if let Some(parent) = self.resolve_parent_page_record(pid, language_id)? {
                let slug = match get(&parent, "slug") {
                    Some(slug) if slug.to_bool() => php::bytes(slug),
                    _ => self.generate_bytes(&parent, php::int_at(&parent, "pid"))?,
                };
                let slug = trim_with(&slug, b"/", 3, &mut Warnings(&mut Vec::new()));
                if !is_empty_string(&slug) {
                    prefix = slug;
                }
            }
        }

        let field_separator = self
            .generator_option("fieldSeparator")
            .map_or_else(|| b"/".to_vec(), php::bytes);
        let replacements = self.generator_option("replacements");
        let regex_replacements = self.generator_option("regexReplacements");
        let mut slug_parts: Vec<Vec<u8>> = Vec::new();
        if let Some(Value::Array(fields)) = self.generator_option("fields") {
            for field_name_parts in fields.values() {
                let field_names: Vec<Value> = match field_name_parts {
                    Value::String(_) => {
                        php::trim_explode(",", &php::string(field_name_parts), false)
                            .into_iter()
                            .map(Value::from)
                            .collect()
                    }
                    Value::Array(parts) => parts.values().cloned().collect(),
                    _ => continue,
                };
                for field_name in &field_names {
                    let Some(value) = record
                        .get(&offset_key(field_name)?)
                        .filter(|value| value.to_bool())
                    else {
                        continue;
                    };
                    let mut piece = php::bytes(value);
                    if let Some(Value::Array(regex_replacements)) = regex_replacements {
                        for (pattern, replacement) in regex_replacements.iter() {
                            let Key::String(pattern) = pattern else {
                                return Err(type_error(
                                    "preg_replace(): Argument #1 ($pattern) must be of type array|string, int given",
                                ));
                            };
                            let replacement = match replacement {
                                Value::String(replacement) => replacement,
                                Value::Array(_) => {
                                    return Err(type_error(
                                        "preg_replace(): Argument #1 ($pattern) must be of type array when argument #2 ($replacement) is an array, string given",
                                    ));
                                }
                                _ => {
                                    return Err(type_error(
                                        "preg_replace(): Argument #2 ($replacement) must be of type array|string",
                                    ));
                                }
                            };
                            if let Ok(replaced) = preg_replace(pattern, replacement, &piece, -1) {
                                piece = replaced;
                            }
                        }
                    }
                    match replacements {
                        None => {}
                        Some(Value::Array(replacements)) => {
                            let search: Vec<Vec<u8>> = replacements
                                .iter()
                                .map(|(key, _)| php::key_string(key).into_bytes())
                                .collect();
                            let replace: Vec<Vec<u8>> =
                                replacements.values().map(php::bytes).collect();
                            piece = str_replace(&search, &replace, &piece);
                        }
                        Some(_) => {
                            return Err(type_error(
                                "array_keys(): Argument #1 ($array) must be of type array",
                            ));
                        }
                    }
                    slug_parts.push(piece);
                    break;
                }
            }
        }

        let mut slug = self.sanitize_bytes(&slug_parts.join(field_separator.as_slice()));
        if slug.is_empty() || slug == b"/" {
            let json = typo3_php::format::json_encode(&Value::Array(record.clone()), 0)
                .unwrap_or_default();
            slug = format!("default-{}", php::md5(&json)).into_bytes();
        }
        if self.prepend_slash && slug.first() != Some(&b'/') {
            slug.insert(0, b'/');
        }
        if !is_empty_string(&prefix) {
            prefix.extend_from_slice(&slug);
            slug = prefix;
        }
        let slug = self.apply_post_modifiers(slug)?;
        Ok(self.sanitize_bytes(&slug))
    }

    /// `applyPostModifiers()` for a slug that is not generated from fields.
    pub fn modify(&self, slug: String) -> Result<String, Error> {
        self.apply_post_modifiers(slug.into_bytes()).map(lossy)
    }

    /// `applyPostModifiers()`: user functions are not supported.
    fn apply_post_modifiers(&self, slug: Vec<u8>) -> Result<Vec<u8>, Error> {
        match php::array_path(&self.configuration, &["generatorOptions", "postModifiers"]) {
            Some(modifiers) if !modifiers.is_empty() => Err(Error::unsupported(format!(
                "slug post modifiers (generatorOptions.postModifiers) of {}.{}",
                self.table, self.field
            ))),
            _ => Ok(slug),
        }
    }

    /// `buildSlug()`: appends a counter to the slug until it is unique; after 100 attempts an md5
    /// hash, which also replaces a unique 100th attempt.
    fn build_slug(
        &self,
        slug: &str,
        state: &RecordState,
        is_unique: impl Fn(&str, &RecordState) -> Result<bool, Error>,
    ) -> Result<String, Error> {
        let slug = self.sanitize(slug);
        let raw_value = self.extract(&slug);
        let mut new_value = slug;
        let mut counter = 0;
        while !is_unique(&new_value, state)? {
            counter += 1;
            if counter > 100 {
                break;
            }
            new_value = self.sanitize(&format!("{raw_value}-{counter}"));
        }
        if counter == 100 {
            let unique_id = self.ctx.unique_id("");
            new_value = self.sanitize(&format!("{raw_value}-{}", php::md5(unique_id.as_bytes())));
        }
        Ok(new_value)
    }

    /// Versions are overlaid with `BackendUtility::workspaceOL()` in a workspace, which the port
    /// does not do.
    fn ensure_live(&self) -> Result<(), Error> {
        if self.workspace != 0 && self.workspace_enabled {
            return Err(Error::unsupported(format!(
                "unique slugs of {} in workspace {}",
                self.table, self.workspace
            )));
        }
        Ok(())
    }

    /// `createPreparedQueryBuilder()`.
    fn prepared_query(&self) -> Result<QueryBuilder<'a>, Error> {
        let mut fields = vec!["uid".to_string(), "pid".to_string(), self.field.clone()];
        if self.workspace_enabled {
            fields.push("t3ver_state".to_string());
            fields.push("t3ver_oid".to_string());
        }
        if let Some(language) = schema_of(self.ctx, &self.table)?.language() {
            fields.push(language.language_field);
            fields.push(language.translation_origin_pointer_field);
        }
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        let mut query = self.ctx.db.query_deleted();
        query.select(&fields).from(&self.table, None);
        Ok(query)
    }

    /// `applyWorkspaceConstraint()`.
    fn apply_workspace_constraint(&self, query: &mut QueryBuilder<'_>, state: &RecordState) {
        if !self.workspace_enabled {
            return;
        }
        query.restrictions.add(Restriction::Workspace {
            workspace_id: self.workspace,
            include_all_versioned_records: false,
        });
        if let Some(version_link) = &state.version_link {
            let condition = query.expr().neq("uid", &version_link.subject.identifier);
            query.and_where(condition);
        }
    }

    /// `applyLanguageConstraint()`: records of the language or of all languages, any record for
    /// all languages (-1).
    fn apply_language_constraint(
        &self,
        query: &mut QueryBuilder<'_>,
        language_id: i64,
    ) -> Result<(), Error> {
        let Some(language) = schema_of(self.ctx, &self.table)?.language() else {
            return Ok(());
        };
        if language_id == -1 {
            return Ok(());
        }
        let language_parameter = query.create_named_parameter(language_id);
        let all_languages = query.create_named_parameter(-1);
        let expr = query.expr();
        let condition = expr.or(vec![
            expr.eq(&language.language_field, &language_parameter),
            expr.eq(&language.language_field, &all_languages),
        ]);
        query.and_where(condition);
        Ok(())
    }

    /// `applySlugConstraint()`.
    fn apply_slug_constraint(&self, query: &mut QueryBuilder<'_>, slug: &str) {
        let parameter = query.create_named_parameter(slug);
        let condition = query.expr().eq(&self.field, &parameter);
        query.and_where(condition);
    }

    /// The records of the query without `resolveVersionOverlays()`, which in the live workspace
    /// only drops delete placeholders.
    fn fetch_without_delete_placeholders(
        &self,
        query: &QueryBuilder<'_>,
    ) -> Result<Vec<Array>, Error> {
        let records = self.ctx.db.fetch_all(query)?;
        if !self.workspace_enabled {
            return Ok(records);
        }
        Ok(records
            .into_iter()
            .filter(|record| {
                php::int_at(record, "t3ver_state") != version_state::DELETE_PLACEHOLDER
            })
            .collect())
    }

    /// `resolveParentPageRecord()`: the first page of the root line of `$pid` that is no spacer
    /// or folder (or the last one), in the language of the record if translated.
    fn resolve_parent_page_record(
        &self,
        pid: i64,
        language_id: i64,
    ) -> Result<Option<Array>, Error> {
        let mut root_line = self.be_root_line(pid)?.into_iter();
        let mut parent_page_record = root_line.next();
        while root_line.len() > 0
            && parent_page_record.as_ref().is_some_and(|record| {
                matches!(
                    php::int_at(record, "doktype"),
                    DOKTYPE_SPACER | DOKTYPE_SYSFOLDER
                )
            })
        {
            parent_page_record = root_line.next();
        }
        if language_id > 0 {
            let Some(Value::Int(parent_uid)) = parent_page_record
                .as_ref()
                .and_then(|record| get(record, "uid"))
            else {
                return Err(type_error(
                    "LocalizationRepository::getPageTranslations(): Argument #1 ($pageUid) must be of type int",
                ));
            };
            let parent_uid = *parent_uid;
            // The fallback languages of the site language (`getFallbackLanguageIds()`) are not
            // part of the sites of the context, only the language itself is looked up.
            if let Some(translation) = self.page_translation(parent_uid, language_id)? {
                parent_page_record = Some(translation);
            }
        }
        Ok(parent_page_record)
    }

    /// `BackendUtility::BEgetRootLine($uid, '', true, ['nav_title'])`: the page and its ancestors
    /// up to the root (uid 0, all fields null) if the root line is complete. The runtime cache of
    /// upstream is not kept.
    fn be_root_line(&self, uid: i64) -> Result<Vec<Array>, Error> {
        if self.ctx.user.workspace != 0
            && self.ctx.db.workspaces_loaded
            && self
                .ctx
                .db
                .schema("pages")
                .is_some_and(|schema| schema.is_workspace_aware())
        {
            return Err(Error::unsupported(format!(
                "slug root line in workspace {}",
                self.ctx.user.workspace
            )));
        }
        let mut select = vec!["pid", "uid"];
        select.extend_from_slice(&ROOT_LINE_FIELDS[2..]);
        let mut rows = Vec::new();
        let mut current = uid;
        let mut loop_check = 100;
        while current != 0 && loop_check > 0 {
            loop_check -= 1;
            let mut query = self.ctx.db.query_deleted();
            let parameter = query.create_named_parameter(current);
            let condition = query.expr().eq("uid", &parameter);
            query
                .select(&select)
                .from("pages", None)
                .and_where(condition);
            let Some(row) = self.ctx.db.fetch_one(&query)? else {
                break;
            };
            current = php::int_at(&row, "pid");
            rows.push(row);
        }
        if current == 0 {
            let mut root: Array = ROOT_LINE_FIELDS
                .iter()
                .map(|field| (*field, Value::Null))
                .collect();
            root.insert("uid", Value::Int(0));
            rows.push(root);
        }
        Ok(rows)
    }

    /// `LocalizationRepository::getPageTranslations($pageUid, [$languageId], $workspace)`: the
    /// translation of the page into the language, as `RawRecord::toArray()`.
    fn page_translation(&self, page_uid: i64, language_id: i64) -> Result<Option<Array>, Error> {
        if page_uid == 0 {
            return Ok(None);
        }
        let Some(schema) = self.ctx.db.schema("pages") else {
            return Ok(None);
        };
        let Some(language) = schema.language() else {
            return Ok(None);
        };
        if self.workspace != 0 && self.ctx.db.workspaces_loaded && schema.is_workspace_aware() {
            return Err(Error::unsupported(format!(
                "page translations of the slug prefix in workspace {}",
                self.workspace
            )));
        }
        let mut query = self.ctx.db.query_deleted_workspace(self.workspace);
        let uid_parameter = query.create_named_parameter(page_uid);
        let languages = query.create_named_parameter_array([language_id]);
        let expr = query.expr();
        let parent_condition = expr.eq(&language.translation_origin_pointer_field, &uid_parameter);
        let language_condition = expr.in_list(&language.language_field, &languages);
        query
            .select(&["*"])
            .from("pages", None)
            .and_where(parent_condition)
            .and_where(language_condition);
        let mut translation = None;
        for row in self.ctx.db.fetch_all(&query)? {
            if php::int_at(&row, "t3ver_state") != version_state::DELETE_PLACEHOLDER {
                translation = Some(raw_record_array(schema, row)?);
            }
        }
        Ok(translation)
    }
}

/// `applyPageIdConstraint()`.
fn apply_page_id_constraint(query: &mut QueryBuilder<'_>, page_id: i64) -> Result<(), Error> {
    if page_id < 0 {
        return Err(Error::exception(
            RUNTIME,
            1534962573,
            format!("Page id must be positive \"{page_id}\""),
        ));
    }
    let parameter = query.create_named_parameter(page_id);
    let condition = query.expr().eq("pid", &parameter);
    query.and_where(condition);
    Ok(())
}

/// `applyRecordConstraint()` in the live workspace: excludes the record itself unless it is new.
fn apply_record_constraint(query: &mut QueryBuilder<'_>, record_id: &str) {
    if !php::is_integer_string(record_id) {
        return;
    }
    let parameter = query.create_named_parameter(php::int(&Value::from(record_id)));
    let condition = query.expr().neq("uid", &parameter);
    query.and_where(condition);
}

/// `RecordFactory::createRawRecord('pages', $row)->toArray()`.
fn raw_record_array(schema: &Schema, mut row: Array) -> Result<Array, Error> {
    if let Some(type_information) = schema.type_information()
        && !type_information.is_pointer_to_foreign_field_in_foreign_schema()
        && !php::isset(get(&row, &type_information.field_name))
    {
        return Err(Error::exception(
            INVALID_ARGUMENT,
            1715267513,
            format!(
                "Missing typeField \"{}\" in record of requested table \"{}\".",
                type_information.field_name, schema.name
            ),
        ));
    }
    if let Some(Value::Array(_)) = get(&row, "_computed") {
        row.remove(&Key::from("_computed"));
    } else {
        for key in [
            "_ORIG_uid",
            "_LOCALIZED_UID",
            "_REQUESTED_OVERLAY_LANGUAGE",
            "_TRANSLATION_SOURCE",
        ] {
            row.remove(&Key::from(key));
        }
    }
    let mut array = Array::new();
    array.insert("uid", Value::Int(php::int_at(&row, "uid")));
    array.insert("pid", Value::Int(php::int_at(&row, "pid")));
    for (key, value) in row.iter() {
        if array.get(key).is_none() {
            array.insert(key.clone(), value.clone());
        }
    }
    Ok(array)
}

/// The key of `$array[$value]` in `empty()`.
fn offset_key(value: &Value) -> Result<Key, Error> {
    Ok(match value {
        Value::Int(i) => Key::Int(*i),
        Value::String(bytes) => Key::from_bytes(bytes),
        Value::Bool(b) => Key::Int(i64::from(*b)),
        Value::Float(_) => Key::Int(php::int(value)),
        Value::Null => Key::from(""),
        Value::Array(_) | Value::Object(_) => {
            return Err(type_error(
                "Cannot access offset of type array in isset or empty",
            ));
        }
    })
}

/// `empty()` of a string.
fn is_empty_string(value: &[u8]) -> bool {
    value.is_empty() || value == b"0"
}

fn type_error(message: &str) -> Error {
    Error::exception(TYPE_ERROR, 0, message)
}

fn lossy(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}

/// `SlugNormalizer::normalize()`.
fn normalize(value: &[u8], fallback_character: &[u8]) -> Vec<u8> {
    let value = mb_strtolower(value);
    let value = strip_tags(&value, None);
    let value =
        preg_replace(br"/[ \t\x{00A0}\-+_]+/u", fallback_character, &value, -1).unwrap_or_default();
    let value = match std::str::from_utf8(&value) {
        Ok(text) => nfc::normalize(text).into_bytes(),
        Err(_) => value,
    };
    let value = utf8_char_mapping(&value);

    let quoted = preg_quote(fallback_character, Some(b'/'));
    let pattern = [br"/[^\p{L}\p{M}0-9\/".as_slice(), &quoted, b"]/u"].concat();
    let mut value = preg_replace(&pattern, b"", &value, -1).unwrap_or_default();
    if !fallback_character.is_empty() {
        let pattern = [b"/".as_slice(), &quoted, b"{2,}/"].concat();
        value = preg_replace(&pattern, fallback_character, &value, -1).unwrap_or_default();
    }

    let value = mb_strtolower(&value);
    let mut characters = fallback_character.to_vec();
    characters.push(b'/');
    let mut extracted = trim_with(&value, &characters, 3, &mut Warnings(&mut Vec::new()));
    if !extracted.is_empty() && value.last() == Some(&b'/') {
        extracted.push(b'/');
    }
    extracted
}

/// `CharsetConverter::utf8_char_mapping()`: characters to ASCII by the table of
/// `CharsetProvider`. Bytes of a sequence are counted by its first byte; stray continuation bytes
/// are dropped.
fn utf8_char_mapping(value: &[u8]) -> Vec<u8> {
    let mapping = char_mapping();
    let mut out = Vec::with_capacity(value.len());
    let mut i = 0;
    while i < value.len() {
        let c = value[i];
        let character: &[u8] = if c & 0x80 == 0 {
            &value[i..=i]
        } else if c & 0xC0 == 0xC0 {
            let length = c.leading_ones() as usize;
            let character = &value[i..(i + length).min(value.len())];
            i += length - 1;
            character
        } else {
            &[]
        };
        match mapping.get(character) {
            Some(replacement) => out.extend_from_slice(replacement),
            None => out.extend_from_slice(character),
        }
        i += 1;
    }
    out
}

/// The `utf-8` table of `CharsetProvider::RAW_DATA`, read from the upstream class.
fn char_mapping() -> &'static HashMap<Vec<u8>, Vec<u8>> {
    static MAPPING: OnceLock<HashMap<Vec<u8>, Vec<u8>>> = OnceLock::new();
    MAPPING.get_or_init(|| {
        let source = include_str!("../../../typo3/sysext/core/Classes/Charset/CharsetProvider.php");
        let start = source.find("'utf-8' => [").unwrap_or(source.len());
        let mut mapping = HashMap::new();
        for line in source[start..].lines().skip(1) {
            let line = line.trim().as_bytes();
            if line == b"]," {
                break;
            }
            let Some((key, rest)) = php_single_quoted(line) else {
                continue;
            };
            let Some((value, _)) = rest.strip_prefix(b" => ").and_then(php_single_quoted) else {
                continue;
            };
            mapping.insert(key, value);
        }
        mapping
    })
}

/// A PHP single-quoted string literal at the start of the input, and the input after it.
fn php_single_quoted(input: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let mut rest = input.strip_prefix(b"'")?;
    let mut value = Vec::new();
    loop {
        match rest {
            [b'\\', escaped @ (b'\'' | b'\\'), tail @ ..] => {
                value.push(*escaped);
                rest = tail;
            }
            [b'\'', tail @ ..] => return Some((value, tail)),
            [c, tail @ ..] => {
                value.push(*c);
                rest = tail;
            }
            [] => return None,
        }
    }
}

/// `\Normalizer::normalize($value)` (NFC) with the Unicode data of the ICU of the PHP images in
/// `slug/nfc.txt`; Hangul syllables are composed algorithmically.
mod nfc {
    use std::collections::HashMap;
    use std::sync::OnceLock;

    const S_BASE: u32 = 0xAC00;
    const L_BASE: u32 = 0x1100;
    const V_BASE: u32 = 0x1161;
    const T_BASE: u32 = 0x11A7;
    const L_COUNT: u32 = 19;
    const V_COUNT: u32 = 21;
    const T_COUNT: u32 = 28;
    const N_COUNT: u32 = V_COUNT * T_COUNT;
    const S_COUNT: u32 = L_COUNT * N_COUNT;

    struct Data {
        combining_class: HashMap<char, u8>,
        decomposition: HashMap<char, Vec<char>>,
        composition: HashMap<(char, char), char>,
    }

    fn data() -> &'static Data {
        static DATA: OnceLock<Data> = OnceLock::new();
        DATA.get_or_init(|| {
            let mut data = Data {
                combining_class: HashMap::new(),
                decomposition: HashMap::new(),
                composition: HashMap::new(),
            };
            let code_point = |hex: &str| u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
            for line in include_str!("slug/nfc.txt").lines() {
                if line.starts_with('#') {
                    continue;
                }
                let columns: Vec<&str> = line.split(';').collect();
                let [character, class, decomposition, exclusion] = columns[..] else {
                    continue;
                };
                let Some(character) = code_point(character) else {
                    continue;
                };
                let class: u8 = class.parse().unwrap_or(0);
                if class != 0 {
                    data.combining_class.insert(character, class);
                }
                let decomposition: Vec<char> =
                    decomposition.split(' ').filter_map(code_point).collect();
                if let [first, second] = decomposition[..]
                    && exclusion != "x"
                {
                    data.composition.insert((first, second), character);
                }
                if !decomposition.is_empty() {
                    data.decomposition.insert(character, decomposition);
                }
            }
            data
        })
    }

    fn class(data: &Data, character: char) -> u8 {
        data.combining_class.get(&character).copied().unwrap_or(0)
    }

    fn decompose(data: &Data, character: char, out: &mut Vec<char>) {
        let code = u32::from(character);
        if (S_BASE..S_BASE + S_COUNT).contains(&code) {
            let index = code - S_BASE;
            out.push(jamo(L_BASE + index / N_COUNT));
            out.push(jamo(V_BASE + index % N_COUNT / T_COUNT));
            if !index.is_multiple_of(T_COUNT) {
                out.push(jamo(T_BASE + index % T_COUNT));
            }
            return;
        }
        match data.decomposition.get(&character) {
            Some(parts) => {
                for &part in parts {
                    decompose(data, part, out);
                }
            }
            None => out.push(character),
        }
    }

    fn jamo(code: u32) -> char {
        char::from_u32(code).unwrap_or_default()
    }

    fn compose(data: &Data, first: char, second: char) -> Option<char> {
        let (a, b) = (u32::from(first), u32::from(second));
        if (L_BASE..L_BASE + L_COUNT).contains(&a) && (V_BASE..V_BASE + V_COUNT).contains(&b) {
            return char::from_u32(S_BASE + ((a - L_BASE) * V_COUNT + (b - V_BASE)) * T_COUNT);
        }
        if (S_BASE..S_BASE + S_COUNT).contains(&a)
            && (a - S_BASE).is_multiple_of(T_COUNT)
            && (T_BASE + 1..T_BASE + T_COUNT).contains(&b)
        {
            return char::from_u32(a + b - T_BASE);
        }
        data.composition.get(&(first, second)).copied()
    }

    /// The canonical composition of the canonical decomposition, with the combining marks in
    /// canonical order.
    pub(super) fn normalize(value: &str) -> String {
        if value.is_ascii() {
            return value.to_string();
        }
        let data = data();
        let mut characters = Vec::with_capacity(value.len());
        for character in value.chars() {
            decompose(data, character, &mut characters);
        }
        let mut start = 0;
        while start < characters.len() {
            if class(data, characters[start]) == 0 {
                start += 1;
                continue;
            }
            let mut end = start;
            while end < characters.len() && class(data, characters[end]) != 0 {
                end += 1;
            }
            characters[start..end].sort_by_key(|&character| class(data, character));
            start = end;
        }

        let mut out: Vec<char> = Vec::with_capacity(characters.len());
        let mut starter: Option<usize> = None;
        let mut last_class = 0;
        for character in characters {
            let character_class = class(data, character);
            if let Some(position) = starter
                && (position + 1 == out.len() || last_class < character_class)
                && let Some(composite) = compose(data, out[position], character)
            {
                out[position] = composite;
                continue;
            }
            if character_class == 0 {
                starter = Some(out.len());
            }
            last_class = character_class;
            out.push(character);
        }
        out.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{
        Environment, NoFiles, NoLabels, PageTsConfigProvider, Site, SiteLanguage,
    };
    use crate::records::Db;

    struct NoTsConfig;

    impl PageTsConfigProvider for NoTsConfig {
        fn page_ts_config(&self, _page_id: i64, _db: &Db<'_>) -> Result<Array, Error> {
            Ok(Array::new())
        }
    }

    const TCA: &str = r#"{
        "pages": {
            "ctrl": {
                "delete": "deleted",
                "type": "doktype",
                "languageField": "sys_language_uid",
                "transOrigPointerField": "l10n_parent",
                "translationSource": "l10n_source",
                "versioningWS": true
            },
            "columns": {
                "l10n_source": {"config": {"type": "passthrough"}}
            }
        },
        "tx_testdatahandler_slug": {
            "ctrl": {
                "delete": "deleted",
                "languageField": "sys_language_uid",
                "transOrigPointerField": "l10n_parent"
            },
            "columns": {}
        }
    }"#;

    const SCHEMA: &str = "
        CREATE TABLE pages (
            uid INTEGER PRIMARY KEY, pid INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0,
            sys_language_uid INTEGER NOT NULL DEFAULT 0, l10n_parent INTEGER NOT NULL DEFAULT 0,
            l10n_source INTEGER NOT NULL DEFAULT 0, t3ver_oid INTEGER NOT NULL DEFAULT 0,
            t3ver_wsid INTEGER NOT NULL DEFAULT 0, t3ver_state INTEGER NOT NULL DEFAULT 0,
            t3ver_stage INTEGER NOT NULL DEFAULT 0, title TEXT NOT NULL DEFAULT '',
            nav_title TEXT NOT NULL DEFAULT '', slug TEXT, doktype INTEGER NOT NULL DEFAULT 1,
            is_siteroot INTEGER NOT NULL DEFAULT 0, tsconfig_includes TEXT, TSconfig TEXT,
            backend_layout TEXT NOT NULL DEFAULT '', backend_layout_next_level TEXT NOT NULL DEFAULT '',
            hidden INTEGER NOT NULL DEFAULT 0, starttime INTEGER NOT NULL DEFAULT 0,
            endtime INTEGER NOT NULL DEFAULT 0, fe_group TEXT NOT NULL DEFAULT '',
            nav_hide INTEGER NOT NULL DEFAULT 0, content_from_pid INTEGER NOT NULL DEFAULT 0,
            module TEXT NOT NULL DEFAULT '', extendToSubpages INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE tx_testdatahandler_slug (
            uid INTEGER PRIMARY KEY, pid INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0,
            sys_language_uid INTEGER NOT NULL DEFAULT 0, l10n_parent INTEGER NOT NULL DEFAULT 0,
            title TEXT NOT NULL DEFAULT '', slug TEXT
        );
    ";

    fn site(root_page_id: i64, language_ids: &[i64]) -> Site {
        Site {
            identifier: format!("site-{root_page_id}"),
            root_page_id,
            languages: language_ids
                .iter()
                .map(|&language_id| SiteLanguage {
                    language_id,
                    title: String::new(),
                    enabled: true,
                })
                .collect(),
        }
    }

    fn with_ctx(data: &str, sites: Vec<Site>, test: impl FnOnce(&Ctx<'_>)) {
        let connection = typo3_database::Connection::open_in_memory().unwrap();
        connection.execute_batch(SCHEMA).unwrap();
        connection.execute_batch(data).unwrap();
        let tca = typo3_core::Tca::from_json(TCA).unwrap();
        let env = Environment {
            connection: &connection,
            tca: &tca,
            exec_time: 0,
            workspaces_loaded: true,
            page_ts_config: &NoTsConfig,
            labels: &NoLabels,
            files: &NoFiles,
            items_processor: &crate::NoItemsProcessors,
            content_restrictions: &crate::NoContentRestrictions,
            richtext: &crate::NoRichtextProcessor,
            password_hashing: Array::new(),
            password_policies: Array::new(),
            system_maintainers: Vec::new(),
            sites: sites.into(),
            default_permissions: Array::new(),
            timezone: "UTC".to_string(),
            page_caches: None,
            security: None,
            hooks: None,
            hook_host: None,
            events: Default::default(),
        };
        let user = typo3_authentication::BackendUser::from_state(
            Array::new(),
            Default::default(),
            Vec::new(),
            0,
            0,
            Array::new(),
            Array::new(),
        );
        test(&Ctx::new(&env, &user));
    }

    fn array(json: &str) -> Array {
        match php::json_decode(json) {
            Some(Value::Array(array)) => array,
            _ => Array::new(),
        }
    }

    fn fields_option(fields: &str) -> Array {
        array(&format!(
            r#"{{"generatorOptions": {{"fields": {fields}}}}}"#
        ))
    }

    /// `sanitizeDataProvider` and `sanitizeForPagesDataProvider` of the unit test (the pages
    /// expectations are those of the other tables with a leading slash), `SlugNormalizerTest`
    /// has the same cases.
    const SANITIZE_CASES: &[(&str, &str, &str, &str)] = &[
        ("empty string", "{}", "", ""),
        ("existing base", "{}", "/", ""),
        ("invalid base", "{}", "//", ""),
        ("invalid slug", "{}", "/slug//", "slug/"),
        ("lowercase characters", "{}", "1AZÄ", "1azae"),
        ("strig tags", "{}", "<foo>bar</foo>", "bar"),
        ("replace special chars to -", "{}", "1 2-3+4_5", "1-2-3-4-5"),
        (
            "empty fallback character",
            r#"{"fallbackCharacter": ""}"#,
            "1_2",
            "12",
        ),
        (
            "different fallback character",
            r#"{"fallbackCharacter": "_"}"#,
            "1-2",
            "1_2",
        ),
        ("convert umlauts", "{}", "ä ß Ö", "ae-ss-oe"),
        ("keep slashes", "{}", "1/2", "1/2"),
        ("keep pending slash", "{}", "/1/2", "1/2"),
        ("do not remove trailing slash", "{}", "1/2/", "1/2/"),
        (
            "keep pending slash and remove fallback",
            "{}",
            "/-1/2",
            "1/2",
        ),
        (
            "do not remove trailing slash, but remove fallback",
            "{}",
            "1/2-/",
            "1/2/",
        ),
        (
            "reduce multiple fallback chars to one",
            "{}",
            "1---2",
            "1-2",
        ),
        (
            "various special chars",
            "{}",
            "special-chars-«-∑-€-®-†-Ω-¨-ø-π-å-‚-∂-ƒ-©-ª-º-∆-@-¥-≈-ç-√-∫-~-µ-∞-…-–",
            "special-chars-eur-r-o-oe-p-aa-f-c-a-o-yen-c-u",
        ),
        (
            "ensure colon and other http related parts are disallowed",
            "{}",
            "https://example.com:80/my/page/slug/",
            "https//examplecom80/my/page/slug/",
        ),
        (
            "non-ASCII characters are kept",
            "{}",
            "bla-arg应---用-ascii",
            "bla-arg应-用-ascii",
        ),
        (
            "non-normalized characters",
            "{}",
            "fru\u{308}hneuzeitlichen",
            "fruehneuzeitlichen",
        ),
    ];

    #[test]
    fn sanitize_converts_string() {
        with_ctx("", Vec::new(), |ctx| {
            for (name, configuration, input, expected) in SANITIZE_CASES {
                let subject =
                    SlugHelper::new(ctx, "dummyTable", "dummyField", &array(configuration), 0);
                assert_eq!(subject.sanitize(input), *expected, "{name}");
            }
        });
    }

    #[test]
    fn sanitize_converts_string_for_pages() {
        let only_pages = [
            ("chinese", "应用", "/应用"),
            ("hindi", "कंपनी", "/कंपनी"),
            ("hindi with plain accent character", "कंपनी^", "/कंपनी"),
            ("hindi with combined accent character", "कंपनीâ", "/कंपनीa"),
            ("japanese numbers (sino-japanese)", "さん", "/さん"),
            ("japanese numbers (kanji)", "三つ", "/三つ"),
            ("persian numbers", "۴", "/4"),
        ];
        with_ctx("", Vec::new(), |ctx| {
            for (name, configuration, input, expected) in SANITIZE_CASES {
                if *name == "non-ASCII characters are kept" || *name == "non-normalized characters"
                {
                    continue;
                }
                let subject = SlugHelper::new(ctx, "pages", "slug", &array(configuration), 0);
                assert_eq!(subject.sanitize(input), format!("/{expected}"), "{name}");
            }
            for (name, input, expected) in only_pages {
                let subject = SlugHelper::new(ctx, "pages", "slug", &Array::new(), 0);
                assert_eq!(subject.sanitize(input), expected, "{name}");
            }
        });
    }

    #[test]
    fn generate_never_delivers_empty_slug() {
        let cases = [
            ("simple title", "Products", "products"),
            ("title with spaces", "Product Cow", "product-cow"),
            (
                "title with invalid characters",
                "Products - Cows",
                "products-cows",
            ),
            (
                "title with only invalid characters",
                "!!!",
                "default-51cf35392ca400f2fce656a936831917",
            ),
        ];
        with_ctx("", Vec::new(), |ctx| {
            for (table, field, prefix) in [("dummyTable", "dummyField", ""), ("pages", "slug", "/")]
            {
                let subject = SlugHelper::new(ctx, table, field, &fields_option(r#"["title"]"#), 0);
                for (name, input, expected) in cases {
                    let record = array(&format!(r#"{{"title": "{input}", "uid": 13}}"#));
                    assert_eq!(
                        subject.generate(&record, 13).unwrap(),
                        format!("{prefix}{expected}"),
                        "{table}: {name}"
                    );
                }
            }
        });
    }

    /// `generatePrependsSlugsForPagesDataProvider`: the parent page 13 has no slug, its parent
    /// page 10 does not exist.
    #[test]
    fn generate_prepends_slugs_for_pages() {
        let cases = [
            ("simple title", "Products", "/parent-page/products", "{}"),
            (
                "title with spaces",
                "Product Cow",
                "/parent-page/product-cow",
                "{}",
            ),
            (
                "title with slash",
                "Product/Cow",
                "/parent-page/product/cow",
                "{}",
            ),
            (
                "title with slash and replace",
                "Product/Cow",
                "/parent-page/productcow",
                r#"{"replacements": {"/": ""}}"#,
            ),
            (
                "title with slash and replace #2",
                "Some Job in city1/city2 (m/w)",
                "/parent-page/some-job-in-city1-city2",
                r#"{"replacements": {"(m/w)": "", "/": "-"}}"#,
            ),
            (
                "title with slash and regex replace",
                "Some Job in city1/city2 (m/w)",
                "/parent-page/some-job-in-city1-city2",
                r#"{"replacements": {"/": "-"}, "regexReplacements": {"/\\(.*\\)/": ""}}"#,
            ),
            (
                "title with slash and regex replace using delim @",
                "Some Job in city1/city2 (m/w)",
                "/parent-page/some-job-in-city1-city2",
                r#"{"regexReplacements": {"@\\(.*\\)@": "", "@/@": "-"}}"#,
            ),
            (
                "title with case insensitive regex replace",
                "Product Cow",
                "/parent-page/product-pig",
                r#"{"regexReplacements": {"/cow/i": "pig"}}"#,
            ),
            (
                "regexp replaces multiple occurrences",
                "Product Cow Tool - Cow specific tool products",
                "/parent-page/product-pig-tool-pig-specific-tool-products",
                r#"{"regexReplacements": {"/cow/i": "pig"}}"#,
            ),
            (
                "invalid regexp pattern ignores the replacement but does not emit errors",
                "Product Cow",
                "/parent-page/product-cow",
                r#"{"regexReplacements": {"cow/i": "pig"}}"#,
            ),
            (
                "early invalid regexp pattern still executes subsequent regexp replacements",
                "Product Cow - Enhances Persons capabilities",
                "/parent-page/product-cow-enhances-animals-capabilities",
                r#"{"regexReplacements": {"cow/i": "pig", "/persons/i": "animals"}}"#,
            ),
            (
                "title with invalid characters",
                "Products - Cows",
                "/parent-page/products-cows",
                "{}",
            ),
            (
                "title with only invalid characters",
                "!!!",
                "/parent-page/default-51cf35392ca400f2fce656a936831917",
                "{}",
            ),
        ];
        let data = "INSERT INTO pages (uid, pid, title, slug) VALUES (13, 10, 'Parent Page', '');";
        with_ctx(data, Vec::new(), |ctx| {
            for (name, input, expected, options) in cases {
                let mut generator_options = array(options);
                generator_options.insert("fields", array(r#"["title"]"#));
                generator_options.insert("prefixParentPageSlug", true);
                let mut configuration = Array::new();
                configuration.insert("generatorOptions", generator_options);
                let subject = SlugHelper::new(ctx, "pages", "slug", &configuration, 0);
                let mut record = Array::new();
                record.insert("title", input);
                record.insert("uid", 13);
                assert_eq!(subject.generate(&record, 13).unwrap(), expected, "{name}");
            }
        });
    }

    #[test]
    fn generate_slug_with_nav_title_and_fallback_for_pages() {
        let cases = [
            (
                "title and empty nav_title",
                ["Products", "", "", ""],
                "/products",
                r#"[["nav_title", "title"]]"#,
            ),
            (
                "title and nav_title",
                ["Products", "Best products", "", ""],
                "/best-products",
                r#"[["nav_title", "title"]]"#,
            ),
            (
                "title and nav_title and subtitle",
                ["Products", "Best products", "Product subtitle", ""],
                "/product-subtitle",
                r#"[["subtitle", "nav_title", "title"]]"#,
            ),
            (
                "definition with a non existing field (misconfiguration)",
                ["Products", "", "", ""],
                "/products",
                r#"[["custom_field", "title"]]"#,
            ),
            (
                "empty fields deliver default slug",
                ["", "", "", ""],
                "/default-b4dac929c2d313b7ff79fc5edeedd207",
                r#"[["nav_title", "title"]]"#,
            ),
            (
                "fallback combined with a second field",
                ["Products", "Best products", "Product subtitle", ""],
                "/best-products/product-subtitle",
                r#"[["nav_title", "title"], "subtitle"]"#,
            ),
            (
                "empty config array deliver default slug",
                ["Products", "Best products", "Product subtitle", ""],
                "/default-e13d142b36dcca110f2c3b57ee7a2dd3",
                "[[]]",
            ),
            (
                "empty config deliver default slug",
                ["Products", "Best products", "Product subtitle", ""],
                "/default-e13d142b36dcca110f2c3b57ee7a2dd3",
                "[]",
            ),
            (
                "combine two fallbacks",
                [
                    "Products",
                    "Best products",
                    "Product subtitle",
                    "SEO product title",
                ],
                "/seo-product-title/best-products",
                r#"[["seo_title", "title"], ["nav_title", "subtitle"]]"#,
            ),
        ];
        with_ctx("", Vec::new(), |ctx| {
            for (name, [title, nav_title, subtitle, seo_title], expected, fields) in cases {
                let subject = SlugHelper::new(ctx, "pages", "slug", &fields_option(fields), 0);
                let mut record = Array::new();
                record.insert("title", title);
                record.insert("nav_title", nav_title);
                record.insert("subtitle", subtitle);
                record.insert("seo_title", seo_title);
                record.insert("uid", 13);
                assert_eq!(subject.generate(&record, 13).unwrap(), expected, "{name}");
            }
        });
    }

    #[test]
    fn generate_slug_with_hook_modifiers_is_unsupported() {
        with_ctx("", Vec::new(), |ctx| {
            let configuration = array(
                r#"{"fallbackCharacter": "-", "generatorOptions": {"fields": ["title"], "postModifiers": ["Vendor\\Hook->modify"]}}"#,
            );
            let subject = SlugHelper::new(ctx, "pages", "slug", &configuration, 0);
            let record = array(r#"{"title": "Products", "uid": 23}"#);
            assert!(matches!(
                subject.generate(&record, 13),
                Err(Error::Unsupported(_))
            ));
        });
    }

    #[test]
    fn generate_slug_with_pid_0() {
        with_ctx("", Vec::new(), |ctx| {
            for (table, expected) in [("pages", "/"), ("dummyTable", "products")] {
                let subject =
                    SlugHelper::new(ctx, table, "title", &fields_option(r#"["title"]"#), 0);
                let record = array(r#"{"title": "Products", "uid": 13}"#);
                assert_eq!(subject.generate(&record, 0).unwrap(), expected, "{table}");
            }
        });
    }

    #[test]
    fn generate_prepends_slugs_for_non_pages() {
        with_ctx("", Vec::new(), |ctx| {
            let configuration = array(
                r#"{"generatorOptions": {"fields": ["title"], "prefixParentPageSlug": true}}"#,
            );
            let subject = SlugHelper::new(ctx, "another_table", "slug", &configuration, 0);
            let record = array(r#"{"title": "Product Name", "uid": 13}"#);
            assert_eq!(subject.generate(&record, 13).unwrap(), "product-name");
        });
    }

    const LANGUAGE_PAGES: &str = "
        INSERT INTO pages (uid, pid, sys_language_uid, l10n_parent, l10n_source, title, slug) VALUES
            (1, 0, 0, 0, 0, 'Root', '/'),
            (13, 1, 0, 0, 0, 'Default parent', '/default-parent'),
            (14, 1, 2, 13, 13, 'German parent', '/german-parent'),
            (15, 13, 0, 0, 0, 'Default Page', '/default-parent/default-page'),
            (16, 13, 1, 15, 15, 'Dansk Page', '/default-parent/dansk-page'),
            (17, 13, 2, 15, 15, 'German Page', '/german-parent/german-page'),
            (18, 13, 3, 15, 15, 'Swiss Page', '/german-parent/swiss-page');
    ";

    /// `generateRespectsFallbackLanguageOfParentPageSlugDataProvider` of the functional test
    /// without "swiss page / german fallback parent": the sites of the context have no fallback
    /// languages.
    #[test]
    fn generate_respects_language_of_parent_page_slug() {
        let cases = [
            (
                "default page / default parent",
                "Default Page",
                0,
                "/default-parent/default-page",
            ),
            (
                "Dansk page / default parent",
                "Dansk Page",
                1,
                "/default-parent/dansk-page",
            ),
            (
                "german page / german parent",
                "German Page",
                2,
                "/german-parent/german-page",
            ),
        ];
        with_ctx(LANGUAGE_PAGES, vec![site(1, &[0, 1, 2, 3])], |ctx| {
            let configuration = array(
                r#"{"generatorOptions": {"fields": ["title"], "prefixParentPageSlug": true}}"#,
            );
            let subject = SlugHelper::new(ctx, "pages", "slug", &configuration, 0);
            for (name, title, language, expected) in cases {
                let mut record = Array::new();
                record.insert("title", title);
                record.insert("uid", "13");
                record.insert("sys_language_uid", language);
                assert_eq!(subject.generate(&record, 13).unwrap(), expected, "{name}");
            }
        });
    }

    #[test]
    fn generate_skips_spacers_and_folders_of_the_root_line() {
        let data = "
            INSERT INTO pages (uid, pid, title, slug, doktype) VALUES
                (1, 0, 'Root', '/', 1),
                (2, 1, 'Section', '/section', 1),
                (3, 2, 'Folder', '/folder', 254),
                (4, 3, 'Spacer', '', 199);
        ";
        with_ctx(data, Vec::new(), |ctx| {
            let configuration = array(
                r#"{"generatorOptions": {"fields": ["title"], "prefixParentPageSlug": true}}"#,
            );
            let subject = SlugHelper::new(ctx, "pages", "slug", &configuration, 0);
            let record = array(r#"{"title": "Page", "uid": "NEW1"}"#);
            assert_eq!(subject.generate(&record, 4).unwrap(), "/section/page");
        });
    }

    fn unique_pages(count: i64) -> String {
        let mut rows = vec!["(1, 0, 'Root', '/')".to_string()];
        for uid in 2..=count {
            let suffix = if uid == 2 {
                String::new()
            } else {
                format!("-{}", uid - 2)
            };
            rows.push(format!("({uid}, 1, 'unique slug', '/unique-slug{suffix}')"));
        }
        format!(
            "INSERT INTO pages (uid, pid, title, slug) VALUES {};",
            rows.join(", ")
        )
    }

    /// `SlugHelperUniqueTest`: after 99 taken suffixes the 100th is replaced by an md5 hash.
    #[test]
    fn build_slug_respects_max_retry_overflow() {
        with_ctx(&unique_pages(101), vec![site(1, &[0])], |ctx| {
            let configuration = array(
                r#"{"generatorOptions": {"fields": ["title"], "prefixParentPageSlug": true}}"#,
            );
            let subject = SlugHelper::new(ctx, "pages", "slug", &configuration, 0);
            let state = RecordState::from_array(
                ctx,
                "pages",
                &array(r#"{"uid": "NEW102", "pid": 1}"#),
                None,
                None,
            );
            for slug in [
                subject
                    .build_slug_for_unique_in_site("/unique-slug", &state)
                    .unwrap(),
                subject
                    .build_slug_for_unique_in_pid("/unique-slug", &state)
                    .unwrap(),
                subject
                    .build_slug_for_unique_in_table("/unique-slug", &state)
                    .unwrap(),
            ] {
                let parts: Vec<&str> = slug.split('-').collect();
                assert_eq!(parts.len(), 3, "{slug}");
                assert_eq!(parts[2].len(), 32, "{slug}");
            }
        });
    }

    #[test]
    fn build_slug_keeps_the_taken_100th_suffix() {
        with_ctx(&unique_pages(102), vec![site(1, &[0])], |ctx| {
            let subject = SlugHelper::new(ctx, "pages", "slug", &Array::new(), 0);
            let state = RecordState::from_array(
                ctx,
                "pages",
                &array(r#"{"uid": "NEW103", "pid": 1}"#),
                None,
                None,
            );
            assert_eq!(
                subject
                    .build_slug_for_unique_in_pid("/unique-slug", &state)
                    .unwrap(),
                "/unique-slug-100"
            );
        });
    }

    /// `SlugHelperUniqueWithLanguageTest`.
    #[test]
    fn build_slug_for_unique_respects_language() {
        let cases = [
            ("sameLanguageSameSlug", "unique-slug-1", 0, "unique-slug"),
            ("sameLanguageDifferentSlug", "other-slug", 0, "other-slug"),
            ("otherLanguageSameSlug", "unique-slug", 1, "unique-slug"),
            ("allLanguagesSameSlug", "unique-slug-1", -1, "unique-slug"),
        ];
        let data = "
            INSERT INTO pages (uid, pid, title) VALUES (1, 0, 'Root');
            INSERT INTO tx_testdatahandler_slug (uid, pid, sys_language_uid, l10n_parent, title, slug)
                VALUES (1, 1, 0, 0, 'Unique slug', 'unique-slug');
        ";
        with_ctx(data, vec![site(1, &[0])], |ctx| {
            let configuration = array(
                r#"{"generatorOptions": {"fields": ["title"], "fieldSeparator": "/", "prefixParentPageSlug": false, "replacements": {"/": "-"}}, "fallbackCharacter": "-", "eval": "unique", "default": ""}"#,
            );
            let subject =
                SlugHelper::new(ctx, "tx_testdatahandler_slug", "slug", &configuration, 0);
            for (name, expected, language, slug) in cases {
                let mut record = Array::new();
                record.insert("uid", 2);
                record.insert("pid", 1);
                record.insert("sys_language_uid", language);
                record.insert("title", "Some title");
                record.insert("slug", slug);
                let state =
                    RecordState::from_array(ctx, "tx_testdatahandler_slug", &record, None, None);
                assert_eq!(
                    subject
                        .build_slug_for_unique_in_table(slug, &state)
                        .unwrap(),
                    expected,
                    "{name}"
                );
            }
        });
    }

    #[test]
    fn unique_in_site_ignores_other_sites() {
        let data = "
            INSERT INTO pages (uid, pid, title, slug, is_siteroot) VALUES
                (1, 0, 'Site A', '/', 1),
                (2, 0, 'Site B', '/', 1),
                (3, 2, 'Foo', '/foo', 0),
                (4, 0, 'Outside', '/', 0),
                (5, 4, 'Foo', '/foo', 0);
        ";
        with_ctx(data, vec![site(1, &[0]), site(2, &[0])], |ctx| {
            let subject = SlugHelper::new(ctx, "pages", "slug", &Array::new(), 0);
            let in_site_a =
                RecordState::from_array(ctx, "pages", &array(r#"{"uid": "NEW1"}"#), Some(1), None);
            let in_site_b =
                RecordState::from_array(ctx, "pages", &array(r#"{"uid": "NEW1"}"#), Some(2), None);
            let existing = RecordState::from_array(
                ctx,
                "pages",
                &array(r#"{"uid": 3, "pid": 2}"#),
                None,
                None,
            );
            assert_eq!(
                subject
                    .build_slug_for_unique_in_site("/foo", &in_site_a)
                    .unwrap(),
                "/foo"
            );
            assert_eq!(
                subject
                    .build_slug_for_unique_in_site("/foo", &in_site_b)
                    .unwrap(),
                "/foo-1"
            );
            assert_eq!(
                subject
                    .build_slug_for_unique_in_site("/foo", &existing)
                    .unwrap(),
                "/foo"
            );
            assert_eq!(
                subject
                    .build_slug_for_unique_in_table("/foo", &existing)
                    .unwrap(),
                "/foo-1"
            );
        });
    }

    #[test]
    fn unique_in_pid_rejects_negative_page_ids() {
        with_ctx("", Vec::new(), |ctx| {
            let subject = SlugHelper::new(ctx, "pages", "slug", &Array::new(), 0);
            let state =
                RecordState::from_array(ctx, "pages", &array(r#"{"uid": "NEW1"}"#), Some(-1), None);
            assert_eq!(
                subject.is_unique_in_pid("/foo", &state).unwrap_err().code(),
                1534962573
            );
        });
    }

    #[test]
    fn uniqueness_of_versioned_tables_in_a_workspace_is_unsupported() {
        with_ctx("", Vec::new(), |ctx| {
            let subject = SlugHelper::new(ctx, "pages", "slug", &Array::new(), 1);
            let state =
                RecordState::from_array(ctx, "pages", &array(r#"{"uid": "NEW1"}"#), Some(1), None);
            assert!(matches!(
                subject.build_slug_for_unique_in_table("/foo", &state),
                Err(Error::Unsupported(_))
            ));
        });
    }

    /// The examples of `RecordState::resolveNodeIdentifier()` and
    /// `resolveNodeAggregateIdentifier()`.
    #[test]
    fn record_state_resolves_node_identifiers() {
        with_ctx("", Vec::new(), |ctx| {
            let cases = [
                (
                    "pages",
                    r#"{"uid": 10, "pid": 5, "sys_language_uid": 0, "l10n_parent": 0}"#,
                    "5",
                    "10",
                ),
                (
                    "pages",
                    r#"{"uid": 11, "pid": 5, "sys_language_uid": 1, "l10n_parent": 10}"#,
                    "10",
                    "10",
                ),
                (
                    "pages",
                    r#"{"uid": 12, "pid": 5, "sys_language_uid": 1, "l10n_parent": 10, "l10n_source": 11}"#,
                    "10",
                    "10",
                ),
                (
                    "pages",
                    r#"{"uid": 20, "pid": 5, "t3ver_oid": 10}"#,
                    "5",
                    "10",
                ),
                (
                    "tx_testdatahandler_slug",
                    r#"{"uid": 12, "pid": 10}"#,
                    "10",
                    "10",
                ),
            ];
            for (table, record, node, aggregate) in cases {
                let state = RecordState::from_array(ctx, table, &array(record), None, None);
                assert_eq!(state.resolve_node_identifier(), node, "{record}");
                assert_eq!(
                    state.resolve_node_aggregate_identifier(),
                    aggregate,
                    "{record}"
                );
                assert!(!state.is_new());
            }
            let state = RecordState::from_array(
                ctx,
                "pages",
                &Array::new(),
                Some(3),
                Some(&Value::from("NEW1")),
            );
            assert!(state.is_new());
            assert_eq!(state.node.identifier, "3");
        });
    }
}
