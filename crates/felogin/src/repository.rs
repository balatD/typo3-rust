//! `Domain\Repository\FrontendUserRepository` and `FrontendUserGroupRepository`.

use typo3_authentication::row_to_array;
use typo3_database::{QueryBuilder, Restrictions, Value as DbValue};
use typo3_extbase::{Extbase, Result};
use typo3_php::Array;

pub(crate) struct UserRepository<'a> {
    extbase: &'a Extbase,
}

impl<'a> UserRepository<'a> {
    pub(crate) fn new(extbase: &'a Extbase) -> Self {
        Self { extbase }
    }

    /// Runs `query` on a new query builder, by default only for users that may log in.
    fn query<T>(
        &self,
        restrictions: Option<Restrictions>,
        query: impl FnOnce(&mut QueryBuilder<'_>) -> Result<T>,
    ) -> Result<T> {
        let services = self.extbase.services();
        let (connection, tca) = (services.connection(), services.tca());
        let restrictions = restrictions
            .unwrap_or_else(|| Restrictions::default_container(services.globals().sim_access_time));
        query(&mut QueryBuilder::new(&connection, &tca, restrictions))
    }

    /// `updatePasswordAndInvalidateHash()`.
    pub(crate) fn update_password_and_invalidate_hash(
        &self,
        forgot_hash: &str,
        hashed_password: &str,
    ) -> Result<()> {
        let timestamp = self.extbase.services().context().date.timestamp;
        self.query(None, |query| {
            let hash = query.create_named_parameter(forgot_hash);
            let condition = query.expr().eq("felogin_forgotHash", hash);
            query
                .update("fe_users")
                .set("password", hashed_password)
                .set("felogin_forgotHash", "")
                .set("tstamp", timestamp)
                .and_where(condition)
                .execute_statement()?;
            Ok(())
        })
    }

    /// `updateForgotHashForUserByUid()`.
    pub(crate) fn update_forgot_hash(&self, uid: i64, forgot_hash: &str) -> Result<()> {
        self.query(None, |query| {
            let uid = query.create_named_parameter(uid);
            let condition = query.expr().eq("uid", uid);
            query
                .update("fe_users")
                .and_where(condition)
                .set("felogin_forgotHash", forgot_hash)
                .execute_statement()?;
            Ok(())
        })
    }

    /// `findUserByUsernameOrEmailOnPages()`: without the password; on all pages if none are given.
    pub(crate) fn find_by_username_or_email(
        &self,
        username_or_email: &str,
        pages: &[i64],
    ) -> Result<Option<Array>> {
        let row = self.query(None, |query| {
            let username = query.create_named_parameter(username_or_email);
            let email = query.create_named_parameter(username_or_email);
            let expr = query.expr();
            let user = expr.or(vec![expr.eq("username", username), expr.eq("email", email)]);
            let has_email = expr.neq("email", expr.literal(""));
            query
                .select(&["*"])
                .from("fe_users", None)
                .and_where(user)
                .and_where(has_email);
            if !pages.is_empty() {
                let pages: Vec<String> = pages.iter().map(i64::to_string).collect();
                let condition = query.expr().in_list("pid", &pages);
                query.and_where(condition);
            }
            Ok(query.fetch_one()?)
        })?;
        Ok(row.map(|row| {
            let mut user = row_to_array(&row);
            user.remove(&"password".into());
            user
        }))
    }

    /// `findOneByForgotPasswordHash()`, also for `existsUserWithHash()`.
    pub(crate) fn find_by_forgot_hash(&self, forgot_hash: &str) -> Result<Option<Array>> {
        if forgot_hash.is_empty() {
            return Ok(None);
        }
        let row = self.query(None, |query| {
            let hash = query.create_named_parameter(forgot_hash);
            let condition = query.expr().eq("felogin_forgotHash", hash);
            query
                .select(&["*"])
                .from("fe_users", None)
                .and_where(condition)
                .set_max_results(1);
            Ok(query.fetch_one()?)
        })?;
        Ok(row.map(|row| row_to_array(&row)))
    }

    /// `findRedirectIdPageByUserId()` for "fe_users", `findRedirectPageIdByGroupId()` for
    /// "fe_groups".
    pub(crate) fn find_redirect_page(&self, table: &str, uid: i64) -> Result<Option<i64>> {
        self.query(Some(Restrictions::default()), |query| {
            let uid = query.create_named_parameter(uid);
            let expr = query.expr();
            let has_page = expr.neq("felogin_redirectPid", expr.literal(""));
            let is_record = expr.eq("uid", uid);
            query
                .select(&["felogin_redirectPid"])
                .from(table, None)
                .and_where(has_page)
                .and_where(is_record)
                .set_max_results(1);
            Ok(query.fetch_one_value()?.map(|page| match page {
                DbValue::Int(page) => page,
                DbValue::Text(page) => typo3_fluid_typo3::php::to_int(&page.into()),
                _ => 0,
            }))
        })
    }
}
