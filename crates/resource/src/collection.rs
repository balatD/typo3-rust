//! File collections: `FileCollectionRepository::findByUid()` with the registered collection
//! types (`static`, `folder`, `category`) and their `loadContents()`.

use std::rc::Rc;

use typo3_database::{Order, QueryBuilder, Restriction, Restrictions};
use typo3_php::Array;

use crate::file::File;
use crate::file_reference::FileReference;
use crate::folder::{FilterMode, Folder};
use crate::values::{self, int_at, string_at};
use crate::{Error, Fal, class, factory, file_repository, storage_repository};

/// An item of a file collection (`FileInterface`).
#[derive(Debug, Clone)]
pub enum CollectionItem {
    File(Rc<File>),
    Reference(Rc<FileReference>),
}

/// `AbstractFileCollection` of a registered type.
#[derive(Debug, Clone)]
pub enum FileCollection {
    /// `StaticFileCollection`: the references of the field `files`.
    Static { uid: i64 },
    /// `FolderBasedFileCollection`: the files of a folder.
    Folder {
        folder: Option<Folder>,
        recursive: bool,
    },
    /// `CategoryBasedFileCollection`: the files whose metadata has the category.
    Category { category: i64 },
}

/// `FileCollectionRepository::findByUid()`: the record with the restrictions of the frontend
/// (frontend requests) or the deleted restriction, as collection of its type.
pub fn find_by_uid(fal: &Fal, uid: i64) -> Result<FileCollection, Error> {
    let mut query = if fal.is_frontend_request() {
        let aspects = fal.aspects.borrow();
        QueryBuilder::new(
            fal.connection,
            fal.tca,
            Restrictions::frontend_container(
                fal.access_time(),
                aspects.workspace,
                fal.frontend_user_groups.clone(),
                aspects.visibility,
            ),
        )
    } else {
        fal.query_with(&[Restriction::Deleted])
    };
    let parameter = query.create_named_parameter(uid);
    let condition = query.expr().eq("uid", &parameter);
    query
        .select(&["*"])
        .from("sys_file_collection", None)
        .and_where(condition);
    let Some(record) = query.fetch_one()?.map(|row| fal.row(&row)) else {
        return Err(Error::exception(
            class::RESOURCE_DOES_NOT_EXIST,
            1314354066,
            format!("Could not find row with uid \"{uid}\" in table \"sys_file_collection\""),
        ));
    };
    create(fal, &record)
}

/// `createDomainObject()`: the class of the type (`FileCollectionRegistry`) and `fromArray()`.
fn create(fal: &Fal, record: &Array) -> Result<FileCollection, Error> {
    match string_at(record, "type").as_str() {
        "static" => Ok(FileCollection::Static {
            uid: int_at(record, "uid"),
        }),
        "folder" => {
            let identifier = string_at(record, "folder_identifier");
            let mut folder = None;
            if identifier.contains(':') {
                let parts = typo3_core::php::trim_explode(":", &identifier, false);
                let storage_uid = values::int(&typo3_php::Value::from(parts[0]));
                if let Some(storage) = storage_repository::find_by_uid(fal, storage_uid)? {
                    folder = Some(storage.get_folder(
                        fal,
                        parts.get(1).copied().unwrap_or(""),
                        false,
                    )?);
                }
            }
            Ok(FileCollection::Folder {
                folder,
                recursive: values::truthy_at(record, "recursive"),
            })
        }
        "category" => Ok(FileCollection::Category {
            category: int_at(record, "category"),
        }),
        other => Err(Error::exception(
            class::INVALID_ARGUMENT,
            1391295644,
            format!(
                "Desired FileCollection type \"{other}\" is not in the list of available FileCollections."
            ),
        )),
    }
}

impl FileCollection {
    /// `loadContents()` and `getItems()`.
    pub fn items(&self, fal: &Fal) -> Result<Vec<CollectionItem>, Error> {
        match self {
            FileCollection::Static { uid } => Ok(file_repository::find_by_relation(
                fal,
                "sys_file_collection",
                "files",
                *uid,
                None,
            )?
            .into_iter()
            .map(CollectionItem::Reference)
            .collect()),
            FileCollection::Folder { folder, recursive } => match folder {
                Some(folder) => Ok(folder
                    .files(
                        fal,
                        0,
                        0,
                        FilterMode::UseOwnAndStorageFilters,
                        *recursive,
                        "",
                        false,
                    )?
                    .into_values()
                    .map(CollectionItem::File)
                    .collect()),
                None => Ok(Vec::new()),
            },
            FileCollection::Category { category } => category_files(fal, *category),
        }
    }
}

/// `CategoryBasedFileCollection::loadContents()`: files of the metadata with the category in
/// all languages, the default language and the content language, the most specific first.
fn category_files(fal: &Fal, category: i64) -> Result<Vec<CollectionItem>, Error> {
    let content_language = fal.aspects.borrow().language_content_id;
    let mut languages = vec![-1, 0];
    if !languages.contains(&content_language) {
        languages.push(content_language);
    }
    let mut query = fal.query_with(&[]);
    let quote = |identifier: &str| query.quote_identifier(identifier);
    let local = quote("sys_category.uid");
    let foreign = quote("sys_file_metadata.uid");
    let expr = query.expr();
    let mm_condition = expr.eq("sys_category_record_mm.uid_local", &local);
    let metadata_condition = expr.eq("sys_category_record_mm.uid_foreign", &foreign);
    query
        .select(&[
            "sys_file_metadata.file",
            "sys_file_metadata.sys_language_uid",
        ])
        .from("sys_category", None)
        .inner_join(
            "sys_category_record_mm",
            "sys_category_record_mm",
            mm_condition,
        )
        .inner_join("sys_file_metadata", "sys_file_metadata", metadata_condition);
    let category_parameter = query.create_named_parameter(category);
    let table_parameter = query.create_named_parameter("sys_file_metadata");
    let language_parameters = query.create_named_parameter_array(languages);
    let expr = query.expr();
    let conditions = vec![
        expr.eq("sys_category.uid", &category_parameter),
        expr.eq("sys_category_record_mm.tablenames", &table_parameter),
        expr.in_list("sys_file_metadata.sys_language_uid", &language_parameters),
    ];
    for condition in conditions {
        query.and_where(condition);
    }
    query.order_by("sys_file_metadata.sys_language_uid", Order::Desc);
    let mut added = Vec::new();
    let mut items = Vec::new();
    for row in query.fetch_all()? {
        let file = int_at(&fal.row(&row), "file");
        if added.contains(&file) {
            continue;
        }
        added.push(file);
        items.push(CollectionItem::File(factory::get_file_object(
            fal, file, None,
        )?));
    }
    Ok(items)
}
