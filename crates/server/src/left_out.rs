//! `SERVER.skipUnsupportedContent`: how much content the visitors do not see.

use std::fmt;

use serde_json::Value as Json;
use typo3_database::Connection;
use typo3_extbase::Registry;

use crate::{Config, Error};

/// The content elements of a plugin without Rust code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    /// The CType, such as "news_pi1".
    pub content_type: String,
    pub elements: i64,
    pub pages: i64,
}

impl fmt::Display for LeftOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            content_type,
            elements,
            pages,
        } = self;
        let is_one = |count: &i64, one: &str| match count {
            1 => format!("1 {one}"),
            count => format!("{count} {one}s"),
        };
        let (elements, pages) = (is_one(elements, "element"), is_one(pages, "page"));
        write!(f, "{content_type}: {elements} on {pages}")
    }
}

/// What the setting leaves out, `None` without it. Elements that fail for another reason than a
/// missing plugin are only known when their page is requested.
pub fn left_out(
    config: &Config,
    environment: &Json,
    connection: &Connection,
) -> Result<Option<Vec<LeftOut>>, Error> {
    if environment["skipUnsupportedContent"] != true {
        return Ok(None);
    }
    let registration = crate::registration(config, environment);
    find(
        environment,
        connection,
        &Registry::new(registration.extensions),
    )
    .map(Some)
}

pub(crate) fn find(
    environment: &Json,
    connection: &Connection,
    registry: &Registry,
) -> Result<Vec<LeftOut>, Error> {
    let mut missing = Vec::new();
    let extensions = &environment["confVars"]["EXTCONF"]["extbase"]["extensions"];
    for (extension, configuration) in extensions.as_object().into_iter().flatten() {
        let plugins = configuration["plugins"].as_object();
        for (plugin, configuration) in plugins.into_iter().flatten() {
            let controllers = configuration["controllers"].as_object();
            let mut controllers = controllers.into_iter().flat_map(|classes| classes.keys());
            if controllers.any(|class| registry.controller(class).is_err()) {
                missing.push(format!("{extension}_{plugin}").to_lowercase());
            }
        }
    }
    if missing.is_empty() {
        return Ok(Vec::new());
    }
    let column = |name: &str| connection.quote_identifier(name);
    let (content_type, pid) = (column("CType"), column("pid"));
    let sql = format!(
        "SELECT {content_type} AS type, COUNT(*) AS elements, COUNT(DISTINCT {pid}) AS pages \
         FROM {} WHERE {} = 0 AND {} = 0 GROUP BY {content_type} ORDER BY {content_type}",
        column("tt_content"),
        column("deleted"),
        column("hidden"),
    );
    let rows = connection
        .fetch_all(&sql, &[])
        .map_err(|error| Error(format!("database: {}", error.message)))?;
    let found = rows.iter().map(|row| LeftOut {
        content_type: row["type"].as_string(),
        elements: row["elements"].as_int(),
        pages: row["pages"].as_int(),
    });
    Ok(found
        .filter(|found| missing.contains(&found.content_type))
        .collect())
}

/// Says at the start what visitors do not see.
pub(crate) fn report(found: &[LeftOut]) {
    if found.is_empty() {
        return;
    }
    eprintln!(
        "WARNING: SERVER.skipUnsupportedContent is on. Visitors do not see content that needs PHP code:"
    );
    for found in found {
        eprintln!("- {found}");
    }
    eprintln!("`typo3-rust check` requests all pages and names everything that is missing.");
}
