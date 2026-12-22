//! `TYPO3\CMS\Extbase\Persistence`: object storages and lazy relations. The rest are the
//! signatures of what is still to be ported: `Repository`, `Generic\{PersistenceManager, Backend,
//! Session, Query, QueryFactory, QueryResult, Typo3QuerySettings}`, `Generic\Mapper`,
//! `Generic\Qom`, `Generic\Storage` and `ClassesConfiguration`.

mod lazy;
mod object_storage;
mod persistence_manager;
mod query;
mod query_result;
mod repository;

pub use lazy::{LAZY_LOADING_PROXY, LAZY_OBJECT_STORAGE, LazyLoadingProxy, RelationLoader};
pub use object_storage::{OBJECT_STORAGE, ObjectStorage};
pub use persistence_manager::PersistenceManager;
pub use query::{Constraint, Query, QuerySettings, SortDirection};
pub use query_result::QueryResult;
pub use repository::{Repository, RepositoryDefinition};
