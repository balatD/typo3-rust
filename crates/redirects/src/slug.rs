//! `SlugService`: when the slug of a page changes, its subpages get new slugs, and the old addresses
//! redirects.

use typo3_authentication::php::{to_int, to_string};
use typo3_database::{Order, QueryBuilder, Restriction, Restrictions};
use typo3_datahandler::php::md5;
use typo3_datahandler::schema::SchemaFactory;
use typo3_datahandler::slug::{RecordState, SlugHelper};
use typo3_datahandler::{CorrelationId, HookContext};
use typo3_extbase::{Extbase, Result, hook_services};
use typo3_php::array::ArrayPath;
use typo3_php::url::http_build_query;
use typo3_php::{Array, Value};

use crate::change_item::{self, RedirectSource, SlugRedirectChangeItem, is_enabled, setting};
use crate::event::{
    AfterAutoCreateRedirectHasBeenPersistedEvent,
    ModifyAutoCreateRedirectRecordBeforePersistingEvent,
};
use crate::permission::{record, with_modify_permission};
use crate::{TABLE, cache};

/// `CORRELATION_ID_IDENTIFIER`: marks the changes of this service.
pub const CORRELATION_ID_IDENTIFIER: &str = "5d8e6e70";

fn number(record: &Array, name: &str) -> i64 {
    record.at(&[name]).map_or(0, to_int)
}

fn text(record: &Array, name: &str) -> String {
    record.at(&[name]).map(to_string).unwrap_or_default()
}

struct SlugService<'s, 'h> {
    extbase: &'s Extbase,
    context: &'s HookContext<'h>,
    page_update: CorrelationId,
    slug_update: CorrelationId,
    redirect_creation: CorrelationId,
    creates_redirects: bool,
    updated_sub_pages: i64,
    created_redirects: i64,
}

/// `rebuildSlugsForSlugChange()`: what the browser is told about it, if anything was changed.
pub(crate) fn rebuild_slugs(
    item: &SlugRedirectChangeItem,
    context: &HookContext,
) -> Result<Option<Array>> {
    let extbase = &*hook_services(context)?;
    let updates_slugs = is_enabled(&item.site, "autoUpdateSlugs");
    let is_live = extbase.services().context().workspace.id == 0;
    let creates_redirects = is_live && is_enabled(&item.site, "autoCreateRedirects");
    if !updates_slugs && !creates_redirects {
        return Ok(None);
    }
    let id = &context.state.correlation_id;
    let id = match id.subject() {
        Some(_) => id.clone(),
        None => id.with_subject(&md5(format!("pages:{}", item.page_id).as_bytes())),
    };
    let mut service = SlugService {
        extbase,
        context,
        slug_update: id.with_aspects(&[CORRELATION_ID_IDENTIFIER, "slug"]),
        redirect_creation: id.with_aspects(&[CORRELATION_ID_IDENTIFIER, "redirect"]),
        page_update: id,
        creates_redirects,
        updated_sub_pages: 0,
        created_redirects: 0,
    };
    let changed = item.changed.clone().unwrap_or_default();
    let language = number(&changed, "sys_language_uid");
    let mut hosts = Vec::new();
    if creates_redirects {
        hosts = service.create_redirects(item, item.default_language_page_id, language)?;
    }
    if updates_slugs {
        add_missing(&mut hosts, service.update_sub_pages(&changed, item)?);
    }
    let notification = service.notification(item, &changed, updates_slugs);
    hosts.sort();
    hosts.dedup();
    for host in hosts {
        cache::rebuild_for_host(extbase, &host)?;
    }
    Ok(notification)
}

/// `$hosts += $others`: PHP adds the entries at positions the list does not have.
fn add_missing(hosts: &mut Vec<String>, others: Vec<String>) {
    hosts.extend(others.into_iter().skip(hosts.len()).collect::<Vec<_>>());
}

impl SlugService<'_, '_> {
    /// `createRedirects()`: the hosts of the redirects.
    fn create_redirects(
        &mut self,
        item: &SlugRedirectChangeItem,
        page: i64,
        language: i64,
    ) -> Result<Vec<String>> {
        let mut hosts = Vec::new();
        for source in &item.sources {
            let record = self.redirect_record(item, source, page, language)?;
            let events = self.extbase.services().context().events;
            let event =
                events.dispatch(|| ModifyAutoCreateRedirectRecordBeforePersistingEvent {
                    slug_redirect_change_item: item.clone(),
                    source: source.clone(),
                    redirect_record: record.clone(),
                })?;
            let mut record = event.map_or(record, |event| event.redirect_record);
            let id = self.context.run.unique_id("NEW");
            let mut data = Array::new();
            data.set_at(&[TABLE, &id], record.clone());
            let user = with_modify_permission(self.context.user);
            let created = self
                .context
                .process_datamap(&user, data, &self.redirect_creation)?;
            let uid = created.subst_new_with_ids.at(&[&id]).cloned();
            let Some(uid) = uid.filter(|_| created.error_log.is_empty()) else {
                continue;
            };
            record.insert("uid", uid);
            events.dispatch(|| AfterAutoCreateRedirectHasBeenPersistedEvent {
                slug_redirect_change_item: item.clone(),
                source: source.clone(),
                redirect_record: record,
            })?;
            self.created_redirects += 1;
            if !hosts.contains(&source.host) {
                hosts.push(source.host.clone());
            }
        }
        Ok(hosts)
    }

