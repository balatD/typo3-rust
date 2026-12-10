//! `Routing\PageSlugCandidateProvider`: pages whose slug could be the start of a path,
//! including pages inside mount points.

use std::cell::RefCell;

use typo3_database::{Order, QueryBuilder, Restriction, Restrictions};
use typo3_page::{
    Context, DOKTYPE_MOUNTPOINT, Field, LanguageAspect, MountPointInfo, PageRepository, Record,
    RootlineUtility, from_row,
};
use typo3_php::pcre;
use typo3_site::value::Value;
use typo3_site::{Site, SiteLanguage};

use crate::enhancer::Enhancer;
use crate::php::smart_strcmp;
use crate::{Environment, Error};

fn int(record: &Record, name: &str) -> i64 {
    record.get(name).map_or(0, Field::as_int)
}

fn string(record: &Record, name: &str) -> String {
    record.get(name).map(Field::as_string).unwrap_or_default()
}

fn truthy(record: &Record, name: &str) -> bool {
    record.get(name).is_some_and(Field::is_truthy)
}

/// `array_unique()` keeping the first occurrence.
fn unique(values: Vec<String>) -> Vec<String> {
    let mut seen = Vec::new();
    for value in values {
        if !seen.contains(&value) {
            seen.push(value);
        }
    }
    seen
}

/// `PageSlugCandidateProvider` for the site of a router and its context.
pub(crate) struct SlugCandidateProvider<'a, 'e> {
    environment: &'e Environment<'a>,
    context: Context,
    site: &'e Site,
    repository: PageRepository<'a>,
    fallback_chain: RefCell<Vec<i64>>,
}

impl<'a, 'e> SlugCandidateProvider<'a, 'e> {
    pub fn new(environment: &'e Environment<'a>, context: Context, site: &'e Site) -> Self {
        Self {
            environment,
            repository: environment.page_repository(context.clone()),
            context,
            site,
            fallback_chain: RefCell::new(Vec::new()),
        }
    }

    fn workspace_id(&self) -> i64 {
        self.context.workspace.id
    }

