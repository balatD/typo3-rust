//! The page tree: `TreeController` (configuration, data, root line, filter, temporary mount
//! point), `PageTreeRepository` for the live workspace, the `PageTreeFilter` listeners and
//! `BackendUtility::titleAttribForPages()`.

use indexmap::IndexMap;
use typo3_authentication::{Permission, row_to_array};
use typo3_database::{Restriction, Restrictions, Value as DbValue};
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::php::{path, to_int, to_string};
use crate::shell::Shell;

/// `JsonResponse::DEFAULT_JSON_FLAGS`.
pub(crate) const JSON_RESPONSE_FLAGS: u32 = typo3_php::format::JSON_HEX_TAG
    | typo3_php::format::JSON_HEX_APOS
    | typo3_php::format::JSON_HEX_AMP
    | typo3_php::format::JSON_HEX_QUOT
    | typo3_php::format::JSON_UNESCAPED_SLASHES;

/// `new JsonResponse($data)`.
pub(crate) fn json_response(value: &Value) -> Response {
    crate::controller::json_response(&crate::shell::json(value, JSON_RESPONSE_FLAGS), 200)
}

/// `new JsonResponse(null, $status)`: the body of `json_encode([])`... of `null` payloads.
fn empty_json_response(status: u16) -> Response {
    crate::controller::json_response("", status)
}

/// The columns `PageTreeRepository` selects.
const FIELDS: [&str; 32] = [
    "uid",
    "pid",
    "sorting",
    "starttime",
    "endtime",
    "hidden",
    "fe_group",
    "title",
    "nav_title",
    "nav_hide",
    "php_tree_stop",
    "doktype",
    "is_siteroot",
    "module",
    "extendToSubpages",
    "content_from_pid",
    "t3ver_oid",
    "t3ver_wsid",
    "t3ver_state",
    "t3ver_stage",
    "perms_userid",
    "perms_user",
    "perms_groupid",
    "perms_group",
    "perms_everybody",
    "mount_pid",
    "shortcut",
    "shortcut_mode",
    "mount_pid_ol",
    "link",
    "sys_language_uid",
    "l10n_parent",
];

/// A page of the tree with its children (`_children`, set once the level was loaded).
#[derive(Debug, Clone)]
struct Node {
    page: Array,
    children: Option<Vec<Node>>,
}

fn field<'a>(record: &'a Array, name: &str) -> Option<&'a Value> {
    record.get(&Key::from(name))
}

fn number(record: &Array, name: &str) -> i64 {
    field(record, name).map(to_int).unwrap_or(0)
}

fn text(record: &Array, name: &str) -> String {
    field(record, name)
        .filter(|value| !value.is_null())
        .map(to_string)
        .unwrap_or_default()
}

/// Pages grouped by parent and sorted (`groupAndSortPages()`).
type Grouped = IndexMap<i64, IndexMap<i64, Array>>;

/// `PageTreeRepository` for the live workspace.
struct Repository<'s, 'a> {
    scope: &'s Scope<'a>,
    excluded_doktypes: Vec<i64>,
    additional_where: String,
    full_tree: Option<Node>,
    /// The runtime cache `pageTree_translationMatches`.
    translation_matches: IndexMap<i64, Vec<i64>>,
}

impl<'s, 'a> Repository<'s, 'a> {
    fn restrictions(&self) -> Restrictions {
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        restrictions.add(Restriction::Workspace {
            workspace_id: 0,
            include_all_versioned_records: false,
        });
        if !self.excluded_doktypes.is_empty() {
            restrictions.add(Restriction::DocumentTypeExclusion {
                doktypes: self.excluded_doktypes.clone(),
            });
        }
        restrictions
    }

    /// `getPageRecords()`.
    fn page_records(&self, page_ids: &[i64], parent_ids: &[i64]) -> Result<Vec<Array>, Error> {
        let mut query = self.scope.database.query_builder(self.restrictions());
        let language = query.create_named_parameter(0);
        let condition = query.expr().eq("sys_language_uid", &language);
        query
            .select(&FIELDS)
            .from("pages", None)
            .and_where(condition)
            .order_by("sorting", typo3_database::Order::Asc)
            .order_by("uid", typo3_database::Order::Asc);
        if !self.additional_where.trim().is_empty() {
            query.and_where(self.additional_where.trim().to_string());
        }
        if !page_ids.is_empty() {
            let placeholders = query.create_named_parameter_array(page_ids.iter().copied());
            let condition = query.expr().in_list("uid", &placeholders);
            query.and_where(condition);
        }
        if !parent_ids.is_empty() {
            let placeholders = query.create_named_parameter_array(parent_ids.iter().copied());
            let condition = query.expr().in_list("pid", &placeholders);
            query.and_where(condition);
        }
        Ok(query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?
            .iter()
            .map(row_to_array)
            .collect())
    }

    /// `hasChildren()`.
    fn has_children(&self, pid: i64) -> Result<bool, Error> {
        Ok(!self.page_records(&[], &[pid])?.is_empty())
    }

    /// `getTreeLevels()`.
    fn tree_levels(
        &self,
        page: Array,
        depth: i64,
        entry_points: Option<&[i64]>,
    ) -> Result<Node, Error> {
        let mut grouped: Grouped = IndexMap::new();
        let uid = number(&page, "uid");
        let mut parents: Vec<i64> = match entry_points {
            None => vec![uid],
            Some([]) => Vec::new(),
            Some(entry_points) => {
                let records = self.page_records(entry_points, &[])?;
                grouped.insert(
                    uid,
                    records
                        .into_iter()
                        .enumerate()
                        .map(|(index, record)| (index as i64, record))
                        .collect(),
                );
                entry_points.to_vec()
            }
        };
        for _ in 0..depth {
            if parents.is_empty() {
                break;
            }
            let records = self.page_records(&[], &parents)?;
            parents = records.iter().map(|record| number(record, "uid")).collect();
            group_and_sort(records, &mut grouped);
        }
        Ok(add_children(page, &grouped))
    }

    /// `getTree()` on the full (or filtered) tree.
    fn tree(&mut self, entry_point: i64, mounts: &[i64]) -> Result<Node, Error> {
        let full = self.fetch_all_pages(mounts)?;
        if entry_point == 0 {
            return Ok(full);
        }
        Ok(find_in_tree(entry_point, &full).unwrap_or(Node {
            page: Array::new(),
            children: None,
        }))
    }

    fn root_record(&self) -> Array {
        let site = sitename(self.scope);
        [
            ("uid", Value::Int(0)),
            (
                "title",
                Value::from(if php_empty(&site) {
                    "TYPO3".to_string()
                } else {
                    site
                }),
            ),
        ]
        .into_iter()
        .collect()
    }