    fn redirect_record(
        &self,
        item: &SlugRedirectChangeItem,
        source: &RedirectSource,
        page: i64,
        language: i64,
    ) -> Result<Array> {
        let days = setting(&item.site, "redirectTTL", 0);
        let mut parameters: Array = [("_language", language)].into_iter().collect();
        for (name, value) in source.target_link_parameters.iter() {
            parameters.insert(name.clone(), value.clone());
        }
        let mut link: Array = [("type", "page")].into_iter().collect();
        link.insert("pageuid", page);
        link.insert(
            "parameters",
            Value::String(http_build_query(&parameters, true)),
        );
        let link = self.extbase.link_service()?.as_string(&link)?;
        let services = self.extbase.services();
        let end = services.exec_time() + days * 86400;
        let mut record = self.default_values()?;
        record.insert("pid", item.site.root_page_id);
        record.insert("createdby", self.context.user.user_id().unwrap_or(0));
        record.insert("endtime", if days > 0 { end } else { 0 });
        record.insert("source_host", source.host.as_str());
        record.insert("source_path", source.path.as_str());
        record.insert("target", Value::String(link));
        record.insert(
            "target_statuscode",
            setting(&item.site, "httpStatusCode", 307),
        );
        record.insert("creation_type", 0);
        Ok(record)
    }

    /// `getTableDefaultValues()`: of the TCA, for the other columns of the database.
    fn default_values(&self) -> Result<Array> {
        let mut defaults = Array::new();
        let run = self.context.run;
        for field in run
            .db
            .schema(TABLE)
            .iter()
            .flat_map(|schema| schema.fields())
        {
            if field.has_default_value() {
                defaults.insert(field.name.as_str(), field.default_value());
            }
        }
        let table = self.context.connection.table_info(TABLE)?;
        for (name, column) in &table.columns {
            if name == "uid" || defaults.contains_key(&name.as_str().into()) {
                continue;
            }
            let default = column.default.as_deref().and_then(default_of_literal);
            if default.is_some() || column.not_null {
                let default = default.as_deref().map_or(Value::Null, Value::from);
                defaults.insert(name.as_str(), default);
            }
        }
        Ok(defaults)
    }

    /// `checkSubPages()`: the hosts of the redirects for subpages.
    fn update_sub_pages(
        &mut self,
        page: &Array,
        parent: &SlugRedirectChangeItem,
    ) -> Result<Vec<String>> {
        let language = number(page, "sys_language_uid");
        let default_page = |page: &Array| match number(page, "sys_language_uid") {
            0 => number(page, "uid"),
            _ => number(page, "l10n_parent"),
        };
        let mut sub_pages = Vec::new();
        self.collect_sub_pages(default_page(page), language, &mut sub_pages)?;
        let mut hosts = Vec::new();
        for sub_page in sub_pages {
            let uid = number(&sub_page, "uid");
            let item = change_item::create(self.extbase, uid, Some(sub_page.clone()))?;
            let Some(mut item) = item else {
                continue;
            };
            let Some(updated) = self.update_slug(&sub_page, parent)? else {
                continue;
            };
            self.updated_sub_pages += 1;
            if self.creates_redirects {
                item.changed = Some(updated);
                let created = self.create_redirects(&item, default_page(&sub_page), language)?;
                add_missing(&mut hosts, created);
            }
        }
        Ok(hosts)
    }

    /// `resolveSubPages()`: with those below them, each page before its own subpages.
    fn collect_sub_pages(&self, page: i64, language: i64, found: &mut Vec<Array>) -> Result<()> {
        let mut pages = self.pages("pid", &[page], 0)?;
        if language > 0 {
            let uids: Vec<i64> = pages.iter().map(|page| number(page, "uid")).collect();
            pages = self.pages("l10n_parent", &uids, language)?;
        }
        for page in pages {
            let default_page = match language {
                0 => number(&page, "uid"),
                _ => number(&page, "l10n_parent"),
            };
            found.push(page);
            self.collect_sub_pages(default_page, language, found)?;
        }
        Ok(())
    }

