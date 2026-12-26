//! The items of select and category trees when `selectTreeCompileItems` is set (the AJAX request
//! of the tree element): `TreeDataProviderFactory`, `DatabaseTreeDataProvider` with the
//! `ModifyTreeDataEvent` listener `CategoryPermissionsAspect`, and `ArrayTreeRenderer`.

use std::collections::HashMap;

use indexmap::IndexMap;
use typo3_backend_utility::php::{htmlspecialchars, in_list, int_explode};
use typo3_fluid_typo3::icon::IconSize;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use super::item_value;
use crate::Error;
use crate::form_engine::{FormData, FormEngine, array_of, filled, string_of};
use crate::php::{to_int, to_string};

fn loose_equals(a: &Value, b: &Value) -> bool {
    typo3_php::compare::equals(a, b, &mut typo3_php::Warnings(&mut Vec::new()))
}

fn invalid_argument(code: i64, message: &str) -> Error {
    Error::exception("InvalidArgumentException", code, message)
}

/// `TreeNode` as `DatabaseTreeDataProvider` builds it: the uid, the row it already fetched and
/// the child nodes (`null` or a collection, possibly empty).
#[derive(Clone)]
struct TreeNode {
    id: i64,
    data: Array,
    children: Option<Vec<TreeNode>>,
}

#[derive(PartialEq)]
enum LookupMode {
    Children,
    Parent,
}

/// The state of a `DatabaseTreeDataProvider`.
struct TreeDataProvider {
    table: String,
    lookup_mode: LookupMode,
    lookup_field: String,
    unselectable_items_include_descendants: bool,
    column_configuration: Array,
    starting_points: Vec<i64>,
    level_maximum: i64,
    non_selectable_level_list: String,
    selected_list: String,
    item_white_list: Vec<i64>,
    item_unselectable_list: Vec<Value>,
    available_items: IndexMap<i64, Array>,
    node_sort_values: HashMap<i64, usize>,
    id_cache: Vec<i64>,
    available_item_uids_by_relation: HashMap<String, HashMap<i64, Vec<i64>>>,
}