    /// `fetchAllPages()`.
    fn fetch_all_pages(&mut self, mounts: &[i64]) -> Result<Node, Error> {
        if let Some(tree) = &self.full_tree
            && tree
                .children
                .as_ref()
                .is_some_and(|children| !children.is_empty())
        {
            return Ok(tree.clone());
        }
        let mut query = self.scope.database.query_builder(self.restrictions());
        let language = query.create_named_parameter(0);
        let condition = query.expr().eq("sys_language_uid", &language);
        query
            .select(&FIELDS)
            .from("pages", None)
            .and_where(condition);
        if !self.additional_where.trim().is_empty() {
            query.and_where(self.additional_where.trim().to_string());
        }
        let mut records: Vec<Array> = query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?
            .iter()
            .map(row_to_array)
            .collect();
        let mut ids: Vec<i64> = records.iter().map(|record| number(record, "uid")).collect();
        for mount in mounts {
            for page in
                typo3_authentication::user::be_root_line(&self.scope.auth(), *mount, "", &FIELDS)?
            {
                let id = number(&page, "uid");
                if ids.contains(&id) || id == 0 {
                    continue;
                }
                records.push(page);
                ids.push(id);
            }
        }
        let mut grouped: Grouped = IndexMap::new();
        for record in records {
            let pid = number(&record, "pid");
            let mut sorting = number(&record, "sorting");
            let group = grouped.entry(pid).or_default();
            while group.contains_key(&sorting) {
                sorting += 1;
            }
            group.insert(sorting, record);
        }
        let tree = add_children(self.root_record(), &grouped);
        self.full_tree = Some(tree.clone());
        Ok(tree)
    }

    /// `fetchFilteredTree()` with the listeners of `BeforePageTreeIsFilteredEvent`.
    fn fetch_filtered_tree(
        &mut self,
        shell: &Shell<'_, '_>,
        search: &str,
        mounts: &[i64],
        perms_clause: &str,
    ) -> Result<Node, Error> {
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        if !self.excluded_doktypes.is_empty() {
            restrictions.add(Restriction::DocumentTypeExclusion {
                doktypes: self.excluded_doktypes.clone(),
            });
        }
        let mut query = self.scope.database.query_builder(restrictions);
        query.select(&FIELDS).from("pages", None);
        let language = query.create_named_parameter(0);
        let condition = query.expr().eq("sys_language_uid", &language);
        query.and_where(condition);
        let workspace = query.create_named_parameter(0);
        let condition = query.expr().eq("t3ver_wsid", &workspace);
        query.and_where(condition);
        if !perms_clause.trim().is_empty() {
            query.and_where(perms_clause.trim().to_string());
        }
        self.translation_matches.clear();
        let mut search_uids: Vec<i64> = Vec::new();
        let phrases = crate::shell::trim_explode(search);
        let mut numeric = Vec::new();
        for phrase in &phrases {
            if crate::php::can_be_interpreted_as_integer(phrase)
                && to_int(&Value::from(phrase.as_str())) > 0
            {
                let uid = to_int(&Value::from(phrase.as_str()));
                search_uids.push(uid);
                numeric.push(uid);
            }
        }
        dedup(&mut search_uids);
        let translated_search = translated_pages_search_enabled(shell)?;
        if !numeric.is_empty() && translated_search {
            let translated = self.translated_pages(TranslatedFilter::Uids(&numeric))?;
            self.process_translated_pages(&translated, &mut search_uids);
        }
        let wildcard = format!("%{}%", escape_like_wildcards(search));
        let mut parts = Vec::new();
        {
            let parameter = query.create_named_parameter(wildcard.as_str());
            let nav_title = format!(
                "{} LIKE {parameter} ESCAPE '\\'",
                query.quote_identifier("nav_title")
            );
            let parameter = query.create_named_parameter(wildcard.as_str());
            let title = format!(
                "{} LIKE {parameter} ESCAPE '\\'",
                query.quote_identifier("title")
            );
            parts.push(query.expr().or(vec![nav_title, title]));
        }
        if translated_search {
            let translated = self.translated_pages(TranslatedFilter::Like(&wildcard))?;
            self.process_translated_pages(&translated, &mut search_uids);
        }
        if frontend_uri_search_enabled(shell)?
            && phrases
                .iter()
                .any(|phrase| phrase.starts_with("http://") || phrase.starts_with("https://"))
        {
            return Err(Error::unsupported("the page tree search by frontend URI"));
        }
        dedup(&mut search_uids);
        if !search_uids.is_empty() {
            let placeholders = query.create_named_parameter_array(search_uids.iter().copied());
            parts.push(query.expr().in_list("uid", &placeholders));
        }
        let condition = query.expr().or(parts);
        query.and_where(condition);
        let records = query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?;
        let mut pages: IndexMap<i64, Array> = IndexMap::new();
        for record in records {
            let record = row_to_array(&record);
            pages.insert(number(&record, "uid"), record);
        }
        let pages = self.filter_pages_on_mount_points(pages, mounts)?;
        let mut grouped: Grouped = IndexMap::new();
        group_and_sort(pages.into_values().collect(), &mut grouped);
        let tree = add_children(self.root_record(), &grouped);
        self.full_tree = Some(tree.clone());
        Ok(tree)
    }

    /// The translated pages `PageTreeFilter::fetchTranslatedPages()` finds.
    fn translated_pages(&self, filter: TranslatedFilter<'_>) -> Result<Vec<(i64, i64)>, Error> {
        let user = self.scope.user.borrow();
        let user = user.as_ref().expect("logged-in user");
        let allowed = user
            .group_data
            .get("allowed_languages")
            .unwrap_or_default()
            .trim()
            .to_string();
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        let mut query = self.scope.database.query_builder(restrictions);
        query
            .select(&["l10n_parent", "sys_language_uid"])
            .from("pages", None);
        let zero = query.create_named_parameter(0);
        let condition = query.expr().gt("sys_language_uid", &zero);
        query.and_where(condition);
        let zero = query.create_named_parameter(0);
        let condition = query.expr().gt("l10n_parent", &zero);
        query.and_where(condition);
        let zero = query.create_named_parameter(0);
        let condition = query.expr().eq("t3ver_wsid", &zero);
        query.and_where(condition);
        match filter {
            TranslatedFilter::Uids(uids) => {
                let placeholders = query.create_named_parameter_array(uids.iter().copied());
                let condition = query.expr().in_list("uid", &placeholders);
                query.and_where(condition);
            }
            TranslatedFilter::Like(wildcard) => {
                let title = query.create_named_parameter(wildcard);
                let nav_title = query.create_named_parameter(wildcard);
                let condition = query.expr().or(vec![
                    format!(
                        "{} LIKE {title} ESCAPE '\\'",
                        query.quote_identifier("title")
                    ),
                    format!(
                        "{} LIKE {nav_title} ESCAPE '\\'",
                        query.quote_identifier("nav_title")
                    ),
                ]);
                query.and_where(condition);
            }
        }
        if !allowed.is_empty() {
            let languages = typo3_authentication::user::int_explode(&allowed);
            let placeholders = query.create_named_parameter_array(languages);
            let condition = query.expr().in_list("sys_language_uid", &placeholders);
            query.and_where(condition);
        }
        Ok(query
            .fetch_all()
            .map_err(typo3_authentication::database::database_error)?
            .iter()
            .map(|row| {
                (
                    row.get("l10n_parent").map(DbValue::as_int).unwrap_or(0),
                    row.get("sys_language_uid")
                        .map(DbValue::as_int)
                        .unwrap_or(0),
                )
            })
            .collect())
    }

