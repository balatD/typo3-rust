//! `Service\CacheService`: the page cache entries to flush after records changed.

use std::cell::RefCell;

use typo3_database::{QueryBuilder, Restrictions};
use typo3_php::{Array, Value};
use typo3_php::array::ArrayPath;

use crate::configuration::{ConfigurationType, text};
use crate::{Error, Extbase, Result};

/// The page TSconfig of a page.
pub(super) type PageTsConfig<'a> = dyn Fn(i64) -> Result<Array> + 'a;

/// Collects changed records until the plugin has run.
#[derive(Default)]
pub struct CacheService {
    records: RefCell<Vec<(String, i64)>>,
    tags: RefCell<Vec<String>>,
}

impl CacheService {
    /// `clearCacheForRecord()`.
    pub fn clear_cache_for_record(&self, table: &str, uid: i64) {
        self.records.borrow_mut().push((table.to_owned(), uid));
    }

    /// `getCacheTagStack()->push()`.
    pub fn push_tag(&self, tag: &str) {
        self.tags.borrow_mut().push(tag.to_owned());
    }

    /// `clearCachesOfRegisteredPageIds()`.
    pub(super) fn flush(&self, extbase: &Extbase, page_ts_config: &PageTsConfig<'_>) -> Result<()> {
        if is_automatic(extbase)? {
            for (table, uid) in self.records.borrow().iter() {
                match self.add_tags_of_record(extbase, page_ts_config, table, *uid) {
                    // The change is saved: clear too much instead of refusing the request.
                    Err(Error::Unsupported(_)) => return extbase.services().flush_page_cache(None),
                    other => other?,
                }
            }
        }
        let mut tags: Vec<String> = Vec::new();
        for tag in self.tags.borrow_mut().drain(..).rev() {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        if tags.is_empty() {
            return Ok(());
        }
        extbase.services().flush_page_cache(Some(&tags))
    }

    /// `clearPageCacheForGivenRecord()`.
    fn add_tags_of_record(
        &self,
        extbase: &Extbase,
        page_ts_config: &PageTsConfig<'_>,
        table: &str,
        uid: i64,
    ) -> Result<()> {
        self.push_tag(table);
        self.push_tag(&format!("{table}_{uid}"));
        let (connection, tca) = (extbase.services().connection(), extbase.services().tca());
        let mut query = QueryBuilder::new(&connection, &tca, Restrictions::default());
        let parameter = query.create_named_parameter(uid);
        let condition = query.expr().eq("uid", &parameter);
        query
            .select(&["pid"])
            .from(table, None)
            .and_where(condition);
        let row = query
            .fetch_one()
            .map_err(|error| Error::new("Doctrine\\DBAL\\Exception", 0, error.message))?;
        let Some(typo3_database::Value::Int(pid)) =
            row.as_ref().and_then(|row| row.get("pid")).cloned()
        else {
            return Ok(());
        };
        let mut pages = vec![pid.to_string()];
        let ts_config = page_ts_config(pid)?;
        let commands = text(ts_config.at(&["TCEMAIN.", "clearCacheCmd"])).to_ascii_lowercase();
        for command in typo3_fluid_typo3::php::trim_explode(",", &commands, true) {
            let int = typo3_fluid_typo3::php::to_int(&command.as_str().into());
            if int.to_string() == command && !pages[1..].contains(&command) {
                pages.push(command);
            }
        }
        for page in pages {
            self.push_tag(&format!("pageId_{page}"));
            self.push_tag(&format!("{table}_pid_{page}"));
        }
        Ok(())
    }
}

/// `persistence.enableAutomaticCacheClearing`.
fn is_automatic(extbase: &Extbase) -> Result<bool> {
    let framework = extbase.configuration_manager().get_configuration(
        ConfigurationType::Framework,
        None,
        None,
    )?;
    Ok(framework
        .at(&["persistence", "enableAutomaticCacheClearing"])
        .is_some_and(Value::to_bool))
}
