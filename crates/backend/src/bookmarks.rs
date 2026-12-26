//! Bookmarks: `BookmarkController`, `BookmarkService`, `BookmarkRepository` and the voters.

use typo3_authentication::Permission;
use typo3_authentication::database::database_error;
use typo3_authentication::user::PageReference;
use typo3_backend_utility::record::get_record;
use typo3_database::{Order, QueryBuilder, Restrictions, Row};
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_resource::class;

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::fal::fal_error;
use crate::php::{to_int, to_string};
use crate::shell::Shell;
use crate::view::fluid_error;

const TABLE: &str = "sys_be_shortcuts";
const GROUP_TABLE: &str = "sys_be_shortcuts_group";
const GROUP_DEFAULT: i64 = 0;
const GROUP_SUPERGLOBAL: i64 = -100;

fn array(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Array {
    entries
        .into_iter()
        .map(|(name, value)| (Key::from(name), value))
        .collect()
}

fn text(row: &Array, name: &str) -> String {
    row.at(&[name]).map(to_string).unwrap_or_default()
}

fn int(row: &Array, name: &str) -> i64 {
    row.at(&[name]).map_or(0, to_int)
}

/// A group: `system` and `global` ones have a number, those of users a UUID.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum GroupId {
    Number(i64),
    Uuid(String),
}

impl GroupId {
    /// `$row['group_uuid'] ?? (int)$row['sc_group']`.
    fn of(bookmark: &Array) -> Self {
        match bookmark.at(&["group_uuid"]).filter(|uuid| !uuid.is_null()) {
            Some(uuid) => Self::Uuid(to_string(uuid)),
            None => Self::Number(int(bookmark, "sc_group")),
        }
    }

    fn is_global(&self) -> bool {
        matches!(self, Self::Number(id) if *id < 0)
    }

    fn value(&self) -> Value {
        match self {
            Self::Number(id) => Value::Int(*id),
            Self::Uuid(uuid) => Value::from(uuid.as_str()),
        }
    }
}

pub(crate) struct Bookmarks<'h, 's, 'a> {
    shell: &'h Shell<'s, 'a>,
    user_id: i64,
    is_admin: bool,
}

impl<'h, 's, 'a> Bookmarks<'h, 's, 'a> {
    pub fn new(shell: &'h Shell<'s, 'a>) -> Self {
        let user_id = shell
            .scope
            .user
            .borrow()
            .as_ref()
            .and_then(typo3_authentication::BackendUser::user_id);
        Self {
            shell,
            user_id: user_id.unwrap_or(0),
            is_admin: shell.is_admin(),
        }
    }