    /// `processTranslatedPages()`.
    fn process_translated_pages(&mut self, pages: &[(i64, i64)], search_uids: &mut Vec<i64>) {
        let mut added: Vec<i64> = Vec::new();
        for (parent, language) in pages {
            if !added.contains(parent) {
                search_uids.push(*parent);
                added.push(*parent);
            }
            let matches = self.translation_matches.entry(*parent).or_default();
            if !matches.contains(language) {
                matches.push(*language);
            }
        }
    }

    /// `filterPagesOnMountPoints()`.
    fn filter_pages_on_mount_points(
        &self,
        mut pages: IndexMap<i64, Array>,
        mounts: &[i64],
    ) -> Result<IndexMap<i64, Array>, Error> {
        let ctx = self.scope.auth();
        let user = self.scope.user.borrow();
        let user = user.as_ref().expect("logged-in user");
        let keys: Vec<i64> = pages.keys().copied().collect();
        for key in keys {
            let Some(page) = pages.get(&key) else {
                continue;
            };
            let mut root_line =
                typo3_authentication::user::be_root_line(&ctx, number(page, "uid"), "", &FIELDS)?;
            root_line.reverse();
            if !mounts.contains(&0) {
                let inside = root_line
                    .iter()
                    .any(|element| mounts.contains(&number(element, "uid")));
                if !inside {
                    pages.shift_remove(&key);
                    continue;
                }
            }
            let mut in_filtered_root_line = false;
            for element in root_line {
                let uid = number(&element, "uid");
                let in_web_mount = if uid > 0 {
                    user.is_in_web_mount(
                        &ctx,
                        typo3_authentication::user::PageReference::Row(&element),
                    )?
                    .unwrap_or(0)
                } else {
                    0
                };
                if in_web_mount == 0 || (Some(&uid) == mounts.first() && uid != in_web_mount) {
                    continue;
                }
                if user.is_admin() || (uid == in_web_mount && mounts.contains(&uid)) {
                    in_filtered_root_line = true;
                }
                if !in_filtered_root_line {
                    continue;
                }
                let mut element = element;
                element.insert("uid", uid);
                pages.entry(uid).or_insert(element);
            }
        }
        for mount in mounts {
            if *mount == 0 {
                continue;
            }
            if !pages.contains_key(mount) {
                let mut record = record_wsol(self.scope, *mount, "")?.unwrap_or_default();
                let uid = number(&record, "uid");
                record.insert("uid", uid);
                pages.insert(*mount, record);
            }
            if let Some(page) = pages.get_mut(mount) {
                page.insert("pid", 0);
            }
        }
        Ok(pages)
    }
}

