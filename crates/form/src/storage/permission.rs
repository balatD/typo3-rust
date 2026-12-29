//! `DatabasePermissionChecker`: what a backend user may do with the forms in the database.

use std::cell::RefCell;

use typo3_authentication::security::{HashService, SecurityAspect};
use typo3_authentication::user::PageReference;
use typo3_authentication::{BackendUser, Context, Database, Permission, row_to_array};
use typo3_database::{QueryBuilder, Restriction, Restrictions};
use typo3_extbase::Result;
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use super::{TABLE, persistence_error};
use crate::Forms;
use crate::array::isset;

pub struct DatabasePermissionChecker<'a> {
    pub(super) forms: &'a Forms<'a>,
}

impl DatabasePermissionChecker<'_> {
    pub fn has_read_permission(&self, page: i64) -> Result<bool> {
        self.has_permission("tables_select", page)
    }

    pub fn has_write_permission(&self, page: i64) -> Result<bool> {
        self.has_permission("tables_modify", page)
    }

    fn has_permission(&self, kind: &str, page: i64) -> Result<bool> {
        let Some(user) = &self.forms.user else {
            return Ok(false);
        };
        Ok(self.forms.extbase.services().tca().has(TABLE)
            && user.check(kind, TABLE)
            && self.has_page_access(user, page)?)
    }

    /// `assertReadAccessForRecord()`.
    pub fn assert_read_access_for_record(&self, uid: i64, record: &Array) -> Result<()> {
        let page = page_of(uid, record, 1774364028)?;
        if self.has_read_permission(page)? {
            return Ok(());
        }
        Err(persistence_error(
            1774364031,
            format!(
                "Access denied: You do not have permission to access forms on page \"{page}\"."
            ),
        ))
    }

    /// `assertWriteAccessForRecord()`.
    pub fn assert_write_access_for_record(&self, uid: i64, record: &Array) -> Result<()> {
        let page = page_of(uid, record, 1767199436)?;
        if self.has_write_permission(page)? {
            return Ok(());
        }
        Err(persistence_error(
            1767199442,
            format!(
                "Access denied: You do not have permission to persist forms on page \"{page}\"."
            ),
        ))
    }

    fn has_page_access(&self, user: &BackendUser, page: i64) -> Result<bool> {
        if user.is_admin() || page <= 0 {
            return Ok(true);
        }
        let services = self.forms.extbase.services();
        let (connection, tca) = (services.connection(), services.tca());
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        let mut query = QueryBuilder::new(&connection, &tca, restrictions);
        let uid = query.create_named_parameter(page);
        let condition = query.expr().eq("uid", uid);
        let row = query
            .select(&["*"])
            .from("pages", None)
            .and_where(condition)
            .fetch_one()?;
        let Some(row) = row.map(|row| row_to_array(&row)) else {
            return Ok(false);
        };

        let variables = services.configuration_variables();
        let section = |name: &str| variables.array_at(&[name]).cloned().unwrap_or_default();
        let (backend, system, frontend) = (section("BE"), section("SYS"), section("FE"));
        let encryption_key = system.at(&["encryptionKey"]).map(value_to_string);
        let fluid = services.fluid();
        let context = Context {
            database: Database {
                connection: &connection,
                tca: &tca,
            },
            backend: &backend,
            system: &system,
            frontend: &frontend,
            hash: &HashService {
                encryption_key: encryption_key.transpose()?.unwrap_or_default(),
            },
            environment: &fluid.services().environment,
            packages: &fluid.services().packages,
            tca: &tca,
            application_context: "",
            env: &Default::default(),
            exec_time: services.exec_time(),
            now: services.now(),
            remote_address: "",
            log_ip: String::new(),
            security: &RefCell::new(SecurityAspect::default()),
            form_protection_token: &RefCell::default(),
            events: &services.context().events,
        };
        Ok(user
            .is_in_web_mount(&context, PageReference::Id(page))?
            .is_some()
            && user.does_user_have_access(&context, &row, Permission::PAGE_SHOW)?)
    }
}

fn page_of(uid: i64, record: &Array, code: i64) -> Result<i64> {
    let page: Option<&Value> = isset(record, "pid");
    page.map(to_int).ok_or_else(|| {
        persistence_error(
            code,
            format!("The form with uid \"{uid}\" has no valid pid."),
        )
    })
}