impl FormEngine<'_, '_, '_> {
    /// `TcaSelectTreeItems::addData()` for a field when `selectTreeCompileItems` is set: the field
    /// configuration with the static items followed by the rendered tree as items.
    pub(super) fn compile_select_tree_items(
        &self,
        r: &FormData,
        field: &str,
        mut field_config: Array,
    ) -> Result<Array, Error> {
        let table = r.table();
        let selected = match r.at(&["databaseRow", field]) {
            Some(Value::Array(values)) => values.clone(),
            _ => Array::new(),
        };
        let mut final_items = Array::new();
        let items_from_tca =
            self.sanitize_item_array(field_config.at(&["config", "items"]), &table, field)?;
        let mut final_page_ts_config_items = Array::new();
        for item in self
            .add_items_from_page_ts_config(r, field, Array::new())
            .values()
        {
            let mut item = match item {
                Value::Array(item) => item.clone(),
                _ => Array::new(),
            };
            if let Some(icon) = item.get(&Key::from("icon")).filter(|icon| !icon.is_null()) {
                let markup = self
                    .shell
                    .scope
                    .backend
                    .icon_factory
                    .get_icon(&to_string(icon), IconSize::Small, None, None)
                    .map_err(crate::view::fluid_error)?
                    .markup(Some("inline"))
                    .map_err(crate::view::fluid_error)?;
                item.insert("icon", markup);
            }
            final_page_ts_config_items.push(item);
        }
        if !items_from_tca.is_empty() || !final_page_ts_config_items.is_empty() {
            let items_from_tca = self.remove_items_by_keep_items(r, field, items_from_tca);
            let mut static_items =
                typo3_php::array::array_merge(&[&items_from_tca, &final_page_ts_config_items]);
            static_items = self.remove_items_by_remove_items(r, field, static_items);
            static_items = self.remove_items_by_user_language(r, field, static_items);
            static_items = self.remove_items_by_user_auth_mode(r, field, static_items);
            static_items = self.remove_items_by_doktype_user_restriction(r, field, static_items);
            let config = array_of(&field_config, "config");
            if filled(&config, "itemsProcFunc") || filled(&config, "itemsProcessors") {
                static_items = self.resolve_items_processor_function(r, field, static_items)?;
                let mut config = config;
                config.remove(&Key::from("itemsProcFunc"));
                config.remove(&Key::from("itemsProcessors"));
                field_config.insert("config", config);
            }
            static_items = self.translate_labels(r, static_items, field)?;
            static_items = self.add_icon_from_alt_icons(r, static_items, field);
            for item in static_items.values() {
                let Value::Array(item) = item else {
                    continue;
                };
                let value = item_value(&Value::Array(item.clone()));
                if matches!(&value, Value::String(s) if s == b"--div--") {
                    continue;
                }
                let mut tree_item = Array::new();
                tree_item.insert("identifier", value.clone());
                tree_item.insert(
                    "name",
                    item.get(&Key::from("label"))
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                tree_item.insert(
                    "icon",
                    item.get(&Key::from("icon"))
                        .filter(|icon| !icon.is_null())
                        .cloned()
                        .unwrap_or_else(|| Value::from("")),
                );
                tree_item.insert("iconOverlay", "");
                tree_item.insert("depth", 0);
                tree_item.insert("hasChildren", false);
                tree_item.insert("selectable", true);
                tree_item.insert(
                    "checked",
                    selected.values().any(|v| loose_equals(&value, v)),
                );
                final_items.push(tree_item);
            }
        }
        let mut dynamic_items = self.add_items_from_foreign_table(r, field, Array::new())?;
        dynamic_items = self.remove_items_by_keep_items(r, field, dynamic_items);
        dynamic_items = self.remove_items_by_remove_items(r, field, dynamic_items);
        dynamic_items = self.remove_items_by_user_language(r, field, dynamic_items);
        dynamic_items = self.remove_items_by_user_auth_mode(r, field, dynamic_items);
        dynamic_items = self.remove_items_by_doktype_user_restriction(r, field, dynamic_items);
        let mut white_list = Vec::new();
        let mut available_items = IndexMap::new();
        for item in dynamic_items.values() {
            let uid = to_int(&item_value(item));
            if uid > 0 {
                white_list.push(uid);
            }
            if let Value::Array(item) = item
                && let Some(Value::Array(row)) = item.get(&Key::from("_row"))
            {
                available_items.insert(
                    to_int(row.get(&Key::from("uid")).unwrap_or(&Value::Null)),
                    row.clone(),
                );
            }
        }
        let tree = self.render_tree(
            &array_of(&field_config, "config"),
            &table,
            field,
            &r.array(&["databaseRow"]),
            &selected,
            available_items,
            white_list,
        )?;
        field_config.set_at(
            &["config", "items"],
            typo3_php::array::array_merge(&[&final_items, &tree]),
        );
        Ok(field_config)
    }

    /// `TcaCategory::addData()` for a field when `selectTreeCompileItems` is set: the rendered
    /// tree of the categories.
    pub(super) fn compile_category_tree_items(
        &self,
        r: &FormData,
        field: &str,
    ) -> Result<Array, Error> {
        let mut dynamic_items = self.add_items_from_foreign_table(r, field, Array::new())?;
        dynamic_items = self.remove_items_by_keep_items(r, field, dynamic_items);
        dynamic_items = self.remove_items_by_remove_items(r, field, dynamic_items);
        let white_list = dynamic_items
            .values()
            .map(|item| to_int(&item_value(item)))
            .filter(|uid| *uid > 0)
            .collect();
        let mut available_items = IndexMap::new();
        for item in dynamic_items.values() {
            if let Value::Array(item) = item
                && let Some(Value::Array(row)) = item.get(&Key::from("_row"))
            {
                available_items.insert(
                    to_int(row.get(&Key::from("uid")).unwrap_or(&Value::Null)),
                    row.clone(),
                );
            }
        }
        let selected = match r.at(&["databaseRow", field]) {
            Some(Value::Array(values)) => values.clone(),
            _ => Array::new(),
        };
        self.render_tree(
            &r.array(&["processedTca", "columns", field, "config"]),
            &r.table(),
            field,
            &r.array(&["databaseRow"]),
            &selected,
            available_items,
            white_list,
        )
    }

    /// `TreeDataProviderFactory::getDataProvider()`, `initializeTreeData()` and the rendering of
    /// a `TableConfigurationTree` with the `ArrayTreeRenderer`.
    #[allow(clippy::too_many_arguments)]
    fn render_tree(
        &self,
        config: &Array,
        table: &str,
        field: &str,
        current_value: &Array,
        selected: &Array,
        available_items: IndexMap<i64, Array>,
        white_list: Vec<i64>,
    ) -> Result<Array, Error> {
        let mut provider = self.tree_data_provider(config, table, field, current_value)?;
        provider.selected_list = selected
            .values()
            .map(to_string)
            .collect::<Vec<_>>()
            .join(",");
        provider.available_items = available_items;
        provider.item_white_list = white_list;
        let mut root = self.initialize_tree_data(&mut provider)?;
        self.add_user_permissions_to_category_tree_data(&provider, &mut root)?;
        let mut items = Array::new();
        self.render_node(&provider, &root, 0, &mut items)?;
        Ok(items)
    }

    /// `TreeDataProviderFactory::getDataProvider()` with `configureDatabaseTreeDataProvider()`.
    fn tree_data_provider(
        &self,
        config: &Array,
        table: &str,
        field: &str,
        current_value: &Array,
    ) -> Result<TreeDataProvider, Error> {
        let Some(Value::Array(tree_config)) = config.get(&Key::from("treeConfig")) else {
            return Err(invalid_argument(
                1288215890,
                "TCA Tree configuration is invalid: \"treeConfig\" array is missing",
            ));
        };
        if filled(tree_config, "dataProvider") {
            return Err(Error::unsupported("custom data providers of trees"));
        }
        if string_of(config, "type") == "folder" {
            return Err(invalid_argument(
                1288215892,
                "TCA Tree configuration is invalid: tree for \"type=folder\" not implemented yet",
            ));
        }
        let Some(foreign_table) = config
            .get(&Key::from("foreign_table"))
            .filter(|v| !v.is_null())
            .map(to_string)
        else {
            return Err(invalid_argument(
                1288215888,
                "TCA Tree configuration is invalid: \"foreign_table\" not set",
            ));
        };
        let mut provider = TreeDataProvider {
            table: foreign_table.clone(),
            lookup_mode: LookupMode::Children,
            lookup_field: String::new(),
            unselectable_items_include_descendants: false,
            column_configuration: Array::new(),
            starting_points: vec![0],
            level_maximum: 4,
            non_selectable_level_list: "0".into(),
            selected_list: String::new(),
            item_white_list: Vec::new(),
            item_unselectable_list: Vec::new(),
            available_items: IndexMap::new(),
            node_sort_values: HashMap::new(),
            id_cache: Vec::new(),
            available_item_uids_by_relation: HashMap::new(),
        };
        if foreign_table == table {
            let live = to_int(
                current_value
                    .get(&Key::from("t3ver_oid"))
                    .unwrap_or(&Value::Null),
            );
            provider.item_unselectable_list = vec![if live > 0 {
                Value::Int(live)
            } else {
                current_value
                    .get(&Key::from("uid"))
                    .cloned()
                    .unwrap_or(Value::Null)
            }];
        }
        let isset = |key: &str| {
            tree_config
                .get(&Key::from(key))
                .is_some_and(|v| !v.is_null())
        };
        if isset("childrenField") {
            provider.lookup_mode = LookupMode::Children;
            provider.lookup_field = string_of(tree_config, "childrenField");
        } else if isset("parentField") {
            provider.lookup_mode = LookupMode::Parent;
            provider.lookup_field = string_of(tree_config, "parentField");
            if foreign_table == table && field == provider.lookup_field {
                provider.unselectable_items_include_descendants = true;
            }
        } else {
            return Err(invalid_argument(
                1288215889,
                "TCA Tree configuration is invalid: neither \"childrenField\" nor \"parentField\" is set",
            ));
        }
        if isset("startingPoints") {
            let mut points = Vec::new();
            for point in int_explode(&string_of(tree_config, "startingPoints"), false) {
                if !points.contains(&point) {
                    points.push(point);
                }
            }
            provider.starting_points = points;
        }
        if let Some(max_levels) = tree_config
            .at(&["appearance", "maxLevels"])
            .filter(|v| !v.is_null())
        {
            provider.level_maximum = to_int(max_levels);
        }
        if let Some(levels) = tree_config
            .at(&["appearance", "nonSelectableLevels"])
            .filter(|v| !v.is_null())
        {
            provider.non_selectable_level_list = to_string(levels);
        } else if isset("startingPoints") {
            provider.non_selectable_level_list =
                if string_of(tree_config, "startingPoints").contains(',') {
                    "0".into()
                } else {
                    String::new()
                };
        }
        Ok(provider)
    }

    /// `DatabaseTreeDataProvider::initializeTreeData()` with `loadTreeData()`.
    fn initialize_tree_data(&self, provider: &mut TreeDataProvider) -> Result<TreeNode, Error> {
        let Some(tca) = self.tca(&provider.table) else {
            return Err(Error::unsupported(format!(
                "a tree of the table {} without TCA",
                provider.table
            )));
        };
        provider.node_sort_values = provider
            .item_white_list
            .iter()
            .enumerate()
            .map(|(index, uid)| (*uid, index))
            .collect();
        provider.available_item_uids_by_relation.clear();
        provider.column_configuration = match tca.at(&["columns", &provider.lookup_field, "config"])
        {
            Some(Value::Array(config)) => config.clone(),
            _ => Array::new(),
        };
        if provider
            .column_configuration
            .get(&Key::from("foreign_table"))
            .is_some_and(|foreign| !foreign.is_null() && to_string(foreign) != provider.table)
        {
            return Err(invalid_argument(
                1290944650,
                "TCA Tree configuration is invalid: tree for different node-Tables is not implemented yet",
            ));
        }
        if provider.unselectable_items_include_descendants
            && provider.lookup_mode == LookupMode::Parent
        {
            self.add_descendants_to_item_unselectable_list(provider)?;
        }
        let starting_points = if provider.starting_points.is_empty() {
            vec![0]
        } else {
            provider.starting_points.clone()
        };
        let mut root = TreeNode {
            id: 0,
            data: Array::new(),
            children: None,
        };
        if let [starting_point] = starting_points[..] {
            root.id = starting_point;
            if provider.level_maximum >= 1 {
                root.children = self.children_of(provider, starting_point, 1)?;
            }
        } else {
            let mut collection = Vec::new();
            for starting_point in starting_points {
                let mut node = TreeNode {
                    id: starting_point,
                    data: Array::new(),
                    children: None,
                };
                if provider.level_maximum >= 1 {
                    node.children = self.children_of(provider, starting_point, 1)?;
                }
                collection.push(node);
            }
            root.children = Some(collection);
        }
        Ok(root)
    }

    /// `addDescendantsToItemUnselectableList()`.
    fn add_descendants_to_item_unselectable_list(
        &self,
        provider: &mut TreeDataProvider,
    ) -> Result<(), Error> {
        let mut to_process: Vec<i64> = Vec::new();
        let mut processed: Vec<i64> = Vec::new();
        for uid in &provider.item_unselectable_list {
            if typo3_backend_utility::php::can_be_interpreted_as_integer(uid) && to_int(uid) > 0 {
                to_process.push(to_int(uid));
                processed.push(to_int(uid));
            }
        }
        let mut descendants = Vec::new();
        while !to_process.is_empty() {
            let uid = to_process.remove(0);
            let row = match provider.available_items.get(&uid) {
                Some(row) => row.clone(),
                None => self.tree_record(&provider.table, uid)?,
            };
            if row.is_empty() {
                continue;
            }
            let mut child_uids = self.children_uids_from_parent_relation(provider, &row)?;
            if !provider.available_items.is_empty() {
                child_uids
                    .extend(self.children_uids_from_parent_relation_in_database(provider, &row)?);
            }
            for child in child_uids {
                if child > 0 && !processed.contains(&child) {
                    processed.push(child);
                    descendants.push(child);
                    to_process.push(child);
                }
            }
        }
        provider
            .item_unselectable_list
            .extend(descendants.into_iter().map(Value::Int));
        Ok(())
    }

    /// `BackendUtility::getRecord($table, $uid, '*', '', false)`.
    fn tree_record(&self, table: &str, uid: i64) -> Result<Array, Error> {
        Ok(typo3_backend_utility::record::get_record(
            &self.utility,
            table,
            &Value::Int(uid),
            "*",
            "",
            false,
        )?
        .unwrap_or_default())
    }

    /// `getChildrenUidsFromParentRelationInDatabase()`.
    fn children_uids_from_parent_relation_in_database(
        &self,
        provider: &TreeDataProvider,
        row: &Array,
    ) -> Result<Vec<i64>, Error> {
        let mut relation_field = provider.lookup_field.clone();
        if is_relation_type(&provider.column_configuration) {
            if filled(&provider.column_configuration, "MM") {
                return Ok(Vec::new());
            }
            if filled(&provider.column_configuration, "foreign_field") {
                relation_field = string_of(&provider.column_configuration, "foreign_field");
            }
        }
        self.list_field_query(
            provider,
            &relation_field,
            to_int(row.get(&Key::from("uid")).unwrap_or(&Value::Null)),
        )
    }

    /// `getChildrenOf()`.
    fn children_of(
        &self,
        provider: &mut TreeDataProvider,
        id: i64,
        level: i64,
    ) -> Result<Option<Vec<TreeNode>>, Error> {
        let mut node_data = Array::new();
        if id != 0 {
            node_data = match provider.available_items.get(&id) {
                Some(row) => row.clone(),
                None => self.tree_record(&provider.table, id)?,
            };
        }
        if node_data.is_empty() {
            node_data.insert("uid", 0);
            node_data.insert(provider.lookup_field.as_str(), "");
        }
        let children = self.related_records(provider, &node_data)?;
        if children.is_empty() {
            return Ok(None);
        }
        let mut storage = Vec::new();
        for child in children {
            let mut node = TreeNode {
                id: child,
                data: provider
                    .available_items
                    .get(&child)
                    .cloned()
                    .unwrap_or_default(),
                children: None,
            };
            if level < provider.level_maximum {
                node.children = self.children_of(provider, child, level + 1)?;
            }
            storage.push(node);
        }
        Ok(Some(storage))
    }

    /// `getRelatedRecords()`.
    fn related_records(
        &self,
        provider: &mut TreeDataProvider,
        row: &Array,
    ) -> Result<Vec<i64>, Error> {
        let children = if provider.lookup_mode == LookupMode::Parent {
            self.children_uids_from_parent_relation(provider, row)?
        } else {
            self.children_uids_from_children_relation(provider, row)?
        };
        let mut allowed = Vec::new();
        for child in children {
            if !provider.id_cache.contains(&child) && provider.item_white_list.contains(&child) {
                allowed.push(child);
            }
        }
        provider.id_cache.extend(allowed.iter().copied());
        Ok(allowed)
    }

    /// `getChildrenUidsFromParentRelation()`.
    fn children_uids_from_parent_relation(
        &self,
        provider: &mut TreeDataProvider,
        row: &Array,
    ) -> Result<Vec<i64>, Error> {
        let uid = to_int(row.get(&Key::from("uid")).unwrap_or(&Value::Null));
        let mut relation_field = provider.lookup_field.clone();
        if is_relation_type(&provider.column_configuration) {
            if filled(&provider.column_configuration, "MM") {
                return Err(Error::unsupported("trees with an MM parent relation"));
            }
            if filled(&provider.column_configuration, "foreign_field") {
                relation_field = string_of(&provider.column_configuration, "foreign_field");
            }
        }
        if !provider.available_items.is_empty() {
            return Ok(available_item_uids_related_to(
                provider,
                &relation_field,
                uid,
            ));
        }
        self.list_field_query(provider, &relation_field, uid)
    }

    /// `getChildrenUidsFromChildrenRelation()`.
    fn children_uids_from_children_relation(
        &self,
        provider: &mut TreeDataProvider,
        row: &Array,
    ) -> Result<Vec<i64>, Error> {
        let uid = to_int(row.get(&Key::from("uid")).unwrap_or(&Value::Null));
        let value = row
            .get(&Key::from(provider.lookup_field.as_str()))
            .map(to_string)
            .unwrap_or_default();
        if !is_relation_type(&provider.column_configuration) {
            return Ok(int_explode(&value, true));
        }
        if filled(&provider.column_configuration, "MM") {
            return Err(Error::unsupported("trees with an MM children relation"));
        }
        if filled(&provider.column_configuration, "foreign_field") {
            let foreign_field = string_of(&provider.column_configuration, "foreign_field");
            if !provider.available_items.is_empty() {
                return Ok(available_item_uids_related_to(
                    provider,
                    &foreign_field,
                    uid,
                ));
            }
            let mut query = self
                .shell
                .scope
                .database
                .query_builder(typo3_database::Restrictions::default());
            let parameter = query.create_named_parameter(uid);
            let condition = query.expr().eq(&foreign_field, parameter);
            query
                .select(&["uid"])
                .from(&provider.table, None)
                .and_where(condition);
            return Ok(query
                .fetch_all()
                .map_err(typo3_authentication::database::database_error)?
                .iter()
                .map(|row| {
                    row.get("uid")
                        .map(typo3_database::Value::as_int)
                        .unwrap_or(0)
                })
                .collect());
        }
        Ok(int_explode(&value, true))
    }

    /// `listFieldQuery()`.
    fn list_field_query(
        &self,
        provider: &TreeDataProvider,
        field: &str,
        query_id: i64,
    ) -> Result<Vec<i64>, Error> {
        let mut query = self
            .shell
            .scope
            .database
            .query_builder(typo3_database::Restrictions::default());
        let expression = query.expr();
        let mut condition = expression
            .in_set(field, &expression.literal(&query_id.to_string()))
            .map_err(typo3_authentication::database::database_error)?;
        if query_id == 0 {
            condition = expression.or(vec![
                condition,
                format!(
                    "CAST({} AS CHAR) = {}",
                    query.quote_identifier(field),
                    expression.literal("")
                ),
            ]);
        }
        query
            .select(&["uid"])
            .from(&provider.table, None)
            .and_where(condition);
        Ok(query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?
            .iter()
            .map(|row| {
                row.get("uid")
                    .map(typo3_database::Value::as_int)
                    .unwrap_or(0)
            })
            .collect())
    }

    /// `CategoryPermissionsAspect::addUserPermissionsToCategoryTreeData()`.
    fn add_user_permissions_to_category_tree_data(
        &self,
        provider: &TreeDataProvider,
        tree: &mut TreeNode,
    ) -> Result<(), Error> {
        if self.is_admin() || provider.table != "sys_category" {
            return Ok(());
        }
        let mounts = self.category_mount_points();
        if mounts.is_empty() || tree.children.is_none() {
            return Ok(());
        }
        if provider.starting_points.len() > 1 {
            let mut secured: IndexMap<i64, TreeNode> = IndexMap::new();
            for node in tree.children.take().unwrap_or_default() {
                if self.is_within_category_mount_points(node.id, &mounts)? {
                    secured.entry(node.id).or_insert(node);
                    continue;
                }
                for mount in find_category_mount_point_nodes(&mounts, &node) {
                    secured.entry(mount.id).or_insert(mount);
                }
            }
            tree.children = Some(secured.into_values().collect());
        } else if !self.is_within_category_mount_points(tree.id, &mounts)? {
            tree.children = Some(find_category_mount_point_nodes(&mounts, tree));
        }
        Ok(())
    }

    /// `BackendUserAuthentication::getCategoryMountPoints()`.
    fn category_mount_points(&self) -> Vec<String> {
        self.user(|user| {
            let mut list = String::new();
            for group in user.user_groups.values() {
                let perms = group
                    .get(&Key::from("category_perms"))
                    .cloned()
                    .unwrap_or(Value::Null);
                if perms.to_bool() {
                    list.push(',');
                    list.push_str(&to_string(&perms));
                }
            }
            let own = user
                .user
                .as_ref()
                .and_then(|row| row.get(&Key::from("category_perms")).cloned())
                .unwrap_or(Value::Null);
            if own.to_bool() {
                list.push(',');
                list.push_str(&to_string(&own));
            }
            let mut mounts: Vec<String> = Vec::new();
            for mount in crate::form_engine::data::trim_explode(",", &list, false) {
                if Value::from(mount.as_str()).to_bool() && !mounts.contains(&mount) {
                    mounts.push(mount);
                }
            }
            mounts
        })
    }

    /// `isWithinCategoryMountPoints()`.
    fn is_within_category_mount_points(&self, uid: i64, mounts: &[String]) -> Result<bool, Error> {
        if mounts
            .iter()
            .any(|mount| loose_equals(&Value::Int(uid), &Value::from(mount.as_str())))
        {
            return Ok(true);
        }
        let rootline: Vec<String> = self
            .category_uids_in_rootline(uid)?
            .iter()
            .map(i64::to_string)
            .collect();
        Ok(mounts.iter().any(|mount| rootline.contains(mount)))
    }

    /// `findUidsInRootline()`.
    fn category_uids_in_rootline(&self, uid: i64) -> Result<Vec<i64>, Error> {
        let mut query = self.shell.scope.database.query_builder(
            typo3_database::Restrictions::default_container(self.shell.scope.globals.access_time()),
        );
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", parameter);
        query
            .select(&["parent"])
            .from("sys_category", None)
            .and_where(condition);
        let parent = query
            .fetch_one()
            .map_err(typo3_authentication::database::database_error)?
            .and_then(|row| row.get("parent").map(typo3_database::Value::as_int))
            .unwrap_or(0);
        let mut parents = Vec::new();
        if parent > 0 {
            parents = self.category_uids_in_rootline(parent)?;
            parents.push(parent);
        }
        Ok(parents)
    }

    /// `DatabaseTreeDataProvider::buildRepresentationForNode()` rendered by
    /// `ArrayTreeRenderer::renderNode()`.
    fn render_node(
        &self,
        provider: &TreeDataProvider,
        node: &TreeNode,
        level: i64,
        items: &mut Array,
    ) -> Result<(), Error> {
        let mut row = Array::new();
        let (label, mut checked) = if node.id == 0 {
            let title = self
                .utility
                .schema(&provider.table)
                .map(|schema| schema.title())
                .unwrap_or_default();
            (self.sl(&title)?, false)
        } else {
            row = if node.data.is_empty() {
                self.tree_record(&provider.table, node.id)?
            } else {
                node.data.clone()
            };
            let title = typo3_backend_utility::record::get_record_title(
                &self.utility,
                &provider.table,
                &row,
                false,
                true,
            )?;
            let label = if Value::from(title.as_str()).to_bool() {
                title
            } else {
                node.id.to_string()
            };
            (
                label,
                in_list(&provider.selected_list, &node.id.to_string()),
            )
        };
        let selectable = !in_list(&provider.non_selectable_level_list, &level.to_string())
            && !provider
                .item_unselectable_list
                .iter()
                .any(|uid| loose_equals(&Value::Int(node.id), uid));
        let icon = self
            .shell
            .scope
            .backend
            .icon_factory
            .get_icon_for_record(&provider.table, &row, IconSize::Small)
            .map_err(crate::view::fluid_error)?;
        if !selectable {
            checked = false;
        }
        let mut item = Array::new();
        item.insert("identifier", htmlspecialchars(&node.id.to_string()));
        item.insert("name", label);
        item.insert("icon", icon.identifier());
        item.insert(
            "overlayIcon",
            icon.overlay_icon()
                .map(|overlay| overlay.identifier())
                .unwrap_or(""),
        );
        item.insert("depth", level);
        item.insert("hasChildren", node.children.is_some());
        item.insert("selectable", selectable);
        item.insert("checked", checked);
        items.push(item);
        if let Some(children) = &node.children {
            let mut children: Vec<&TreeNode> = children.iter().collect();
            children.sort_by_key(|child| provider.node_sort_values.get(&child.id).copied());
            for child in children {
                self.render_node(provider, child, level + 1, items)?;
            }
        }
        Ok(())
    }
}

