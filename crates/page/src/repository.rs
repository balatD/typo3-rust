//! Port of `Domain\Repository\PageRepository` and the `Domain\Access\RecordAccessVoter`
//! checks it relies on.
//!
//! The PSR-14 events `BeforePageLanguageOverlayEvent`, `BeforeRecordLanguageOverlayEvent` and
//! `AfterRecordLanguageOverlayEvent` have no listeners in core and are left out. The runtime
//! cache is dropped where results do not depend on it; `getMountPointInfo()` keeps its
//! cache per repository because its entries outlive the arguments they were built with.

use std::cell::RefCell;
use std::collections::HashMap;

use indexmap::IndexMap;
use typo3_core::{EventError, Tca};
use typo3_database::{Connection, Order, QueryBuilder, Restriction, Restrictions, Value};

use crate::Error;
use crate::context::{Context, Globals, LanguageAspect, OverlayType, VisibilityAspect};
use crate::event::{
    BeforePageIsRetrievedEvent, ModifyDefaultConstraintsForDatabaseQueryEvent,
    RecordAccessGrantedEvent,
};
use crate::link::{self, PageLink};
use crate::record::{Field, Record, from_row, int, isset, truthy};

pub const DOKTYPE_DEFAULT: i64 = 1;
pub const DOKTYPE_LINK: i64 = 3;
pub const DOKTYPE_SHORTCUT: i64 = 4;
pub const DOKTYPE_BE_USER_SECTION: i64 = 6;
pub const DOKTYPE_MOUNTPOINT: i64 = 7;
pub const DOKTYPE_SPACER: i64 = 199;
pub const DOKTYPE_SYSFOLDER: i64 = 254;

pub const SHORTCUT_MODE_NONE: i64 = 0;
pub const SHORTCUT_MODE_FIRST_SUBPAGE: i64 = 1;
pub const SHORTCUT_MODE_PARENT_PAGE: i64 = 3;

/// Properties PageRepository adds to rows; they are no columns.
const COMPUTED_PROPERTY_NAMES: [&str; 7] = [
    "_LOCALIZED_UID",
    "_REQUESTED_OVERLAY_LANGUAGE",
    "_MP_PARAM",
    "_ORIG_uid",
    "_ORIG_pid",
    "_SHORTCUT_ORIGINAL_PAGE_UID",
    "_MOUNT_POINT_ORIGINAL_PAGE_PID",
];

/// Error codes of the exceptions `checkValidLinkOfPage()` treats as "not linkable".
const UNRESOLVABLE_REFERENCE_CODES: [u64; 6] = [
    1301648358, 1301648404, 1301648328, 1761831322, 1763640566, 1294587212,
];

/// `VersionState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VersionState {
    Default,
    NewPlaceholder,
    DeletePlaceholder,
    MovePointer,
}

impl VersionState {
    /// `VersionState::tryFrom()`.
    pub(crate) fn of(value: i64) -> Option<Self> {
        Some(match value {
            0 => Self::Default,
            1 => Self::NewPlaceholder,
            2 => Self::DeletePlaceholder,
            4 => Self::MovePointer,
            _ => return None,
        })
    }

    fn indicates_placeholder(state: Option<Self>) -> bool {
        matches!(state, Some(Self::DeletePlaceholder | Self::MovePointer))
    }
}

fn version_state(record: &Record) -> Option<VersionState> {
    VersionState::of(int(record, "t3ver_state"))
}

/// A page given by uid or as record, the input of `getPagesOverlay()`.
#[derive(Debug, Clone, PartialEq)]
pub enum PageInput {
    Uid(i64),
    Record(Record),
}

/// The result of `getMountPointInfo()`.
#[derive(Debug, Clone, PartialEq)]
pub enum MountPointInfo {
    /// `false`: no mount point, or mount points are disabled.
    None,
    /// `-1`: a mount point whose mounted page does not exist.
    Broken,
    Mount(Box<MountPoint>),
}

/// The array `getMountPointInfo()` returns for a valid mount point.
#[derive(Debug, Clone, PartialEq)]
pub struct MountPoint {
    pub mount_pid: i64,
    /// `mount_pid_ol` of the mount point record as it is.
    pub overlay: Field,
    pub mp_var: String,
    pub mount_point_rec: Record,
    pub mount_pid_rec: Record,
}

/// The result of `getWorkspaceVersionOfRecord()`.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkspaceVersion {
    /// `false`: live workspace or a table without versioning.
    NotVersioned,
    /// The workspace version, accessible.
    Version(Record),
    /// `1`: no workspace version, the live record is accessible.
    LiveAccessible,
    /// `-1`: the workspace version is not accessible.
    VersionInaccessible,
    /// `-2`: no workspace version and the live record is not accessible.
    LiveInaccessible,
}

/// `PageRepository` for one context.
pub struct PageRepository<'a> {
    connection: &'a Connection,
    tca: &'a Tca,
    context: Context,
    globals: Globals,
    mount_point_cache: RefCell<HashMap<i64, MountPointInfo>>,
}

impl<'a> PageRepository<'a> {
    pub fn new(
        connection: &'a Connection,
        tca: &'a Tca,
        context: Context,
        globals: Globals,
    ) -> Self {
        Self {
            connection,
            tca,
            context,
            globals,
            mount_point_cache: RefCell::new(HashMap::new()),
        }
    }

    fn workspace_id(&self) -> i64 {
        self.context.workspace.id
    }