    fn query(&self) -> QueryBuilder<'h> {
        self.shell
            .scope
            .database
            .query_builder(Restrictions::default())
    }

    fn rows(query: &QueryBuilder<'_>) -> Result<Vec<Array>, Error> {
        let rows = query.fetch_all().map_err(database_error)?;
        Ok(rows
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect())
    }

    fn execute(query: &QueryBuilder<'_>) -> Result<u64, Error> {
        query.execute_statement().map_err(database_error)
    }

    /// `findByUser()`: the own bookmarks and those of all users.
    fn rows_of_user(&self) -> Result<Vec<Array>, Error> {
        let mut query = self.query();
        let user = query.create_named_parameter(self.user_id);
        let zero = query.create_named_parameter(0);
        let zero_of_global = query.create_named_parameter(0);
        let expr = query.expr();
        let own = expr.and(vec![expr.eq("userid", &user), expr.gte("sc_group", &zero)]);
        let condition = expr.or(vec![own, expr.lt("sc_group", &zero_of_global)]);
        query
            .select(&["*"])
            .from(TABLE, None)
            .and_where(condition)
            .order_by("sc_group", Order::Asc)
            .order_by("sorting", Order::Asc);
        Self::rows(&query)
    }

    fn row(&self, id: i64) -> Result<Option<Array>, Error> {
        let mut query = self.query();
        let id = query.create_named_parameter(id);
        let condition = query.expr().eq("uid", &id);
        query.select(&["*"]).from(TABLE, None).and_where(condition);
        Ok(Self::rows(&query)?.into_iter().next())
    }

    fn groups_of_user(&self) -> Result<Vec<Array>, Error> {
        let mut query = self.query();
        let user = query.create_named_parameter(self.user_id);
        let condition = query.expr().eq("userid", &user);
        query
            .select(&["*"])
            .from(GROUP_TABLE, None)
            .and_where(condition)
            .order_by("sorting", Order::Asc);
        Self::rows(&query)
    }

    /// Whether the group exists and belongs to the user, which allows everything
    /// (`BookmarkGroupVoter`).
    fn is_own_group(&self, uuid: &str) -> Result<bool, Error> {
        let mut query = self.query();
        let uuid = query.create_named_parameter(uuid);
        let condition = query.expr().eq("uuid", &uuid);
        query
            .select(&["*"])
            .from(GROUP_TABLE, None)
            .and_where(condition);
        let group = Self::rows(&query)?.into_iter().next();
        Ok(group.is_some_and(|group| int(&group, "userid") == self.user_id))
    }

    /// `getGroups()`.
    pub fn groups(&self) -> Result<Vec<Value>, Error> {
        Ok(self
            .sorted_groups()?
            .into_iter()
            .map(|(_, group)| group)
            .collect())
    }

    fn sorted_groups(&self) -> Result<Vec<(GroupId, Value)>, Error> {
        let mut groups = Vec::new();
        let mut add = |id: GroupId, label: String, priority: i64, sorting: i64| {
            let group = array([
                ("id", id.value()),
                ("label", Value::from(label)),
                (
                    "type",
                    Value::from(["user", "system", "global"][priority as usize]),
                ),
                ("priority", Value::Int(priority)),
                ("sorting", Value::Int(sorting)),
                ("editable", Value::Bool(priority == 0)),
                ("selectable", Value::Bool(self.is_admin || !id.is_global())),
            ]);
            groups.push(((priority, sorting, id), Value::Array(group)));
        };
        for row in self.groups_of_user()? {
            let id = GroupId::Uuid(text(&row, "uuid"));
            add(id, text(&row, "label"), 0, int(&row, "sorting"));
        }
        let global = self.shell.sl("core.bookmarks:global")?;
        let ts_config = self.shell.ts_config()?;
        if let Some(Value::Array(configured)) = ts_config.at(&["options.", "bookmarkGroups."]) {
            let mut sorting = 0;
            for (id, label) in configured.iter() {
                let id = crate::php::bytes_to_int(crate::php::key_string(id).as_bytes());
                if id <= 0 || id == 100 || !label.to_bool() || matches!(label, Value::Array(_)) {
                    continue;
                }
                let label = self.shell.sl(&to_string(label))?;
                add(GroupId::Number(id), label.clone(), 1, sorting);
                add(
                    GroupId::Number(-id),
                    format!("{global}: {label}"),
                    2,
                    sorting,
                );
                sorting += 1;
            }
        }
        let all = self.shell.sl("core.bookmarks:all")?;
        let all_id = GroupId::Number(GROUP_SUPERGLOBAL);
        add(all_id, format!("{global}: {all}"), 2, 0);
        let default = self.shell.sl("core.bookmarks:group_default")?;
        add(GroupId::Number(GROUP_DEFAULT), default, 1, 100);
        // array_multisort() compares equal ones by their properties, the id first
        groups.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(groups
            .into_iter()
            .map(|((_, _, id), group)| (id, group))
            .collect())
    }

    /// `getBookmarks()`.
    pub fn bookmarks(&self) -> Result<Vec<Value>, Error> {
        let rows = self.rows_of_user()?;
        let groups = self.sorted_groups()?;
        let mut bookmarks = Vec::new();
        for row in rows {
            if self.can_read(&row)?
                && let Some(bookmark) = self.bookmark_of_row(&row, &groups)?
            {
                bookmarks.push(bookmark);
            }
        }
        Ok(bookmarks)
    }

    /// `getBookmark()`.
    fn bookmark(&self, id: i64) -> Result<Option<Value>, Error> {
        match self.row(id)? {
            Some(row) if self.can_read(&row)? => self.bookmark_of_row(&row, &self.sorted_groups()?),
            _ => Ok(None),
        }
    }

    /// `migrateBookmarkGroup()` and `createBookmarkFromRow()`.
    fn bookmark_of_row(
        &self,
        row: &Array,
        groups: &[(GroupId, Value)],
    ) -> Result<Option<Value>, Error> {
        let mut group = GroupId::of(row);
        if !groups.iter().any(|(id, _)| *id == group) {
            group = GroupId::Number(match int(row, "sc_group") {
                id if id < 0 => GROUP_SUPERGLOBAL,
                _ => GROUP_DEFAULT,
            });
        }
        let row = &{
            let mut row = row.clone();
            if let GroupId::Number(id) = group {
                row.insert("group_uuid", Value::Null);
                row.insert("sc_group", id);
            }
            row
        };
        let route = text(row, "route");
        let Some(arguments) = arguments(row) else {
            return Ok(None);
        };
        let module = self.module_of_route(&route);
        if module.is_empty() {
            return Ok(None);
        }
        let (icon, overlay) = self.icon(&route, &module, &arguments)?;
        let is_accessible = self.can_navigate(row)?;
        let href = match is_accessible {
            true => self.shell.uri(&route, &arguments)?,
            false => String::new(),
        };
        let title = match text(row, "description") {
            empty if empty.is_empty() || empty == "0" => "Bookmark".to_string(),
            title => title,
        };
        Ok(Some(Value::Array(array([
            ("id", Value::Int(int(row, "uid"))),
            ("route", Value::from(route)),
            ("arguments", Value::from(text(row, "arguments"))),
            ("title", Value::from(title)),
            ("groupId", group.value()),
            ("iconIdentifier", Value::from(icon)),
            ("iconOverlayIdentifier", Value::from(overlay)),
            ("module", Value::from(module)),
            ("href", Value::from(href)),
            ("editable", Value::Bool(self.can_edit(row)?)),
            ("accessible", Value::Bool(is_accessible)),
        ]))))
    }

    /// `getModuleNameFromRouteIdentifier()`, empty for routes that are no module.
    fn module_of_route(&self, route: &str) -> String {
        if ["record_edit", "file_edit"].contains(&route) {
            return route.to_string();
        }
        let route = self.shell.scope.backend.router.route(route);
        route
            .and_then(|route| route.module.clone())
            .unwrap_or_default()
    }

    /// `resolveBookmarkIcon()`: the identifiers of the icon and its overlay.
    fn icon(
        &self,
        route: &str,
        module: &str,
        arguments: &Array,
    ) -> Result<(String, String), Error> {
        if route == "file_edit" {
            return Ok(("mimetypes-text-html".into(), String::new()));
        }
        if route != "record_edit" {
            let modules = &self.shell.scope.backend.modules;
            let icon = match modules.has_module(module) {
                true => modules.icon_identifier(module),
                false => String::new(),
            };
            return Ok(match icon.is_empty() {
                true => ("empty-empty".into(), String::new()),
                false => (icon, String::new()),
            });
        }
        let icons = &self.shell.scope.backend.icon_factory;
        let utility = self.shell.utility();
        let Some(edited) = EditedRecord::of(arguments).filter(|edited| edited.action.is_some())
        else {
            return Ok(("empty-empty".into(), String::new()));
        };
        if utility.schema(&edited.table).is_none() {
            return Ok(("default-not-found".into(), String::new()));
        }
        let row = match edited.action {
            Some(Action::Edit) => {
                let uid = Value::Int(edited.id);
                get_record(&utility, &edited.table, &uid, "*", "", true)?.unwrap_or_default()
            }
            _ => Array::new(),
        };
        let icon = icons
            .get_icon_for_record(&edited.table, &row, IconSize::Small)
            .map_err(fluid_error)?;
        let overlay = icon
            .overlay_icon()
            .map(|icon| icon.identifier().to_string());
        Ok((icon.identifier().to_string(), overlay.unwrap_or_default()))
    }

    /// `BookmarkVoter::canRead()`.
    fn can_read(&self, bookmark: &Array) -> Result<bool, Error> {
        Ok(int(bookmark, "userid") == self.user_id
            || (int(bookmark, "sc_group") < 0 && self.can_navigate(bookmark)?))
    }

    /// `BookmarkVoter::canEdit()`: admins edit the global bookmarks, nobody else does.
    fn can_edit(&self, bookmark: &Array) -> Result<bool, Error> {
        if !self.can_read(bookmark)? {
            return Ok(false);
        }
        let is_global = text(bookmark, "group_uuid").is_empty() && int(bookmark, "sc_group") < 0;
        Ok(match is_global {
            true => self.is_admin,
            false => int(bookmark, "userid") == self.user_id,
        })
    }

    /// `BookmarkVoter::canDelete()`.
    fn can_delete(&self, bookmark: &Array) -> bool {
        int(bookmark, "userid") == self.user_id || (self.is_admin && int(bookmark, "sc_group") < 0)
    }

    /// `BookmarkVoter::canNavigate()`.
    fn can_navigate(&self, bookmark: &Array) -> Result<bool, Error> {
        let route = text(bookmark, "route");
        let Some(arguments) = arguments(bookmark) else {
            return Ok(false);
        };
        let module = self.module_of_route(&route);
        if module.is_empty() {
            return Ok(false);
        }
        if route != "record_edit" {
            let user = self.shell.scope.user.borrow();
            let user = user.as_ref().expect("backend user");
            let user = self.shell.module_user(user)?;
            if !self.shell.modules().access_granted(&module, &user) {
                return Ok(false);
            }
        }
        if module == "media_management" {
            return self.can_access_folder(&text(&arguments, "id"));
        }
        self.can_access_record(&route, &arguments)
    }

    /// `BookmarkVoter::canAccessFile()`. A folder that does not exist any more is no secret.
    fn can_access_folder(&self, identifier: &str) -> Result<bool, Error> {
        if identifier.is_empty() {
            return Ok(true);
        }
        let fal = crate::fal::fal(self.shell)?;
        let storage =
            typo3_resource::storage_repository::find_by_combined_identifier(&fal.fal, identifier)
                .map_err(fal_error)?;
        let Some(storage) = storage.filter(|storage| !storage.is_fallback_storage()) else {
            return Ok(false);
        };
        let folder = identifier
            .split_once(':')
            .map_or(identifier, |(_, folder)| folder);
        Ok(match storage.get_folder(&fal.fal, folder, false) {
            Ok(_) => true,
            Err(error) => error.is(class::FOLDER_DOES_NOT_EXIST),
        })
    }

    /// `BookmarkVoter::canAccessRecord()`.
    fn can_access_record(&self, route: &str, arguments: &Array) -> Result<bool, Error> {
        let scope = self.shell.scope;
        let utility = self.shell.utility();
        let edited = match route {
            "record_edit" => EditedRecord::of(arguments),
            _ => None,
        };
        let page = match edited {
            None => int(arguments, "id"),
            Some(edited) => {
                let user = scope.user.borrow();
                let user = user.as_ref().expect("backend user");
                if !user.check("tables_modify", &edited.table) {
                    return Ok(false);
                }
                match edited.action {
                    Some(Action::New) if edited.id >= 0 => edited.id,
                    Some(_) => {
                        let uid = Value::Int(edited.id.abs());
                        let record = get_record(&utility, &edited.table, &uid, "*", "", true)?;
                        match record.filter(|record| !record.is_empty()) {
                            None => return Ok(false),
                            Some(record) if edited.table == "pages" => int(&record, "uid"),
                            Some(record) => int(&record, "pid"),
                        }
                    }
                    None => 0,
                }
            }
        };
        if page <= 0 || self.is_admin {
            return Ok(true);
        }
        let user = scope.user.borrow();
        let user = user.as_ref().expect("backend user");
        let ctx = scope.auth();
        if user
            .is_in_web_mount(&ctx, PageReference::Id(page))?
            .is_none()
        {
            return Ok(false);
        }
        match get_record(&utility, "pages", &Value::Int(page), "*", "", true)? {
            Some(page) => user.does_user_have_access(&ctx, &page, Permission::PAGE_SHOW),
            None => Ok(false),
        }
    }

    /// The bookmarks of `$ids` the user may edit or delete, in this order.
    fn manageable(&self, ids: &[i64], is_deletion: bool) -> Result<Vec<i64>, Error> {
        let mut manageable = Vec::new();
        for id in ids {
            let Some(row) = self.row(*id)? else {
                continue;
            };
            let is_granted = match is_deletion {
                true => self.can_delete(&row),
                false => self.can_edit(&row)?,
            };
            if is_granted {
                manageable.push(*id);
            }
        }
        Ok(manageable)
    }

    /// A query that changes own bookmarks: `$ids` in the place of its where condition.
    fn own(&self, ids: &[i64]) -> QueryBuilder<'h> {
        let mut query = self.query();
        let ids = query.create_named_parameter_array(ids.to_vec());
        let user = query.create_named_parameter(self.user_id);
        let expr = query.expr();
        let conditions = [expr.in_list("uid", &ids), expr.eq("userid", &user)];
        for condition in conditions {
            query.and_where(condition);
        }
        query
    }

    /// Sets the group. Only admins can use the global ones.
    fn set_group(&self, query: &mut QueryBuilder<'_>, group: &GroupId) {
        match group {
            GroupId::Uuid(uuid) => query
                .set("group_uuid", uuid.as_str())
                .set("sc_group", GROUP_DEFAULT),
            GroupId::Number(id) => {
                let id = match self.is_admin {
                    true => *id,
                    false => (*id).max(GROUP_DEFAULT),
                };
                query
                    .set("sc_group", id)
                    .set("group_uuid", typo3_database::Value::Null)
            }
        };
    }

    /// `createBookmark()`, `None` if it cannot be created.
    fn create(&self, route: &str, arguments: &str, title: &str) -> Result<Option<i64>, Error> {
        let scope = self.shell.scope;
        let is_json = crate::shell::json_decode(arguments).is_some();
        if self.user_id <= 0
            || scope.backend.router.route(route).is_none()
            || !(arguments.is_empty() || is_json)
        {
            return Ok(None);
        }
        let title = match title {
            "" | "0" => "Bookmark",
            title => title,
        };
        let row: Row = [
            ("userid", typo3_database::Value::Int(self.user_id)),
            ("route", typo3_database::Value::Text(route.into())),
            ("arguments", typo3_database::Value::Text(arguments.into())),
            ("description", typo3_database::Value::Text(title.into())),
            (
                "sorting",
                typo3_database::Value::Int(scope.globals.exec_time),
            ),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect();
        let connection = &scope.instance.connection;
        connection
            .insert_typed(TABLE, &row)
            .map_err(database_error)?;
        Ok(Some(
            connection
                .last_insert_id()
                .map_err(typo3_authentication::database::database_error)?,
        ))
    }

    /// `updateBookmark()`: the label of the error, if it is refused.
    fn update(&self, id: i64, title: &str, group: &GroupId) -> Result<Option<&str>, Error> {
        let Some(row) = self.row(id)? else {
            return Ok(Some("notFound"));
        };
        if !self.can_edit(&row)? {
            return Ok(Some("accessDenied"));
        }
        if group.is_global() && !self.is_admin {
            return Ok(Some("globalGroupNotAllowed"));
        }
        let mut query = self.query();
        let id = query.create_named_parameter(id);
        let condition = query.expr().eq("uid", &id);
        query
            .update(TABLE)
            .set("description", title)
            .and_where(condition);
        self.set_group(&mut query, group);
        Self::execute(&query)?;
        Ok(None)
    }

    /// `deleteBookmark()`.
    fn delete(&self, id: i64) -> Result<Option<&str>, Error> {
        let Some(row) = self.row(id)? else {
            return Ok(Some("notFound"));
        };
        if !self.can_delete(&row) {
            return Ok(Some("accessDenied"));
        }
        let mut query = self.query();
        let id = query.create_named_parameter(id);
        let condition = query.expr().eq("uid", &id);
        query.delete(TABLE).and_where(condition);
        Ok((Self::execute(&query)? != 1).then_some("deleteFailed"))
    }

    fn reorder(&self, ids: &[i64]) -> Result<(), Error> {
        for (sorting, id) in self.manageable(ids, false)?.into_iter().enumerate() {
            let mut query = self.own(&[id]);
            query.update(TABLE).set("sorting", sorting as i64);
            Self::execute(&query)?;
        }
        Ok(())
    }

    fn delete_multiple(&self, ids: &[i64]) -> Result<(), Error> {
        let ids = self.manageable(ids, true)?;
        if !ids.is_empty() {
            Self::execute(self.own(&ids).delete(TABLE))?;
        }
        Ok(())
    }

    /// `moveBookmarks()`.
    fn move_to_group(&self, ids: &[i64], group: &GroupId) -> Result<bool, Error> {
        if let GroupId::Uuid(uuid) = group
            && !self.is_own_group(uuid)?
        {
            return Ok(false);
        }
        let ids = self.manageable(ids, false)?;
        if ids.is_empty() {
            return Ok(false);
        }
        let mut query = self.own(&ids);
        query.update(TABLE);
        self.set_group(&mut query, group);
        Self::execute(&query)?;
        Ok(true)
    }

    /// `createGroup()`.
    fn create_group(&self, label: &str) -> Result<Value, Error> {
        let uuid = typo3_csp::uuid_v4().map_err(crate::csp::error)?;
        let last = self.groups_of_user()?.last().map(|row| int(row, "sorting"));
        let row: Row = [
            ("uuid", typo3_database::Value::Text(uuid.clone())),
            ("userid", typo3_database::Value::Int(self.user_id)),
            ("label", typo3_database::Value::Text(label.into())),
            ("sorting", typo3_database::Value::Int(last.unwrap_or(0) + 1)),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect();
        let connection = &self.shell.scope.instance.connection;
        connection
            .insert_typed(GROUP_TABLE, &row)
            .map_err(database_error)?;
        let groups = self.sorted_groups()?;
        let group = groups
            .into_iter()
            .find(|(id, _)| *id == GroupId::Uuid(uuid.clone()));
        let Some((_, Value::Array(mut group))) = group else {
            return Err(Error::engine("the group was not stored"));
        };
        // whatever its place
        group.insert("sorting", 0);
        Ok(Value::Array(group))
    }

    fn update_group(&self, uuid: &str, label: &str) -> Result<bool, Error> {
        if !self.is_own_group(uuid)? {
            return Ok(false);
        }
        let mut query = self.query();
        let uuid = query.create_named_parameter(uuid);
        let condition = query.expr().eq("uuid", &uuid);
        query
            .update(GROUP_TABLE)
            .set("label", label)
            .and_where(condition);
        Self::execute(&query)?;
        Ok(true)
    }

    /// `deleteGroup()`: its bookmarks go to the default group.
    fn delete_group(&self, uuid: &str) -> Result<bool, Error> {
        if !self.is_own_group(uuid)? {
            return Ok(false);
        }
        let mut query = self.query();
        let group = query.create_named_parameter(uuid);
        let user = query.create_named_parameter(self.user_id);
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.eq("group_uuid", &group),
            expr.eq("userid", &user),
        ]);
        query.update(TABLE).and_where(condition);
        self.set_group(&mut query, &GroupId::Number(GROUP_DEFAULT));
        Self::execute(&query)?;
        let mut query = self.query();
        let uuid = query.create_named_parameter(uuid);
        let condition = query.expr().eq("uuid", &uuid);
        query.delete(GROUP_TABLE).and_where(condition);
        Ok(Self::execute(&query)? > 0)
    }

    /// `reorderGroups()`: nothing changes if one of them belongs to somebody else.
    fn reorder_groups(&self, uuids: &[String]) -> Result<bool, Error> {
        for uuid in uuids {
            if !self.is_own_group(uuid)? {
                return Ok(false);
            }
        }
        for (sorting, uuid) in uuids.iter().enumerate() {
            let mut query = self.query();
            let uuid = query.create_named_parameter(uuid.as_str());
            let condition = query.expr().eq("uuid", &uuid);
            query
                .update(GROUP_TABLE)
                .set("sorting", sorting as i64)
                .and_where(condition);
            Self::execute(&query)?;
        }
        Ok(true)
    }

    fn exists(&self, route: &str, arguments: &str) -> Result<bool, Error> {
        let mut query = self.query();
        let user = query.create_named_parameter(self.user_id);
        let route = query.create_named_parameter(route);
        let arguments = query.create_named_parameter(arguments);
        let expr = query.expr();
        let condition = expr.and(vec![
            expr.eq("userid", &user),
            expr.eq("route", &route),
            expr.eq("arguments", &arguments),
        ]);
        query
            .select(&["uid"])
            .from(TABLE, None)
            .and_where(condition);
        Ok(!Self::rows(&query)?.is_empty())
    }
}