    fn pages(&self, field: &str, uids: &[i64], language: i64) -> Result<Vec<Array>> {
        let (connection, tca) = (self.context.connection, self.context.tca);
        let mut restrictions = Restrictions::default();
        restrictions.add(Restriction::Deleted);
        let mut query = QueryBuilder::new(connection, tca, restrictions);
        let uids = query.create_named_parameter_array(uids.iter().copied());
        let language = query.create_named_parameter(language);
        let conditions = [
            query.expr().in_list(field, &uids),
            query.expr().eq("sys_language_uid", language),
        ];
        query.select(&["*"]).from("pages", None);
        for condition in conditions {
            query.and_where(condition);
        }
        query.order_by("uid", Order::Asc);
        let rows = query.fetch_all()?;
        Ok(rows
            .iter()
            .map(typo3_authentication::row_to_array)
            .collect())
    }

    /// `updateSlug()`: the record of the page afterwards, `None` if its slug does not begin with the
    /// old one of the parent page.
    fn update_slug(&self, page: &Array, parent: &SlugRedirectChangeItem) -> Result<Option<Array>> {
        let slug = text(page, "slug");
        let old = text(&parent.original, "slug");
        let Some(changed) = parent.changed.as_ref().filter(|_| slug.starts_with(&old)) else {
            return Ok(None);
        };
        let new = text(changed, "slug");
        let old_length = old.trim_end_matches('/').len() + 1;
        let own = slug.as_bytes().get(old_length..).unwrap_or_default();
        let own = String::from_utf8_lossy(own);
        let run = self.context.run;
        let uid = number(page, "uid");
        let state = RecordState::from_array(
            run,
            "pages",
            page,
            Some(number(page, "pid")),
            Some(&Value::Int(uid)),
        );
        let configuration = slug_configuration(&run.db.schema);
        let helper = SlugHelper::new(run, "pages", "slug", &configuration, 0);
        let slug = helper.modify(format!("{}/{own}", new.trim_end_matches('/')))?;
        let mut slug = helper.sanitize(&slug);
        if !helper.is_unique_in_site(&slug, &state)? {
            slug = helper.build_slug_for_unique_in_site(&slug, &state)?;
        }
        let mut data = Array::new();
        data.set_at(&["pages", &uid.to_string(), "slug"], slug.as_str());
        self.context
            .process_datamap(self.context.user, data, &self.slug_update)?;
        record(self.extbase, "pages", uid, &["*"], true)
    }

    /// `sendNotification()`.
    fn notification(
        &self,
        item: &SlugRedirectChangeItem,
        changed: &Array,
        updates_slugs: bool,
    ) -> Option<Array> {
        if self.updated_sub_pages == 0 && self.created_redirects == 0 {
            return None;
        }
        let mut correlations = Array::new();
        for (name, id) in [
            ("correlationIdPageUpdate", &self.page_update),
            ("correlationIdSlugUpdate", &self.slug_update),
            ("correlationIdRedirectCreation", &self.redirect_creation),
        ] {
            correlations.insert(name, id.to_string().as_str());
        }
        let mut page = Array::new();
        page.insert("uid", number(changed, "uid"));
        page.insert("title", text(changed, "title").as_str());
        page.insert("oldSlug", text(&item.original, "slug").as_str());
        page.insert("newSlug", text(changed, "slug").as_str());
        let mut notification = Array::new();
        notification.insert("componentName", "redirects");
        notification.insert("eventName", "slugChanged");
        notification.insert("correlations", correlations);
        notification.insert("autoUpdateSlugs", updates_slugs);
        notification.insert("autoCreateRedirects", self.creates_redirects);
        notification.insert("page", page);
        notification.insert("updatedSubPages", self.updated_sub_pages);
        notification.insert("createdRedirects", self.created_redirects);
        Some(notification)
    }
}

fn slug_configuration(schemata: &SchemaFactory) -> Array {
    let schema = schemata.get("pages");
    let field = schema.and_then(|schema| schema.field("slug").cloned());
    field.map(|field| field.config.clone()).unwrap_or_default()
}

/// The value of a default in the SQL of a table, `None` for `NULL`.
fn default_of_literal(literal: &str) -> Option<String> {
    // PostgreSQL adds the type: ''::character varying
    let literal = literal.split("::").next().unwrap_or_default().trim();
    if literal.eq_ignore_ascii_case("null") {
        return None;
    }
    let quoted = literal
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''));
    Some(quoted.map_or(literal.to_string(), |text| text.replace("''", "'")))
}
