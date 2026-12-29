//! What a backend user may see: `BackendUserAuthentication::doesUserHaveAccess()`,
//! `WebMountSiteFinder`, and `LinkService` with the files of the user.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_authentication::php::to_string;
use typo3_authentication::security::HashService;
use typo3_authentication::user::PageReference;
use typo3_authentication::{BackendUser, Database};
use typo3_database::{QueryBuilder, Restriction, Restrictions};
use typo3_fluid_typo3::resource::FalProvider;
use typo3_html::link_service::{LinkService, Resource, Resources};
use typo3_page::RootlineUtility;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};
use typo3_resource::link_service::lookup;
use typo3_site::Site;

use crate::{Extbase, Result};

/// Page ids of `RootlineUtility` that do not exist.
const PAGE_NOT_FOUND: [u64; 2] = [1343464101, 1721913589];

impl Extbase {
    /// Runs a check of the permissions of pages, which only reads the database and the user.
    fn check_pages<T>(
        &self,
        check: impl FnOnce(&BackendUser, &typo3_authentication::Context) -> Result<T>,
    ) -> Result<T> {
        let services = self.services();
        let (connection, tca) = (services.connection(), services.tca());
        let nothing = Array::new();
        let context = typo3_authentication::Context {
            database: Database {
                connection: &connection,
                tca: &tca,
            },
            backend: &nothing,
            system: &nothing,
            frontend: &nothing,
            hash: &HashService {
                encryption_key: String::new(),
            },
            environment: &Default::default(),
            packages: &Default::default(),
            tca: &tca,
            application_context: "",
            env: &Default::default(),
            exec_time: services.exec_time(),
            now: services.now(),
            remote_address: "",
            log_ip: String::new(),
            security: &RefCell::default(),
            form_protection_token: &RefCell::default(),
            events: &Default::default(),
        };
        check(&services.backend_user()?, &context)
    }

    /// `doesUserHaveAccess()`: whether the page is in a web mount and the user has the permission.
    pub fn does_user_have_access(&self, page: &Array, permission: i64) -> Result<bool> {
        self.check_pages(|user, context| Ok(user.does_user_have_access(context, page, permission)?))
    }

    /// `SiteFinder::getSiteByPageId()`: `None` for `SiteNotFoundException`.
    pub fn site_of_page<'s>(
        &self,
        sites: &'s typo3_site::Sites,
        page: i64,
    ) -> Result<Option<&'s Site>> {
        if page == 0 {
            return Ok(None);
        }
        let services = self.services();
        let (connection, tca) = (services.connection(), services.tca());
        let (context, globals) = (services.context(), services.globals());
        let root_line = RootlineUtility::new(page, "", &connection, &tca, context, globals)
            .and_then(|utility| utility.get());
        let root_line: Vec<i64> = match root_line {
            Ok(pages) => pages
                .iter()
                .map(|page| page.get("uid").map_or(0, typo3_page::Field::as_int))
                .collect(),
            Err(error) if PAGE_NOT_FOUND.contains(&error.code) => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        Ok(sites.by_page_id(page, &root_line).ok())
    }

    /// `WebMountSiteFinder::getSitesForBackendUser()`: sites with a web mount in them, and those
    /// whose root page is in a web mount.
    pub fn sites_for_backend_user<'s>(
        &self,
        sites: &'s typo3_site::Sites,
    ) -> Result<Vec<&'s Site>> {
        let user = self.services().backend_user()?;
        if user.is_admin() {
            return Ok(sites.sites.values().collect());
        }
        let web_mounts = user.webmounts();
        if web_mounts.is_empty() {
            return Ok(Vec::new());
        }
        let mut found: Vec<&str> = Vec::new();
        for page in web_mounts {
            if let Some(site) = self.site_of_page(sites, page)? {
                found.push(&site.identifier);
            }
        }
        let (mut found, others): (Vec<&Site>, Vec<&Site>) = sites
            .sites
            .values()
            .partition(|site| found.contains(&site.identifier.as_str()));
        if others.is_empty() {
            return Ok(found);
        }
        let (connection, tca) = (self.services().connection(), self.services().tca());
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        let mut query = QueryBuilder::new(&connection, &tca, restrictions);
        let ids = others.iter().map(|site| site.root_page_id);
        let ids = query.create_named_parameter_array(ids);
        let condition = query.expr().in_list("uid", &ids);
        query
            .select(&["uid", "t3ver_oid", "sys_language_uid", "l10n_parent"])
            .from("pages", None)
            .and_where(condition);
        let mut root_pages: Vec<(i64, Array)> = Vec::new();
        for row in query.fetch_all()? {
            let uid = row.get("uid").map_or(0, typo3_database::Value::as_int);
            root_pages.push((uid, typo3_authentication::row_to_array(&row)));
        }
        for site in others {
            let page = root_pages.iter().find(|(uid, _)| *uid == site.root_page_id);
            if let Some((_, page)) = page
                && self
                    .check_pages(|user, context| {
                        Ok(user.is_in_web_mount(context, PageReference::Row(page))?)
                    })?
                    .is_some()
            {
                found.push(site);
            }
        }
        Ok(found)
    }

    /// `LinkService` with the files as the user of the request sees them.
    pub fn link_service(&self) -> Result<LinkService> {
        let variables = self.services().configuration_variables();
        let system = |name: &str| variables.at(&["SYS", name]);
        let mut links = link_service(self.services().files()?);
        if let Some(Value::Array(handlers)) = system("linkHandler") {
            links.handlers = handlers
                .iter()
                .map(|(kind, class)| (to_string(&kind.to_value()), to_string(class)))
                .collect();
        }
        links.default_scheme = system("defaultScheme").map(to_string).unwrap_or_default();
        Ok(links)
    }
}

/// `LinkService` with the handlers of the core, for where there is no [`Extbase`].
pub fn link_service(files: Rc<dyn FalProvider>) -> LinkService {
    LinkService::new(Rc::new(Files(files)))
}

struct Files(Rc<dyn FalProvider>);

type Found = std::result::Result<Option<Resource>, typo3_html::Error>;

impl Resources for Files {
    fn file(&self, uid: &[u8]) -> Found {
        lookup::file(&self.0.fal(), uid)
    }

    fn file_by_identifier(&self, identifier: &[u8]) -> Found {
        lookup::file_by_identifier(&self.0.fal(), identifier)
    }

    fn folder(&self, combined_identifier: &[u8]) -> Found {
        lookup::folder(&self.0.fal(), combined_identifier)
    }

    fn file_or_folder(&self, input: &[u8]) -> Found {
        lookup::file_or_folder(&self.0.fal(), input)
    }

    fn public_file_exists(&self, path: &[u8]) -> std::result::Result<bool, typo3_html::Error> {
        Ok(lookup::public_file_exists(&self.0.fal(), path))
    }
}
