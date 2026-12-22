//! The frontend TypoScript of a page for Extbase modules of the backend
//! (`BackendConfigurationManager::getTypoScriptSetup()`).

use std::rc::Rc;

use typo3_page::{Context, Globals, RootlineUtility};
use typo3_typoscript::include_tree::SysTemplateRow;
use typo3_typoscript::{FrontendTypoScriptFactory, sys_template_repository};

use crate::bridge::typoscript_to_php;
use crate::http::ServerRequest;
use crate::services::{database_error, page_error};
use crate::{Error, Instance, NormalizedParams, conditions};

/// Triggers the inclusion of the global TypoScript where neither a template record nor a site
/// set is there.
fn fake_row() -> SysTemplateRow {
    SysTemplateRow {
        uid: 0,
        pid: 0,
        title: "Fake sys_template row to force global TypoScript loading".into(),
        root: true,
        clear: 3,
        constants: Some(String::new()),
        config: Some(String::new()),
        include_static_file: String::new(),
        based_on: String::new(),
        include_static_after_based_on: false,
        static_file_mode: 0,
    }
}

/// The setup of a page, or the global one for the page id 0.
pub fn backend_typoscript_setup(
    instance: &Instance,
    server: &ServerRequest,
    params: &NormalizedParams,
    context: &Context,
    globals: Globals,
    backend_user: Option<&typo3_authentication::BackendUser>,
    page_id: i64,
) -> Result<Rc<typo3_php::Array>, Error> {
    let mut root_line = Vec::new();
    if page_id > 0 {
        root_line = RootlineUtility::new(
            page_id,
            "",
            &instance.connection,
            &instance.tca,
            context.clone(),
            globals,
        )
        .and_then(|utility| utility.get())
        .map_err(page_error)?;
    }
    let uid = |page: &typo3_page::Record| page.get("uid").map_or(0, typo3_page::Field::as_int);
    let mut uids: Vec<i64> = root_line.iter().map(uid).collect();
    let site = instance.sites().by_page_id(page_id, &uids).ok();
    if let Some(site) = site.filter(|site| site.is_typoscript_root())
        && let Some(root) = uids.iter().position(|uid| *uid == site.root_page_id)
    {
        uids.truncate(root + 1);
    }
    let visibility = typo3_database::Visibility {
        include_hidden_pages: context.visibility.include_hidden_pages,
        include_hidden_content: context.visibility.include_hidden_content,
        include_scheduled_records: context.visibility.include_scheduled_records,
    };
    let (connection, tca) = (&instance.connection, &instance.tca);
    let access_time = globals.sim_access_time;
    let rows =
        sys_template_repository::rows_by_rootline(connection, tca, &uids, access_time, visibility)
            .map_err(database_error)?;
    let mut rows: Vec<SysTemplateRow> = rows.iter().map(SysTemplateRow::from_row).collect();
    if rows.is_empty() && site.is_none_or(|site| site.sets.is_empty()) {
        rows.push(fake_row());
    }
    let based_on =
        sys_template_repository::enabled_by_uid(connection, tca, access_time, visibility)
            .map_err(database_error)?;
    root_line.reverse();
    let environment = conditions::request_environment(instance, context, backend_user, None);
    let matcher =
        conditions::backend_matcher(&environment, server, params, site, page_id, &root_line)?;
    let site = site.map(|site| site.typoscript_site(&instance.set_registry));
    let typoscript = FrontendTypoScriptFactory {
        context: &instance.typoscript_context,
        based_on: &based_on,
    }
    .create(&rows, site.as_ref(), "0", &mut matcher.evaluator())
    .map_err(|error| Error::exception(error.code, error.message))?;
    Ok(Rc::new(typoscript_to_php(&typoscript.setup_array)))
}
