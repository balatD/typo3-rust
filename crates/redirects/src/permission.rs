//! `RedirectPermissionGuard`: a user may see and change redirects from the hosts of the own sites
//! to pages and files the user has access to.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;

use typo3_authentication::php::{to_int, to_string};
use typo3_authentication::{BackendUser, Permission};
use typo3_core::Tca;
use typo3_database::{Connection, QueryBuilder, Restriction, Restrictions, Value as DatabaseValue};
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::link::decode_typolink;
use typo3_html::link_service::{UNKNOWN_LINK_HANDLER_EXCEPTION, UNKNOWN_URN_EXCEPTION};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::TABLE;

/// The guard for one request, which keeps what it has found out.
pub struct PermissionGuard<'e> {
    extbase: &'e Extbase,
    user: BackendUser,
    hosts: OnceCell<Vec<String>>,
    targets: RefCell<HashMap<String, bool>>,
}

impl<'e> PermissionGuard<'e> {
    pub fn new(extbase: &'e Extbase) -> Result<Self> {
        Ok(Self {
            extbase,
            user: extbase.services().backend_user()?,
            hosts: OnceCell::new(),
            targets: RefCell::default(),
        })
    }

    pub fn user(&self) -> &BackendUser {
        &self.user
    }

    /// `isAllowedRedirect()`: for a record or the fields of one.
    pub fn allows(&self, redirect: &Array) -> Result<bool> {
        if self.user.is_admin() {
            return Ok(true);
        }
        let text = |name: &str| match redirect.at(&[name]) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::Array(_)) => Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                format!("the {name} of a redirect is an array"),
            )),
            Some(value) => Ok(to_string(value)),
        };
        Ok(self.allowed_hosts()?.contains(&text("source_host")?)
            && self.allows_target(&text("target")?)?)
    }

    /// `getAllowedHosts()`.
    pub fn allowed_hosts(&self) -> Result<&[String]> {
        if self.hosts.get().is_none() {
            let hosts = crate::hosts::accessible_hosts(self.extbase)?;
            let _ = self.hosts.set(hosts);
        }
        Ok(self.hosts.get().map_or(&[], Vec::as_slice))
    }

    fn allows_target(&self, target: &str) -> Result<bool> {
        if let Some(known) = self.targets.borrow().get(target) {
            return Ok(*known);
        }
        let link = decode_typolink(target);
        let is_allowed = self.may_access(link.get("url").map_or("", String::as_str))?;
        self.targets
            .borrow_mut()
            .insert(target.to_string(), is_allowed);
        Ok(is_allowed)
    }

    fn may_access(&self, link: &str) -> Result<bool> {
        if !link.starts_with("t3://") {
            return Ok(true);
        }
        let link_service = self.extbase.link_service()?;
        let link = match link_service
            .resolve_by_string_representation(link.as_bytes())
            .map_err(Error::from)
        {
            Ok(link) => link,
            Err(error) if is_unknown_link(&error) => return Ok(true),
            Err(error) => return Err(error),
        };
        let page = link.at(&["pageuid"]).map_or(0, to_int);
        if page > 0 {
            return self.may_show_page(page);
        }
        match link.at(&["file", "uid"]) {
            Some(file) => self.may_read_file(to_int(file)),
            None => Ok(true),
        }
    }

    /// A page that does not exist any longer is no reason to refuse.
    fn may_show_page(&self, page: i64) -> Result<bool> {
        let page = record(self.extbase, "pages", page, &["*"], false)?;
        match page {
            Some(page) => self
                .extbase
                .does_user_have_access(&page, Permission::PAGE_SHOW),
            None => Ok(true),
        }
    }

    fn may_read_file(&self, file: i64) -> Result<bool> {
        let files = self.extbase.services().files()?;
        let fal = files.fal();
        let file = typo3_resource::factory::get_file_object(&fal, file, None)?;
        Ok(file.check_action_permission(&fal, "read")?)
    }
}

/// `catch (UnknownUrnException | UnknownLinkHandlerException)`.
pub(crate) fn is_unknown_link(error: &Error) -> bool {
    let unknown = [UNKNOWN_URN_EXCEPTION, UNKNOWN_LINK_HANDLER_EXCEPTION];
    matches!(error, Error::Exception(exception) if unknown.contains(&&*exception.class))
}

/// `BackendUtility::getRecord()`.
pub(crate) fn record(
    extbase: &Extbase,
    table: &str,
    uid: i64,
    fields: &[&str],
    without_deleted: bool,
) -> Result<Option<Array>> {
    let services = extbase.services();
    let (connection, tca) = (services.connection(), services.tca());
    find_record(&connection, &tca, table, uid, fields, without_deleted)
}

pub(crate) fn find_record(
    connection: &Connection,
    tca: &Tca,
    table: &str,
    uid: i64,
    fields: &[&str],
    without_deleted: bool,
) -> Result<Option<Array>> {
    let mut restrictions = Restrictions::default();
    if without_deleted {
        restrictions.add(Restriction::Deleted);
    }
    let mut query = QueryBuilder::new(connection, tca, restrictions);
    let uid = query.create_named_parameter(DatabaseValue::Int(uid));
    let condition = query.expr().eq("uid", uid);
    query.select(fields).from(table, None).and_where(condition);
    let row = query.fetch_one()?;
    Ok(row.as_ref().map(typo3_authentication::row_to_array))
}

const TABLES_SELECT: &str = "tables_select";
const TABLES_MODIFY: &str = "tables_modify";

/// `TemporaryPermissionMutationService`: the user with the right to change redirects, for those
/// the extension creates itself.
pub(crate) fn with_modify_permission(user: &BackendUser) -> BackendUser {
    with_permission(user, &[TABLES_MODIFY])
}

/// The same with the right to see redirects.
pub(crate) fn with_all_permissions(user: &BackendUser) -> BackendUser {
    with_permission(user, &[TABLES_SELECT, TABLES_MODIFY])
}

fn with_permission(user: &BackendUser, lists: &[&str]) -> BackendUser {
    let mut user = user.clone();
    for list in lists {
        let tables = user.group_data.get(list).unwrap_or_default();
        let mut tables: Vec<&str> = tables.split(',').map(str::trim).collect();
        tables.retain(|table| !table.is_empty());
        if !tables.contains(&TABLE) {
            tables.push(TABLE);
            let tables = tables.join(",");
            user.group_data.set(list, tables);
        }
    }
    user
}