fn is_relation_type(config: &Array) -> bool {
    matches!(
        string_of(config, "type").as_str(),
        "select" | "category" | "inline" | "file"
    )
}

/// `getAvailableItemUidsRelatedTo()`.
fn available_item_uids_related_to(
    provider: &mut TreeDataProvider,
    field: &str,
    uid: i64,
) -> Vec<i64> {
    if !provider.available_item_uids_by_relation.contains_key(field) {
        let mut related: HashMap<i64, Vec<i64>> = HashMap::new();
        for item in provider.available_items.values() {
            let value = item
                .get(&Key::from(field))
                .map(to_string)
                .unwrap_or_default();
            let related_uids = if value.is_empty() {
                vec![0]
            } else {
                int_explode(&value, true)
            };
            for related_uid in related_uids {
                related
                    .entry(related_uid)
                    .or_default()
                    .push(to_int(item.get(&Key::from("uid")).unwrap_or(&Value::Null)));
            }
        }
        provider
            .available_item_uids_by_relation
            .insert(field.to_string(), related);
    }
    provider.available_item_uids_by_relation[field]
        .get(&uid)
        .cloned()
        .unwrap_or_default()
}

/// `findCategoryMountPointNodes()`.
fn find_category_mount_point_nodes(mounts: &[String], node: &TreeNode) -> Vec<TreeNode> {
    let mut secured = Vec::new();
    let Some(children) = &node.children else {
        return secured;
    };
    for mount in mounts {
        if let Some(found) =
            look_up_category_mount_point(to_int(&Value::from(mount.as_str())), children)
        {
            secured.push(found.clone());
        }
    }
    secured
}

/// `lookUpCategoryMountPointInTreeNodes()`.
fn look_up_category_mount_point(mount: i64, nodes: &[TreeNode]) -> Option<&TreeNode> {
    for node in nodes {
        if node.id == mount {
            return Some(node);
        }
        if let Some(children) = &node.children
            && let Some(found) = look_up_category_mount_point(mount, children)
        {
            return Some(found);
        }
    }
    None
}