enum TranslatedFilter<'f> {
    Uids(&'f [i64]),
    Like(&'f str),
}

fn dedup(list: &mut Vec<i64>) {
    let mut seen = Vec::new();
    list.retain(|item| {
        if seen.contains(item) {
            false
        } else {
            seen.push(*item);
            true
        }
    });
}

/// `QueryBuilder::escapeLikeWildcards()`.
fn escape_like_wildcards(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// `groupAndSortPages()`.
fn group_and_sort(records: Vec<Array>, grouped: &mut Grouped) {
    for record in records {
        let pid = number(&record, "pid");
        let mut sorting = number(&record, "sorting");
        let group = grouped.entry(pid).or_default();
        if group
            .get(&sorting)
            .is_some_and(|existing| number(existing, "uid") == number(&record, "uid"))
        {
            continue;
        }
        while group.contains_key(&sorting) {
            sorting += 1;
        }
        group.insert(sorting, record);
    }
}

/// `addChildrenToPage()`: the children of each page by their sorting keys (`ksort()`).
fn add_children(page: Array, grouped: &Grouped) -> Node {
    let uid = number(&page, "uid");
    let mut children: Vec<(i64, &Array)> = grouped
        .get(&uid)
        .map(|group| group.iter().map(|(key, record)| (*key, record)).collect())
        .unwrap_or_default();
    children.sort_by_key(|(key, _)| *key);
    Node {
        page,
        children: Some(
            children
                .into_iter()
                .map(|(_, child)| add_children(child.clone(), grouped))
                .collect(),
        ),
    }
}

fn find_in_tree(uid: i64, tree: &Node) -> Option<Node> {
    for child in tree.children.as_deref().unwrap_or_default() {
        if number(&child.page, "uid") == uid {
            return Some(child.clone());
        }
        if let Some(found) = find_in_tree(uid, child) {
            return Some(found);
        }
    }
    None
}

fn php_empty(text: &str) -> bool {
    text.is_empty() || text == "0"
}

fn sitename(scope: &Scope<'_>) -> String {
    crate::page::sitename(scope)
}

/// `BackendUtility::getRecordWSOL('pages', $uid, '*', $where)` in the live workspace.
fn record_wsol(scope: &Scope<'_>, uid: i64, clause: &str) -> Result<Option<Array>, Error> {
    if uid < 1 {
        return Ok(None);
    }
    let mut restrictions = Restrictions::default();
    restrictions.add(Restriction::Deleted);
    let mut query = scope.database.query_builder(restrictions);
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query
        .select(&["*"])
        .from("pages", None)
        .and_where(condition);
    if !clause.trim().is_empty() {
        query.and_where(clause.trim().to_string());
    }
    Ok(query
        .fetch_one()
        .map_err(typo3_authentication::database::database_error)?
        .map(|row| row_to_array(&row)))
}

/// `isTranslatedPagesSearchEnabled()`.
fn translated_pages_search_enabled(shell: &Shell<'_, '_>) -> Result<bool, Error> {
    let ts_config = shell.ts_config()?;
    if !path(
        &ts_config,
        &["options.", "pageTree.", "searchInTranslatedPages"],
    )
    .is_none_or(Value::to_bool)
    {
        return Ok(false);
    }
    Ok(shell
        .uc()
        .get(&Key::from("pageTree_searchInTranslatedPages"))
        .filter(|value| !value.is_null())
        .is_none_or(Value::to_bool))
}

/// `isFrontendUriSearchEnabled()`.
fn frontend_uri_search_enabled(shell: &Shell<'_, '_>) -> Result<bool, Error> {
    let ts_config = shell.ts_config()?;
    if !path(
        &ts_config,
        &["options.", "pageTree.", "searchByFrontendUri"],
    )
    .is_none_or(Value::to_bool)
    {
        return Ok(false);
    }
    Ok(shell
        .uc()
        .get(&Key::from("pageTree_searchByFrontendUri"))
        .filter(|value| !value.is_null())
        .is_none_or(Value::to_bool))
}

/// The state of `TreeController` for one request (`initializeConfiguration()`).
struct Controller<'s, 'a, 'h> {
    shell: &'h Shell<'s, 'a>,
    use_nav_title: bool,
    add_id_as_prefix: bool,
    add_domain_name: bool,
    show_mount_path_above_mounts: bool,
    hidden_records: Vec<i64>,
    labels: Array,
    levels_to_fetch: i64,
    expand_all_nodes: bool,
    modify_pages_and_default_language: bool,
    repository: Repository<'s, 'a>,
}

impl<'s, 'a, 'h> Controller<'s, 'a, 'h> {
    fn new(shell: &'h Shell<'s, 'a>) -> Result<Self, Error> {
        let scope = shell.scope;
        let ts_config = shell.ts_config()?;
        if shell
            .request
            .query
            .get(&Key::from("readOnly"))
            .is_some_and(Value::to_bool)
        {
            // initializeWebmountsForElementBrowser() changes nothing without alternative mounts
            let temporary = scope
                .user
                .borrow()
                .as_ref()
                .and_then(|user| user.session_data("pageTree_temporaryMountPoint"))
                .is_some_and(|value| to_int(&value) != 0);
            let alternative = path(
                &ts_config,
                &["options.", "pageTree.", "altElementBrowserMountPoints"],
            )
            .is_some_and(|value| !to_string(value).trim().is_empty());
            if temporary || alternative {
                return Err(Error::unsupported(
                    "alternative mount points of the element browser",
                ));
            }
        }
        if shell
            .request
            .query
            .get(&Key::from("alternativeEntryPoints"))
            .is_some_and(Value::to_bool)
        {
            return Err(Error::unsupported(
                "alternative entry points of the element browser",
            ));
        }
        let option = |keys: &[&str]| -> Option<Value> {
            let mut full = vec!["options."];
            full.extend_from_slice(keys);
            path(&ts_config, &full).cloned()
        };
        let flag = |keys: &[&str]| option(keys).is_some_and(|value| value.to_bool());
        let hidden_records = typo3_authentication::user::int_explode(
            &option(&["hideRecords.", "pages"])
                .map(|value| to_string(&value))
                .unwrap_or_default(),
        )
        .into_iter()
        .collect();
        let labels = match option(&["pageTree.", "label."]) {
            Some(Value::Array(labels)) => labels,
            _ => Array::new(),
        };
        let (modify, perms_clause) = {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("logged-in user");
            (
                user.check("tables_modify", "pages") && user.check_language_access(0),
                user.page_perms_clause(Permission::PAGE_SHOW),
            )
        };
        let excluded_doktypes = typo3_authentication::user::int_explode(
            &option(&["pageTree.", "excludeDoktypes"])
                .map(|value| to_string(&value))
                .unwrap_or_default(),
        );
        Ok(Self {
            shell,
            use_nav_title: flag(&["pageTree.", "showNavTitle"]),
            add_id_as_prefix: flag(&["pageTree.", "showPageIdWithTitle"]),
            add_domain_name: flag(&["pageTree.", "showDomainNameWithTitle"]),
            show_mount_path_above_mounts: flag(&["pageTree.", "showPathAboveMounts"]),
            hidden_records,
            labels,
            levels_to_fetch: 2,
            expand_all_nodes: false,
            modify_pages_and_default_language: modify,
            repository: Repository {
                scope,
                excluded_doktypes,
                additional_where: perms_clause,
                full_tree: None,
                translation_matches: IndexMap::new(),
            },
        })
    }

    fn uc_temporary_mount_point(&self) -> i64 {
        self.shell
            .uc()
            .get(&Key::from("pageTree_temporaryMountPoint"))
            .map(to_int)
            .unwrap_or(0)
    }

    /// `getAllEntryPointPageTrees()`.
    fn entry_point_trees(&mut self, start_pid: i64, query: &str) -> Result<Vec<Node>, Error> {
        let scope = self.shell.scope;
        let start_pid = if start_pid == 0 {
            self.uc_temporary_mount_point()
        } else {
            start_pid
        };
        let mut entry_points: Option<Vec<i64>> = (start_pid > 0).then(|| vec![start_pid]);
        let (perms_clause, webmounts) = {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("logged-in user");
            (
                user.page_perms_clause(Permission::PAGE_SHOW),
                user.webmounts(),
            )
        };
        if !query.is_empty() {
            self.levels_to_fetch = 999;
            let mounts = self.allowed_mount_points(&webmounts);
            let shell = self.shell;
            self.repository
                .fetch_filtered_tree(shell, query, &mounts, &perms_clause)?;
        }
        let root = self.repository.root_record();
        let mut records = Vec::new();
        let mut mounts = Vec::new();
        if entry_points.is_none() {
            mounts = webmounts
                .into_iter()
                .filter(|id| !self.hidden_records.contains(id))
                .collect();
            if mounts.contains(&0) {
                entry_points = Some(mounts.clone());
            }
        }
        match entry_points {
            None => {
                let mut tree = if query.is_empty() {
                    self.repository
                        .tree_levels(root, self.levels_to_fetch, Some(&mounts))?
                } else {
                    self.repository.tree(0, &mounts)?
                };
                if let Some(children) = tree.children.as_mut() {
                    let position = |uid: i64| -> i64 {
                        // array_flip(): the last position of a mount wins
                        mounts
                            .iter()
                            .rposition(|mount| *mount == uid)
                            .map_or(0, |index| index as i64)
                    };
                    children.sort_by_key(|child| position(number(&child.page, "uid")));
                }
                records.push(tree);
            }
            Some(entry_points) => {
                let entry_points: Vec<i64> = entry_points
                    .into_iter()
                    .filter(|id| !self.hidden_records.contains(id))
                    .collect();
                for entry_point in &entry_points {
                    let record = if *entry_point == 0 {
                        root.clone()
                    } else {
                        let Some(record) = record_wsol(scope, *entry_point, &perms_clause)? else {
                            continue;
                        };
                        let in_mount = {
                            let user = scope.user.borrow();
                            let user = user.as_ref().expect("logged-in user");
                            user.is_in_web_mount(
                                &scope.auth(),
                                typo3_authentication::user::PageReference::Id(*entry_point),
                            )?
                        };
                        if in_mount.is_none() {
                            continue;
                        }
                        record
                    };
                    let mut record = record;
                    let uid = number(&record, "uid");
                    record.insert("uid", uid);
                    let tree = if query.is_empty() {
                        self.repository
                            .tree_levels(record, self.levels_to_fetch, None)?
                    } else {
                        self.repository.tree(uid, &entry_points)?
                    };
                    if !tree.page.is_empty() {
                        records.push(tree);
                    }
                }
            }
        }
        Ok(records)
    }

    /// `getAllowedMountPoints()`.
    fn allowed_mount_points(&self, webmounts: &[i64]) -> Vec<i64> {
        match self.uc_temporary_mount_point() {
            0 => webmounts.to_vec(),
            mount => vec![mount],
        }
    }

    /// `pagesToFlatArray()`.
    fn pages_to_flat_array(
        &self,
        node: &Node,
        entry_point: i64,
        depth: i64,
    ) -> Result<Vec<Item>, Error> {
        let scope = self.shell.scope;
        let page = &node.page;
        let page_id = number(page, "uid");
        if self.hidden_records.contains(&page_id) {
            return Ok(Vec::new());
        }
        let stop = field(page, "php_tree_stop").is_some_and(Value::to_bool) && depth > 0;
        let mut name_source = "title";
        let mut visible = text(page, "title");
        let tooltip = title_attrib_for_pages(self.shell, page, self.use_nav_title)?;
        let icon = if page_id != 0 {
            scope.backend.icon_factory.get_icon_for_record(
                "pages",
                page,
                typo3_fluid_typo3::icon::IconSize::Small,
            )
        } else {
            scope.backend.icon_factory.get_icon(
                "apps-pagetree-root",
                typo3_fluid_typo3::icon::IconSize::Small,
                None,
                None,
            )
        }
        .map_err(crate::view::fluid_error)?;
        if self.use_nav_title && !text(page, "nav_title").trim().is_empty() {
            name_source = "nav_title";
            visible = text(page, "nav_title");
        }
        if visible.trim().is_empty() {
            visible = crate::php::htmlspecialchars(&format!(
                "[{}]",
                self.shell.sl(
                    "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.no_title"
                )?
            ));
        }
        if self.add_domain_name && field(page, "is_siteroot").is_some_and(Value::to_bool) {
            return Err(Error::unsupported(
                "options.pageTree.showDomainNameWithTitle",
            ));
        }
        if record_locked(scope, page_id)? {
            return Err(Error::unsupported("locked records in the page tree"));
        }
        let prefix = if self.add_id_as_prefix {
            format!("[{page_id}] ")
        } else {
            String::new()
        };
        let mut labels = Vec::new();
        if let Some(Value::Array(label)) =
            self.labels.get(&Key::from(format!("{page_id}.").as_str()))
            && let Some(text) = label.get(&Key::from("label")).map(to_string)
            && !text.trim().is_empty()
        {
            labels.push(Label {
                label: self.shell.sl(&text)?,
                color: label
                    .get(&Key::from("color"))
                    .map(to_string)
                    .unwrap_or_else(|| "#ff8700".into()),
                priority: 0,
                inherit_by_children: true,
            });
        }
        let (editable, deletable) = {
            let user = scope.user.borrow();
            let user = user.as_ref().expect("logged-in user");
            let ctx = scope.auth();
            let editable = page_id != 0
                && self.modify_pages_and_default_language
                && user.does_user_have_access(&ctx, page, Permission::PAGE_EDIT)?;
            (
                editable,
                user.does_user_have_access(&ctx, page, Permission::PAGE_DELETE)?,
            )
        };
        let has_children = node.children.as_ref().is_some_and(|c| !c.is_empty())
            || self.repository.has_children(page_id)?;
        let mut node = node.clone();
        if has_children && depth >= self.levels_to_fetch {
            node = self.repository.tree_levels(node.page.clone(), 1, None)?;
        }
        let note = if self.show_mount_path_above_mounts && depth == 0 {
            Some(mount_point_path(self.shell, page_id, self.use_nav_title)?)
        } else if self.show_mount_path_above_mounts && entry_point == 0 && depth == 1 {
            return Err(Error::unsupported("options.pageTree.showPathAboveMounts"));
        } else {
            None
        };
        let mut items = vec![Item {
            identifier: page_id.to_string(),
            parent_identifier: if field(page, "pid").is_some_and(|pid| !pid.is_null()) {
                text(page, "pid")
            } else {
                String::new()
            },
            name: visible,
            prefix: crate::php::htmlspecialchars(&prefix),
            tooltip,
            depth,
            has_children,
            loaded: false,
            icon: icon.identifier().to_string(),
            overlay_icon: icon
                .overlay_icon()
                .map(|overlay| overlay.identifier().to_string())
                .unwrap_or_default(),
            note: note.unwrap_or_default(),
            labels,
            editable,
            deletable,
            doktype: number(page, "doktype"),
            name_source_field: name_source,
            workspace_id: if field(page, "t3ver_oid").is_some_and(Value::to_bool) {
                number(page, "t3ver_oid")
            } else {
                page_id
            },
            stop_page_tree: stop,
            mount_point: entry_point,
            page: page.clone(),
            translations: self
                .repository
                .translation_matches
                .get(&page_id)
                .cloned()
                .unwrap_or_default(),
        }];
        if !stop
            && let Some(children) = node
                .children
                .as_ref()
                .filter(|children| !children.is_empty())
            && (depth < self.levels_to_fetch || self.expand_all_nodes)
        {
            items[0].loaded = true;
            for child in children {
                items.extend(self.pages_to_flat_array(child, entry_point, depth + 1)?);
            }
        }
        Ok(items)
    }

    /// `getPostProcessedPageItems()` with the listeners of `AfterPageTreeItemsPreparedEvent`.
    fn post_process(&self, search: Option<&str>, mut items: Vec<Item>) -> Result<Value, Error> {
        if let Some(search) = search.filter(|search| !search.trim().is_empty()) {
            let label = match self.shell.sl(
                "LLL:EXT:backend/Resources/Private/Language/locallang.xlf:pageTree.searchResult",
            )? {
                label if label.is_empty() => "Search result".to_string(),
                label => label,
            };
            let lower =
                String::from_utf8_lossy(&typo3_php::string::mb_strtolower(search.as_bytes()))
                    .into_owned();
            for item in &mut items {
                let mut matched = crate::php::can_be_interpreted_as_integer(search)
                    && to_int(&Value::from(search)) == number(&item.page, "uid");
                if !matched {
                    let lower_of = |name: &str| {
                        String::from_utf8_lossy(&typo3_php::string::mb_strtolower(
                            text(&item.page, name).as_bytes(),
                        ))
                        .into_owned()
                    };
                    matched = lower_of("title").contains(&lower)
                        || lower_of("nav_title").contains(&lower);
                }
                if matched {
                    item.labels.push(Label {
                        label: label.clone(),
                        color: "#F5A770".into(),
                        priority: 0,
                        inherit_by_children: false,
                    });
                }
            }
            for item in &mut items {
                if item.translations.is_empty() {
                    continue;
                }
                return Err(Error::unsupported(
                    "page tree search results found in translations",
                ));
            }
        }
        Ok(Value::Array(items.iter().map(Item::value).collect()))
    }
}

/// A label of a tree item.
#[derive(Debug, Clone)]
struct Label {
    label: String,
    color: String,
    priority: i64,
    inherit_by_children: bool,
}

/// An item of `pagesToFlatArray()` as `PageTreeItem` serializes it.
#[derive(Debug, Clone)]
struct Item {
    identifier: String,
    parent_identifier: String,
    name: String,
    prefix: String,
    tooltip: String,
    depth: i64,
    has_children: bool,
    loaded: bool,
    icon: String,
    overlay_icon: String,
    note: String,
    labels: Vec<Label>,
    editable: bool,
    deletable: bool,
    doktype: i64,
    name_source_field: &'static str,
    workspace_id: i64,
    stop_page_tree: bool,
    mount_point: i64,
    page: Array,
    translations: Vec<i64>,
}

impl Item {
    fn value(&self) -> Value {
        let labels: Array = self
            .labels
            .iter()
            .map(|label| {
                Value::Array(
                    [
                        ("label", Value::from(label.label.as_str())),
                        ("color", Value::from(label.color.as_str())),
                        ("priority", Value::Int(label.priority)),
                        ("inheritByChildren", Value::Bool(label.inherit_by_children)),
                    ]
                    .into_iter()
                    .collect(),
                )
            })
            .collect();
        Value::Array(
            [
                ("type", Value::from("PageTreeItem")),
                ("identifier", Value::from(self.identifier.as_str())),
                (
                    "parentIdentifier",
                    Value::from(self.parent_identifier.as_str()),
                ),
                ("recordType", Value::from("pages")),
                ("name", Value::from(self.name.as_str())),
                ("prefix", Value::from(self.prefix.as_str())),
                ("suffix", Value::from("")),
                ("tooltip", Value::from(self.tooltip.as_str())),
                ("depth", Value::Int(self.depth)),
                ("hasChildren", Value::Bool(self.has_children)),
                ("loaded", Value::Bool(self.loaded)),
                ("icon", Value::from(self.icon.as_str())),
                ("overlayIcon", Value::from(self.overlay_icon.as_str())),
                ("note", Value::from(self.note.as_str())),
                ("statusInformation", Value::Array(Array::new())),
                ("labels", Value::Array(labels)),
                ("editable", Value::Bool(self.editable)),
                ("deletable", Value::Bool(self.deletable)),
                ("doktype", Value::Int(self.doktype)),
                ("nameSourceField", Value::from(self.name_source_field)),
                ("workspaceId", Value::Int(self.workspace_id)),
                ("locked", Value::Bool(false)),
                ("stopPageTree", Value::Bool(self.stop_page_tree)),
                ("mountPoint", Value::Int(self.mount_point)),
            ]
            .into_iter()
            .collect(),
        )
    }
}

/// `BackendUtility::isRecordLocked('pages', $uid)`: whether another user edits the page.
fn record_locked(scope: &Scope<'_>, uid: i64) -> Result<bool, Error> {
    let user = scope
        .user
        .borrow()
        .as_ref()
        .and_then(typo3_authentication::BackendUser::user_id)
        .unwrap_or(0);
    let rows = scope
        .instance
        .connection
        .fetch_all(
            "SELECT \"uid\" FROM \"sys_lockedrecords\" WHERE \"userid\" <> :user AND \"tstamp\" > :time AND \"record_table\" = 'pages' AND \"record_uid\" = :uid",
            &[
                (":user".into(), DbValue::Int(user)),
                (":time".into(), DbValue::Int(scope.globals.exec_time - 7200)),
                (":uid".into(), DbValue::Int(uid)),
            ],
        )
        .map_err(typo3_authentication::database::database_error)?;
    Ok(!rows.is_empty())
}

/// `getMountPointPath()`.
fn mount_point_path(shell: &Shell<'_, '_>, uid: i64, use_nav_title: bool) -> Result<String, Error> {
    if uid <= 0 {
        return Ok(String::new());
    }
    let mut root_line =
        typo3_authentication::user::be_root_line(&shell.scope.auth(), uid, "", &["nav_title"])?;
    root_line.reverse();
    let parts: Vec<String> = root_line
        .iter()
        .skip(1)
        .map(|record| {
            let mut title = text(record, "title");
            if use_nav_title && !text(record, "nav_title").trim().is_empty() {
                title = text(record, "nav_title");
            }
            crate::php::htmlspecialchars(&title)
        })
        .collect();
    Ok(format!("/{}", parts.join("/")))
}

/// The TCA label of a column of `pages`.
fn column_label(shell: &Shell<'_, '_>, column: &str) -> Result<String, Error> {
    let label = shell
        .scope
        .instance
        .tca
        .table("pages")
        .and_then(|table| table.get("columns"))
        .and_then(|columns| columns.get(column))
        .and_then(|column| column.get("label"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    shell.sl(&label)
}

/// `BackendUtility::titleAttribForPages($row, '', false, $preferNavTitle)`.
fn title_attrib_for_pages(
    shell: &Shell<'_, '_>,
    row: &Array,
    prefer_nav_title: bool,
) -> Result<String, Error> {
    let Some(uid) = field(row, "uid") else {
        return Ok(String::new());
    };
    let mut parts = vec![format!("id={}", to_string(uid))];
    if prefer_nav_title && !text(row, "nav_title").trim().is_empty() {
        parts.push(text(row, "nav_title"));
    } else {
        parts.push(text(row, "title"));
    }
    if matches!(uid, Value::Int(0)) {
        return Ok(parts.join(" - "));
    }
    if number(row, "t3ver_state") != 0 {
        return Err(Error::unsupported("workspace versions in page titles"));
    }
    match number(row, "doktype") {
        3 => {
            parts.push(format!(
                "{} {}",
                column_label(shell, "url")?,
                text(row, "url")
            ));
        }
        4 => {
            let shortcut = number(row, "shortcut");
            let title = record_wsol(shell.scope, shortcut, "")?
                .map(|record| text(&record, "title"))
                .unwrap_or_default();
            let mut label = format!("{title} (id={shortcut})");
            if number(row, "shortcut_mode") != 0 {
                label.push_str(", ");
                return Err(Error::unsupported("shortcut modes in page titles"));
            }
            parts.push(format!("{} {label}", column_label(shell, "shortcut")?));
        }
        7 => {
            let mount = number(row, "mount_pid");
            if mount > 0 {
                let title = record_wsol(shell.scope, mount, "")?
                    .map(|record| text(&record, "title"))
                    .unwrap_or_default();
                parts.push(format!(
                    "{} {title} (id={mount})",
                    column_label(shell, "mount_pid")?
                ));
                if field(row, "mount_pid_ol").is_some_and(Value::to_bool) {
                    parts.push(column_label(shell, "mount_pid_ol")?);
                }
            } else {
                parts.push(shell.sl(
                    "LLL:EXT:frontend/Resources/Private/Language/locallang_tca.xlf:no_mount_pid",
                )?);
            }
        }
        _ => {}
    }
    if field(row, "nav_hide").is_some_and(Value::to_bool) {
        parts.push(
            shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_tca.xlf:pages.nav_hide")?,
        );
    }
    if field(row, "hidden").is_some_and(Value::to_bool) {
        parts.push(
            shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.hidden")?,
        );
    }
    for name in ["starttime", "endtime"] {
        let value = field(row, name).map(to_int).unwrap_or(0);
        if value != 0 {
            parts.push(format!(
                "{} {}",
                column_label(shell, name)?,
                typo3_backend_utility::date::date_time_age(&shell.utility(), value, -1, "date")?
            ));
        }
    }
    if field(row, "fe_group").is_some_and(Value::to_bool) {
        return Err(Error::unsupported("frontend groups in page titles"));
    }
    if field(row, "extendToSubpages").is_some_and(Value::to_bool) {
        parts.push(shell.sl(
            "LLL:EXT:core/Resources/Private/Language/locallang_tca.xlf:pages.extendToSubpages",
        )?);
    }
    Ok(parts.join(" - "))
}

/// `TreeController::fetchConfigurationAction()`.
pub(crate) fn fetch_configuration(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let ts_config = shell.ts_config()?;
    let uc = shell.uc();
    let available =
        |key: &str| path(&ts_config, &["options.", "pageTree.", key]).is_none_or(Value::to_bool);
    let enabled = |key: &str| {
        uc.get(&Key::from(key))
            .filter(|value| !value.is_null())
            .is_none_or(Value::to_bool)
    };
    let translation_available = available("searchInTranslatedPages");
    let translation_enabled = translation_available && enabled("pageTree_searchInTranslatedPages");
    let uri_available = available("searchByFrontendUri");
    let uri_enabled = uri_available && enabled("pageTree_searchByFrontendUri");
    let (allow_drag_move, copy_confirmation, delete_confirmation) = {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        let ctx = scope.auth();
        (
            user.is_admin()
                || (user.check("tables_modify", "pages") && user.check_language_access(0)),
            user.js_confirmation(&ctx, 2)?,
            user.js_confirmation(&ctx, 4)?,
        )
    };
    let temporary = uc
        .get(&Key::from("pageTree_temporaryMountPoint"))
        .map(to_int)
        .unwrap_or(0);
    let configuration: Array = [
        ("allowDragMove", Value::Bool(allow_drag_move)),
        ("doktypes", Value::Array(doktypes(&shell)?)),
        (
            "displayCopyMoveConfirmation",
            Value::Bool(copy_confirmation),
        ),
        (
            "displayDeleteConfirmation",
            Value::Bool(delete_confirmation),
        ),
        (
            "temporaryMountPoint",
            Value::from(mount_point_path(&shell, temporary, false)?),
        ),
        ("showIcons", Value::Bool(true)),
        (
            "dataUrl",
            Value::from(shell.uri("ajax_page_tree_data", &Array::new())?),
        ),
        (
            "rootlineUrl",
            Value::from(shell.uri("ajax_page_tree_rootline", &Array::new())?),
        ),
        (
            "filterUrl",
            Value::from(shell.uri("ajax_page_tree_filter", &Array::new())?),
        ),
        (
            "setTemporaryMountPointUrl",
            Value::from(shell.uri("ajax_page_tree_set_temporary_mount_point", &Array::new())?),
        ),
        (
            "searchInTranslatedPagesEnabled",
            Value::Bool(translation_enabled),
        ),
        (
            "searchInTranslatedPagesAvailable",
            Value::Bool(translation_available),
        ),
        ("searchByFrontendUriEnabled", Value::Bool(uri_enabled)),
        ("searchByFrontendUriAvailable", Value::Bool(uri_available)),
    ]
    .into_iter()
    .collect();
    Ok(json_response(&Value::Array(configuration)))
}

/// `fetchReadOnlyConfigurationAction()`: the page tree of the element browser and the page
/// browser of the move wizards.
pub(crate) fn fetch_read_only_configuration(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let entry_points = request
        .query
        .get(&Key::from("alternativeEntryPoints"))
        .map(to_string)
        .unwrap_or_default();
    let entry_points = typo3_authentication::user::int_explode(&entry_points);
    let mut arguments: Array = [("readOnly", Value::Int(1))].into_iter().collect();
    if !entry_points.is_empty() {
        arguments.insert(
            "alternativeEntryPoints",
            Value::Array(entry_points.into_iter().map(Value::Int).collect()),
        );
    }
    let delete_confirmation = {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        user.js_confirmation(&scope.auth(), 4)?
    };
    let temporary = shell
        .uc()
        .get(&Key::from("pageTree_temporaryMountPoint"))
        .map(to_int)
        .unwrap_or(0);
    let non_viewable: Array = scope
        .instance
        .tca
        .table("pages")
        .and_then(|pages| pages.get("types"))
        .and_then(|types| types.as_object())
        .into_iter()
        .flatten()
        .filter(|(_, configuration)| {
            configuration
                .get("isViewable")
                .filter(|value| !value.is_null())
                .is_some_and(|value| !typo3_core::tca::php_bool(value))
        })
        .map(|(doktype, _)| Value::Int(to_int(&Value::from(doktype.as_str()))))
        .collect();
    let configuration: Array = [
        (
            "displayDeleteConfirmation",
            Value::Bool(delete_confirmation),
        ),
        (
            "temporaryMountPoint",
            Value::from(mount_point_path(&shell, temporary, false)?),
        ),
        ("showIcons", Value::Bool(true)),
        (
            "dataUrl",
            Value::from(shell.uri("ajax_page_tree_data", &arguments)?),
        ),
        (
            "filterUrl",
            Value::from(shell.uri("ajax_page_tree_filter", &arguments)?),
        ),
        (
            "setTemporaryMountPointUrl",
            Value::from(shell.uri("ajax_page_tree_set_temporary_mount_point", &Array::new())?),
        ),
        ("nonViewableDoktypes", Value::Array(non_viewable)),
    ]
    .into_iter()
    .collect();
    Ok(json_response(&Value::Array(configuration)))
}

/// `getDokTypesByFormDataCompiler()`: the items of `pages.doktype` as `TcaSelectItems`
/// prepares them (item groups, the user's `pagetypes_select`).
fn doktypes(shell: &Shell<'_, '_>) -> Result<Array, Error> {
    let ts_config = shell.ts_config()?;
    let configured = path(
        &ts_config,
        &["options.", "pageTree.", "doktypesToShowInNewPageDragArea"],
    )
    .map(to_string)
    .unwrap_or_default();
    if !configured.is_empty() && configured != "1,6,4,7,3,254,199" {
        return Err(Error::unsupported(
            "options.pageTree.doktypesToShowInNewPageDragArea",
        ));
    }
    let config = shell
        .scope
        .instance
        .tca
        .table("pages")
        .and_then(|table| table.get("columns"))
        .and_then(|columns| columns.get("doktype"))
        .and_then(|column| column.get("config"))
        .cloned()
        .unwrap_or_default();
    let items = config
        .get("items")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let groups: Vec<String> = config
        .get("itemGroups")
        .and_then(serde_json::Value::as_object)
        .map(|groups| groups.keys().cloned().collect())
        .unwrap_or_default();
    let (is_admin, allowed) = {
        let user = shell.scope.user.borrow();
        let user = user.as_ref().expect("logged-in user");
        (
            user.is_admin(),
            user.group_data
                .get("pagetypes_select")
                .unwrap_or_default()
                .to_string(),
        )
    };
    let value_of = |item: &serde_json::Value| -> String {
        match item.get("value") {
            Some(serde_json::Value::String(value)) => value.clone(),
            Some(serde_json::Value::Number(value)) => value.to_string(),
            _ => String::new(),
        }
    };
    let mut ordered: Vec<serde_json::Value> = Vec::new();
    for group in &groups {
        ordered.extend(
            items
                .iter()
                .filter(|item| {
                    item.get("group").and_then(serde_json::Value::as_str) == Some(group.as_str())
                })
                .cloned(),
        );
    }
    ordered.extend(
        items
            .iter()
            .filter(|item| {
                item.get("group")
                    .and_then(serde_json::Value::as_str)
                    .is_none_or(|group| !groups.iter().any(|g| g == group))
            })
            .cloned(),
    );
    let create = shell.sl("core.core:labels.createNewPage")?;
    let mut doktypes = Array::new();
    for item in ordered {
        let value = value_of(&item);
        if value.is_empty() || value == "--div--" {
            continue;
        }
        if !is_admin && !allowed.split(',').any(|allowed| allowed == value) {
            continue;
        }
        let label = shell.sl(item
            .get("label")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default())?;
        let title = typo3_php::format::sprintf(
            create.as_bytes(),
            &[Value::from(label)],
            typo3_php::format::FormatArguments::Variadic,
            &mut typo3_php::Warnings(&mut Vec::new()),
        )
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
        let entry: Array = [
            ("nodeType", Value::from(value.as_str())),
            (
                "icon",
                Value::from(
                    item.get("icon")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default(),
                ),
            ),
            ("title", Value::from(title)),
        ]
        .into_iter()
        .collect();
        doktypes.push(Value::Array(entry));
    }
    Ok(doktypes)
}

/// `TreeController::fetchDataAction()`.
pub(crate) fn fetch_data(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let mut controller = Controller::new(&shell)?;
    let query = &request.query;
    let parent = query
        .get(&Key::from("parent"))
        .filter(|value| value.to_bool());
    let mut items = Vec::new();
    if let Some(parent) = parent {
        let depth = query.get(&Key::from("depth")).map(to_int).unwrap_or(0);
        let entry_points = controller.entry_point_trees(to_int(parent), "")?;
        let mount = query.get(&Key::from("mount")).map(to_int).unwrap_or(0);
        controller.levels_to_fetch += depth;
        for page in &entry_points {
            items.extend(controller.pages_to_flat_array(page, mount, depth)?);
        }
    } else {
        let entry_points = controller.entry_point_trees(0, "")?;
        for page in &entry_points {
            let uid = number(&page.page, "uid");
            items.extend(controller.pages_to_flat_array(page, uid, 0)?);
        }
    }
    Ok(json_response(&controller.post_process(None, items)?))
}

/// `TreeController::filterDataAction()`.
pub(crate) fn filter_data(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let search = request
        .query
        .get(&Key::from("q"))
        .map(to_string)
        .unwrap_or_default();
    if search.trim().is_empty() {
        return Ok(json_response(&Value::Array(Array::new())));
    }
    let shell = Shell::new(scope, request)?;
    let mut controller = Controller::new(&shell)?;
    controller.expand_all_nodes = true;
    let entry_points = controller.entry_point_trees(0, &search)?;
    let mut items = Vec::new();
    for page in &entry_points {
        if page.page.is_empty() {
            continue;
        }
        let uid = number(&page.page, "uid");
        items.extend(controller.pages_to_flat_array(page, uid, 0)?);
    }
    Ok(json_response(
        &controller.post_process(Some(&search), items)?,
    ))
}

/// `TreeController::fetchRootlineAction()`.
pub(crate) fn fetch_rootline(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let identifier = request
        .query
        .get(&Key::from("identifier"))
        .map(to_string)
        .unwrap_or_default();
    if !crate::php::can_be_interpreted_as_integer(&identifier) {
        return Ok(empty_json_response(400));
    }
    let page = to_int(&Value::from(identifier.as_str()));
    if page == 0 {
        let body: Array = [(
            "rootline",
            Value::Array([Value::from("0")].into_iter().collect()),
        )]
        .into_iter()
        .collect();
        return Ok(json_response(&Value::Array(body)));
    }
    let root_line = typo3_authentication::user::be_root_line(&scope.auth(), page, "", &[])?;
    if root_line.is_empty() {
        return Ok(empty_json_response(404));
    }
    let uids: Array = root_line
        .iter()
        .rev()
        .map(|record| Value::from(to_string(field(record, "uid").unwrap_or(&Value::Null))))
        .collect();
    let body: Array = [("rootline", Value::Array(uids))].into_iter().collect();
    Ok(json_response(&Value::Array(body)))
}

/// `TreeController::setTemporaryMountPointAction()`.
pub(crate) fn set_temporary_mount_point(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let pid = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("pid")))
        .filter(|value| value.to_bool())
        .map(to_int)
        .ok_or_else(|| {
            Error::exception(
                "RuntimeException",
                1511792197,
                "Required \"pid\" parameter is missing.",
            )
        })?;
    {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        user.uc.insert("pageTree_temporaryMountPoint", pid);
        user.write_uc(&scope.auth())?;
    }
    let shell = Shell::new(scope, request)?;
    let body: Array = [(
        "mountPointPath",
        Value::from(mount_point_path(&shell, pid, false)?),
    )]
    .into_iter()
    .collect();
    Ok(json_response(&Value::Array(body)))
}
