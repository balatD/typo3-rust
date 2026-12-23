//! `TYPO3\CMS\Extbase\Persistence`: queries, repositories, the mapping of rows to domain objects
//! and writing them back, on the live workspace.

mod backend;
mod data_map;
mod data_mapper;
mod dates;
mod history;
mod lazy;
mod object_storage;
mod persistence_manager;
mod query;
mod query_parser;
mod query_result;
mod reference_index;
mod repository;
mod session;
mod storage;

use std::rc::{Rc, Weak};

use typo3_datahandler::php::{array_path, get, path, string};
use typo3_php::{Array, Value};

pub use data_map::{ColumnMap, DataMap, Relation};
pub use data_mapper::DataMapper;
pub(crate) use dates::date_of;
pub use dates::{create_date, create_from_database_value};
pub use lazy::{LAZY_LOADING_PROXY, LAZY_OBJECT_STORAGE, LazyLoadingProxy, RelationLoader};
pub use object_storage::{OBJECT_STORAGE, ObjectStorage};
pub use persistence_manager::PersistenceManager;
pub use query::{Constraint, Operand, Operator, Query, QuerySettings, SortDirection, Source};
pub use query_result::{QUERY_RESULT, QueryResult};
pub(crate) use reference_index::delete_file_reference;
pub use repository::{Repository, RepositoryDefinition};

use crate::{Error, Extbase, Result};

fn upgrade(extbase: &Weak<Extbase>) -> Result<Rc<Extbase>> {
    extbase
        .upgrade()
        .ok_or_else(|| Error::unsupported("persistence after the end of the request"))
}

/// `Features::isFeatureEnabled()`.
fn feature(extbase: &Extbase, name: &str) -> bool {
    let variables = extbase.services().configuration_variables();
    array_path(&variables, &["SYS", "features"])
        .and_then(|features| get(features, name))
        .is_some_and(Value::to_bool)
}

/// `persistence.storagePid` of the framework configuration.
fn storage_pages(configuration: &Array) -> String {
    path(configuration, &["persistence", "storagePid"])
        .filter(|value| !value.is_null())
        .map_or("0".into(), string)
}