    /// `getCandidatesForPath()`.
    pub fn candidates_for_path(
        &self,
        url_path: &str,
        language: &SiteLanguage,
    ) -> Result<Vec<Record>, Error> {
        let path = if url_path.is_empty() || url_path == "0" {
            "/"
        } else {
            url_path
        };
        let slug_candidates = self.candidate_slugs_from_route_path(path)?;
        let mut languages = vec![language.language_id];
        languages.extend(language.fallback_language_ids.iter().copied());
        *self.fallback_chain.borrow_mut() = languages.clone();
        let mut candidates = Vec::new();
        'languages: for language_id in languages {
            for candidate in
                self.pages_for_candidates(self.site, &slug_candidates, language_id, Vec::new())?
            {
                let slug = format!("/{}", string(&candidate, "slug").trim_matches('/'));
                if slug == "/" || url_path.starts_with(&slug) {
                    if url_path == slug {
                        candidates = vec![candidate];
                        break 'languages;
                    }
                    candidates.push(candidate);
                }
            }
        }
        Ok(candidates)
    }

    /// `getRealPageIdForPageIdAsPossibleCandidate()`.
    pub fn real_page_id(&self, page_id: i64) -> Result<Option<i64>, Error> {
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
        let mut query = QueryBuilder::new(
            self.environment.connection,
            self.environment.tca,
            restrictions,
        );
        let parameter = query.create_named_parameter(page_id);
        let condition = query.expr().eq("uid", parameter);
        query
            .select(&["uid", "l10n_parent"])
            .from("pages", None)
            .and_where(condition);
        let Some(page) = query.fetch_one()?.map(from_row) else {
            return Ok(None);
        };
        if page.is_empty() {
            return Ok(None);
        }
        Ok(Some(if truthy(&page, "l10n_parent") {
            int(&page, "l10n_parent")
        } else {
            int(&page, "uid")
        }))
    }

    /// `getRoutePathRedecorationPattern()`.
    fn redecoration_pattern(&self) -> Result<String, Error> {
        let mut patterns = Vec::new();
        if let Some(Value::Array(enhancers)) = self.site.configuration.get("routeEnhancers") {
            for configuration in enhancers.values() {
                let configuration = configuration.as_array().cloned().unwrap_or_default();
                let enhancer = Enhancer::create(&configuration)?;
                if enhancer.is_decorating() {
                    patterns.push(format!("(?:{})", enhancer.redecoration_pattern()));
                }
            }
        }
        if patterns.is_empty() {
            return Ok(String::new());
        }
        Ok(format!("(?P<decoration>{})", patterns.join("|")))
    }

    /// `getCandidateSlugsFromRoutePath()`.
    fn candidate_slugs_from_route_path(&self, route_path: &str) -> Result<Vec<String>, Error> {
        let mut route_path = route_path.to_string();
        let pattern = self.redecoration_pattern()?;
        if !pattern.is_empty()
            && let Ok(Some(found)) =
                pcre::preg_match(format!("#{pattern}#").as_bytes(), route_path.as_bytes())
        {
            let decoration = found.name_or_empty("decoration");
            let quoted = pcre::preg_quote(decoration, Some(b'#'));
            let mut regex = b"#".to_vec();
            regex.extend_from_slice(&quoted);
            regex.extend_from_slice(b"$#");
            route_path = pcre::preg_replace(&regex, b"", route_path.as_bytes(), -1)
                .map(crate::php::lossy)
                .unwrap_or_default();
        }
        let mut parts: Vec<&str> = route_path
            .split('/')
            .filter(|part| !crate::php::trim(part).is_empty())
            .map(crate::php::trim)
            .collect();
        if parts.is_empty() {
            return Ok(vec!["/".to_string()]);
        }
        let mut candidates = Vec::new();
        while !parts.is_empty() {
            let prefix = format!("/{}", parts.join("/"));
            candidates.push(format!("{prefix}/"));
            candidates.push(prefix);
            parts.pop();
        }
        candidates.push("/".to_string());
        Ok(candidates)
    }

    /// `getPagesFromDatabaseForCandidates()` for the provider of `site`.
    fn pages_for_candidates(
        &self,
        site: &Site,
        slug_candidates: &[String],
        language_id: i64,
        mut exclude_uids: Vec<i64>,
    ) -> Result<Vec<Record>, Error> {
        let environment = self.environment;
        let restrictions = Restrictions {
            restrictions: vec![
                Restriction::Deleted,
                Restriction::Workspace {
                    workspace_id: self.workspace_id(),
                    include_all_versioned_records: true,
                },
            ],
            visibility: None,
        };
        let mut query = QueryBuilder::new(environment.connection, environment.tca, restrictions);
        let language = query.create_named_parameter(language_id);
        let slugs = query.create_named_parameter_array(slug_candidates.iter().map(String::as_str));
        let expression = query.expr();
        let mut constraints = vec![
            expression.eq("sys_language_uid", language),
            expression.in_list("slug", &slugs),
        ];
        let non_viewable = environment.non_viewable_doktypes();
        if !non_viewable.is_empty() {
            let doktypes = query.create_named_parameter_array(non_viewable);
            constraints.push(query.expr().not_in_list("doktype", &doktypes));
        }
        query.select(&["*"]).from("pages", None);
        for constraint in constraints {
            query.and_where(constraint);
        }
        query
            .order_by("slug", Order::Desc)
            .order_by("t3ver_wsid", Order::Desc)
            .order_by("mount_pid_ol", Order::Asc)
            .order_by("mount_pid", Order::Asc)
            .order_by("uid", Order::Asc);
        let rows = query.fetch_all()?;
        let is_recursive_call = !exclude_uids.is_empty();
        let mut pages = Vec::new();
        for row in rows {
            let mut row = from_row(row);
            let page_id = if language_id > 0 {
                int(&row, "l10n_parent")
            } else if truthy(&row, "t3ver_oid") {
                int(&row, "t3ver_oid")
            } else {
                int(&row, "uid")
            };
            if exclude_uids.contains(&page_id) {
                continue;
            }
            let is_on_same_site = environment
                .site_by_page_id(page_id, "")?
                .is_some_and(|found| found.root_page_id == site.root_page_id);
            if !is_on_same_site && is_recursive_call {
                continue;
            }
            let mount = self.repository.get_mount_point_info(page_id, Some(&row))?;
            if !is_on_same_site && !is_recursive_call && mount != MountPointInfo::None {
                continue;
            }
            let mut mounted_page = None;
            if let MountPointInfo::Mount(mount) = &mount {
                row.insert("MPvar".to_string(), Field::Text(mount.mp_var.clone()));
                let target = self
                    .repository
                    .get_page_no_check(int(&mount.mount_pid_rec, "uid"))?;
                let target = self
                    .repository
                    .get_language_overlay("pages", target, Some(&LanguageAspect::new(language_id)))?
                    .filter(|page| !page.is_empty());
                let Some(target) = target else {
                    continue;
                };
                if int(&row, "doktype") == DOKTYPE_MOUNTPOINT && truthy(&row, "mount_pid_ol") {
                    if exclude_uids.contains(&int(&target, "uid")) {
                        continue;
                    }
                    let mut page = target.clone();
                    page.insert("MPvar".to_string(), Field::Text(mount.mp_var.clone()));
                    page.insert(
                        "slug".to_string(),
                        row.get("slug").cloned().unwrap_or(Field::Null),
                    );
                    exclude_uids.push(int(&page, "uid"));
                    exclude_uids.push(page_id);
                    pages.push(page);
                }
                mounted_page = Some(target);
            }
            if is_on_same_site && !exclude_uids.contains(&page_id) {
                pages.push(row.clone());
                exclude_uids.push(page_id);
            }
            if let Some(mounted_page) = mounted_page {
                let mounted_site =
                    environment.find_site_by_page_id(int(&mounted_page, "uid"), "")??;
                for candidate in self.mount_point_candidates_in_fallback_chain(
                    &row,
                    &mounted_page,
                    mounted_site,
                    language_id,
                    slug_candidates,
                )? {
                    if exclude_uids.contains(&int(&candidate, "uid")) {
                        continue;
                    }
                    pages.push(candidate);
                }
            }
        }
        Ok(pages)
    }

    /// `findPageCandidatesOfMountPointInFallbackChain()`.
    fn mount_point_candidates_in_fallback_chain(
        &self,
        mount_point_page: &Record,
        mounted_page: &Record,
        mounted_site: &Site,
        language_id: i64,
        slug_candidates: &[String],
    ) -> Result<Vec<Record>, Error> {
        let mut language_ids = self.fallback_chain.borrow().clone();
        if language_ids.is_empty() {
            language_ids = vec![language_id];
        }
        if !language_ids.contains(&language_id) {
            language_ids.push(language_id);
        }
        let mut default_page: Option<Record> = None;
        let mut pages = Vec::new();
        for language in language_ids {
            let mut page = mounted_page.clone();
            if language != language_id {
                if default_page.is_none() {
                    default_page = Some(
                        self.repository
                            .get_page_no_check(int(mounted_page, "uid"))?,
                    );
                }
                let default = default_page.clone().expect("set above");
                page = self
                    .repository
                    .get_language_overlay(
                        "pages",
                        default.clone(),
                        Some(&LanguageAspect::new(language)),
                    )?
                    .unwrap_or(default);
            }
            pages.extend(self.mount_point_candidates(
                mount_point_page,
                &page,
                mounted_site,
                language,
                slug_candidates,
            )?);
        }
        Ok(pages)
    }

    /// `findPageCandidatesOfMountPoint()`.
    fn mount_point_candidates(
        &self,
        mount_point_page: &Record,
        mounted_page: &Record,
        mounted_site: &Site,
        language_id: i64,
        slug_candidates: &[String],
    ) -> Result<Vec<Record>, Error> {
        let slug_of_mount_point = string(mount_point_page, "slug");
        let common_prefix = string(mounted_page, "slug")
            .trim_end_matches('/')
            .to_string();
        let common_prefix_truthy = !common_prefix.is_empty() && common_prefix != "0";
        let mut narrowed = Vec::new();
        for candidate in slug_candidates {
            if let Some(rest) = candidate.strip_prefix(slug_of_mount_point.as_str()) {
                let prefix = format!("/{}", rest.trim_matches('/'));
                narrowed.push(prefix.clone());
                narrowed.push(format!("{prefix}/"));
                if common_prefix_truthy {
                    let prefixed = format!("{common_prefix}{prefix}");
                    narrowed.push(prefixed.clone());
                    narrowed.push(format!("{prefixed}/"));
                }
            }
        }
        let mut trimmed = Vec::new();
        for prefix in unique(narrowed) {
            let prefix = prefix.trim_matches('/');
            trimmed.push(format!("/{prefix}"));
            if !prefix.is_empty() && prefix != "0" {
                trimmed.push(format!("/{prefix}/"));
            }
        }
        let mut trimmed = unique(trimmed);
        trimmed.sort_by(|a, b| smart_strcmp(b, a));
        let excluded = vec![int(mount_point_page, "uid")];
        let candidates =
            self.pages_for_candidates(mounted_site, &trimmed, language_id, excluded)?;
        let mount_point_id = if int(mount_point_page, "sys_language_uid") > 0 {
            int(mount_point_page, "l10n_parent")
        } else if truthy(mount_point_page, "t3ver_oid") {
            int(mount_point_page, "t3ver_oid")
        } else {
            int(mount_point_page, "uid")
        };
        let required_in_root_line = if truthy(mount_point_page, "mount_pid_ol") {
            int(mounted_page, "uid")
        } else {
            mount_point_id
        };
        let mount_point_variable = string(mount_point_page, "MPvar");
        let mut pages = Vec::new();
        for mut candidate in candidates {
            if !truthy(&candidate, "mount_pid_ol") {
                let variable = if truthy(&candidate, "MPvar") {
                    format!("{mount_point_variable},{}", string(&candidate, "MPvar"))
                } else {
                    mount_point_variable.clone()
                };
                candidate.insert("MPvar".to_string(), Field::Text(variable));
            }
            let parameter = match candidate
                .get("MPvar")
                .filter(|value| **value != Field::Null)
            {
                Some(variable) => variable.as_string(),
                None => string(&candidate, "mount_pid_ol"),
            };
            let root_line = RootlineUtility::new(
                int(&candidate, "uid"),
                &parameter,
                self.environment.connection,
                self.environment.tca,
                self.context.clone(),
                self.environment.globals,
            )?
            .get()?;
            if !root_line
                .iter()
                .any(|page| int(page, "uid") == required_in_root_line)
            {
                continue;
            }
            let mut slug_of_subpage = string(&candidate, "slug");
            if common_prefix_truthy && slug_of_subpage.starts_with(&common_prefix) {
                slug_of_subpage = slug_of_subpage[common_prefix.len()..].to_string();
            }
            let suffix = if !slug_of_subpage.is_empty()
                && slug_of_subpage != "0"
                && slug_of_subpage != "/"
            {
                format!("/{}", slug_of_subpage.trim_matches('/'))
            } else {
                String::new()
            };
            candidate.insert(
                "slug".to_string(),
                Field::Text(format!("{slug_of_mount_point}{suffix}")),
            );
            pages.push(candidate);
        }
        Ok(pages)
    }
}
