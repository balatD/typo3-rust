//! Cache clearing: `clear_cacheCmd()`, `processClearCacheQueue()` and `prepareCacheFlush()`.

use typo3_authentication::BackendUser;
use typo3_core::PageCaches;

use crate::context::{ClearCacheQueue, Ctx};
use crate::handler::{Instance, log_data};
use crate::log::{self, error as log_error, log_type};
use crate::php;
use crate::records::Fields;
use crate::{Array, DataHandler, Error, Key, Value};

/// What `clear_cacheCmd($cacheCmd)` flushes for the user; the log entry is up to the caller.
pub fn flush_by_command(user: &BackendUser, command: &str, caches: &dyn PageCaches) {
    let option = |name: &str| {
        user.cached_ts_config()
            .and_then(|config| php::path(config, &["options.", "clearCache.", name]))
            .filter(|value| !value.is_null())
            .map(Value::to_bool)
    };
    let lower = command.to_ascii_lowercase();
    let everything = match lower.as_str() {
        "pages" => user.is_admin() || option("pages") == Some(true),
        "all" => option("all").unwrap_or(user.is_admin()),
        _ => false,
    };
    if everything {
        caches.flush();
    }
    if php::can_be_interpreted_as_integer(&Value::from(command)) {
        let page_id = php::int(&Value::from(command));
        caches.flush_by_tags(&[format!("pageId_{page_id}")]);
    }
    if lower.starts_with("cachetag:") {
        caches.flush_by_tags(&[command["cachetag:".len()..].to_string()]);
    }
}

impl DataHandler<'_> {
    /// `clear_cacheCmd()`.
    pub fn clear_cache_cmd(&self, command: &str) -> Result<(), Error> {
        self.ctx().clear_cache_cmd(command)
    }
}

impl Instance<'_, '_> {
    /// `processClearCacheQueue()`.
    pub(crate) fn process_clear_cache_queue(&mut self) -> Result<(), Error> {
        let ctx = self.ctx;
        let queue: ClearCacheQueue = std::mem::take(&mut *ctx.clear_cache.borrow_mut());
        let mut tags: Vec<String> = Vec::new();
        let mut commands: Vec<String> = Vec::new();
        for (table, uids) in &queue.records {
            for uid in php::unique(uids.iter().map(i64::to_string).collect()) {
                let uid: i64 = uid.parse().unwrap_or(0);
                if uid <= 0 || !ctx.db.schema.has(table) {
                    continue;
                }
                let pids = match queue
                    .pids_of_deleted_records
                    .iter()
                    .find(|(t, u, _)| t == table && *u == uid)
                {
                    Some((_, _, pids)) => pids.clone(),
                    None => vec![
                        ctx.db
                            .real_page_id(table, &Value::Int(uid), &Value::Null)?
                            .unwrap_or(0),
                    ],
                };
                for pid in pids {
                    let ts_config = ctx.tcemain(pid)?;
                    tags.extend(ctx.tags_to_clear(table, uid, &ts_config)?);
                    if let Some(command) = ts_config
                        .get(&Key::from("clearCacheCmd"))
                        .map(php::string)
                        .filter(|c| !c.is_empty())
                    {
                        commands.extend(php::unique(php::trim_explode(",", &command, true)));
                    }
                    for hook in ctx.env.hooks.iter().flat_map(|hooks| &hooks.clear_cache) {
                        self.run_hook(|context| {
                            hook.clear_cache_post_process(table, uid, context)
                        })?;
                    }
                }
            }
        }
        if let Some(caches) = ctx.env.page_caches {
            caches.flush_by_tags(&tags);
        }
        for command in php::unique(commands) {
            ctx.clear_cache_cmd(&command)?;
        }
        Ok(())
    }
}

impl Ctx<'_> {
    /// `clear_cacheCmd()`.
    fn clear_cache_cmd(&self, command: &str) -> Result<(), Error> {
        let username = self.user_field("username").cloned().unwrap_or(Value::Null);
        let data = log_data(&[("username", username), ("command", Value::from(command))]);
        log::write_log_entry(
            self,
            log_type::CACHE,
            1,
            log_error::MESSAGE,
            "User {username} has cleared the cache (cacheCmd={command})",
            &data,
            "",
            0,
            -1,
        )?;
        if let Some(caches) = self.env.page_caches {
            flush_by_command(self.user, command, caches);
        }
        Ok(())
    }

    /// `prepareCacheFlush()`: the cache tags a changed record clears.
    fn tags_to_clear(
        &self,
        table: &str,
        uid: i64,
        ts_config: &Array,
    ) -> Result<Vec<String>, Error> {
        let enabled = |name: &str| ts_config.get(&Key::from(name)).is_some_and(Value::to_bool);
        if enabled("clearCache_disable") {
            return Ok(Vec::new());
        }
        let db = &self.db;
        let parent = |page: i64| -> Result<i64, Error> {
            Ok(db
                .record_fields("pages", page, &["pid"])?
                .map_or(0, |row| php::int_at(&row, "pid")))
        };
        let mut pages: Vec<i64> = Vec::new();
        if table == "pages" {
            let page = db
                .record_raw("pages", uid)?
                .map(|row| php::int_at(&row, "l10n_parent"))
                .filter(|default| *default > 0)
                .unwrap_or(uid);
            let parent_page = db
                .record_fields("pages", page, &["pid"])?
                .map(|row| php::int_at(&row, "pid"))
                .filter(|pid| *pid >= 0);
            if let Some(parent_page) = parent_page {
                for sibling in self.subpage_ids(parent_page)? {
                    pages.push(sibling);
                    if enabled("clearCache_pageSiblingChildren") {
                        pages.extend(self.subpage_ids(sibling)?);
                    }
                }
                if parent_page > 0 {
                    pages.push(parent_page);
                }
            }
            if enabled("clearCache_pageGrandParent") {
                pages.push(parent(parent_page.unwrap_or(0))?);
            }
        } else {
            let page = db
                .get_record(table, &Value::Int(uid), Fields::List(&["pid"]), false)?
                .map_or(0, |row| php::int_at(&row, "pid"));
            if page > 0 {
                pages.push(page);
                if enabled("clearCache_pageGrandParent") {
                    pages.extend(Some(parent(page)?).filter(|page| *page > 0));
                }
            }
        }
        let mut tags: Vec<String> = pages.iter().map(|page| format!("pageId_{page}")).collect();
        tags.extend([table.to_string(), format!("{table}_{uid}")]);
        Ok(tags)
    }

    /// The pages on a page, hidden ones and translations included.
    fn subpage_ids(&self, page: i64) -> Result<Vec<i64>, Error> {
        let mut query = self.db.query_deleted();
        let parameter = query.create_named_parameter(page);
        let condition = query.expr().eq("pid", &parameter);
        query
            .select(&["uid"])
            .from("pages", None)
            .and_where(condition);
        Ok(self
            .db
            .fetch_all(&query)?
            .iter()
            .map(|row| php::int_at(row, "uid"))
            .collect())
    }
}