enum Action {
    Edit,
    New,
}

/// The record in the arguments of `record_edit` (`parseRecordEditData()`).
struct EditedRecord {
    table: String,
    id: i64,
    action: Option<Action>,
}

impl EditedRecord {
    fn of(arguments: &Array) -> Option<Self> {
        let Some(Value::Array(edit)) = arguments.at(&["edit"]) else {
            return None;
        };
        let (Key::String(_), Value::Array(records)) = edit.iter().next()? else {
            return None;
        };
        let table = crate::php::key_string(edit.iter().next()?.0);
        let id = crate::php::key_string(records.iter().next()?.0);
        let id = id.strip_suffix(',').unwrap_or(&id);
        let action = match records.at(&[id]) {
            Some(Value::String(action)) if **action == *b"edit" => Some(Action::Edit),
            Some(Value::String(action)) if **action == *b"new" => Some(Action::New),
            _ => None,
        };
        Some(Self {
            table: table.to_string(),
            id: crate::php::bytes_to_int(id.as_bytes()),
            action,
        })
    }
}

/// The arguments of a bookmark, `None` unless they are a JSON array or object.
fn arguments(bookmark: &Array) -> Option<Array> {
    match crate::shell::json_decode(&text(bookmark, "arguments"))? {
        Value::Array(arguments) => Some(arguments),
        _ => None,
    }
}