    fn query(&self, restrictions: Restrictions) -> QueryBuilder<'a> {
        QueryBuilder::new(self.connection, self.tca, restrictions)
    }

    /// `removeAll()->add(DeletedRestriction)`.
    fn deleted_restriction_only() -> Restrictions {
        Restrictions {
            restrictions: vec![Restriction::Deleted],
            visibility: None,
        }
    }

    /// `FrontendRestrictionContainer` for this context.
    pub fn frontend_restrictions(&self) -> Restrictions {
        Restrictions::frontend_container(
            self.globals.sim_access_time,
            self.workspace_id(),
            self.context.frontend_user.group_ids.clone(),
            self.context.visibility.restriction_visibility(),
        )
    }

    /// `getEnableFieldsConstraint()`: the page constraints of `getPage()` and menus.
    fn enable_fields_constraint(&self) -> String {
        let expression = self.query(Restrictions::default()).expr();
        let workspace_id = self.workspace_id();
        if workspace_id > 0 {
            return expression.and(vec![
                expression.eq("pages.deleted", 0),
                expression.or(vec![
                    expression.eq("pages.t3ver_wsid", 0),
                    expression.eq("pages.t3ver_wsid", workspace_id),
                ]),
            ]);
        }
        let constraints = self.get_default_constraints("pages", &[("fe_group", true)], None);
        expression.and(constraints.into_values().collect())
    }

    /// `getPage()`: the page with enable fields and group access checked, with workspace
    /// and language overlay. Empty if not found.
    pub fn get_page(&self, uid: i64, disable_group_access_check: bool) -> Result<Record, Error> {
        let event = self.context.events.dispatch(|| BeforePageIsRetrievedEvent {
            page_id: uid,
            skip_group_access_check: disable_group_access_check,
            context: self.context.clone(),
            page: None,
        });
        let (uid, disable_group_access_check) = match event.map_err(|error| self.fail(error))? {
            Some(BeforePageIsRetrievedEvent {
                page: Some(page), ..
            }) => return Ok(page),
            Some(event) => (event.page_id, event.skip_group_access_check),
            None => (uid, disable_group_access_check),
        };
        let enable_fields = self.enable_fields_constraint();
        let mut query = self.query(Restrictions::default());
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", parameter);
        query
            .select(&["*"])
            .from("pages", None)
            .and_where(condition)
            .and_where(enable_fields);
        if !disable_group_access_check {
            query.and_where(strip_logical_operator_prefix(
                &self.get_multiple_groups_where_clause("pages.fe_group"),
            ));
        }
        self.overlay_page(query.fetch_one()?.map(from_row))
    }

    /// `getPage_noCheck()`: the page, only deleted pages are excluded.
    pub fn get_page_no_check(&self, uid: i64) -> Result<Record, Error> {
        let mut query = self.query(Self::deleted_restriction_only());
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", parameter);
        query
            .select(&["*"])
            .from("pages", None)
            .and_where(condition);
        self.overlay_page(query.fetch_one()?.map(from_row))
    }

    /// Workspace and language overlay of a page fetched by `getPage()` or `getPage_noCheck()`.
    fn overlay_page(&self, mut row: Option<Record>) -> Result<Record, Error> {
        self.version_ol("pages", &mut row, false, false)?;
        match row {
            Some(row) => Ok(self
                .get_language_overlay("pages", row, None)?
                .unwrap_or_default()),
            None => Ok(Record::new()),
        }
    }

    /// `getLanguageOverlay()`: `None` when overlays are required but there is none.
    pub fn get_language_overlay(
        &self,
        table: &str,
        original_row: Record,
        language_aspect: Option<&LanguageAspect>,
    ) -> Result<Option<Record>, Error> {
        if !self.tca.is_language_aware(table) {
            return Ok(Some(original_row));
        }
        let aspect = language_aspect.unwrap_or(&self.context.language);
        if aspect.do_overlays() {
            let localized = if table == "pages" {
                let overlay =
                    self.get_page_overlay(PageInput::Record(original_row.clone()), Some(aspect))?;
                if aspect.overlay_type == OverlayType::Mixed && overlay.is_empty() {
                    Some(original_row)
                } else {
                    Some(overlay)
                }
            } else {
                let overlay = self.get_record_overlay(table, original_row.clone(), aspect)?;
                if aspect.overlay_type == OverlayType::Mixed && overlay.is_none() {
                    Some(original_row)
                } else {
                    overlay
                }
            };
            return Ok(localized);
        }
        if table == "pages" && aspect.id > 0 {
            return Ok(Some(self.get_page_overlay(
                PageInput::Record(original_row),
                Some(aspect),
            )?));
        }
        if table == "sys_file_metadata" {
            return self.get_record_overlay(table, original_row, aspect);
        }
        Ok(Some(original_row))
    }

    /// `getPageOverlay()`: the page overlaid with its translation, or the translation alone
    /// for a uid. Empty if a uid has no translation.
    pub fn get_page_overlay(
        &self,
        page: PageInput,
        language: Option<&LanguageAspect>,
    ) -> Result<Record, Error> {
        let mut pages = IndexMap::new();
        pages.insert(0, page);
        Ok(self
            .get_pages_overlay(pages, language)?
            .shift_remove(&0)
            .unwrap_or_default())
    }

    /// `getPagesOverlay()`: keys are kept; uids without translation are left out, records
    /// without translation are returned as they are.
    pub fn get_pages_overlay(
        &self,
        pages: IndexMap<i64, PageInput>,
        language: Option<&LanguageAspect>,
    ) -> Result<IndexMap<i64, Record>, Error> {
        if pages.is_empty() {
            return Ok(IndexMap::new());
        }
        let aspect = language.unwrap_or(&self.context.language);
        let mut overlays = HashMap::new();
        if aspect.id > 0 {
            let page_ids: Vec<i64> = pages
                .values()
                .map(|page| match page {
                    PageInput::Record(record) => int(record, "uid"),
                    PageInput::Uid(uid) => *uid,
                })
                .collect();
            overlays = self.page_overlays_for_language(&page_ids, aspect)?;
        }
        let mut output = IndexMap::new();
        for (key, page) in pages {
            match page {
                PageInput::Record(original) => {
                    let mut record = original.clone();
                    let overlay = isset(&original, "uid")
                        .then(|| overlays.get(&int(&original, "uid")))
                        .flatten();
                    if let Some(overlay) = overlay {
                        for (field, value) in overlay {
                            if field != "uid" && field != "pid" {
                                record.insert(field.clone(), value.clone());
                            }
                        }
                        record.insert(
                            "_TRANSLATION_SOURCE".into(),
                            Field::Page(Box::new(original)),
                        );
                    }
                    output.insert(key, record);
                }
                PageInput::Uid(uid) => {
                    if let Some(overlay) = overlays.get(&uid) {
                        output.insert(key, overlay.clone());
                    }
                }
            }
        }
        Ok(output)
    }

    /// `isPageSuitableForLanguage()`.
    pub fn is_page_suitable_for_language(
        &self,
        page: &Record,
        language_aspect: &LanguageAspect,
    ) -> bool {
        let language_uid = language_aspect.id;
        let l18n_cfg = int(page, "l18n_cfg");
        let localized = isset(page, "_LOCALIZED_UID");
        if (language_uid == 0 || !localized) && l18n_cfg & 1 != 0 {
            return false;
        }
        let hide_untranslated =
            self.globals.hide_pages_if_not_translated_by_default ^ (l18n_cfg & 2 != 0);
        if language_uid > 0 && hide_untranslated {
            if !localized || int(page, "sys_language_uid") != language_uid {
                return false;
            }
        } else if language_uid > 0 {
            let mut language_uids = vec![language_uid];
            language_uids.extend(language_aspect.fallback_languages());
            return language_uids.contains(&int(page, "sys_language_uid"));
        }
        true
    }

    /// `getPageOverlaysForLanguage()`: the first translation per page along the fallback chain.
    fn page_overlays_for_language(
        &self,
        page_uids: &[i64],
        aspect: &LanguageAspect,
    ) -> Result<HashMap<i64, Record>, Error> {
        if page_uids.is_empty() {
            return Ok(HashMap::new());
        }
        // array_filter() keeps the positions, which serve as priorities.
        let language_uids: Vec<(usize, i64)> = std::iter::once(aspect.id)
            .chain(aspect.fallback_languages())
            .enumerate()
            .filter(|&(_, id)| id != 0)
            .collect();
        let language_field = self.tca.language_field("pages").unwrap_or_default();
        let pointer_field = self
            .tca
            .trans_orig_pointer_field("pages")
            .unwrap_or_default();
        let user_group_field = self.tca.user_group_field("pages");

        let mut restrictions = self.frontend_restrictions();
        restrictions.remove(&Restriction::FrontendGroup {
            group_ids: Vec::new(),
        });
        if self.workspace_id() > 0 {
            restrictions
                .remove(&Restriction::Hidden)
                .remove(&Restriction::StartTime { access_time: 0 })
                .remove(&Restriction::EndTime { access_time: 0 });
        }
        let mut candidates: HashMap<i64, Vec<(usize, Record)>> = HashMap::new();
        // Upstream adds another FROM to its builder per chunk and fails beyond one chunk.
        for chunk in page_uids.chunks(333) {
            let mut query = self.query(restrictions.clone());
            let languages =
                query.create_named_parameter_array(language_uids.iter().map(|&(_, id)| id));
            let uids = query.create_named_parameter_array(chunk.iter().copied());
            let expression = query.expr();
            query
                .select(&["*"])
                .from("pages", None)
                .and_where(expression.and(vec![
                    expression.in_list(&language_field, &languages),
                    expression.in_list(&pointer_field, &uids),
                ]));
            for row in query.fetch_all()? {
                let row = from_row(row);
                let page_id = int(&row, &pointer_field);
                let language = int(&row, &language_field);
                let priority = language_uids
                    .iter()
                    .find(|&&(_, id)| id == language)
                    .map_or(0, |&(position, _)| position);
                let rows = candidates.entry(page_id).or_default();
                match rows.iter_mut().find(|(p, _)| *p == priority) {
                    Some(existing) => existing.1 = row,
                    None => rows.push((priority, row)),
                }
            }
        }
        let mut overlays = HashMap::new();
        for page_id in page_uids {
            let mut language_rows = candidates.get(page_id).cloned().unwrap_or_default();
            language_rows.sort_by_key(|&(priority, _)| priority);
            for (_, row) in language_rows {
                let mut row = Some(row);
                self.version_ol("pages", &mut row, false, false)?;
                if let Some(mut row) = row {
                    let uid = int(&row, "uid");
                    row.insert("_LOCALIZED_UID".into(), Field::Int(uid));
                    row.insert(
                        "_REQUESTED_OVERLAY_LANGUAGE".into(),
                        Field::Int(language_uids.first().map_or(0, |&(_, id)| id)),
                    );
                    row.shift_remove("uid");
                    row.shift_remove("pid");
                    if let Some(field) = &user_group_field {
                        row.shift_remove(field);
                    }
                    overlays.insert(*page_id, row);
                    break;
                }
            }
        }
        Ok(overlays)
    }

    /// `getRecordOverlay()`: `None` when the record has to be hidden in the requested language.
    fn get_record_overlay(
        &self,
        table: &str,
        mut row: Record,
        aspect: &LanguageAspect,
    ) -> Result<Option<Record>, Error> {
        if !self.tca.is_language_aware(table) {
            return Ok(Some(row));
        }
        let language_field = self.tca.language_field(table).unwrap_or_default();
        let pointer_field = self.tca.trans_orig_pointer_field(table).unwrap_or_default();
        let incoming_language = int(&row, &language_field);
        if incoming_language == -1 {
            return Ok(Some(row));
        }
        let record_uid = int(&row, "uid");
        let incoming_pid = int(&row, "pid");
        if record_uid <= 0 {
            return Ok(Some(row));
        }
        if incoming_pid <= 0 && !matches!(self.tca.root_level(table), 1 | -1) {
            return Ok(Some(row));
        }
        let content_id = aspect.content_id();
        if content_id == 0 && incoming_language > 0 {
            return Ok(None);
        }
        if content_id == 0 {
            return Ok(Some(row));
        }
        if incoming_language != 0 {
            return Ok((content_id == incoming_language).then_some(row));
        }
        let workspace_aware = self.tca.is_workspace_aware(table);
        let mut restrictions = self.frontend_restrictions();
        let in_workspace = self.workspace_id() > 0;
        if in_workspace {
            restrictions
                .remove(&Restriction::Hidden)
                .remove(&Restriction::StartTime { access_time: 0 })
                .remove(&Restriction::EndTime { access_time: 0 });
        }
        let mut query = self.query(restrictions);
        if in_workspace && workspace_aware {
            query.order_by("t3ver_wsid", Order::Asc);
        }
        let mut pid = incoming_pid;
        let mut language_uids = vec![content_id];
        language_uids.extend(aspect.fallback_languages());
        if isset(&row, "_ORIG_pid")
            && workspace_aware
            && version_state(&row) == Some(VersionState::MovePointer)
        {
            pid = int(&row, "_ORIG_pid");
        }
        let pid_parameter = query.create_named_parameter(pid);
        let languages = query.create_named_parameter_array(language_uids.iter().copied());
        let uid_parameter = query.create_named_parameter(record_uid);
        let expression = query.expr();
        query
            .select(&["*"])
            .from(table, None)
            .and_where(expression.and(vec![
                expression.eq("pid", pid_parameter),
                expression.in_list(&language_field, &languages),
                expression.eq(&pointer_field, uid_parameter),
            ]));
        let overlay_rows: Vec<Record> = query.fetch_all()?.into_iter().map(from_row).collect();
        let mut overlay = language_uids.iter().find_map(|&language_id| {
            overlay_rows
                .iter()
                .find(|overlay_row| int(overlay_row, &language_field) == language_id)
                .cloned()
        });
        self.version_ol(table, &mut overlay, false, false)?;
        if let Some(overlay) = overlay {
            if isset(&overlay, "_ORIG_uid") {
                row.insert("_ORIG_uid".into(), overlay["_ORIG_uid"].clone());
            }
            if isset(&overlay, "_ORIG_pid") {
                row.insert("_ORIG_pid".into(), overlay["_ORIG_pid"].clone());
            }
            let fields: Vec<String> = row.keys().cloned().collect();
            for field in fields {
                if field != "uid" && field != "pid" {
                    if let Some(value) = overlay.get(&field) {
                        row.insert(field, value.clone());
                    }
                } else if field == "uid" {
                    row.insert("_LOCALIZED_UID".into(), Field::Int(int(&overlay, "uid")));
                    row.insert("_REQUESTED_OVERLAY_LANGUAGE".into(), Field::Int(content_id));
                }
            }
            return Ok(Some(row));
        }
        if matches!(
            aspect.overlay_type,
            OverlayType::OnWithFloating | OverlayType::On
        ) {
            return Ok(None);
        }
        Ok(Some(row))
    }

    /// `getMenu()`: subpages of the given pages, keyed by uid, with overlays applied.
    pub fn get_menu(
        &self,
        page_ids: &[i64],
        fields: &str,
        sort_field: &str,
        additional_where_clause: &str,
        check_shortcuts: bool,
        disable_group_access_check: bool,
    ) -> Result<IndexMap<i64, Record>, Error> {
        self.get_subpages_for_pages(
            page_ids,
            fields,
            sort_field,
            additional_where_clause,
            check_shortcuts,
            true,
            disable_group_access_check,
        )
    }

    /// `getMenuForPages()`: the given pages, keyed by uid, with overlays applied.
    pub fn get_menu_for_pages(
        &self,
        page_ids: &[i64],
        fields: &str,
        sort_field: &str,
        additional_where_clause: &str,
        check_shortcuts: bool,
        disable_group_access_check: bool,
    ) -> Result<IndexMap<i64, Record>, Error> {
        self.get_subpages_for_pages(
            page_ids,
            fields,
            sort_field,
            additional_where_clause,
            check_shortcuts,
            false,
            disable_group_access_check,
        )
    }

    /// `getSubpagesForPages()`.
    #[allow(clippy::too_many_arguments)]
    fn get_subpages_for_pages(
        &self,
        page_ids: &[i64],
        fields: &str,
        sort_field: &str,
        additional_where_clause: &str,
        check_shortcuts: bool,
        parent_pages: bool,
        disable_group_access_check: bool,
    ) -> Result<IndexMap<i64, Record>, Error> {
        let relation_field = if parent_pages { "pid" } else { "uid" };
        let language_field = self.tca.language_field("pages").unwrap_or_default();
        let mut query = self.query(Restrictions {
            restrictions: vec![Restriction::Workspace {
                workspace_id: self.workspace_id(),
                include_all_versioned_records: false,
            }],
            visibility: None,
        });
        let ids = query.create_named_parameter_array(page_ids.iter().copied());
        let language = query.create_named_parameter(0);
        let expression = query.expr();
        let group_access = if disable_group_access_check {
            String::new()
        } else {
            self.get_multiple_groups_where_clause("pages.fe_group")
        };
        let selected = typo3_core::php::trim_explode(",", fields, true);
        query
            .select(&selected)
            .from("pages", None)
            .and_where(expression.and(vec![
                expression.in_list(relation_field, &ids),
                expression.eq(&language_field, language),
                self.enable_fields_constraint(),
                strip_logical_operator_prefix(&group_access),
                strip_logical_operator_prefix(additional_where_clause),
            ]));
        if !typo3_core::php::empty(Some(sort_field)) {
            for (field, order) in parse_order_by(sort_field) {
                let order = match order {
                    Some(order) if order.eq_ignore_ascii_case("DESC") => Order::Desc,
                    _ => Order::Asc,
                };
                query.order_by(&field, order);
            }
        }
        let mut pages = IndexMap::new();
        for row in query.fetch_all()? {
            let row = from_row(row);
            let original_uid = int(&row, "uid");
            let mut page = Some(row);
            self.version_ol("pages", &mut page, true, false)?;
            let Some(page) = page.filter(|page| !page.is_empty()) else {
                continue;
            };
            let mut page =
                self.add_mount_point_parameter_to_page(page, disable_group_access_check)?;
            if check_shortcuts {
                page = self.check_valid_shortcut_of_page(
                    page,
                    additional_where_clause,
                    disable_group_access_check,
                )?;
                page = self.check_valid_link_of_page(page, disable_group_access_check)?;
            }
            if !page.is_empty() {
                pages.insert(original_uid, PageInput::Record(page));
            }
        }
        self.get_pages_overlay(pages, None)
    }

    /// `addMountPointParameterToPage()`: a mount point in overlay mode is replaced by the
    /// mounted page.
    fn add_mount_point_parameter_to_page(
        &self,
        page: Record,
        disable_group_access_check: bool,
    ) -> Result<Record, Error> {
        if page.is_empty() {
            return Ok(page);
        }
        let uid = int(&page, "uid");
        if let MountPointInfo::Mount(info) =
            self.mount_point_info(uid, Some(&page), &[], &Field::Int(0))?
            && info.overlay.is_truthy()
        {
            let original_pid = int(&page, "pid");
            let mut mounted = self.get_page(info.mount_pid, disable_group_access_check)?;
            if mounted.is_empty() {
                return Ok(Record::new());
            }
            mounted.insert("_MP_PARAM".into(), Field::Text(info.mp_var));
            mounted.insert(
                "_MOUNT_POINT_ORIGINAL_PAGE_PID".into(),
                Field::Int(original_pid),
            );
            return Ok(mounted);
        }
        Ok(page)
    }

    /// `checkValidShortcutOfPage()`: shortcuts without visible target are removed.
    fn check_valid_shortcut_of_page(
        &self,
        page: Record,
        additional_where_clause: &str,
        disable_group_access_check: bool,
    ) -> Result<Record, Error> {
        if page.is_empty() {
            return Ok(page);
        }
        let doktype = int(&page, "doktype");
        let shortcut_mode = int(&page, "shortcut_mode");
        let shortcut = int(&page, "shortcut");
        if doktype != DOKTYPE_SHORTCUT {
            return Ok(page);
        }
        if shortcut == 0 && shortcut_mode == 0 {
            return Ok(Record::new());
        }
        let (search_field, search_uid) = if shortcut_mode == SHORTCUT_MODE_NONE && shortcut > 0 {
            ("uid", shortcut)
        } else if shortcut_mode == SHORTCUT_MODE_PARENT_PAGE {
            ("uid", int(&page, "pid"))
        } else if shortcut_mode != 0 {
            (
                "pid",
                if shortcut != 0 {
                    shortcut
                } else {
                    int(&page, "uid")
                },
            )
        } else {
            return Ok(Record::new());
        };
        let group_access = if disable_group_access_check {
            String::new()
        } else {
            self.get_multiple_groups_where_clause("pages.fe_group")
        };
        let mut query = self.query(Restrictions::default());
        let parameter = query.create_named_parameter(search_uid);
        let expression = query.expr();
        query
            .count("uid")
            .from("pages", None)
            .and_where(expression.and(vec![
                expression.eq(search_field, parameter),
                self.enable_fields_constraint(),
                strip_logical_operator_prefix(&group_access),
                strip_logical_operator_prefix(additional_where_clause),
            ]));
        let count = query.fetch_one_value()?.map_or(0, |value| value.as_int());
        Ok(if count == 0 { Record::new() } else { page })
    }

    /// `checkValidLinkOfPage()`: links to pages that cannot be resolved are removed.
    fn check_valid_link_of_page(
        &self,
        page: Record,
        disable_group_access_check: bool,
    ) -> Result<Record, Error> {
        if page.is_empty() || int(&page, "doktype") != DOKTYPE_LINK {
            return Ok(page);
        }
        if page
            .get("link")
            .map(Field::as_string)
            .unwrap_or_default()
            .is_empty()
        {
            return Ok(Record::new());
        }
        match self.resolve_referenced_page_record(&page, Vec::new(), 20, disable_group_access_check)
        {
            Ok(_) => Ok(page),
            Err(error) if UNRESOLVABLE_REFERENCE_CODES.contains(&error.code) => Ok(Record::new()),
            Err(error) => Err(error),
        }
    }

    /// `getPageShortcut()`: the page a shortcut points to, resolved recursively.
    fn get_page_shortcut(
        &self,
        shortcut_field_value: &str,
        shortcut_mode: i64,
        this_uid: &Field,
        iteration: i64,
        page_log: Vec<Field>,
        disable_group_check: bool,
    ) -> Result<Record, Error> {
        let shortcut_id = Value::Text(
            shortcut_field_value
                .split(',')
                .next()
                .unwrap_or_default()
                .to_string(),
        )
        .as_int();
        let this_uid_string = this_uid.as_string();
        let referenced = if shortcut_mode == SHORTCUT_MODE_PARENT_PAGE {
            let start = if shortcut_id != 0 {
                shortcut_id
            } else {
                this_uid.as_int()
            };
            let parent = self.get_page(start, disable_group_check)?;
            let referenced = if parent.is_empty() {
                Record::new()
            } else {
                self.get_page(int(&parent, "pid"), disable_group_check)?
            };
            if referenced.is_empty() {
                return Err(Error::new(
                    1301648358,
                    format!(
                        "This page (ID {this_uid_string}) is of type \"Shortcut\" and configured to redirect to its parent page. However, the parent page is not accessible."
                    ),
                ));
            }
            referenced
        } else if shortcut_mode == DOKTYPE_SHORTCUT
            || (shortcut_mode != SHORTCUT_MODE_FIRST_SUBPAGE && shortcut_id != 0)
        {
            let referenced = self.get_page(shortcut_id, disable_group_check)?;
            if referenced.is_empty() {
                return Err(Error::new(
                    1301648404,
                    format!(
                        "This page (ID {this_uid_string}) is of type \"Shortcut\" and configured to redirect to a page, which is not accessible (ID {shortcut_id})."
                    ),
                ));
            }
            referenced
        } else {
            let pid = if shortcut_id != 0 {
                shortcut_id
            } else {
                this_uid.as_int()
            };
            let excluded = format!(
                "AND pages.doktype NOT IN ({}, {}, {})",
                DOKTYPE_SPACER, DOKTYPE_SYSFOLDER, DOKTYPE_BE_USER_SECTION
            );
            let menu =
                self.get_menu(&[pid], "*", "sorting", &excluded, true, disable_group_check)?;
            match menu.into_values().next() {
                Some(referenced) => referenced,
                None => {
                    return Err(Error::new(
                        1301648328,
                        format!(
                            "This page (ID {this_uid_string}) is of type \"Shortcut\" and configured to redirect to a subpage. However, this page has no accessible subpages."
                        ),
                    ));
                }
            }
        };
        self.resolve_referenced_page_record(&referenced, page_log, iteration, disable_group_check)
    }

    /// `resolveShortcutPage()`: a shortcut page is replaced by its target, which gets
    /// `_SHORTCUT_ORIGINAL_PAGE_UID`.
    pub fn resolve_shortcut_page(
        &self,
        page: &Record,
        disable_group_access_check: bool,
    ) -> Result<Record, Error> {
        if int(page, "doktype") != DOKTYPE_SHORTCUT {
            return Ok(page.clone());
        }
        let shortcut_mode = int(page, "shortcut_mode");
        let shortcut_target = page
            .get("shortcut")
            .map(Field::as_string)
            .unwrap_or_default();
        let uid = page.get("uid").cloned().unwrap_or(Field::Null);
        let shortcut = self.get_page_shortcut(
            &shortcut_target,
            shortcut_mode,
            &uid,
            20,
            Vec::new(),
            disable_group_access_check,
        )?;
        if shortcut.is_empty() {
            return Ok(page.clone());
        }
        let mut resolved = shortcut;
        resolved.insert(
            "_SHORTCUT_ORIGINAL_PAGE_UID".into(),
            Field::Int(uid.as_int()),
        );
        Ok(resolved)
    }

    /// `resolveLinkPage()`: the page a page of doktype "Link" points to.
    pub fn resolve_link_page(
        &self,
        page: &Record,
        disable_group_access_check: bool,
    ) -> Result<Record, Error> {
        if int(page, "doktype") != DOKTYPE_LINK {
            return Ok(page.clone());
        }
        let link = page.get("link").map(Field::as_string).unwrap_or_default();
        match link::resolve(&link)? {
            Some(target) => {
                self.get_page_link(target, page, 20, Vec::new(), disable_group_access_check)
            }
            None => Ok(page.clone()),
        }
    }

    /// `getPageLink()`.
    fn get_page_link(
        &self,
        target: PageLink,
        page: &Record,
        iteration: i64,
        page_log: Vec<Field>,
        disable_group_check: bool,
    ) -> Result<Record, Error> {
        let referenced_id = match target {
            PageLink::Current => return Ok(page.clone()),
            PageLink::Page(uid) => uid,
        };
        let referenced = self.get_page(referenced_id, disable_group_check)?;
        if referenced.is_empty() {
            return Err(Error::new(
                1761831322,
                format!(
                    "This page (ID {}) is of type \"Link\" and configured to redirect to a page, which is not accessible (ID {referenced_id}).",
                    int(page, "uid")
                ),
            ));
        }
        self.resolve_referenced_page_record(&referenced, page_log, iteration, disable_group_check)
    }

    /// `resolveReferencedPageRecord()`: shortcuts and links resolved to their final page.
    pub fn resolve_referenced_page_record(
        &self,
        page: &Record,
        mut page_log: Vec<Field>,
        iteration: i64,
        disable_group_check: bool,
    ) -> Result<Record, Error> {
        let doktype = int(page, "doktype");
        if doktype != DOKTYPE_LINK && doktype != DOKTYPE_SHORTCUT {
            return Ok(page.clone());
        }
        let uid = page.get("uid").cloned().unwrap_or(Field::Null);
        let chain = |log: &[Field]| {
            log.iter()
                .map(Field::as_string)
                .collect::<Vec<_>>()
                .join(" → ")
        };
        if page_log.contains(&uid) {
            page_log.push(uid);
            return Err(Error::new(
                1294587212,
                format!(
                    "A circular reference occurred while resolving page references (shortcut/link). Chain: {}",
                    chain(&page_log)
                ),
            ));
        }
        page_log.push(uid.clone());
        if iteration <= 0 {
            return Err(Error::new(
                1763640566,
                format!(
                    "Resolving page references reached max depth before resolving final page record for shortcut/link. Chain: {}",
                    chain(&page_log)
                ),
            ));
        }
        if doktype == DOKTYPE_LINK {
            let link = page.get("link").map(Field::as_string).unwrap_or_default();
            return match link::resolve(&link)? {
                Some(target) => {
                    self.get_page_link(target, page, iteration - 1, page_log, disable_group_check)
                }
                None => Ok(page.clone()),
            };
        }
        let shortcut = page
            .get("shortcut")
            .map(Field::as_string)
            .unwrap_or_default();
        self.get_page_shortcut(
            &shortcut,
            int(page, "shortcut_mode"),
            &uid,
            iteration - 1,
            page_log,
            disable_group_check,
        )
    }

    /// `getMountPointInfo()`, for a page given by uid and optionally its record.
    pub fn get_mount_point_info(
        &self,
        page_id: i64,
        page: Option<&Record>,
    ) -> Result<MountPointInfo, Error> {
        self.mount_point_info(page_id, page, &[], &Field::Int(0))
    }

    fn mount_point_info(
        &self,
        page_id: i64,
        page: Option<&Record>,
        previous_mount_pids: &[i64],
        first_page_uid: &Field,
    ) -> Result<MountPointInfo, Error> {
        if !self.globals.enable_mount_pids {
            return Ok(MountPointInfo::None);
        }
        if let Some(cached) = self.mount_point_cache.borrow().get(&page_id) {
            return Ok(cached.clone());
        }
        let page = match page {
            Some(page) => Some(page.clone()),
            None => {
                let mut page = self.mount_point_record(page_id)?;
                self.version_ol("pages", &mut page, false, false)?;
                page
            }
        };
        let first_page_uid = if first_page_uid.is_truthy() {
            first_page_uid.clone()
        } else {
            match page.as_ref() {
                Some(page) if int(page, "l10n_parent") != 0 => Field::Int(int(page, "l10n_parent")),
                Some(page) => page.get("uid").cloned().unwrap_or(Field::Int(0)),
                None => Field::Int(0),
            }
        };
        let mut result = MountPointInfo::None;
        if let Some(page) = &page {
            let mount_pid = int(page, "mount_pid");
            if int(page, "doktype") == DOKTYPE_MOUNTPOINT
                && mount_pid > 0
                && !previous_mount_pids.contains(&mount_pid)
            {
                let mut mount_record = self.mount_point_record(mount_pid)?;
                self.version_ol("pages", &mut mount_record, false, false)?;
                result = match mount_record {
                    Some(mount_record) => {
                        let mut previous = previous_mount_pids.to_vec();
                        previous.push(mount_pid);
                        match self.mount_point_info(
                            mount_pid,
                            Some(&mount_record),
                            &previous,
                            &first_page_uid,
                        )? {
                            MountPointInfo::None => MountPointInfo::Mount(Box::new(MountPoint {
                                mount_pid,
                                overlay: page.get("mount_pid_ol").cloned().unwrap_or(Field::Null),
                                mp_var: format!("{mount_pid}-{}", first_page_uid.as_string()),
                                mount_point_rec: page.clone(),
                                mount_pid_rec: mount_record,
                            })),
                            recursive => recursive,
                        }
                    }
                    None => MountPointInfo::Broken,
                };
            }
        }
        self.mount_point_cache
            .borrow_mut()
            .insert(page_id, result.clone());
        Ok(result)
    }

    /// The fields `getMountPointInfo()` selects of a page.
    fn mount_point_record(&self, uid: i64) -> Result<Option<Record>, Error> {
        let mut query = self.query(Self::deleted_restriction_only());
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", parameter);
        query
            .select(&[
                "uid",
                "pid",
                "doktype",
                "mount_pid",
                "mount_pid_ol",
                "t3ver_state",
                "l10n_parent",
            ])
            .from("pages", None)
            .and_where(condition);
        Ok(query.fetch_one()?.map(from_row))
    }

    /// `filterAccessiblePageIds()`: the uids of pages visible with the restrictions, by
    /// default the frontend restrictions of the context.
    pub fn filter_accessible_page_ids(
        &self,
        page_ids: &[i64],
        restrictions: Option<Restrictions>,
    ) -> Result<Vec<i64>, Error> {
        if page_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut query = self.query(restrictions.unwrap_or_else(|| self.frontend_restrictions()));
        let ids = query.create_named_parameter_array(page_ids.iter().copied());
        let condition = query.expr().in_list("uid", &ids);
        query
            .select(&["uid"])
            .from("pages", None)
            .and_where(condition);
        Ok(query
            .fetch_all()?
            .iter()
            .map(|row| row.get("uid").map_or(0, Value::as_int))
            .collect())
    }

    /// `checkRecord()`: the record if it is accessible, with workspace overlay.
    pub fn check_record(
        &self,
        table: &str,
        uid: i64,
        check_page: bool,
    ) -> Result<Option<Record>, Error> {
        if !self.tca.has(table) || uid <= 0 {
            return Ok(None);
        }
        let mut query = self.query(self.frontend_restrictions());
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", parameter);
        query.select(&["*"]).from(table, None).and_where(condition);
        let mut row = query.fetch_one()?.map(from_row);
        self.version_ol(table, &mut row, false, false)?;
        let Some(row) = row else {
            return Ok(None);
        };
        if !check_page {
            return Ok(Some(row));
        }
        let mut query = self.query(self.frontend_restrictions());
        let parameter = query.create_named_parameter(int(&row, "pid"));
        let condition = query.expr().eq("uid", parameter);
        query.count("*").from("pages", None).and_where(condition);
        let count = query.fetch_one_value()?.map_or(0, |value| value.as_int());
        Ok((count > 0).then_some(row))
    }

    /// `getRawRecord()`: the record with workspace overlay, only deleted records excluded.
    pub fn get_raw_record(
        &self,
        table: &str,
        uid: i64,
        fields: &[&str],
    ) -> Result<Option<Record>, Error> {
        if uid <= 0 || !self.tca.has(table) {
            return Ok(None);
        }
        let mut query = self.query(Self::deleted_restriction_only());
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", parameter);
        query.select(fields).from(table, None).and_where(condition);
        let mut row = query.fetch_one()?.map(from_row);
        self.version_ol(table, &mut row, false, false)?;
        Ok(row)
    }

    /// `getDefaultConstraints()`: the enable field constraints by name. `ignore` holds the
    /// `enablecolumns` keys (and `pid`) to leave out, mapped to whether they are ignored.
    pub fn get_default_constraints(
        &self,
        table: &str,
        ignore: &[(&str, bool)],
        table_alias: Option<&str>,
    ) -> IndexMap<String, String> {
        let mut constraints = IndexMap::new();
        if !self.tca.has(table) {
            return constraints;
        }
        let alias = table_alias.unwrap_or(table);
        let ignored = |key: &str| {
            ignore
                .iter()
                .rev()
                .find(|(k, _)| *k == key)
                .map(|&(_, v)| v)
        };
        let visibility = &self.context.visibility;
        let ignore_disabled = ignored("disabled").unwrap_or(if table == "pages" {
            visibility.include_hidden_pages
        } else {
            visibility.include_hidden_content
        });
        let ignore_start_time =
            ignored("starttime").unwrap_or(visibility.include_scheduled_records);
        let ignore_end_time = ignored("endtime").unwrap_or(visibility.include_scheduled_records);
        let expression = self.query(Restrictions::default()).expr();
        let field = |name: &str| format!("{alias}.{name}");
        let workspace_id = self.workspace_id();
        if let Some(deleted) = self.tca.soft_delete_field(table) {
            constraints.insert("deleted".into(), expression.eq(&field(&deleted), 0));
        }
        let workspace_aware = self.tca.is_workspace_aware(table);
        if workspace_aware {
            let workspaces = if workspace_id == 0 {
                expression.and(vec![
                    expression.lte(&field("t3ver_state"), 0),
                    expression.eq(&field("t3ver_wsid"), 0),
                ])
            } else {
                expression.or(vec![
                    expression.eq(&field("t3ver_wsid"), 0),
                    expression.eq(&field("t3ver_wsid"), workspace_id),
                ])
            };
            constraints.insert("workspaces".into(), workspaces);
            if !ignored("pid").unwrap_or(false) {
                constraints.insert(
                    "pid".into(),
                    expression.or(vec![
                        expression.eq(&field("t3ver_oid"), 0),
                        expression.eq(&field("t3ver_state"), 4),
                    ]),
                );
            }
        }
        if workspace_id == 0 || !workspace_aware {
            let access_time = self.context.date.access_time();
            if let Some(disabled) = self.tca.disabled_field(table)
                && !ignore_disabled
            {
                constraints.insert("disabled".into(), expression.eq(&field(&disabled), 0));
            }
            if let Some(start_time) = self.tca.start_time_field(table)
                && !ignore_start_time
            {
                constraints.insert(
                    "starttime".into(),
                    expression.lte(&field(&start_time), access_time),
                );
            }
            if let Some(end_time) = self.tca.end_time_field(table)
                && !ignore_end_time
            {
                let end_time = field(&end_time);
                constraints.insert(
                    "endtime".into(),
                    expression.or(vec![
                        expression.eq(&end_time, 0),
                        expression.gt(&end_time, access_time),
                    ]),
                );
            }
            if let Some(user_group) = self.tca.user_group_field(table)
                && !ignored("fe_group").unwrap_or(false)
            {
                constraints.insert(
                    "fe_group".into(),
                    strip_logical_operator_prefix(
                        &self.get_multiple_groups_where_clause(&field(&user_group)),
                    ),
                );
            }
        }
        let refused = IndexMap::from([("event".to_string(), "1=0".to_string())]);
        let event = || ModifyDefaultConstraintsForDatabaseQueryEvent {
            table: table.to_string(),
            table_alias: alias.to_string(),
            constraints: constraints.clone(),
            enable_fields_to_ignore: ignore
                .iter()
                .filter(|(_, ignored)| *ignored)
                .map(|(name, _)| name.to_string())
                .collect(),
            context: self.context.clone(),
        };
        let events = &self.context.events;
        events.decide(event, refused, |event| match event {
            Some(event) => event.constraints,
            None => constraints.clone(),
        })
    }

    /// Keeps the error of a listener, with its class, for the end of the request.
    fn fail(&self, error: EventError) -> Error {
        let code = match &error {
            EventError::Exception { code, .. } => *code as u64,
            EventError::Unsupported(_) => 0,
        };
        let message = error.to_string();
        self.context.events.report(error);
        Error::new(code, message)
    }

    /// `getMultipleGroupsWhereClause()`: ` AND (...)` matching records without group
    /// restriction or with one of the user's groups. Upstream's `$table` argument only picks
    /// the database connection.
    pub fn get_multiple_groups_where_clause(&self, field: &str) -> String {
        let expression = self.query(Restrictions::default()).expr();
        let mut checks = vec![
            expression.eq(field, expression.literal("")),
            expression.is_null(field),
            expression.eq(field, expression.literal("0")),
        ];
        for group in &self.context.frontend_user.group_ids {
            let group = expression.literal(&group.to_string());
            checks.push(expression.in_set(field, &group).expect("a number"));
        }
        format!(" AND ({})", expression.or(checks))
    }

    /// `versionOL()`: the record replaced by its workspace version. `None` when the record
    /// must not be shown (deleted, moved away with `unset_move_pointers`, not accessible).
    pub fn version_ol(
        &self,
        table: &str,
        row: &mut Option<Record>,
        unset_move_pointers: bool,
        bypass_enable_fields_check: bool,
    ) -> Result<(), Error> {
        if self.workspace_id() <= 0 {
            return Ok(());
        }
        let Some(current) = row.as_ref() else {
            return Ok(());
        };
        if !isset(current, "uid") || !isset(current, "t3ver_oid") {
            return Ok(());
        }
        let fields: Vec<String> = purge_computed_properties(current).into_keys().collect();
        let incoming_is_move_version = int(current, "t3ver_oid") > 0
            && version_state(current) == Some(VersionState::MovePointer);
        if incoming_is_move_version {
            let mut query = self.query(Self::deleted_restriction_only());
            let parameter = query.create_named_parameter(int(current, "t3ver_oid"));
            let condition = query.expr().eq("uid", parameter);
            let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
            query.select(&fields).from(table, None).and_where(condition);
            // A move pointer whose live record is gone has nothing to point to (logged upstream).
            *row = query.fetch_one()?.map(from_row);
        }
        let Some(live) = row.as_ref() else {
            return Ok(());
        };
        let workspace_version =
            self.get_workspace_version_of_record(table, live, bypass_enable_fields_check)?;
        match workspace_version {
            WorkspaceVersion::NotVersioned => {}
            WorkspaceVersion::Version(mut version) => {
                let state = version_state(&version);
                if state == Some(VersionState::MovePointer) {
                    version.insert(
                        "_ORIG_pid".into(),
                        live.get("pid").cloned().unwrap_or(Field::Null),
                    );
                }
                if state != Some(VersionState::NewPlaceholder) {
                    let uid = version.get("uid").cloned().unwrap_or(Field::Null);
                    version.insert("_ORIG_uid".into(), uid);
                }
                version.insert(
                    "uid".into(),
                    live.get("uid").cloned().unwrap_or(Field::Null),
                );
                let unset = state == Some(VersionState::DeletePlaceholder)
                    || (state == Some(VersionState::MovePointer)
                        && !incoming_is_move_version
                        && unset_move_pointers);
                *row = (!unset).then_some(version);
            }
            WorkspaceVersion::LiveAccessible => {
                if VersionState::indicates_placeholder(version_state(live)) {
                    *row = None;
                }
            }
            WorkspaceVersion::VersionInaccessible | WorkspaceVersion::LiveInaccessible => {
                *row = None
            }
        }
        Ok(())
    }

    /// `getWorkspaceVersionOfRecord()`.
    pub fn get_workspace_version_of_record(
        &self,
        table: &str,
        live_record: &Record,
        bypass_enable_fields_check: bool,
    ) -> Result<WorkspaceVersion, Error> {
        self.workspace_version_of_record(
            table,
            live_record,
            bypass_enable_fields_check,
            &self.context.visibility,
        )
    }

    fn workspace_version_of_record(
        &self,
        table: &str,
        live_record: &Record,
        bypass_enable_fields_check: bool,
        visibility: &VisibilityAspect,
    ) -> Result<WorkspaceVersion, Error> {
        let uid = int(live_record, "uid");
        let workspace_id = self.workspace_id();
        if workspace_id == 0 || !self.tca.is_workspace_aware(table) {
            return Ok(WorkspaceVersion::NotVersioned);
        }
        let fields: Vec<String> = purge_computed_properties(live_record).into_keys().collect();
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        let mut query = self.query(Self::deleted_restriction_only());
        let workspace = query.create_named_parameter(workspace_id);
        let uid_parameter = query.create_named_parameter(uid);
        let new_placeholder = query.create_named_parameter(1);
        let oid_parameter = query.create_named_parameter(uid);
        let expression = query.expr();
        query
            .select(&fields)
            .from(table, None)
            .and_where(expression.and(vec![
                expression.eq("t3ver_wsid", workspace),
                expression.or(vec![
                    expression.and(vec![
                        expression.eq("uid", uid_parameter),
                        expression.eq("t3ver_state", new_placeholder),
                    ]),
                    expression.eq("t3ver_oid", oid_parameter),
                ]),
            ]))
            .set_max_results(1);
        if let Some(version) = query.fetch_one()?.map(from_row) {
            return Ok(
                if bypass_enable_fields_check || self.access_granted(table, &version, visibility) {
                    WorkspaceVersion::Version(version)
                } else {
                    WorkspaceVersion::VersionInaccessible
                },
            );
        }
        Ok(
            if bypass_enable_fields_check || self.access_granted(table, live_record, visibility) {
                WorkspaceVersion::LiveAccessible
            } else {
                WorkspaceVersion::LiveInaccessible
            },
        )
    }

    /// `RecordAccessVoter::accessGranted()` with the context's visibility.
    pub fn record_access_granted(&self, table: &str, record: &Record) -> bool {
        self.access_granted(table, record, &self.context.visibility)
    }

    /// `RecordAccessVoter::accessGranted()`.
    fn access_granted(&self, table: &str, record: &Record, visibility: &VisibilityAspect) -> bool {
        let event = || RecordAccessGrantedEvent {
            table: table.to_string(),
            record: record.clone(),
            context: Context {
                visibility: *visibility,
                ..self.context.clone()
            },
            access_granted: None,
        };
        let events = &self.context.events;
        events.decide(event, false, |event| match event {
            Some(event) => event
                .access_granted
                .unwrap_or_else(|| self.access_granted_by_fields(table, &event.record, visibility)),
            None => self.access_granted_by_fields(table, record, visibility),
        })
    }

    /// `accessGranted()` without a decision of a listener.
    fn access_granted_by_fields(
        &self,
        table: &str,
        record: &Record,
        visibility: &VisibilityAspect,
    ) -> bool {
        let include_hidden = if table == "pages" {
            visibility.include_hidden_pages
        } else {
            visibility.include_hidden_content
        };
        if let Some(field) = self.tca.disabled_field(table)
            && truthy(record, &field)
            && !include_hidden
        {
            return false;
        }
        let access_time = self.globals.sim_access_time;
        if let Some(field) = self.tca.start_time_field(table)
            && isset(record, &field)
            && int(record, &field) > access_time
            && !visibility.include_scheduled_records
        {
            return false;
        }
        if let Some(field) = self.tca.end_time_field(table)
            && isset(record, &field)
            && int(record, &field) != 0
            && int(record, &field) < access_time
            && !visibility.include_scheduled_records
        {
            return false;
        }
        self.group_access_granted(table, record)
    }

    /// `RecordAccessVoter::groupAccessGranted()`.
    fn group_access_granted(&self, table: &str, record: &Record) -> bool {
        let Some(field) = self.tca.user_group_field(table) else {
            return true;
        };
        if !truthy(record, &field) {
            return true;
        }
        let groups = record[&field].as_string();
        let groups: Vec<&str> = groups.split(',').collect();
        self.context
            .frontend_user
            .group_ids
            .iter()
            .any(|id| groups.contains(&id.to_string().as_str()))
    }

    /// `RecordAccessVoter::accessGrantedForPageInRootLine()` with the context's visibility.
    pub fn access_granted_for_page_in_root_line(&self, page: &Record) -> bool {
        self.access_granted_for_page_in_rootline(page)
    }

    /// `RecordAccessVoter::accessGrantedForPageInRootLine()`.
    fn access_granted_for_page_in_rootline(&self, page: &Record) -> bool {
        !truthy(page, "extendToSubpages")
            || self.access_granted("pages", page, &self.context.visibility)
    }

    /// `getPageIdsRecursive()`: the pages and their descendants. Keys are the positions
    /// `array_unique()` keeps.
    pub fn get_page_ids_recursive(
        &self,
        page_ids: &[i64],
        depth: i64,
    ) -> Result<IndexMap<usize, i64>, Error> {
        if page_ids.is_empty() {
            return Ok(IndexMap::new());
        }
        if depth == 0 {
            return Ok(page_ids.iter().copied().enumerate().collect());
        }
        let mut all = Vec::new();
        for &page_id in page_ids {
            all.push(page_id);
            all.extend(self.get_descendant_page_ids_recursive(page_id, depth, 0, &[], false)?);
        }
        let mut unique = IndexMap::new();
        for (position, id) in all.into_iter().enumerate() {
            if !unique.values().any(|&existing| existing == id) {
                unique.insert(position, id);
            }
        }
        Ok(unique)
    }

    /// `getDescendantPageIdsRecursive()`: the visible subpages of a page, mount points
    /// followed.
    pub fn get_descendant_page_ids_recursive(
        &self,
        start_page_id: i64,
        depth: i64,
        begin: i64,
        exclude_page_ids: &[i64],
        bypass_enable_fields_check: bool,
    ) -> Result<Vec<i64>, Error> {
        if start_page_id == 0
            || self
                .get_raw_record("pages", start_page_id, &["uid"])?
                .is_none()
        {
            return Ok(Vec::new());
        }
        let mut start_page_id = start_page_id;
        let mut include_page_id = false;
        if let MountPointInfo::Mount(info) = self.get_mount_point_info(start_page_id, None)? {
            start_page_id = info.mount_pid;
            include_page_id = info.overlay.is_truthy();
        }
        let mut ids = self.subpages_recursive(
            start_page_id,
            depth,
            begin,
            exclude_page_ids,
            bypass_enable_fields_check,
            Vec::new(),
        )?;
        if include_page_id {
            ids.insert(0, start_page_id);
        }
        Ok(ids)
    }

    /// `getSubpagesRecursive()`.
    fn subpages_recursive(
        &self,
        page_id: i64,
        depth: i64,
        begin: i64,
        exclude_page_ids: &[i64],
        bypass: bool,
        mut previous_ids: Vec<i64>,
    ) -> Result<Vec<i64>, Error> {
        let mut ids = Vec::new();
        if depth == 0 {
            return Ok(ids);
        }
        if begin <= 0 {
            previous_ids.push(page_id);
        }
        let restrictions = Restrictions {
            restrictions: vec![
                Restriction::Deleted,
                Restriction::Workspace {
                    workspace_id: self.workspace_id(),
                    include_all_versioned_records: false,
                },
            ],
            visibility: None,
        };
        let mut query = self.query(restrictions.clone());
        let parameter = query.create_named_parameter(page_id);
        let expression = query.expr();
        query
            .select(&["*"])
            .from("pages", None)
            .and_where(expression.and(vec![
                expression.eq("pid", parameter),
                expression.eq("sys_language_uid", 0),
            ]))
            .order_by("sorting", Order::Asc);
        if !exclude_page_ids.is_empty() {
            let excluded = query.create_named_parameter_array(exclude_page_ids.iter().copied());
            let condition = query.expr().not_in_list("uid", &excluded);
            query.and_where(condition);
        }
        for row in query.fetch_all()? {
            let row = from_row(row);
            let mut version = version_state(&row);
            let mut row = Some(row);
            self.version_ol("pages", &mut row, false, bypass)?;
            let Some(mut page) = row else {
                continue;
            };
            if int(&page, "doktype") == DOKTYPE_BE_USER_SECTION
                || VersionState::indicates_placeholder(version)
            {
                continue;
            }
            let mut next_id = int(&page, "uid");
            let mount_info = self.mount_point_info(next_id, Some(&page), &[], &Field::Int(0))?;
            if let MountPointInfo::Mount(info) = &mount_info
                && info.overlay.is_truthy()
            {
                next_id = info.mount_pid;
                let mut query = self.query(restrictions.clone());
                let parameter = query.create_named_parameter(next_id);
                let condition = query.expr().eq("uid", parameter);
                query
                    .select(&["*"])
                    .from("pages", None)
                    .and_where(condition)
                    .order_by("sorting", Order::Asc)
                    .set_max_results(1);
                if !exclude_page_ids.is_empty() {
                    let excluded =
                        query.create_named_parameter_array(exclude_page_ids.iter().copied());
                    let condition = query.expr().not_in_list("uid", &excluded);
                    query.and_where(condition);
                }
                let mut mounted = query.fetch_one()?.map(from_row);
                self.version_ol("pages", &mut mounted, false, false)?;
                version = mounted
                    .as_ref()
                    .map_or(Some(VersionState::Default), version_state);
                let Some(mounted) = mounted else {
                    continue;
                };
                if int(&mounted, "doktype") == DOKTYPE_BE_USER_SECTION
                    || VersionState::indicates_placeholder(version)
                {
                    continue;
                }
                page = mounted;
            }
            if bypass || self.access_granted_for_page_in_rootline(&page) {
                if begin <= 0
                    && (bypass || self.access_granted("pages", &page, &self.context.visibility))
                {
                    ids.push(next_id);
                }
                if let MountPointInfo::Mount(info) = &mount_info
                    && !info.overlay.is_truthy()
                {
                    next_id = info.mount_pid;
                }
                if !previous_ids.contains(&next_id) {
                    ids.extend(self.subpages_recursive(
                        next_id,
                        depth - 1,
                        begin - 1,
                        exclude_page_ids,
                        bypass,
                        previous_ids.clone(),
                    )?);
                }
            }
        }
        Ok(ids)
    }

    /// `checkIfPageIsHidden()`: whether the page (in the language) is hidden in the current
    /// workspace, which makes the frontend a preview.
    pub fn check_if_page_is_hidden(
        &self,
        page_id: i64,
        language_aspect: &LanguageAspect,
    ) -> Result<bool, Error> {
        if page_id == 0 {
            return Ok(false);
        }
        let mut query = self.query(Self::deleted_restriction_only());
        query.select(&["*"]).from("pages", None).set_max_results(1);
        if language_aspect.id > 0 {
            let mut languages = vec![language_aspect.id];
            languages.extend(language_aspect.fallback_languages());
            let parent = query.create_named_parameter(page_id);
            let language_ids =
                query.create_named_parameter_array(languages.iter().copied().filter(|&id| id != 0));
            let expression = query.expr();
            let mut constraint = expression.and(vec![
                expression.eq("l10n_parent", parent),
                expression.in_list("sys_language_uid", &language_ids),
            ]);
            if languages.contains(&0) {
                let uid = query.create_named_parameter(page_id);
                constraint = expression.or(vec![
                    constraint,
                    expression.and(vec![
                        expression.eq("uid", uid),
                        expression.eq("sys_language_uid", 0),
                    ]),
                ]);
            }
            query
                .and_where(constraint)
                .order_by("sys_language_uid", Order::Desc);
        } else {
            let uid = query.create_named_parameter(page_id);
            let condition = query.expr().eq("uid", uid);
            query.and_where(condition);
        }
        let Some(page) = query.fetch_one()?.map(from_row) else {
            return Ok(false);
        };
        if self.workspace_id() > 0 {
            let target = self.workspace_version_of_record(
                "pages",
                &page,
                false,
                &VisibilityAspect::default(),
            )?;
            return Ok(matches!(
                target,
                WorkspaceVersion::VersionInaccessible | WorkspaceVersion::LiveInaccessible
            ));
        }
        let exec_time = self.globals.sim_exec_time;
        Ok(truthy(&page, "hidden")
            || int(&page, "starttime") > exec_time
            || (int(&page, "endtime") != 0 && int(&page, "endtime") <= exec_time))
    }
}

