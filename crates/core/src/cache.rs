//! The caches of the group "pages", as code that changes records flushes them.

/// `CacheManager` for the cache group "pages".
pub trait PageCaches {
    /// `flushCachesInGroup('pages')`.
    fn flush(&self);

    /// `flushCachesInGroupByTags('pages', $tags)`.
    fn flush_by_tags(&self, tags: &[String]);
}
