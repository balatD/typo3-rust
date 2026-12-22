//! `DataHandling\Localization\DataMapProcessor` with `DataMapItem`, `State` and
//! `VersionToLiveIdMap`: synchronizes the fields of translations (`l10n_mode = exclude`,
//! `allowLanguageSynchronization`) and localizes inline children in the data map before the
//! DataHandler processes it.
//!
//! Where upstream runs a local DataHandler with a command map (copying, localizing or deleting
//! inline children), [`process()`] calls back into its caller.

use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_php::format::FormatArguments;
use typo3_php::{Array, Key, Value, Warnings};

use crate::Error;
use crate::context::Ctx;
use crate::php::{self, get, key_string, string_at};
use crate::records::{Fields, version_state};
use crate::relation::RelationHandler;
use crate::schema::{Schema, SchemaFactory};

/// `LanguageMarker::DEFAULT_LANGUAGE`.
const DEFAULT_LANGUAGE: i64 = 0;
/// `LanguageMarker::ALL_LANGUAGES`.
const ALL_LANGUAGES: i64 = -1;
/// `PlatformInformation::getMaxBindParameters()` of SQLite: the chunk size of id lists.
const MAX_BIND_PARAMETERS: usize = 999;

/// Result of a local DataHandler run with a command map, as `DataMapProcessor` reads it.
#[derive(Debug, Clone, Default)]
pub struct LocalResult {
    /// `copyMappingArray_merged`: table → id → id of the copy or localization.
    pub copy_mapping_array_merged: Array,
    /// `errorLog`.
    pub error_log: Vec<String>,
    /// `autoVersionIdMap`: table → id → id of the workspace version.
    pub auto_version_id_map: Array,
}

/// `DataMapProcessor::process()`: the data map with the synchronized values of translations,
/// after inline children were copied, localized or deleted through `local_cmdmap`, which
/// processes a command map with a local DataHandler.
pub fn process(
    ctx: &Ctx<'_>,
    data_map: &Array,
    local_cmdmap: &mut dyn FnMut(Array) -> Result<LocalResult, Error>,
) -> Result<Array, Error> {
    let mut processor = Processor {
        ctx,
        schema: ctx.db.schema.clone(),
        workspace: ctx.user.workspace,
        local_cmdmap,
        all_data_map: data_map.clone(),
        modified_data_map: data_map.clone(),
        sanitization_map: Array::new(),
        all_items: IndexMap::new(),
        next_items: IndexMap::new(),
        version_maps: HashMap::new(),
    };
    processor.run()?;
    Ok(purge_data_map(&processor.all_data_map))
}

/// `State`: the `l10n_state` of a translation, the synchronization state ("custom", "parent" or
/// "source") of each field with `allowLanguageSynchronization`.
#[derive(Debug, Clone)]
pub struct State {
    table: String,
    field_names: Vec<String>,
    states: Array,
    original_states: Array,
}

impl State {
    pub const STATE_CUSTOM: &'static str = "custom";
    pub const STATE_PARENT: &'static str = "parent";
    pub const STATE_SOURCE: &'static str = "source";