fn json(data: impl IntoIterator<Item = (&'static str, Value)>, status: u16) -> Response {
    let mut response = crate::tree::json_response(&Value::Array(array(data)));
    response.status = status;
    response
}

fn error_response(shell: &Shell<'_, '_>, label: &str, status: u16) -> Result<Response, Error> {
    let message = shell.sl(&format!("core.bookmarks:error.{label}.message"))?;
    Ok(json(
        [
            ("success", Value::Bool(false)),
            ("error", Value::from(message)),
        ],
        status,
    ))
}

/// The actions of `BookmarkController`.
pub(crate) fn dispatch(
    scope: &Scope<'_>,
    request: &BackendRequest,
    action: &str,
) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let service = Bookmarks::new(&shell);
    let body = request.body.clone().unwrap_or_default();
    let string = |name: &str| match body.at(&[name]) {
        Some(Value::Array(_)) => Err(Error::engine(format!(
            "TypeError: \"{name}\" must be of type string, array given"
        ))),
        value => Ok(value.map(to_string).unwrap_or_default()),
    };
    let trimmed = |name: &str| {
        let is_space = |c: char| " \t\n\r\0\x0b".contains(c);
        string(name).map(|text| text.trim_matches(is_space).to_string())
    };
    let group = |name: &str| -> Result<GroupId, Error> {
        if body.at(&[name]).is_none_or(Value::is_null) {
            return Ok(GroupId::Number(GROUP_DEFAULT));
        }
        let id = string(name)?;
        Ok(match typo3_php::php::is_numeric(id.as_bytes()) {
            Some(_) => GroupId::Number(to_int(&Value::from(id))),
            None => GroupId::Uuid(id),
        })
    };
    let list = |name: &str| match body.at(&[name]) {
        Some(Value::Array(values)) => values.values().cloned().collect(),
        _ => Vec::new(),
    };
    let ids = || -> Vec<i64> { list("bookmarkIds").iter().map(to_int).collect() };
    let success = |success: bool| json([("success", Value::Bool(success))], 200);
    let groups =
        || -> Result<Value, Error> { Ok(Value::Array(service.groups()?.into_iter().collect())) };
    let bookmarks =
        || -> Result<Value, Error> { Ok(Value::Array(service.bookmarks()?.into_iter().collect())) };
    let with_groups = || -> Result<Response, Error> {
        Ok(json(
            [("success", Value::Bool(true)), ("groups", groups()?)],
            200,
        ))
    };
    match action {
        "listAction" => Ok(json(
            [
                ("success", Value::Bool(true)),
                ("bookmarks", bookmarks()?),
                ("groups", groups()?),
            ],
            200,
        )),
        "createAction" => {
            let (route, arguments) = (string("routeIdentifier")?, string("arguments")?);
            if route.is_empty() {
                return error_response(&shell, "missingRoute", 400);
            }
            if service.exists(&route, &arguments)? {
                return error_response(&shell, "createFailed", 200);
            }
            let Some(id) = service.create(&route, &arguments, &string("displayName")?)? else {
                return error_response(&shell, "createFailed", 500);
            };
            let bookmark = service.bookmark(id)?.unwrap_or(Value::Null);
            Ok(json(
                [("success", Value::Bool(true)), ("bookmark", bookmark)],
                201,
            ))
        }
        "updateAction" => {
            let (title, group) = (trimmed("bookmarkTitle")?, group("bookmarkGroup")?);
            let id = body.at(&["bookmarkId"]).map_or(0, to_int);
            if id == 0 {
                return error_response(&shell, "missingBookmarkId", 400);
            }
            if let Some(error) = service.update(id, &title, &group)? {
                return error_response(&shell, error, 200);
            }
            Ok(match service.bookmark(id)? {
                Some(bookmark) => json(
                    [("success", Value::Bool(true)), ("bookmark", bookmark)],
                    200,
                ),
                None => success(true),
            })
        }
        "deleteAction" => {
            let id = body.at(&["bookmarkId"]).map_or(0, to_int);
            if id == 0 {
                return error_response(&shell, "missingBookmarkId", 400);
            }
            match service.delete(id)? {
                Some(error) => error_response(&shell, error, 200),
                None => Ok(success(true)),
            }
        }
        "reorderAction" | "deleteMultipleAction" | "moveAction" => {
            let ids = ids();
            if ids.is_empty() {
                return error_response(&shell, "missingBookmarkIds", 400);
            }
            match action {
                "reorderAction" => {
                    service.reorder(&ids)?;
                    let data = [("success", Value::Bool(true)), ("bookmarks", bookmarks()?)];
                    Ok(json(data, 200))
                }
                "deleteMultipleAction" => {
                    service.delete_multiple(&ids)?;
                    Ok(success(true))
                }
                _ => Ok(success(service.move_to_group(&ids, &group("groupId")?)?)),
            }
        }
        "createGroupAction" => {
            let label = trimmed("label")?;
            if label.is_empty() {
                return error_response(&shell, "missingLabel", 400);
            }
            let group = service.create_group(&label)?;
            Ok(json(
                [("success", Value::Bool(true)), ("group", group)],
                201,
            ))
        }
        "updateGroupAction" | "deleteGroupAction" => {
            let (uuid, label) = (trimmed("uuid")?, trimmed("label")?);
            if uuid.is_empty() {
                return error_response(&shell, "missingGroupId", 400);
            }
            if action == "deleteGroupAction" {
                return match service.delete_group(&uuid)? {
                    true => with_groups(),
                    false => error_response(&shell, "groupDeleteFailed", 500),
                };
            }
            if label.is_empty() {
                return error_response(&shell, "missingLabel", 400);
            }
            match service.update_group(&uuid, &label)? {
                true => with_groups(),
                false => error_response(&shell, "groupUpdateFailed", 500),
            }
        }
        "reorderGroupsAction" => {
            let uuids: Vec<String> = list("uuids").iter().map(to_string).collect();
            if uuids.is_empty() {
                return error_response(&shell, "missingGroupIds", 400);
            }
            match service.reorder_groups(&uuids)? {
                true => with_groups(),
                false => error_response(&shell, "groupReorderFailed", 500),
            }
        }
        action => Err(Error::unsupported(format!(
            "backend route target BookmarkController::{action}"
        ))),
    }
}