/// `purgeComputedProperties()`.
fn purge_computed_properties(row: &Record) -> Record {
    row.iter()
        .filter(|(key, _)| !COMPUTED_PROPERTY_NAMES.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `QueryHelper::stripLogicalOperatorPrefix()`.
pub(crate) fn strip_logical_operator_prefix(constraint: &str) -> String {
    let is_space = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C');
    let mut rest = typo3_core::php::trim(constraint);
    while let Some(operator) = ["AND", "OR"]
        .into_iter()
        .find(|operator| starts_with_ignore_case(rest, operator))
    {
        rest = rest[operator.len()..].trim_start_matches(is_space);
    }
    rest.to_string()
}

/// `QueryHelper::parseOrderBy()`: field and optional direction per ordering.
fn parse_order_by(input: &str) -> Vec<(String, Option<String>)> {
    let mut input = typo3_core::php::trim(input);
    while starts_with_ignore_case(input, "ORDER") {
        let rest = input[5..].trim_start();
        if !starts_with_ignore_case(rest, "BY") {
            break;
        }
        input = rest[2..].trim_start();
    }
    split_outside_parentheses(input, ',')
        .iter()
        .map(|expression| typo3_core::php::trim(expression))
        .filter(|expression| !expression.is_empty())
        .map(|expression| {
            // array_filter() keeps the keys: a direction after two spaces is lost.
            let mut parts = split_outside_parentheses(expression, ' ').into_iter();
            let field = parts.next().unwrap_or_default();
            (field, parts.next().filter(|order| !order.is_empty()))
        })
        .collect()
}

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// `QueryHelper::splitOutsideParentheses()`.
fn split_outside_parentheses(input: &str, delimiter: char) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut depth = 0usize;
    for c in input.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if c == delimiter && depth == 0 {
            parts.push(String::new());
        } else if let Some(last) = parts.last_mut() {
            last.push(c);
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_logical_operators_like_upstream() {
        assert_eq!(strip_logical_operator_prefix(" AND (a = 1)"), "(a = 1)");
        assert_eq!(strip_logical_operator_prefix("and or  x"), "x");
        assert_eq!(strip_logical_operator_prefix("ANDROID = 1"), "ROID = 1");
    }

    #[test]
    fn parses_order_by() {
        assert_eq!(
            parse_order_by("ORDER BY sorting DESC, uid"),
            vec![
                ("sorting".into(), Some("DESC".into())),
                ("uid".into(), None)
            ]
        );
    }
}