    const VALID_STATES: [&'static str; 3] =
        [Self::STATE_CUSTOM, Self::STATE_SOURCE, Self::STATE_PARENT];

    /// `State::create()`: all fields in "parent" state; `None` if the table has no
    /// synchronized fields.
    pub fn create(schema: &SchemaFactory, table: &str) -> Option<State> {
        Self::is_applicable(schema, table)
            .then(|| Self::new(table, Self::field_names(schema, table), Array::new()))
    }

    /// `State::fromJSON()` with the schemata of the DataHandler run.
    pub fn from_json(ctx: &Ctx<'_>, table: &str, json: Option<&str>) -> Option<State> {
        Self::from_json_with(&ctx.db.schema, table, json)
    }

    /// `State::fromJSON()`: the states of an `l10n_state` value; `None` if the table has no
    /// synchronized fields. A JSON value that is no object counts as no states.
    pub fn from_json_with(
        schema: &SchemaFactory,
        table: &str,
        json: Option<&str>,
    ) -> Option<State> {
        if !Self::is_applicable(schema, table) {
            return None;
        }
        let states = match php::json_decode(json.unwrap_or("")) {
            Some(Value::Array(states)) => states,
            _ => Array::new(),
        };
        Some(Self::new(table, Self::field_names(schema, table), states))
    }

    /// `State::isApplicable()`: the table is language aware and has synchronized fields.
    pub fn is_applicable(schema: &SchemaFactory, table: &str) -> bool {
        schema
            .get(table)
            .is_some_and(|schema| schema.is_language_aware())
            && !Self::field_names(schema, table).is_empty()
    }

    /// `State::getFieldNames()`: the fields with `allowLanguageSynchronization`.
    pub fn field_names(schema: &SchemaFactory, table: &str) -> Vec<String> {
        schema
            .get(table)
            .map(|schema| {
                schema
                    .fields()
                    .filter(|field| {
                        !php::empty(php::path(
                            &field.config,
                            &["behaviour", "allowLanguageSynchronization"],
                        ))
                    })
                    .map(|field| field.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn new(table: &str, field_names: Vec<String>, states: Array) -> Self {
        let mut state = Self {
            table: table.to_string(),
            field_names,
            states: Array::new(),
            original_states: states.clone(),
        };
        state.states = state.enrich(state.sanitize(&states));
        state
    }

    /// The table of the states.
    pub fn table(&self) -> &str {
        &self.table
    }

    /// `update()`: merges states of synchronized fields, without validating them.
    pub fn update(&mut self, states: &Array) {
        self.states = php::array_merge(&self.states, &self.sanitize(states));
    }

    /// `updateStates()`: moves all fields of one state to another.
    pub fn update_states(&mut self, current_state: &str, target_state: &str) {
        let states: Array = self
            .filter_field_names(current_state, false)
            .into_iter()
            .map(|field_name| (field_name, target_state))
            .collect();
        if !states.is_empty() {
            self.update(&states);
        }
    }

    /// `export()`: the JSON of the states, `null` without states, `false` if not encodable.
    pub fn export(&self) -> Value {
        if self.states.is_empty() {
            return Value::Null;
        }
        match php::json_encode(&Value::Array(self.states.clone())) {
            Some(json) => Value::from(json),
            None => Value::Bool(false),
        }
    }

    /// `json_encode()` of the states.
    pub fn to_json(&self) -> String {
        php::json_encode(&Value::Array(self.states.clone())).unwrap_or_default()
    }

    /// `toArray()`.
    pub fn to_array(&self) -> &Array {
        &self.states
    }

    /// `getModifiedFieldNames()`: fields whose state differs from the one given initially.
    pub fn modified_field_names(&self) -> Vec<String> {
        self.states
            .iter()
            .filter(|(key, value)| {
                self.original_states
                    .get(key)
                    .is_none_or(|original| php::bytes(original) != php::bytes(value))
            })
            .map(|(key, _)| key_string(key))
            .collect()
    }

    /// `isModified()`.
    pub fn is_modified(&self) -> bool {
        !self.modified_field_names().is_empty()
    }

    /// `isUndefined()`.
    pub fn is_undefined(&self, field_name: &str) -> bool {
        !php::isset(get(&self.states, field_name))
    }

    /// `isCustomState()`.
    pub fn is_custom_state(&self, field_name: &str) -> bool {
        self.has_state(field_name, Self::STATE_CUSTOM)
    }

    /// `isParentState()`.
    pub fn is_parent_state(&self, field_name: &str) -> bool {
        self.has_state(field_name, Self::STATE_PARENT)
    }

    /// `isSourceState()`.
    pub fn is_source_state(&self, field_name: &str) -> bool {
        self.has_state(field_name, Self::STATE_SOURCE)
    }

    /// `getState()`.
    pub fn state(&self, field_name: &str) -> Option<&Value> {
        get(&self.states, field_name).filter(|value| !value.is_null())
    }

    /// `filterFieldNames()`: the (modified) fields in the desired state.
    pub fn filter_field_names(&self, desired_state: &str, modified: bool) -> Vec<String> {
        let field_names = if modified {
            self.modified_field_names()
        } else {
            self.states.iter().map(|(key, _)| key_string(key)).collect()
        };
        field_names
            .into_iter()
            .filter(|field_name| self.has_state(field_name, desired_state))
            .collect()
    }

    fn has_state(&self, field_name: &str, state: &str) -> bool {
        matches!(get(&self.states, field_name), Some(Value::String(value)) if value == state.as_bytes())
    }

    fn sanitize(&self, states: &Array) -> Array {
        states
            .iter()
            .filter(|(key, _)| self.field_names.contains(&key_string(key)))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }

    fn enrich(&self, mut states: Array) -> Array {
        for field_name in &self.field_names {
            let key = Key::from(field_name.as_str());
            let valid = states
                .get(&key)
                .and_then(Value::as_str)
                .is_some_and(|state| Self::VALID_STATES.contains(&state));
            if !valid {
                states.insert(key, Self::STATE_PARENT);
            }
        }
        states
    }
}

/// `VersionToLiveIdMap`: the live ids of the workspace versions of a table.
#[derive(Debug, Clone)]
pub struct VersionToLiveIdMap {
    table: String,
    workspace: i64,
    map: IndexMap<i64, i64>,
}

impl VersionToLiveIdMap {
    /// A map of the versions of a table in a workspace.
    pub fn new(table: &str, workspace: i64) -> Self {
        Self {
            table: table.to_string(),
            workspace,
            map: IndexMap::new(),
        }
    }

    /// `update()`: resolves the live ids of ids that are not mapped yet.
    pub fn update(&mut self, ctx: &Ctx<'_>, ids: &[i64]) -> Result<&mut Self, Error> {
        let candidates: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|id| !self.map.contains_key(id) && !self.map.values().any(|value| value == id))
            .collect();
        if candidates.is_empty() {
            return Ok(self);
        }
        let mut candidate_map: IndexMap<i64, i64> =
            candidates.iter().map(|id| (*id, *id)).collect();
        let workspace_aware = ctx
            .db
            .schema(&self.table)
            .map(|schema| schema.is_workspace_aware());
        if workspace_aware.is_none() || self.workspace == 0 || workspace_aware == Some(false) {
            self.merge(candidate_map);
            return Ok(self);
        }
        candidate_map.retain(|_, id| *id != 0);
        if ctx.db.workspaces_loaded && !candidate_map.is_empty() {
            let mut query = ctx.db.query_deleted();
            let placeholders = query.create_named_parameter_array(candidate_map.values().copied());
            let condition = query.expr().in_list("uid", &placeholders);
            query
                .select(&["uid", "t3ver_oid"])
                .from(&self.table, None)
                .and_where(condition);
            let mut version_ids: HashMap<i64, i64> = HashMap::new();
            for record in ctx.db.fetch_all(&query)? {
                version_ids.insert(
                    php::int_at(&record, "uid"),
                    php::int_at(&record, "t3ver_oid"),
                );
            }
            for id in candidate_map.values().copied().collect::<Vec<_>>() {
                if let Some(live_id) = version_ids.get(&id).filter(|live_id| **live_id != 0) {
                    candidate_map.insert(id, *live_id);
                }
            }
        }
        self.merge(candidate_map);
        Ok(self)
    }

    fn merge(&mut self, ids: IndexMap<i64, i64>) {
        for (version_id, live_id) in ids {
            self.map.entry(version_id).or_insert(live_id);
        }
    }

    /// `getVersionId()`.
    pub fn version_id(&self, live_id: i64) -> i64 {
        self.map
            .iter()
            .find(|(_, value)| **value == live_id)
            .map(|(version_id, _)| *version_id)
            .filter(|version_id| *version_id != 0)
            .unwrap_or(live_id)
    }

    /// `getLiveId()`.
    pub fn live_id(&self, version_id: i64) -> i64 {
        self.map.get(&version_id).copied().unwrap_or(version_id)
    }

    /// `getLiveIds()`.
    pub fn live_ids(&self, version_ids: &[i64]) -> Vec<i64> {
        version_ids.iter().map(|id| self.live_id(*id)).collect()
    }
}

/// `DataMapItem::TYPE_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemType {
    Parent,
    DirectChild,
    GrandChild,
}

/// `DataMapItem::SCOPE_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Source,
    Parent,
    Exclude,
}

/// The `$fieldNames` arrays of upstream: role (`uid`, `language`, `parent`, ...) → column.
#[derive(Debug, Clone, Default)]
struct FieldNames(Vec<(&'static str, String)>);

impl FieldNames {
    fn push(&mut self, role: &'static str, column: impl Into<String>) {
        self.0.push((role, column.into()));
    }

    fn get(&self, role: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(name, _)| *name == role)
            .map(|(_, column)| column.as_str())
    }

    fn columns(&self) -> Vec<&str> {
        self.0.iter().map(|(_, column)| column.as_str()).collect()
    }
}

/// `language`, `parent` and `source` of the foreign table in `synchronizeReferences()`.
#[derive(Debug, Clone, Default)]
struct ReferenceFieldNames {
    language: Option<String>,
    parent: Option<String>,
    source: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Dependencies {
    parent: Vec<Rc<DataMapItem>>,
    source: Vec<Rc<DataMapItem>>,
}

impl Dependencies {
    fn is_empty(&self) -> bool {
        self.parent.is_empty() && self.source.is_empty()
    }
}

/// `DataMapItem`; type and state, computed lazily upstream, are computed on build.
#[derive(Debug)]
struct DataMapItem {
    table: String,
    id: Key,
    live_id: Option<i64>,
    new: bool,
    item_type: ItemType,
    state: Option<State>,
    language: i64,
    parent: Value,
    source: Value,
    has_source_field: bool,
    dependencies: Dependencies,
}

impl DataMapItem {
    /// `DataMapItem::build()`.
    fn build(
        schema: &SchemaFactory,
        table: &str,
        id: Key,
        suggested: &Array,
        persisted: &Array,
        field_names: &FieldNames,
    ) -> Result<Self, Error> {
        let value_of = |field: Option<&str>| {
            field
                .and_then(|field| {
                    get(suggested, field)
                        .filter(|value| !value.is_null())
                        .or_else(|| get(persisted, field).filter(|value| !value.is_null()))
                })
                .cloned()
        };
        let language = value_of(field_names.get("language"))
            .map_or(DEFAULT_LANGUAGE, |value| php::int(&value));
        let parent =
            extract_id(value_of(field_names.get("parent")).unwrap_or_else(|| Value::from("")))?;
        let source_field = field_names.get("source");
        let source = match source_field {
            Some(_) => extract_id(value_of(source_field).unwrap_or_else(|| Value::from("")))?,
            None => Value::Null,
        };
        let live_id = field_names
            .get("versionSource")
            .and_then(|field| get(persisted, field))
            .filter(|value| value.to_bool())
            .map(php::int);
        let new = !php::can_be_interpreted_as_integer(&id.to_value());
        let item_type = if language == DEFAULT_LANGUAGE {
            ItemType::Parent
        } else if !php::identical(&source, &Value::Int(0))
            && !source.is_null()
            && !php::identical(&source, &parent)
        {
            ItemType::GrandChild
        } else {
            ItemType::DirectChild
        };
        let state = if item_type != ItemType::Parent && State::is_applicable(schema, table) {
            build_state(schema, table, new, item_type, suggested, persisted)
        } else {
            None
        };
        Ok(Self {
            table: table.to_string(),
            id,
            live_id,
            new,
            item_type,
            state,
            language,
            parent,
            source,
            has_source_field: non_empty(source_field).is_some(),
            dependencies: Dependencies::default(),
        })
    }

    fn identifier(&self) -> String {
        identifier(&self.table, &self.id)
    }

    /// `getLiveId()`.
    fn live_id_value(&self) -> Value {
        self.live_id.map_or_else(|| self.id.to_value(), Value::Int)
    }

    /// `getApplicableScopes()`.
    fn applicable_scopes(&self) -> Vec<Scope> {
        let mut scopes = Vec::new();
        if self.has_source_field {
            scopes.push(Scope::Source);
        }
        scopes.push(Scope::Parent);
        scopes.push(Scope::Exclude);
        scopes
    }

    /// `getIdForScope()`.
    fn id_for_scope(&self, scope: Scope) -> Value {
        match scope {
            Scope::Parent | Scope::Exclude => self.parent.clone(),
            Scope::Source => self.source.clone(),
        }
    }

    /// `findDependencies()`.
    fn find_dependencies(&self, scope: Scope) -> &[Rc<DataMapItem>] {
        match scope {
            Scope::Parent => &self.dependencies.parent,
            Scope::Source => &self.dependencies.source,
            Scope::Exclude => &[],
        }
    }
}

/// `DataMapItem::buildState()`.
fn build_state(
    schema: &SchemaFactory,
    table: &str,
    new: bool,
    item_type: ItemType,
    suggested: &Array,
    persisted: &Array,
) -> Option<State> {
    let l10n_state = |values: &Array| {
        get(values, "l10n_state")
            .filter(|value| !value.is_null())
            .cloned()
    };
    let mut state = if !new {
        State::from_json_with(
            schema,
            table,
            l10n_state(persisted)
                .map(|json| php::string(&json))
                .as_deref(),
        )
    } else if let Some(json @ Value::String(_)) = l10n_state(suggested) {
        State::from_json_with(schema, table, Some(&php::string(&json)))
    } else {
        State::create(schema, table)
    }?;
    if new && item_type == ItemType::GrandChild {
        state.update_states(State::STATE_CUSTOM, State::STATE_SOURCE);
    }
    if let Some(Value::Array(states)) = l10n_state(suggested) {
        state.update(&states);
    }
    Some(state)
}

/// `DataMapItem::extractId()` (of `setParent()`/`setSource()`): a uid, a "NEW..." id or the
/// uid of a combined "<table>_<uid>" identifier.
fn extract_id(value: Value) -> Result<Value, Error> {
    if !matches!(value, Value::Int(_) | Value::String(_)) {
        return Err(type_error(format!(
            "DataMapItem::setParent(): Argument #1 ($parent) must be of type string|int, {} given",
            type_name(Some(&value))
        )));
    }
    if php::can_be_interpreted_as_integer(&value) {
        return Ok(value);
    }
    let id = php::bytes(&value);
    if id.starts_with(b"NEW") {
        return Ok(Value::String(id));
    }
    Ok(Value::String(split_table_uid(&id).1.to_vec()))
}

/// `BackendUtility::splitTable_Uid()`: table and uid of "<table>_<uid>".
fn split_table_uid(value: &[u8]) -> (&[u8], &[u8]) {
    match value.iter().rposition(|byte| *byte == b'_') {
        Some(position) => (&value[..position], &value[position + 1..]),
        None => (&[], value),
    }
}

/// `DataMapProcessor::resolveRelationId()`: "<table>_<uid>" of the given table as uid.
fn resolve_relation_id(table: &str, id: &str) -> Value {
    if php::is_integer_string(id) || id.starts_with("NEW") {
        return Value::from(id);
    }
    let (relation_table, relation_id) = split_table_uid(id.as_bytes());
    let relation_id = Value::String(relation_id.to_vec());
    if relation_table == table.as_bytes() && php::can_be_interpreted_as_integer(&relation_id) {
        return Value::Int(php::int(&relation_id));
    }
    Value::from(id)
}

/// `DataMapProcessor` during one `process()` call.
struct Processor<'p, 'c, 'a> {
    ctx: &'c Ctx<'a>,
    schema: Rc<SchemaFactory>,
    workspace: i64,
    local_cmdmap: &'p mut dyn FnMut(Array) -> Result<LocalResult, Error>,
    all_data_map: Array,
    modified_data_map: Array,
    sanitization_map: Array,
    all_items: IndexMap<String, Rc<DataMapItem>>,
    next_items: IndexMap<String, Rc<DataMapItem>>,
    /// The `cache.runtime` entries of `getVersionToLiveIdMap()`.
    version_maps: HashMap<String, VersionToLiveIdMap>,
}

impl Processor<'_, '_, '_> {
    fn run(&mut self) -> Result<(), Error> {
        let mut iterations = 0;
        while !self.modified_data_map.is_empty() {
            self.next_items.clear();
            let modified = std::mem::take(&mut self.modified_data_map);
            for (table, id_values) in modified.iter() {
                self.collect_items(table, id_values)?;
            }
            if self.next_items.is_empty() {
                break;
            }
            if iterations == 0 {
                let items: Vec<_> = self.all_items.values().cloned().collect();
                self.sanitize(&items)?;
            }
            iterations += 1;
            let items: Vec<_> = self.next_items.values().cloned().collect();
            self.enrich(&items)?;
        }
        Ok(())
    }

    fn schema(&self, table: &str) -> Option<Rc<Schema>> {
        self.schema.get(table).cloned()
    }

    /// `collectItems()`.
    fn collect_items(&mut self, table: &Key, id_values: &Value) -> Result<(), Error> {
        let Key::String(_) = table else {
            return Err(type_error(
                "DataMapProcessor::collectItems(): Argument #1 ($tableName) must be of type string, int given",
            ));
        };
        let Value::Array(id_values) = id_values else {
            return Err(type_error(format!(
                "DataMapProcessor::collectItems(): Argument #2 ($idValues) must be of type array, {} given",
                type_name(Some(id_values))
            )));
        };
        let table = key_string(table);
        if !self.is_applicable(&table) {
            return Ok(());
        }
        let Some(schema) = self.schema(&table) else {
            return Err(runtime_exception(
                1744454610,
                format!(
                    "TCA schema for table \"{table}\" not found, but table was considered applicable for language synchronization"
                ),
            ));
        };
        let ids: Vec<Value> = id_values.iter().map(|(id, _)| id.to_value()).collect();
        let real_ids = filter_numeric_ids(&ids);
        let ctx = self.ctx;
        let live_ids = self
            .version_map(&table)
            .update(ctx, &real_ids)?
            .live_ids(&real_ids);
        let live_and_version_ids =
            unique(live_ids.into_iter().map(Value::Int).chain(ids).collect());

        let mut field_names = language_field_names(&schema);
        if schema.is_workspace_aware() {
            field_names.push("versionSource", "t3ver_oid");
        }
        let new_real_ids: Vec<i64> = real_ids
            .iter()
            .copied()
            .filter(|id| {
                !self
                    .all_items
                    .contains_key(&identifier(&table, &Key::Int(*id)))
            })
            .collect();
        let translation_values =
            self.fetch_translation_values(&table, &field_names, &new_real_ids)?;
        let new_ids: Vec<Value> = live_and_version_ids
            .into_iter()
            .filter(|id| {
                !self
                    .all_items
                    .contains_key(&identifier(&table, &key_of(id)))
            })
            .collect();
        let dependencies = self.fetch_dependencies(&table, &new_ids)?;

        for (id, values) in id_values.iter() {
            let item = match self.all_items.get(&identifier(&table, id)) {
                Some(item) => item.clone(),
                None => {
                    let Value::Array(values) = values else {
                        return Err(type_error(format!(
                            "DataMapItem::build(): Argument #3 ($suggestedValues) must be of type array, {} given",
                            type_name(Some(values))
                        )));
                    };
                    let persisted = translation_values.get(id).cloned().unwrap_or_default();
                    let mut item = DataMapItem::build(
                        &self.schema,
                        &table,
                        id.clone(),
                        values,
                        &persisted,
                        &field_names,
                    )?;
                    if item.language == ALL_LANGUAGES {
                        continue;
                    }
                    if item.language > DEFAULT_LANGUAGE && !item.parent.to_bool() {
                        continue;
                    }
                    let live_dependencies = dependencies
                        .get(&key_of(&item.live_id_value()))
                        .filter(|dependencies| !dependencies.is_empty());
                    if let Some(found) = live_dependencies {
                        item.dependencies = found.clone();
                    } else if let Some(found) = dependencies
                        .get(&item.id)
                        .filter(|dependencies| !dependencies.is_empty())
                    {
                        item.dependencies = found.clone();
                    }
                    Rc::new(item)
                }
            };
            self.add_next_item(item);
        }
        Ok(())
    }

    /// `sanitize()`.
    fn sanitize(&mut self, items: &[Rc<DataMapItem>]) -> Result<(), Error> {
        for item_type in [ItemType::DirectChild, ItemType::GrandChild] {
            for item in filter_items_by_type(item_type, items) {
                self.sanitize_translation_item(&item)?;
            }
        }
        Ok(())
    }

    /// `enrich()`.
    fn enrich(&mut self, items: &[Rc<DataMapItem>]) -> Result<(), Error> {
        for item_type in [ItemType::DirectChild, ItemType::GrandChild] {
            for item in filter_items_by_type(item_type, items) {
                for scope in item.applicable_scopes() {
                    let from_id = item.id_for_scope(scope);
                    let field_names = self.field_names_for_item_scope(&item, scope, !item.new);
                    self.synchronize_translation_item(&item, &field_names, &from_id)?;
                }
                self.populate_translation_item(&item)?;
                self.finish_translation_item(&item);
            }
        }
        for item in filter_items_by_type(ItemType::Parent, items) {
            self.populate_translation_item(&item)?;
        }
        Ok(())
    }

    /// `sanitizeTranslationItem()`: moves fields that are not in "custom" state from the data
    /// map to the sanitization map.
    fn sanitize_translation_item(&mut self, item: &DataMapItem) -> Result<(), Error> {
        let mut field_names = Vec::new();
        for scope in item.applicable_scopes() {
            field_names.extend(self.field_names_for_item_scope(item, scope, false));
        }
        let Some(values) = record(&self.all_data_map, &item.table, &item.id).cloned() else {
            return Err(type_error(
                "array_intersect_key(): Argument #1 ($array) must be of type array, null given",
            ));
        };
        let (sanitized, remaining): (Vec<_>, Vec<_>) = values
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .partition(|(key, _)| field_names.contains(&key_string(key)));
        let keys = [Key::from(item.table.as_str()), item.id.clone()];
        set_nested(
            &mut self.sanitization_map,
            &keys,
            Value::Array(sanitized.into_iter().collect()),
        );
        set_nested(
            &mut self.all_data_map,
            &keys,
            Value::Array(remaining.into_iter().collect()),
        );
        Ok(())
    }

    /// `synchronizeTranslationItem()`.
    fn synchronize_translation_item(
        &mut self,
        item: &DataMapItem,
        field_names: &[String],
        from_id: &Value,
    ) -> Result<(), Error> {
        if field_names.is_empty() {
            return Ok(());
        }
        let mut select_fields = vec!["uid".to_string()];
        select_fields.extend(field_names.iter().cloned());
        if let Some(language) = self
            .schema(&item.table)
            .and_then(|schema| schema.language())
        {
            select_fields.push(language.language_field);
        }
        let from_record = if php::can_be_interpreted_as_integer(from_id) {
            self.record_wsol(&item.table, php::int(from_id), &select_fields)?
        } else {
            Some([("uid", from_id.clone())].into_iter().collect())
        };
        let for_record = if item.new {
            Some(Array::new())
        } else {
            self.record_wsol(&item.table, php::int(&item.id.to_value()), &select_fields)?
        };
        if let (Some(from_record), Some(for_record)) = (from_record, for_record) {
            for field_name in field_names {
                self.synchronize_field_values(item, field_name, &from_record, &for_record)?;
            }
        }
        Ok(())
    }

    /// `populateTranslationItem()`: synchronizes the translations depending on the item.
    fn populate_translation_item(&mut self, item: &DataMapItem) -> Result<(), Error> {
        for scope in [Scope::Parent, Scope::Source] {
            for dependent in item.find_dependencies(scope).to_vec() {
                let mut dependent = dependent;
                if let Some(suggested) = self.all_items.get(&dependent.identifier()).cloned() {
                    if !depends_on_item_in_scope(&suggested, item, scope) {
                        continue;
                    }
                    dependent = suggested;
                }
                for dependent_scope in [scope, Scope::Exclude] {
                    let field_names =
                        self.field_names_for_item_scope(&dependent, dependent_scope, false);
                    self.synchronize_translation_item(
                        &dependent,
                        &field_names,
                        &item.id.to_value(),
                    )?;
                }
            }
        }
        Ok(())
    }

    /// `finishTranslationItem()`: the states to be persisted.
    fn finish_translation_item(&mut self, item: &DataMapItem) {
        if item.item_type == ItemType::Parent || !State::is_applicable(&self.schema, &item.table) {
            return;
        }
        let state = item.state.as_ref().map_or(Value::Null, State::export);
        set_nested(
            &mut self.all_data_map,
            &[
                Key::from(item.table.as_str()),
                item.id.clone(),
                Key::from("l10n_state"),
            ],
            state,
        );
    }

    /// `synchronizeFieldValues()`.
    fn synchronize_field_values(
        &mut self,
        item: &DataMapItem,
        field_name: &str,
        from_record: &Array,
        for_record: &Array,
    ) -> Result<(), Error> {
        if self.is_set_in_data_map(&item.table, &item.id, field_name) {
            return Ok(());
        }
        let from_id = key_of(get(from_record, "uid").unwrap_or(&Value::Null));
        let from_value = if self.is_set_in_data_map(&item.table, &from_id, field_name) {
            self.data_map_value(&item.table, &from_id, field_name)
        } else if let Some(value) = get(from_record, field_name) {
            value.clone()
        } else {
            return Ok(());
        };
        if !self.is_relation_field(&item.table, field_name) {
            self.modify_data_map(&item.table, &item.id, single(field_name, from_value))
        } else if !self.is_reference_field(&item.table, field_name) {
            self.synchronize_direct_relations(item, field_name, from_record)
        } else {
            self.synchronize_references(item, field_name, from_record, for_record)
        }
    }

    /// `synchronizeDirectRelations()`: select, group and category fields.
    fn synchronize_direct_relations(
        &mut self,
        item: &DataMapItem,
        field_name: &str,
        from_record: &Array,
    ) -> Result<(), Error> {
        let configuration = self.field_config(&item.table, field_name);
        let from_id = get(from_record, "uid").cloned().unwrap_or(Value::Null);
        let from_key = key_of(&from_id);
        let in_data_map = self.is_set_in_data_map(&item.table, &from_key, field_name);
        let from_value = if in_data_map {
            self.data_map_value(&item.table, &from_key, field_name)
        } else {
            get(from_record, field_name).cloned().unwrap_or(Value::Null)
        };
        if php::empty(get(&configuration, "MM")) || in_data_map {
            return self.modify_data_map(&item.table, &item.id, single(field_name, from_value));
        }
        let field_type = string_at(&configuration, "type");
        let many_to_many_table = string_at(&configuration, "MM");
        let allowed = php::trim(&string_at(&configuration, "allowed")).to_string();
        let table_names = if field_type == "group" && !allowed.is_empty() {
            allowed
        } else if field_type == "select" || field_type == "category" {
            string_at(&configuration, "foreign_table")
        } else {
            return Ok(());
        };
        let mut relation_handler = RelationHandler::without_updater(self.ctx, self.workspace);
        relation_handler.start(
            "",
            &table_names,
            &many_to_many_table,
            &from_id,
            &item.table,
            &configuration,
        )?;
        let value = relation_handler.value_array(false).join(",");
        self.modify_data_map(&item.table, &item.id, single(field_name, value))
    }

    /// `synchronizeReferences()`: inline and file fields; children are copied, localized or
    /// deleted to match the children of the parent or source record.
    fn synchronize_references(
        &mut self,
        item: &DataMapItem,
        field_name: &str,
        from_record: &Array,
        for_record: &Array,
    ) -> Result<(), Error> {
        let configuration = self.field_config(&item.table, field_name);
        let is_localization_mode_exclude = matches!(get(&configuration, "l10n_mode"), Some(Value::String(mode)) if mode == b"exclude");
        let foreign_table = string_at(&configuration, "foreign_table");
        let foreign_schema = self.schema(&foreign_table);
        let foreign_language = foreign_schema.as_ref().and_then(|schema| schema.language());
        let is_translatable = foreign_language.is_some();
        let is_localized = item.language != 0;
        let field_names = match foreign_language {
            Some(language) => ReferenceFieldNames {
                language: Some(language.language_field),
                parent: Some(language.translation_origin_pointer_field),
                source: language.translation_source_field,
            },
            None => ReferenceFieldNames::default(),
        };

        let suggested_ancestor_ids =
            self.resolve_suggested_inline_relations(item, field_name, from_record)?;
        let persisted_ids =
            self.resolve_persisted_inline_relations(item, field_name, for_record)?;
        let suggested_ancestor_ids =
            self.map_to_live_ids(&foreign_table, suggested_ancestor_ids)?;

        let mut dependent_id_map =
            self.fetch_dependent_id_map(&foreign_table, &suggested_ancestor_ids, item.language)?;
        let suggested_dependent_id_map = self.resolve_suggested_dependent_id_map(
            &foreign_table,
            &suggested_ancestor_ids,
            item.language,
        )?;
        for (ancestor_id, translation_id) in suggested_dependent_id_map.iter() {
            if dependent_id_map.get(ancestor_id).is_none() {
                dependent_id_map.insert(ancestor_id.clone(), translation_id.clone());
            }
        }
        let dependent_ids: Vec<Value> = dependent_id_map.values().cloned().collect();
        let dependent_ancestor_ids: Vec<Value> = dependent_id_map
            .iter()
            .map(|(key, _)| key.to_value())
            .collect();
        let suggested_ancestor_ids = array_diff(&suggested_ancestor_ids, &dependent_ids);
        let remove_ids = array_diff(&persisted_ids, &dependent_ids);
        let remove_ancestor_ids = array_diff(&dependent_ancestor_ids, &suggested_ancestor_ids);
        let missing_ancestor_ids = array_diff(&suggested_ancestor_ids, &dependent_ancestor_ids);
        let create_ancestor_ids = filter_numeric_ids(&missing_ancestor_ids);
        let populate_ancestor_ids = array_diff(
            &missing_ancestor_ids,
            &create_ancestor_ids
                .iter()
                .map(|id| Value::Int(*id))
                .collect::<Vec<_>>(),
        );
        let mut desired_id_map: Array = suggested_ancestor_ids
            .iter()
            .map(|id| (key_of(id), id.clone()))
            .collect();
        for (ancestor_id, translation_id) in dependent_id_map.iter() {
            if php::isset(desired_id_map.get(ancestor_id)) {
                desired_id_map.insert(ancestor_id.clone(), translation_id.clone());
            }
        }
        if remove_ids.is_empty()
            && remove_ancestor_ids.is_empty()
            && missing_ancestor_ids.is_empty()
        {
            return self.modify_data_map(
                &item.table,
                &item.id,
                single(field_name, implode(&desired_id_map)),
            );
        }

        let sanitized_value = nested(
            &self.sanitization_map,
            &[
                Key::from(item.table.as_str()),
                item.id.clone(),
                Key::from(field_name),
            ],
        )
        .filter(|value| !value.is_null())
        .cloned();
        if !missing_ancestor_ids.is_empty()
            && item.new
            && let Some(sanitized_value) = sanitized_value
            && php::trim_explode(
                ",",
                &string_argument(&sanitized_value, "trimExplode")?,
                true,
            )
            .len()
                == missing_ancestor_ids.len()
        {
            return self.modify_data_map(
                &item.table,
                &item.id,
                single(field_name, sanitized_value),
            );
        }

        let foreign_key = Key::from(foreign_table.as_str());
        let mut local_command_map = Array::new();
        for remove_id in &remove_ids {
            set_nested(
                &mut local_command_map,
                &[foreign_key.clone(), key_of(remove_id), Key::from("delete")],
                Value::Bool(true),
            );
        }
        for remove_ancestor_id in &remove_ancestor_ids {
            let remove_id = dependent_id_map
                .get(&key_of(remove_ancestor_id))
                .cloned()
                .unwrap_or(Value::Null);
            set_nested(
                &mut local_command_map,
                &[foreign_key.clone(), key_of(&remove_id), Key::from("delete")],
                Value::Bool(true),
            );
        }
        for create_ancestor_id in &create_ancestor_ids {
            if is_localization_mode_exclude || !is_translatable {
                let mut copy = Array::new();
                copy.insert("target", -create_ancestor_id);
                copy.insert("ignoreLocalization", true);
                set_nested(
                    &mut local_command_map,
                    &[
                        foreign_key.clone(),
                        Key::Int(*create_ancestor_id),
                        Key::from("copy"),
                    ],
                    Value::Array(copy),
                );
            } else {
                set_nested(
                    &mut local_command_map,
                    &[
                        foreign_key.clone(),
                        Key::Int(*create_ancestor_id),
                        Key::from("localize"),
                    ],
                    Value::Int(item.language),
                );
            }
        }
        if !local_command_map.is_empty() {
            let result = (self.local_cmdmap)(local_command_map)?;
            for create_ancestor_id in &create_ancestor_ids {
                let new_localization_id = nested(
                    &result.copy_mapping_array_merged,
                    &[foreign_key.clone(), Key::Int(*create_ancestor_id)],
                )
                .filter(|value| value.to_bool())
                .cloned();
                let Some(new_localization_id) = new_localization_id else {
                    let mut additional_information = String::new();
                    if !result.error_log.is_empty() {
                        additional_information =
                            format!(", reason \"{}\"", result.error_log.join(", "));
                    }
                    return Err(runtime_exception(
                        1486233164,
                        format!("Child record was not processed{additional_information}"),
                    ));
                };
                let new_localization_id = auto_version_id(
                    &result.auto_version_id_map,
                    &foreign_table,
                    &new_localization_id,
                )
                .map_or(new_localization_id, Value::Int);
                desired_id_map.insert(Key::Int(*create_ancestor_id), new_localization_id.clone());
                if is_localization_mode_exclude && is_translatable && is_localized {
                    let adjust_copied_values = self.apply_localization_references(
                        &foreign_table,
                        &Value::Int(*create_ancestor_id),
                        item.language,
                        &field_names,
                        Array::new(),
                    );
                    self.modify_data_map(
                        &foreign_table,
                        &key_of(&new_localization_id),
                        adjust_copied_values,
                    )?;
                }
            }
        }
        for populate_ancestor_id in &populate_ancestor_ids {
            let new_localization_id = self.ctx.unique_id("NEW");
            desired_id_map.insert(key_of(populate_ancestor_id), new_localization_id.as_str());
            let mut duplicated_values = record(
                &self.all_data_map,
                &foreign_table,
                &key_of(populate_ancestor_id),
            )
            .cloned()
            .unwrap_or_default();
            if is_translatable && is_localized {
                duplicated_values = self.apply_localization_references(
                    &foreign_table,
                    populate_ancestor_id,
                    item.language,
                    &field_names,
                    duplicated_values,
                );
            }
            if !is_translatable
                && let Some(origin) = foreign_schema
                    .as_ref()
                    .and_then(|schema| schema.ancestor_reference_field())
            {
                duplicated_values.insert(origin, populate_ancestor_id.clone());
            }
            if is_translatable && is_localized && !is_localization_mode_exclude {
                duplicated_values = self.prefix_language_title(
                    &foreign_table,
                    populate_ancestor_id,
                    item.language,
                    duplicated_values,
                )?;
            }
            self.modify_data_map(
                &foreign_table,
                &Key::from(new_localization_id),
                duplicated_values,
            )?;
        }
        self.modify_data_map(
            &item.table,
            &item.id,
            single(field_name, implode(&desired_id_map)),
        )
    }

    /// `resolveSuggestedInlineRelations()`: the children of the parent or source record, from
    /// the data map or the database.
    fn resolve_suggested_inline_relations(
        &self,
        item: &DataMapItem,
        field_name: &str,
        from_record: &Array,
    ) -> Result<Vec<Value>, Error> {
        let from_id = get(from_record, "uid").cloned().unwrap_or(Value::Null);
        let from_key = key_of(&from_id);
        let configuration = self.field_config(&item.table, field_name);
        let foreign_table = string_at(&configuration, "foreign_table");
        let many_to_many_table = string_at(&configuration, "MM");
        let suggested_ancestor_ids: Vec<Value> =
            if self.is_set_in_data_map(&item.table, &from_key, field_name) {
                let list = string_argument(
                    &self.data_map_value(&item.table, &from_key, field_name),
                    "trimExplode",
                )?;
                php::trim_explode(",", &list, true)
                    .iter()
                    .map(|id| resolve_relation_id(&foreign_table, id))
                    .collect()
            } else if php::can_be_interpreted_as_integer(&from_id) {
                let mut relation_handler =
                    RelationHandler::without_updater(self.ctx, self.workspace);
                relation_handler.start(
                    &php::string(get(from_record, field_name).unwrap_or(&Value::Null)),
                    &foreign_table,
                    &many_to_many_table,
                    &from_id,
                    &item.table,
                    &configuration,
                )?;
                let ids = relation_handler
                    .item_array
                    .iter()
                    .map(|item| item.id_int())
                    .collect();
                self.remove_relation_ids_translated_to_other_languages(
                    &item.table,
                    &foreign_table,
                    ids,
                    from_record,
                )?
                .into_iter()
                .map(Value::Int)
                .collect()
            } else {
                Vec::new()
            };
        Ok(suggested_ancestor_ids
            .into_iter()
            .filter(Value::to_bool)
            .collect())
    }

    /// `removeRelationIdsTranslatedToOtherLanguages()`.
    fn remove_relation_ids_translated_to_other_languages(
        &self,
        table: &str,
        foreign_table: &str,
        ids: Vec<i64>,
        from_record: &Array,
    ) -> Result<Vec<i64>, Error> {
        let language = self.schema(table).and_then(|schema| schema.language());
        let foreign_language = self
            .schema(foreign_table)
            .and_then(|schema| schema.language());
        let (Some(language), Some(foreign_language)) = (language, foreign_language) else {
            return Ok(ids);
        };
        if ids.is_empty() {
            return Ok(ids);
        }
        let Some(record_language) =
            get(from_record, &language.language_field).filter(|value| !value.is_null())
        else {
            return Ok(ids);
        };
        let mut query = self.ctx.db.query_unrestricted();
        let uids = query.create_named_parameter_array(ids.iter().copied());
        let default_language = query.create_named_parameter(DEFAULT_LANGUAGE);
        let record_language = query.create_named_parameter(php::int(record_language));
        let expr = query.expr();
        let uid_condition = expr.in_list("uid", &uids);
        let translated_condition = expr.gt(&foreign_language.language_field, &default_language);
        let other_language_condition = expr.neq(&foreign_language.language_field, &record_language);
        query
            .select(&["uid"])
            .from(foreign_table, None)
            .and_where(uid_condition)
            .and_where(translated_condition)
            .and_where(other_language_condition);
        let translated_ids: Vec<Vec<u8>> = self
            .ctx
            .db
            .fetch_all(&query)?
            .iter()
            .map(|row| php::bytes(get(row, "uid").unwrap_or(&Value::Null)))
            .collect();
        Ok(ids
            .into_iter()
            .filter(|id| !translated_ids.contains(&id.to_string().into_bytes()))
            .collect())
    }

    /// `resolvePersistedInlineRelations()`: the children of the translation.
    fn resolve_persisted_inline_relations(
        &self,
        item: &DataMapItem,
        field_name: &str,
        for_record: &Array,
    ) -> Result<Vec<Value>, Error> {
        if item.new {
            return Ok(Vec::new());
        }
        let configuration = self.field_config(&item.table, field_name);
        let mut relation_handler = RelationHandler::without_updater(self.ctx, self.workspace);
        relation_handler.start(
            &php::string(get(for_record, field_name).unwrap_or(&Value::from(""))),
            &string_at(&configuration, "foreign_table"),
            &string_at(&configuration, "MM"),
            &item.live_id_value(),
            &item.table,
            &configuration,
        )?;
        Ok(relation_handler
            .item_array
            .iter()
            .map(|item| item.id_int())
            .filter(|id| *id != 0)
            .map(Value::Int)
            .collect())
    }

    /// `resolveSuggestedDependentIdMap()`: translations of the ancestors declared in the data
    /// map but not persisted yet; ancestor id → translation id.
    fn resolve_suggested_dependent_id_map(
        &self,
        table: &str,
        ids: &[Value],
        desired_language: i64,
    ) -> Result<Array, Error> {
        let ids = filter_numeric_ids(ids);
        let language = self.schema(table).and_then(|schema| schema.language());
        let Some(language) = language.filter(|_| !ids.is_empty()) else {
            return Ok(Array::new());
        };
        let mut ancestor_ids: IndexMap<i64, i64> = IndexMap::new();
        if let Some(Value::Array(records)) = get(&self.all_data_map, table) {
            for (id, values) in records.iter() {
                let id = id.to_value();
                if !php::can_be_interpreted_as_integer(&id) {
                    continue;
                }
                let Some(parent) = php::item(values, &language.translation_origin_pointer_field)
                    .filter(|value| !value.is_null())
                else {
                    continue;
                };
                let ancestor_id = resolve_relation_id(table, &php::string(parent));
                if php::can_be_interpreted_as_integer(&ancestor_id)
                    && ids.contains(&php::int(&ancestor_id))
                {
                    ancestor_ids.insert(php::int(&id), php::int(&ancestor_id));
                }
            }
        }
        if ancestor_ids.is_empty() {
            return Ok(Array::new());
        }
        let mut field_names = FieldNames::default();
        field_names.push("uid", "uid");
        field_names.push("language", language.language_field.clone());
        let persisted_values = self.fetch_translation_values(
            table,
            &field_names,
            &ancestor_ids.keys().copied().collect::<Vec<_>>(),
        )?;
        let mut dependent_id_map = Array::new();
        for (id, ancestor_id) in ancestor_ids {
            let record_language = nested(
                &self.all_data_map,
                &[
                    Key::from(table),
                    Key::Int(id),
                    Key::from(language.language_field.as_str()),
                ],
            )
            .filter(|value| !value.is_null())
            .or_else(|| {
                persisted_values
                    .get(&Key::Int(id))
                    .and_then(|values| get(values, &language.language_field))
                    .filter(|value| !value.is_null())
            });
            if record_language.is_some_and(|value| php::int(value) == desired_language) {
                dependent_id_map.insert(ancestor_id, id);
            }
        }
        Ok(dependent_id_map)
    }

    /// `isSetInDataMap()`: the field is in the data map, also with a null value.
    fn is_set_in_data_map(&self, table: &str, id: &Key, field_name: &str) -> bool {
        record(&self.all_data_map, table, id)
            .is_some_and(|values| get(values, field_name).is_some())
    }

    fn data_map_value(&self, table: &str, id: &Key, field_name: &str) -> Value {
        record(&self.all_data_map, table, id)
            .and_then(|values| get(values, field_name))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `modifyDataMap()`: changes the data map and queues the changes for the next iteration.
    fn modify_data_map(&mut self, table: &str, id: &Key, values: Array) -> Result<(), Error> {
        let existing = record(&self.all_data_map, table, id)
            .cloned()
            .unwrap_or_default();
        let same_values: Vec<String> = existing
            .iter()
            .filter(|(key, value)| {
                values
                    .get(key)
                    .is_some_and(|new_value| php::bytes(new_value) == php::bytes(value))
            })
            .map(|(key, _)| key_string(key))
            .collect();
        if !same_values.is_empty() {
            return Err(runtime_exception(
                1488634845,
                format!(
                    "Issued data-map change for table {table} with same values for these fields names {}",
                    same_values.join(", ")
                ),
            ));
        }
        let keys = [Key::from(table), id.clone()];
        let modified = record(&self.modified_data_map, table, id)
            .cloned()
            .unwrap_or_default();
        set_nested(
            &mut self.modified_data_map,
            &keys,
            Value::Array(php::array_merge(&modified, &values)),
        );
        set_nested(
            &mut self.all_data_map,
            &keys,
            Value::Array(php::array_merge(&existing, &values)),
        );
        Ok(())
    }

    /// `addNextItem()`.
    fn add_next_item(&mut self, item: Rc<DataMapItem>) {
        let identifier = item.identifier();
        if !self.all_items.contains_key(&identifier) {
            self.all_items.insert(identifier.clone(), item.clone());
        }
        self.next_items.insert(identifier, item);
    }

    /// `fetchTranslationValues()`: the translation fields of records by uid, live records and
    /// versions of the current workspace.
    fn fetch_translation_values(
        &self,
        table: &str,
        field_names: &FieldNames,
        ids: &[i64],
    ) -> Result<IndexMap<Key, Array>, Error> {
        let mut translation_values = IndexMap::new();
        if ids.is_empty() {
            return Ok(translation_values);
        }
        let is_workspace_aware = self
            .schema(table)
            .is_some_and(|schema| schema.is_workspace_aware());
        let columns = field_names.columns();
        for chunk in ids.chunks(MAX_BIND_PARAMETERS) {
            let mut query = self.ctx.db.query_deleted();
            let mut expressions = Vec::new();
            if is_workspace_aware {
                expressions.push(query.expr().eq("t3ver_wsid", 0));
                if self.workspace > 0 {
                    let workspace = query.create_named_parameter(self.workspace);
                    let states = query.create_named_parameter_array([
                        version_state::DEFAULT_STATE,
                        version_state::NEW_PLACEHOLDER,
                        version_state::MOVE_POINTER,
                    ]);
                    let expr = query.expr();
                    expressions.push(expr.and(vec![
                        expr.eq("t3ver_wsid", &workspace),
                        expr.in_list("t3ver_state", &states),
                    ]));
                }
            }
            let uids = quote_integer_list(&query, chunk);
            let expr = query.expr();
            let uid_condition = expr.in_list("uid", &[uids]);
            let workspace_condition = expr.or(expressions);
            query
                .select(&columns)
                .from(table, None)
                .and_where(uid_condition)
                .and_where(workspace_condition);
            for record in self.ctx.db.fetch_all(&query)? {
                translation_values
                    .insert(key_of(get(&record, "uid").unwrap_or(&Value::Null)), record);
            }
        }
        Ok(translation_values)
    }

    /// `fetchDependencies()`: the translations depending on records (by parent or source),
    /// persisted ones and new ones of the data map; id → dependencies.
    fn fetch_dependencies(
        &self,
        table: &str,
        ids: &[Value],
    ) -> Result<IndexMap<Key, Dependencies>, Error> {
        let mut dependency_map: IndexMap<Key, Dependencies> = IndexMap::new();
        if ids.is_empty() {
            return Ok(dependency_map);
        }
        let Some(schema) = self
            .schema(table)
            .filter(|schema| schema.is_language_aware())
        else {
            return Ok(dependency_map);
        };
        let field_names = language_field_names(&schema);
        let columns = field_names.columns();
        let persisted_ids = filter_numeric_ids(ids);
        let created_ids = array_diff(
            ids,
            &persisted_ids
                .iter()
                .map(|id| Value::Int(*id))
                .collect::<Vec<_>>(),
        );
        let mut dependent_elements =
            self.fetch_dependent_elements(table, &persisted_ids, &field_names)?;
        for created_id in created_ids {
            let data = match nested(&self.all_data_map, &[Key::from(table), key_of(&created_id)]) {
                None | Some(Value::Null) => continue,
                Some(Value::Array(data)) => data,
                Some(other) => {
                    return Err(type_error(format!(
                        "array_intersect_key(): Argument #1 ($array) must be of type array, {} given",
                        type_name(Some(other))
                    )));
                }
            };
            let element: Array = [("uid", created_id.clone())].into_iter().collect();
            let values: Array = data
                .iter()
                .filter(|(key, _)| columns.contains(&key_string(key).as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            dependent_elements.push(php::array_merge(&element, &values));
        }
        for dependent_element in dependent_elements {
            let id = key_of(get(&dependent_element, "uid").unwrap_or(&Value::Null));
            let item = Rc::new(DataMapItem::build(
                &self.schema,
                table,
                id,
                &Array::new(),
                &dependent_element,
                &field_names,
            )?);
            if item.item_type == ItemType::DirectChild || item.item_type == ItemType::GrandChild {
                dependency_map
                    .entry(key_of(&item.parent))
                    .or_default()
                    .parent
                    .push(item.clone());
            }
            if item.item_type == ItemType::GrandChild {
                dependency_map
                    .entry(key_of(&item.source))
                    .or_default()
                    .source
                    .push(item);
            }
        }
        Ok(dependency_map)
    }

    /// `fetchDependentIdMap()`: ancestor id → id of its translation into the desired language
    /// (or its copy for tables that cannot be translated), following chains of sources.
    fn fetch_dependent_id_map(
        &self,
        table: &str,
        ids: &[Value],
        desired_language: i64,
    ) -> Result<Array, Error> {
        let mut dependent_id_map = Array::new();
        if ids.is_empty() {
            return Ok(dependent_id_map);
        }
        let ids = filter_numeric_ids(ids);
        let schema = self.schema(table);
        let is_translatable = schema
            .as_ref()
            .is_some_and(|schema| schema.is_language_aware());
        let origin_field_name = schema
            .as_ref()
            .and_then(|schema| schema.ancestor_reference_field());
        let Some(schema) = schema.filter(|_| is_translatable || origin_field_name.is_some()) else {
            return Ok(dependent_id_map);
        };
        let mut field_names = if is_translatable {
            language_field_names(&schema)
        } else {
            let mut field_names = FieldNames::default();
            field_names.push("uid", "uid");
            field_names.push("origin", origin_field_name.clone().unwrap_or_default());
            field_names
        };
        if schema.is_workspace_aware() {
            field_names.push("versionSource", "t3ver_oid");
        }
        let mut ancestor_id_map: IndexMap<i64, Vec<i64>> = IndexMap::new();
        let mut fetch_ids = ids.clone();
        if is_translatable {
            let translation_values = self.fetch_translation_values(table, &field_names, &ids)?;
            ancestor_id_map =
                build_element_ancestor_id_map(&field_names, translation_values.values());
            for ancestor_id in ancestor_id_map.keys() {
                if !fetch_ids.contains(ancestor_id) {
                    fetch_ids.push(*ancestor_id);
                }
            }
        }
        let dependent_elements = self.fetch_dependent_elements(table, &fetch_ids, &field_names)?;
        for dependent_element in dependent_elements {
            let mut dependent_id = get(&dependent_element, "uid")
                .cloned()
                .unwrap_or(Value::Null);
            if let Some(live_id) =
                get(&dependent_element, "t3ver_oid").filter(|value| value.to_bool())
            {
                dependent_id = live_id.clone();
            }
            let ancestor_id = if !is_translatable {
                Some(php::int_at(
                    &dependent_element,
                    field_names.get("origin").unwrap_or_default(),
                ))
            } else if php::int_at(
                &dependent_element,
                field_names.get("language").unwrap_or_default(),
            ) == desired_language
            {
                resolve_ancestor_id(&field_names, &dependent_element)
            } else {
                continue;
            };
            let Some(ancestor_id) = ancestor_id else {
                continue;
            };
            if ids.contains(&ancestor_id) {
                dependent_id_map.insert(ancestor_id, dependent_id);
            } else if let Some(chained_ids) = ancestor_id_map
                .get(&ancestor_id)
                .filter(|chained| !chained.is_empty())
                && let Some(first) = ids.iter().find(|id| chained_ids.contains(id))
            {
                dependent_id_map.insert(*first, dependent_id);
            }
        }
        Ok(dependent_id_map)
    }

    /// `fetchDependentElements()`: records pointing to the ids as parent or source, or as
    /// origin for tables that cannot be translated.
    fn fetch_dependent_elements(
        &self,
        table: &str,
        ids: &[i64],
        field_names: &FieldNames,
    ) -> Result<Vec<Array>, Error> {
        let mut dependent_elements = Vec::new();
        if ids.is_empty() {
            return Ok(dependent_elements);
        }
        let columns = field_names.columns();
        for chunk in ids.chunks(MAX_BIND_PARAMETERS) {
            let mut query = self.ctx.db.query_deleted_workspace(self.workspace);
            let zero = query.create_named_parameter(0);
            let uids = quote_integer_list(&query, chunk);
            let expr = query.expr();
            let language = non_empty(field_names.get("language"));
            let parent = non_empty(field_names.get("parent"));
            let predicates = if let (Some(language), Some(parent)) = (language, parent) {
                let mut ancestor_predicates =
                    vec![expr.in_list(parent, std::slice::from_ref(&uids))];
                if let Some(source) = non_empty(field_names.get("source")) {
                    ancestor_predicates.push(expr.in_list(source, std::slice::from_ref(&uids)));
                }
                vec![
                    expr.gt(language, &zero),
                    expr.gt(parent, &zero),
                    expr.or(ancestor_predicates),
                ]
            } else if let Some(origin) = non_empty(field_names.get("origin")) {
                vec![expr.in_list(origin, &[uids])]
            } else {
                return Err(Error::exception(
                    "InvalidArgumentException",
                    1487192370,
                    "Invalid combination of query field names given",
                ));
            };
            query.select(&columns).from(table, None);
            for predicate in predicates {
                query.and_where(predicate);
            }
            dependent_elements.extend(self.ctx.db.fetch_all(&query)?);
        }
        Ok(dependent_elements)
    }

    /// `mapToLiveIds()`.
    fn map_to_live_ids(&mut self, table: &str, ids: Vec<Value>) -> Result<Vec<Value>, Error> {
        if self.workspace == 0 {
            return Ok(ids);
        }
        let ctx = self.ctx;
        let version_map = self.version_map(table);
        version_map.update(ctx, &filter_numeric_ids(&ids))?;
        Ok(ids
            .into_iter()
            .map(|id| {
                if php::can_be_interpreted_as_integer(&id) {
                    Value::Int(version_map.live_id(php::int(&id)))
                } else {
                    id
                }
            })
            .collect())
    }

    /// `applyLocalizationReferences()`: language, parent and source of a new translation.
    fn apply_localization_references(
        &self,
        table: &str,
        from_id: &Value,
        language: i64,
        field_names: &ReferenceFieldNames,
        mut data: Array,
    ) -> Array {
        if language == 0 {
            return data;
        }
        data.insert(field_names.language.clone().unwrap_or_default(), language);
        let parent = field_names.parent.clone().unwrap_or_default();
        if php::empty(get(&data, &parent)) {
            data.insert(parent, from_id.clone());
        }
        if let Some(source) = non_empty(field_names.source.as_deref()) {
            data.insert(source, from_id.clone());
        }
        for field_name in self.field_names_to_be_handled(table) {
            data.remove(&Key::from(field_name.as_str()));
        }
        data
    }

    /// `prefixLanguageTitle()`: `TCEMAIN.translateToMessage` before the values of
    /// `l10n_mode = prefixLangTitle` fields.
    fn prefix_language_title(
        &self,
        table: &str,
        from_id: &Value,
        language: i64,
        mut data: Array,
    ) -> Result<Array, Error> {
        let prefix_language_title_field_names = self.prefix_language_title_field_names(table);
        let prefix_field_names: Vec<String> = data
            .iter()
            .map(|(key, _)| key_string(key))
            .filter(|field_name| prefix_language_title_field_names.contains(field_name))
            .collect();
        if prefix_field_names.is_empty() {
            return Ok(data);
        }
        let pid = get(&data, "pid").cloned().unwrap_or(Value::Null);
        let page_id = self
            .ctx
            .db
            .real_page_id(table, &Value::Int(php::int(from_id)), &pid)?
            .unwrap_or(0);
        let ts_config = self.ctx.tcemain(page_id)?;
        let translate_to_message = string_at(&ts_config, "translateToMessage");
        if translate_to_message.is_empty() {
            return Ok(data);
        }
        let mut table_related_config = php::array_at(&ts_config, "default.")
            .cloned()
            .unwrap_or_default();
        if let Some(overrule) = php::array_path(&ts_config, &["table.", &format!("{table}.")]) {
            merge_recursive_with_overrule(&mut table_related_config, overrule);
        }
        if php::bool_at(&table_related_config, "disablePrependAtCopy") {
            return Ok(data);
        }
        let language_title = self
            .ctx
            .site_by_page_id(page_id)?
            .and_then(|site| site.language(language).cloned())
            .map(|site_language| site_language.title.clone())
            .unwrap_or_default();
        let translate_to_message =
            sprintf(&self.ctx.label(&translate_to_message), &language_title)?;
        if translate_to_message.is_empty() {
            return Ok(data);
        }
        let translate_to_message = format!("[{translate_to_message}] ");
        let schema = self.schema(table);
        for prefix_field_name in prefix_field_names {
            let key = Key::from(prefix_field_name.as_str());
            let Some(field_content) = data.get(&key).filter(|value| !value.is_null()).cloned()
            else {
                continue;
            };
            let is_text = schema
                .as_ref()
                .and_then(|schema| schema.field(&prefix_field_name))
                .is_some_and(|field| field.field_type() == "text");
            let starts_with_tag = is_text
                && match &field_content {
                    Value::String(content) => content.starts_with(b"<"),
                    other => {
                        return Err(type_error(format!(
                            "str_starts_with(): Argument #1 ($haystack) must be of type string, {} given",
                            type_name(Some(other))
                        )));
                    }
                };
            let value = if starts_with_tag {
                let mut replacement = b"$1".to_vec();
                replacement.extend_from_slice(translate_to_message.as_bytes());
                match typo3_php::pcre::preg_replace(
                    b"/(<[^>]+>)/",
                    &replacement,
                    &php::bytes(&field_content),
                    1,
                ) {
                    Ok(replaced) => Value::String(replaced),
                    Err(_) => Value::Null,
                }
            } else {
                let mut prefixed = translate_to_message.as_bytes().to_vec();
                prefixed.extend_from_slice(&php::bytes(&field_content));
                Value::String(prefixed)
            };
            data.insert(key, value);
        }
        Ok(data)
    }

    /// `getFieldNamesForItemScope()`.
    fn field_names_for_item_scope(
        &self,
        item: &DataMapItem,
        scope: Scope,
        modified: bool,
    ) -> Vec<String> {
        match scope {
            Scope::Parent | Scope::Source => {
                if !State::is_applicable(&self.schema, &item.table) {
                    return Vec::new();
                }
                let state = if scope == Scope::Parent {
                    State::STATE_PARENT
                } else {
                    State::STATE_SOURCE
                };
                item.state
                    .as_ref()
                    .map(|item_state| item_state.filter_field_names(state, modified))
                    .unwrap_or_default()
            }
            Scope::Exclude => self.localization_mode_exclude_field_names(&item.table),
        }
    }

    /// `getLocalizationModeExcludeFieldNames()`.
    fn localization_mode_exclude_field_names(&self, table: &str) -> Vec<String> {
        self.schema(table)
            .map(|schema| {
                schema
                    .fields()
                    .filter(|field| {
                        matches!(get(&field.config, "l10n_mode"), Some(Value::String(mode)) if mode == b"exclude")
                            && field.field_type() != "none"
                    })
                    .map(|field| field.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `getFieldNamesToBeHandled()`.
    fn field_names_to_be_handled(&self, table: &str) -> Vec<String> {
        let mut field_names = State::field_names(&self.schema, table);
        field_names.extend(self.localization_mode_exclude_field_names(table));
        field_names
    }

    /// `getPrefixLanguageTitleFieldNames()`.
    fn prefix_language_title_field_names(&self, table: &str) -> Vec<String> {
        self.schema(table)
            .map(|schema| {
                schema
                    .fields()
                    .filter(|field| {
                        matches!(get(&field.config, "l10n_mode"), Some(Value::String(mode)) if mode == b"prefixLangTitle")
                            && field.is_type(&["input", "text", "email"])
                    })
                    .map(|field| field.name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `isRelationField()`: group, select and category fields with relations, inline and file
    /// fields.
    fn is_relation_field(&self, table: &str, field_name: &str) -> bool {
        let Some(field) = self
            .schema(table)
            .and_then(|schema| schema.field(field_name).cloned())
        else {
            return false;
        };
        let field_type = field.field_type();
        (field_type == "group" && !php::empty(get(&field.config, "allowed")))
            || ((field_type == "select" || field_type == "category")
                && self.schema.has(&string_at(&field.config, "foreign_table")))
            || self.is_reference_field(table, field_name)
    }

    /// `isReferenceField()`: inline and file fields.
    fn is_reference_field(&self, table: &str, field_name: &str) -> bool {
        let Some(field) = self
            .schema(table)
            .and_then(|schema| schema.field(field_name).cloned())
        else {
            return false;
        };
        field.is_type(&["inline", "file"])
            && self.schema.has(&string_at(&field.config, "foreign_table"))
    }

    /// `isApplicable()`: the table has synchronized or `l10n_mode = exclude` fields.
    fn is_applicable(&self, table: &str) -> bool {
        State::is_applicable(&self.schema, table)
            || (self
                .schema(table)
                .is_some_and(|schema| schema.is_language_aware())
                && !self.localization_mode_exclude_field_names(table).is_empty())
    }

    /// `getVersionToLiveIdMap()`.
    fn version_map(&mut self, table: &str) -> &mut VersionToLiveIdMap {
        let workspace = self.workspace;
        self.version_maps
            .entry(table.to_string())
            .or_insert_with(|| VersionToLiveIdMap::new(table, workspace))
    }

    fn field_config(&self, table: &str, field_name: &str) -> Array {
        self.schema(table)
            .and_then(|schema| schema.field(field_name).map(|field| field.config.clone()))
            .unwrap_or_default()
    }

    /// `BackendUtility::getRecordWSOL()` with a list of fields.
    fn record_wsol(
        &self,
        table: &str,
        uid: i64,
        fields: &[String],
    ) -> Result<Option<Array>, Error> {
        let fields: Vec<&str> = fields
            .iter()
            .map(|field| php::trim(field))
            .filter(|field| !field.is_empty())
            .collect();
        let mut internal_fields: Vec<&str> = Vec::new();
        for field in fields.iter().copied().chain(["uid", "pid"]) {
            if !internal_fields.contains(&field) {
                internal_fields.push(field);
            }
        }
        let mut row = self.ctx.db.get_record(
            table,
            &Value::Int(uid),
            Fields::List(&internal_fields),
            true,
        )?;
        self.ctx.db.workspace_ol(table, &mut row, self.workspace)?;
        Ok(row.map(|row| {
            row.iter()
                .filter(|(key, _)| {
                    let key = key_string(key);
                    fields.contains(&key.as_str()) || key.starts_with('_')
                })
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        }))
    }
}

/// `filterItemsByType()`.
fn filter_items_by_type(item_type: ItemType, items: &[Rc<DataMapItem>]) -> Vec<Rc<DataMapItem>> {
    items
        .iter()
        .filter(|item| item.item_type == item_type)
        .cloned()
        .collect()
}

/// `dependsOnItemInScope()`: the parent or source pointer of the translation is the item.
fn depends_on_item_in_scope(dependent: &DataMapItem, item: &DataMapItem, scope: Scope) -> bool {
    if dependent.item_type == ItemType::Parent {
        return false;
    }
    let pointer = php::bytes(if scope == Scope::Source {
        &dependent.source
    } else {
        &dependent.parent
    });
    pointer == php::bytes(&item.id.to_value()) || pointer == php::bytes(&item.live_id_value())
}

/// `uid`, `l10n_state`, `language`, `parent` and (if any) `source` of a language aware schema.
fn language_field_names(schema: &Schema) -> FieldNames {
    let mut field_names = FieldNames::default();
    field_names.push("uid", "uid");
    field_names.push("l10n_state", "l10n_state");
    if let Some(language) = schema.language() {
        field_names.push("language", language.language_field);
        field_names.push("parent", language.translation_origin_pointer_field);
        if let Some(source) = language.translation_source_field {
            field_names.push("source", source);
        }
    }
    field_names
}

/// `resolveAncestorId()`: the source, else the parent pointer, if not empty.
fn resolve_ancestor_id(field_names: &FieldNames, element: &Array) -> Option<i64> {
    for role in ["source", "parent"] {
        if let Some(field_name) = field_names.get(role)
            && let Some(value) = get(element, field_name).filter(|value| value.to_bool())
        {
            return Some(php::int(value));
        }
    }
    None
}

/// `buildElementAncestorIdMap()`: ancestor id → uids of its dependents.
fn build_element_ancestor_id_map<'e>(
    field_names: &FieldNames,
    elements: impl Iterator<Item = &'e Array>,
) -> IndexMap<i64, Vec<i64>> {
    let mut ancestor_id_map: IndexMap<i64, Vec<i64>> = IndexMap::new();
    for element in elements {
        if let Some(ancestor_id) = resolve_ancestor_id(field_names, element) {
            ancestor_id_map
                .entry(ancestor_id)
                .or_default()
                .push(php::int_at(element, "uid"));
        }
    }
    ancestor_id_map
}

/// `purgeDataMap()`: drops unprocessed `l10n_state` arrays and empty records and tables.
fn purge_data_map(data_map: &Array) -> Array {
    let state_key = Key::from("l10n_state");
    let mut purged = data_map.clone();
    for (table, id_values) in data_map.iter() {
        if let Value::Array(id_values) = id_values {
            for (id, values) in id_values.iter() {
                let mut values = values.clone();
                if let Value::Array(record) = &mut values
                    && matches!(record.get(&state_key), Some(Value::Array(_)))
                {
                    unset_nested(&mut purged, &[table.clone(), id.clone(), state_key.clone()]);
                    record.remove(&state_key);
                }
                if !values.to_bool() {
                    unset_nested(&mut purged, &[table.clone(), id.clone()]);
                }
            }
        }
        if purged.get(table).is_none_or(|value| !value.to_bool()) {
            purged.remove(table);
        }
    }
    purged
}

/// `ArrayUtility::mergeRecursiveWithOverrule()` with default flags, including `__UNSET`.
fn merge_recursive_with_overrule(original: &mut Array, overrule: &Array) {
    for (key, value) in overrule.iter() {
        if matches!(value, Value::String(unset) if unset == b"__UNSET") {
            original.remove(key);
            continue;
        }
        match original.get(key) {
            Some(Value::Array(existing)) => {
                if let Value::Array(inner) = value {
                    let mut merged = existing.clone();
                    merge_recursive_with_overrule(&mut merged, inner);
                    original.insert(key.clone(), merged);
                }
            }
            _ => original.insert(key.clone(), value.clone()),
        }
    }
}

/// `getAutoVersionId()` of the local DataHandler.
fn auto_version_id(auto_version_id_map: &Array, table: &str, id: &Value) -> Option<i64> {
    nested(auto_version_id_map, &[Key::from(table), key_of(id)])
        .filter(|value| !value.is_null())
        .map(|value| php::int(&Value::from(php::trim(&php::string(value)))))
}

/// `sprintf($format, $argument)`; throws like PHP for invalid formats.
fn sprintf(format: &str, argument: &str) -> Result<String, Error> {
    typo3_php::format::sprintf(
        format.as_bytes(),
        &[Value::from(argument)],
        FormatArguments::Variadic,
        &mut Warnings(&mut Vec::new()),
    )
    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    .map_err(|error| Error::exception(&error.class, 0, error.message))
}

/// A `$tableName . ':' . $id` identifier of `$allItems`.
fn identifier(table: &str, id: &Key) -> String {
    format!("{table}:{}", key_string(id))
}

/// A value as array key, like PHP converts it.
fn key_of(value: &Value) -> Key {
    match value {
        Value::Int(i) => Key::Int(*i),
        Value::String(bytes) => Key::from_bytes(bytes),
        Value::Bool(b) => Key::Int(i64::from(*b)),
        Value::Float(f) => Key::Int(*f as i64),
        _ => Key::String(Vec::new()),
    }
}

/// `filterNumericIds()`.
fn filter_numeric_ids(ids: &[Value]) -> Vec<i64> {
    ids.iter()
        .filter(|id| php::can_be_interpreted_as_integer(id))
        .map(php::int)
        .collect()
}

/// `array_diff()`: the values of `a` whose string is not one of `b`.
fn array_diff(a: &[Value], b: &[Value]) -> Vec<Value> {
    let excluded: Vec<Vec<u8>> = b.iter().map(php::bytes).collect();
    a.iter()
        .filter(|value| !excluded.contains(&php::bytes(value)))
        .cloned()
        .collect()
}

/// `array_unique()`: the first of values with the same string.
fn unique(values: Vec<Value>) -> Vec<Value> {
    let mut seen: Vec<Vec<u8>> = Vec::new();
    values
        .into_iter()
        .filter(|value| {
            let string = php::bytes(value);
            let new = !seen.contains(&string);
            if new {
                seen.push(string);
            }
            new
        })
        .collect()
}

/// `implode(',', array_values($ids))`.
fn implode(ids: &Array) -> String {
    ids.values().map(php::string).collect::<Vec<_>>().join(",")
}

/// `QueryBuilder::quoteArrayBasedValueListToIntegerList()`.
fn quote_integer_list(query: &typo3_database::QueryBuilder<'_>, ids: &[i64]) -> String {
    ids.iter()
        .map(|id| query.expr().literal(&id.to_string()))
        .collect::<Vec<_>>()
        .join(",")
}

/// `[$field => $value]`.
fn single(field_name: &str, value: impl Into<Value>) -> Array {
    let mut values = Array::new();
    values.insert(field_name, value);
    values
}

/// `!empty($name)` of a field name.
fn non_empty(name: Option<&str>) -> Option<&str> {
    name.filter(|name| !name.is_empty() && *name != "0")
}

/// `$array[$k1][$k2]...`.
fn nested<'m>(array: &'m Array, keys: &[Key]) -> Option<&'m Value> {
    let (first, rest) = keys.split_first()?;
    let mut value = array.get(first)?;
    for key in rest {
        let Value::Array(inner) = value else {
            return None;
        };
        value = inner.get(key)?;
    }
    Some(value)
}

/// The record `$map[$table][$id]`, if it is an array.
fn record<'m>(map: &'m Array, table: &str, id: &Key) -> Option<&'m Array> {
    match nested(map, &[Key::from(table), id.clone()]) {
        Some(Value::Array(values)) => Some(values),
        _ => None,
    }
}

/// `$array[$k1][$k2]... = $value`, creating arrays on the way.
fn set_nested(array: &mut Array, keys: &[Key], value: Value) {
    let Some((first, rest)) = keys.split_first() else {
        return;
    };
    if rest.is_empty() {
        array.insert(first.clone(), value);
        return;
    }
    let mut inner = match array.get(first) {
        Some(Value::Array(inner)) => inner.clone(),
        _ => Array::new(),
    };
    if array.get(first).is_some() {
        array.insert(first.clone(), Value::Null);
    }
    set_nested(&mut inner, rest, value);
    array.insert(first.clone(), inner);
}

/// `unset($array[$k1][$k2]...)`.
fn unset_nested(array: &mut Array, keys: &[Key]) {
    match keys {
        [] => {}
        [last] => {
            array.remove(last);
        }
        [first, rest @ ..] => {
            let Some(Value::Array(inner)) = array.get(first) else {
                return;
            };
            let mut inner = inner.clone();
            array.insert(first.clone(), Value::Null);
            unset_nested(&mut inner, rest);
            array.insert(first.clone(), inner);
        }
    }
}

/// A string argument of a function with a `string` parameter under `strict_types`.
fn string_argument(value: &Value, function: &str) -> Result<String, Error> {
    match value {
        Value::String(bytes) => Ok(String::from_utf8_lossy(bytes).into_owned()),
        other => Err(type_error(format!(
            "{function}(): Argument #2 ($string) must be of type string, {} given",
            type_name(Some(other))
        ))),
    }
}

fn type_name(value: Option<&Value>) -> &'static str {
    match value {
        None | Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "bool",
        Some(Value::Int(_)) => "int",
        Some(Value::Float(_)) => "float",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn type_error(message: impl Into<String>) -> Error {
    Error::exception("TypeError", 0, message)
}

fn runtime_exception(code: i64, message: impl Into<String>) -> Error {
    Error::exception("RuntimeException", code, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> SchemaFactory {
        let tca = typo3_core::Tca::from_json(
            r#"{
                "tt_content": {
                    "ctrl": {
                        "languageField": "sys_language_uid",
                        "transOrigPointerField": "l18n_parent",
                        "translationSource": "l10n_source"
                    },
                    "columns": {
                        "sys_language_uid": {"config": {"type": "language"}},
                        "l18n_parent": {"config": {"type": "group", "allowed": "tt_content"}},
                        "l10n_source": {"config": {"type": "passthrough"}},
                        "header": {"config": {"type": "input", "behaviour": {"allowLanguageSynchronization": true}}},
                        "bodytext": {"config": {"type": "text", "behaviour": {"allowLanguageSynchronization": true}}},
                        "subheader": {"config": {"type": "input"}}
                    }
                },
                "pages": {
                    "ctrl": {},
                    "columns": {
                        "title": {"config": {"type": "input", "behaviour": {"allowLanguageSynchronization": true}}}
                    }
                }
            }"#,
        )
        .unwrap();
        SchemaFactory::new(&tca)
    }

    fn content_field_names() -> FieldNames {
        let mut field_names = FieldNames::default();
        field_names.push("uid", "uid");
        field_names.push("l10n_state", "l10n_state");
        field_names.push("language", "sys_language_uid");
        field_names.push("parent", "l18n_parent");
        field_names.push("source", "l10n_source");
        field_names
    }

    fn array(json: &str) -> Array {
        match php::json_decode(json) {
            Some(Value::Array(array)) => array,
            _ => Array::new(),
        }
    }

    #[test]
    fn state_from_json_keeps_known_fields_and_defaults_to_parent() {
        let schema = schema();
        let state = State::from_json_with(
            &schema,
            "tt_content",
            Some(r#"{"bodytext":"custom","unknown":"source","header":"invalid"}"#),
        )
        .unwrap();
        assert_eq!(
            state.to_json(),
            r#"{"bodytext":"custom","header":"parent"}"#
        );
        assert!(state.is_custom_state("bodytext"));
        assert!(state.is_parent_state("header"));
        assert!(!state.is_custom_state("subheader"));
        assert!(state.is_undefined("subheader"));
        assert_eq!(
            state.filter_field_names(State::STATE_PARENT, false),
            ["header"]
        );
        assert_eq!(state.modified_field_names(), ["header"]);
    }

    #[test]
    fn state_json_round_trip_is_unmodified() {
        let schema = schema();
        let state = State::from_json_with(&schema, "tt_content", None).unwrap();
        assert_eq!(
            state.to_json(),
            r#"{"header":"parent","bodytext":"parent"}"#
        );
        assert!(state.is_modified());
        let again = State::from_json_with(&schema, "tt_content", Some(&state.to_json())).unwrap();
        assert_eq!(again.to_json(), state.to_json());
        assert!(!again.is_modified());
        assert!(
            matches!(again.export(), Value::String(json) if json == state.to_json().as_bytes())
        );
    }

    #[test]
    fn state_is_only_applicable_to_language_aware_tables_with_synchronized_fields() {
        let schema = schema();
        assert!(State::from_json_with(&schema, "pages", Some("{}")).is_none());
        assert!(State::create(&schema, "tx_unknown").is_none());
        assert_eq!(
            State::field_names(&schema, "tt_content"),
            ["header", "bodytext"]
        );
    }

    #[test]
    fn state_updates_are_not_validated() {
        let schema = schema();
        let mut state = State::create(&schema, "tt_content").unwrap();
        state.update(&array(r#"{"header":"custom","subheader":"custom"}"#));
        state.update_states(State::STATE_PARENT, State::STATE_SOURCE);
        assert_eq!(
            state.to_json(),
            r#"{"header":"custom","bodytext":"source"}"#
        );
        state.update(&array(r#"{"bodytext":"anything"}"#));
        assert_eq!(
            state.state("bodytext").map(php::string).as_deref(),
            Some("anything")
        );
        assert!(
            state
                .filter_field_names(State::STATE_SOURCE, false)
                .is_empty()
        );
    }

    #[test]
    fn item_type_compares_parent_and_source_strictly() {
        let schema = schema();
        let field_names = content_field_names();
        let build = |suggested: &str, persisted: &str| {
            DataMapItem::build(
                &schema,
                "tt_content",
                Key::Int(10),
                &array(suggested),
                &array(persisted),
                &field_names,
            )
            .unwrap()
            .item_type
        };
        assert_eq!(build(r#"{"sys_language_uid":0}"#, "{}"), ItemType::Parent);
        assert_eq!(
            build(
                r#"{"sys_language_uid":1,"l18n_parent":5}"#,
                r#"{"l10n_source":5}"#
            ),
            ItemType::DirectChild
        );
        assert_eq!(
            build(
                r#"{"sys_language_uid":1,"l18n_parent":"5"}"#,
                r#"{"l10n_source":5}"#
            ),
            ItemType::GrandChild
        );
        assert_eq!(
            build(
                r#"{"sys_language_uid":2,"l18n_parent":5,"l10n_source":0}"#,
                "{}"
            ),
            ItemType::DirectChild
        );
        assert_eq!(
            build(
                r#"{"sys_language_uid":2,"l18n_parent":"tt_content_5","l10n_source":"tt_content_6"}"#,
                "{}"
            ),
            ItemType::GrandChild
        );
    }

    #[test]
    fn new_grand_child_turns_custom_states_into_source_states() {
        let schema = schema();
        let item = DataMapItem::build(
            &schema,
            "tt_content",
            Key::from("NEW1"),
            &array(r#"{"sys_language_uid":2,"l18n_parent":5,"l10n_source":6,"l10n_state":"{\"header\":\"custom\"}"}"#),
            &Array::new(),
            &content_field_names(),
        )
        .unwrap();
        assert!(item.new);
        assert_eq!(item.item_type, ItemType::GrandChild);
        assert_eq!(
            item.state.unwrap().to_json(),
            r#"{"header":"source","bodytext":"parent"}"#
        );
    }

    #[test]
    fn ids_are_extracted_like_upstream() {
        assert!(matches!(extract_id(Value::Int(5)).unwrap(), Value::Int(5)));
        assert_eq!(
            php::string(&extract_id(Value::from("tt_content_13")).unwrap()),
            "13"
        );
        assert_eq!(
            php::string(&extract_id(Value::from("NEW_1")).unwrap()),
            "NEW_1"
        );
        assert_eq!(php::string(&extract_id(Value::from("")).unwrap()), "");
        assert!(extract_id(Value::Float(1.0)).is_err());
        assert!(matches!(
            resolve_relation_id("tt_content", "tt_content_13"),
            Value::Int(13)
        ));
        assert!(matches!(
            resolve_relation_id("tt_content", "pages_13"),
            Value::String(_)
        ));
        assert!(matches!(
            resolve_relation_id("tt_content", "13"),
            Value::String(_)
        ));
        assert_eq!(split_table_uid(b"tx_a_b_7"), (&b"tx_a_b"[..], &b"7"[..]));
    }

    #[test]
    fn purge_drops_state_arrays_and_empty_records() {
        let data_map = array(
            r#"{"tt_content":{"1":{"l10n_state":{"header":"custom"}},"2":{"header":"x","l10n_state":{}}},"pages":{"3":[]}}"#,
        );
        let purged = purge_data_map(&data_map);
        assert_eq!(
            php::json_encode(&Value::Array(purged)).unwrap(),
            r#"{"tt_content":{"2":{"header":"x"}}}"#
        );
    }

    #[test]
    fn modify_detection_compares_values_as_strings() {
        assert_eq!(
            array_diff(
                &[Value::Int(1), Value::from("2"), Value::from("NEW3")],
                &[Value::from("1"), Value::Int(2)]
            )
            .len(),
            1
        );
        assert_eq!(
            unique(vec![Value::Int(4), Value::from("4"), Value::from("NEW1")]).len(),
            2
        );
    }
}
