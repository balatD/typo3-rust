//! `File` (with `AbstractFile`) and `MetaDataAspect`; `AnyFile` stands for `FileInterface` as
//! the storage operations accept it (a file or a processed file).

use std::cell::RefCell;
use std::rc::Rc;

use typo3_php::standard::pathinfo;
use typo3_php::{Array, Value};

use crate::folder::Folder;
use crate::processing::ProcessedFile;
use crate::storage::{DuplicationBehavior, ResourceStorage, UrlResource};
use crate::values::{self, get, key, string};
use crate::{Error, Fal, class, index, storage_repository};

/// `FileType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    Unknown = 0,
    Text = 1,
    Image = 2,
    Audio = 3,
    Video = 4,
    Application = 5,
}

impl FileType {
    /// `FileType::tryFromMimeType()`.
    pub fn from_mime_type(mime_type: &str) -> Self {
        match mime_type
            .split('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "text" => FileType::Text,
            "image" => FileType::Image,
            "audio" => FileType::Audio,
            "video" => FileType::Video,
            "application" | "software" => FileType::Application,
            _ => FileType::Unknown,
        }
    }

    pub fn from_value(value: i64) -> Option<Self> {
        Some(match value {
            0 => FileType::Unknown,
            1 => FileType::Text,
            2 => FileType::Image,
            3 => FileType::Audio,
            4 => FileType::Video,
            5 => FileType::Application,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Default)]
struct MetaData {
    data: Array,
    loaded: bool,
    resolved_for_context: Option<String>,
}

#[derive(Debug)]
struct FileState {
    identifier: String,
    name: String,
    properties: Array,
    updated_properties: Vec<String>,
    storage: Rc<ResourceStorage>,
    deleted: bool,
    metadata: MetaData,
}

/// `File`. Shared like the PHP object: `ResourceFactory` hands out the same instance per uid.
#[derive(Debug)]
pub struct File {
    state: RefCell<FileState>,
}

impl File {
    /// `new File($fileData, $storage, $metaData)`.
    pub fn new(data: Array, storage: Rc<ResourceStorage>, metadata: Array) -> Rc<File> {
        let file = Rc::new(File {
            state: RefCell::new(FileState {
                identifier: get(&data, "identifier").map(string).unwrap_or_default(),
                name: get(&data, "name").map(string).unwrap_or_default(),
                properties: data,
                updated_properties: Vec::new(),
                storage,
                deleted: false,
                metadata: MetaData::default(),
            }),
        });
        if !metadata.is_empty() {
            file.metadata_add(metadata);
        }
        file
    }

    pub fn identifier(&self) -> String {
        self.state.borrow().identifier.clone()
    }

    pub fn name(&self) -> String {
        self.state.borrow().name.clone()
    }

    pub fn storage(&self) -> Rc<ResourceStorage> {
        self.state.borrow().storage.clone()
    }

    /// `AbstractFile::setStorage()`.
    pub fn set_storage(&self, storage: Rc<ResourceStorage>) {
        let mut state = self.state.borrow_mut();
        state.properties.insert("storage", storage.uid());
        state.storage = storage;
    }

    pub fn uid(&self) -> i64 {
        get(&self.state.borrow().properties, "uid").map_or(0, values::int)
    }

    /// `_getPropertyRaw()`: the property without the metadata.
    pub fn raw_property(&self, name: &str) -> Option<Value> {
        get(&self.state.borrow().properties, name).cloned()
    }

    /// The properties without the metadata (`AbstractFile::getProperties()`).
    pub fn raw_properties(&self) -> Array {
        self.state.borrow().properties.clone()
    }

    /// `getProperty()`: the property, otherwise the metadata field.
    pub fn property(&self, fal: &Fal, name: &str) -> Result<Value, Error> {
        if let Some(value) = self.state.borrow().properties.get(&key(name)) {
            return Ok(value.clone());
        }
        Ok(get(&self.metadata(fal)?, name)
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// `hasProperty()`.
    pub fn has_property(&self, fal: &Fal, name: &str) -> Result<bool, Error> {
        if self.state.borrow().properties.contains_key(&key(name)) {
            return Ok(true);
        }
        Ok(get(&self.metadata(fal)?, name).is_some_and(|value| !value.is_null()))
    }

    /// `getProperties()`: the properties, the metadata fields not among them and `metadata_uid`.
    pub fn properties(&self, fal: &Fal) -> Result<Array, Error> {
        let raw = self.raw_properties();
        let metadata = self.metadata(fal)?;
        let mut merged = raw.clone();
        for (name, value) in metadata.iter() {
            if !raw.contains_key(name) {
                merged.insert(name.clone(), value.clone());
            }
        }
        merged.insert(
            "metadata_uid",
            get(&metadata, "uid").cloned().unwrap_or(Value::Int(0)),
        );
        Ok(merged)
    }

    pub fn hashed_identifier(&self) -> String {
        values::string_at(&self.state.borrow().properties, "identifier_hash")
    }

    pub fn name_without_extension(&self) -> String {
        pathinfo(&self.name()).filename
    }

    fn assert_not_deleted(&self, code: i64) -> Result<(), Error> {
        if self.state.borrow().deleted {
            return Err(Error::exception(
                class::RUNTIME,
                code,
                "File has been deleted.",
            ));
        }
        Ok(())
    }

    /// `getSize()`.
    pub fn size(&self, fal: &Fal) -> Result<i64, Error> {
        self.assert_not_deleted(1329821480)?;
        let size = match get(&self.state.borrow().properties, "size").filter(|size| size.to_bool())
        {
            Some(size) => size.clone(),
            None => Value::Null,
        };
        let size = if size.is_null() {
            let info =
                self.storage()
                    .file_info_by_identifier(fal, &self.identifier(), &["size"])?;
            info.last()
                .map(|(_, value)| value.clone())
                .unwrap_or(Value::Null)
        } else {
            size
        };
        Ok(if values::can_be_interpreted_as_integer(&size) {
            values::int(&size)
        } else {
            0
        })
    }

    /// `getSha1()`: the stored hash, computed once if empty.
    pub fn sha1(&self, fal: &Fal) -> Result<String, Error> {
        if !values::truthy_at(&self.state.borrow().properties, "sha1") {
            self.assert_not_deleted(1329821481)?;
            let hash = self
                .storage()
                .hash_file_by_identifier(fal, &self.identifier(), "sha1")?;
            self.state
                .borrow_mut()
                .properties
                .insert("sha1", hash.as_str());
        }
        Ok(values::string_at(&self.state.borrow().properties, "sha1"))
    }

    pub fn creation_time(&self, fal: &Fal) -> Result<i64, Error> {
        self.assert_not_deleted(1329821487)?;
        Ok(values::int(&self.property(fal, "creation_date")?))
    }

    pub fn modification_time(&self, fal: &Fal) -> Result<i64, Error> {
        self.assert_not_deleted(1329821488)?;
        Ok(values::int(&self.property(fal, "modification_date")?))
    }

    /// `getExtension()`: lower case.
    pub fn extension(&self) -> String {
        pathinfo(&self.name())
            .extension
            .unwrap_or_default()
            .to_ascii_lowercase()
    }

    /// `getMimeType()`.
    pub fn mime_type(&self, fal: &Fal) -> Result<String, Error> {
        if let Some(mime_type) =
            get(&self.state.borrow().properties, "mime_type").filter(|value| value.to_bool())
        {
            return Ok(string(mime_type));
        }
        let info =
            self.storage()
                .file_info_by_identifier(fal, &self.identifier(), &["mimetype"])?;
        Ok(info
            .last()
            .map(|(_, value)| string(value))
            .unwrap_or_default())
    }

    /// `getFileType()`: from the `type` property or the MIME type.
    pub fn file_type(&self, fal: &Fal) -> Result<FileType, Error> {
        if !values::truthy_at(&self.state.borrow().properties, "type") {
            let file_type = FileType::from_mime_type(&self.mime_type(fal)?);
            self.state
                .borrow_mut()
                .properties
                .insert("type", file_type as i64);
        }
        let value = values::int_at(&self.state.borrow().properties, "type");
        FileType::from_value(value).ok_or_else(|| {
            Error::exception("ValueError", 0, format!("{value} is not a valid backing value for enum TYPO3\\CMS\\Core\\Resource\\FileType"))
        })
    }

    /// `getType()`.
    pub fn file_type_value(&self, fal: &Fal) -> Result<i64, Error> {
        Ok(self.file_type(fal)? as i64)
    }

    /// `isImage()`.
    pub fn is_image(&self, fal: &Fal) -> Result<bool, Error> {
        Ok(in_list(
            &fal.configuration
                .graphics
                .imagefile_ext
                .to_ascii_lowercase(),
            &self.extension(),
        ) && self.size(fal)? > 0)
    }

    /// `isMediaFile()`.
    pub fn is_media_file(&self, fal: &Fal) -> Result<bool, Error> {
        Ok(in_list(
            &fal.configuration.mediafile_ext.to_ascii_lowercase(),
            &self.extension(),
        ) && self.size(fal)? > 0)
    }

    /// `isTextFile()`.
    pub fn is_text_file(&self, fal: &Fal) -> bool {
        in_list(
            &fal.configuration.textfile_ext.to_ascii_lowercase(),
            &self.extension(),
        )
    }

    pub fn contents(self: &Rc<Self>, fal: &Fal) -> Result<Vec<u8>, Error> {
        self.storage()
            .file_contents(fal, &AnyFile::File(self.clone()))
    }

    pub fn set_contents(self: &Rc<Self>, fal: &Fal, contents: &[u8]) -> Result<(), Error> {
        self.storage()
            .set_file_contents(fal, &AnyFile::File(self.clone()), contents)?;
        Ok(())
    }

    /// `exists()`.
    pub fn exists(&self, fal: &Fal) -> Result<bool, Error> {
        if self.state.borrow().deleted {
            return Ok(false);
        }
        self.storage().has_file(fal, &self.identifier())
    }

    /// `getCombinedIdentifier()`.
    pub fn combined_identifier(&self) -> String {
        let state = self.state.borrow();
        match get(&state.properties, "storage") {
            Some(storage)
                if storage.to_bool() && values::can_be_interpreted_as_integer(storage) =>
            {
                format!("{}:{}", string(storage), state.identifier)
            }
            _ => format!("{}:{}", state.storage.uid(), state.identifier),
        }
    }

    /// `delete()`.
    pub fn delete(self: &Rc<Self>, fal: &Fal) -> Result<bool, Error> {
        let deleted = self
            .storage()
            .delete_file(fal, &AnyFile::File(self.clone()))?;
        self.state.borrow_mut().properties = Array::new();
        Ok(deleted)
    }

    pub fn set_deleted(&self) {
        self.state.borrow_mut().deleted = true;
    }

    pub fn is_deleted(&self) -> bool {
        self.state.borrow().deleted
    }

    /// `getPublicUrl()`: `null` for missing and deleted files.
    pub fn public_url(self: &Rc<Self>, fal: &Fal) -> Result<Option<String>, Error> {
        if self.is_missing(fal)? || self.is_deleted() {
            return Ok(None);
        }
        self.storage().public_url(fal, UrlResource::File(self))
    }

    /// `getForLocalProcessing()`.
    pub fn for_local_processing(
        self: &Rc<Self>,
        fal: &Fal,
        writable: bool,
    ) -> Result<String, Error> {
        self.assert_not_deleted(1329821486)?;
        self.storage()
            .file_for_local_processing(fal, &AnyFile::File(self.clone()), writable)
    }

    /// `getParentFolder()`.
    pub fn parent_folder(&self, fal: &Fal) -> Result<Folder, Error> {
        let storage = self.storage();
        let identifier = storage.folder_identifier_from_file_identifier(&self.identifier())?;
        storage.get_folder(fal, &identifier, false)
    }

    pub fn rename(
        self: &Rc<Self>,
        fal: &Fal,
        new_name: &str,
        conflict_mode: DuplicationBehavior,
    ) -> Result<AnyFile, Error> {
        self.assert_not_deleted(1329821482)?;
        self.storage()
            .rename_file(fal, &AnyFile::File(self.clone()), new_name, conflict_mode)
    }

    pub fn copy_to(
        self: &Rc<Self>,
        fal: &Fal,
        target: &Folder,
        name: Option<&str>,
        conflict_mode: DuplicationBehavior,
    ) -> Result<Rc<File>, Error> {
        self.assert_not_deleted(1329821483)?;
        target.storage().copy_file(
            fal,
            &AnyFile::File(self.clone()),
            target,
            name,
            conflict_mode,
        )
    }

    pub fn move_to(
        self: &Rc<Self>,
        fal: &Fal,
        target: &Folder,
        name: Option<&str>,
        conflict_mode: DuplicationBehavior,
    ) -> Result<AnyFile, Error> {
        self.assert_not_deleted(1329821484)?;
        target.storage().move_file(
            fal,
            &AnyFile::File(self.clone()),
            target,
            name,
            conflict_mode,
        )
    }

    /// `updateProperties()`.
    pub fn update_properties(&self, fal: &Fal, properties: &Array) -> Result<(), Error> {
        let mut properties = properties.clone();
        {
            let mut state = self.state.borrow_mut();
            if let Some(identifier) =
                get(&properties, "identifier").filter(|value| !value.is_null())
            {
                state.identifier = string(identifier);
            }
            if let Some(name) = get(&properties, "name").filter(|value| !value.is_null()) {
                state.name = string(name);
            }
            let current_uid = get(&state.properties, "uid")
                .cloned()
                .unwrap_or(Value::Null);
            if get(&properties, "uid").is_some_and(|value| !value.is_null())
                && !typo3_php::compare::equals(
                    &current_uid,
                    &Value::Int(0),
                    &mut typo3_php::Warnings(&mut Vec::new()),
                )
            {
                properties.remove(&key("uid"));
            }
            for (name, value) in properties.iter() {
                let current = state.properties.get(name);
                if current.is_none_or(|current| {
                    current.is_null() || !typo3_php::compare::identical(current, value)
                }) {
                    let name_string = values::key_string(name);
                    if !state.updated_properties.contains(&name_string) {
                        state.updated_properties.push(name_string);
                    }
                    state.properties.insert(name.clone(), value.clone());
                }
            }
        }
        if properties.contains_key(&key("mime_type"))
            && self
                .state
                .borrow()
                .updated_properties
                .iter()
                .any(|name| name == "mime_type")
        {
            {
                let mut state = self.state.borrow_mut();
                state.updated_properties.push("type".into());
                state.properties.remove(&key("type"));
            }
            self.file_type(fal)?;
        }
        if properties.contains_key(&key("storage"))
            && self
                .state
                .borrow()
                .updated_properties
                .iter()
                .any(|name| name == "storage")
        {
            let uid = values::int(get(&properties, "storage").unwrap_or(&Value::Null));
            if let Some(storage) = storage_repository::find_by_uid(fal, uid)? {
                self.state.borrow_mut().storage = storage;
            } else {
                return Err(Error::exception(
                    "TypeError",
                    0,
                    "File::$storage must be ResourceStorage, null given",
                ));
            }
        }
        Ok(())
    }

    /// `getUpdatedProperties()`.
    pub fn updated_properties(&self) -> Vec<String> {
        self.state.borrow().updated_properties.clone()
    }

    /// `checkActionPermission()`.
    pub fn check_action_permission(
        self: &Rc<Self>,
        fal: &Fal,
        action: &str,
    ) -> Result<bool, Error> {
        self.storage()
            .check_file_action_permission(fal, action, &AnyFile::File(self.clone()))
    }

    /// `calculateChecksum()`.
    pub fn calculate_checksum(&self, fal: &Fal) -> Result<String, Error> {
        Ok(crate::driver::local::md5_hex(
            format!(
                "{}|{}|{}",
                self.combined_identifier(),
                self.mime_type(fal)?,
                fal.configuration.encryption_key
            )
            .as_bytes(),
        ))
    }

    /// `process()`.
    pub fn process(
        self: &Rc<Self>,
        fal: &Fal,
        task_type: &str,
        configuration: &Array,
    ) -> Result<Rc<ProcessedFile>, Error> {
        self.storage()
            .process_file(fal, self, task_type, configuration)
    }

    /// `isMissing()`.
    pub fn is_missing(&self, fal: &Fal) -> Result<bool, Error> {
        Ok(self.property(fal, "missing")?.to_bool())
    }

    /// `setMissing()`.
    pub fn set_missing(&self, fal: &Fal, missing: bool) -> Result<(), Error> {
        self.update_properties(
            fal,
            &values::array([("missing", Value::Int(i64::from(missing)))]),
        )
    }

    /// `getMetaData()->get()`: loaded from the repository once per context.
    pub fn metadata(&self, fal: &Fal) -> Result<Array, Error> {
        let context = fal.context_identifier();
        let reload = {
            let state = self.state.borrow();
            !state.metadata.loaded
                || state
                    .metadata
                    .resolved_for_context
                    .as_ref()
                    .is_some_and(|resolved| *resolved != context)
        };
        if reload {
            let data = index::metadata_repository::find_by_file_uid(fal, self.uid())?;
            let mut state = self.state.borrow_mut();
            state.metadata.loaded = true;
            state.metadata.resolved_for_context = Some(context);
            state.metadata.data = data;
        }
        Ok(self.state.borrow().metadata.data.clone())
    }

    /// `getMetaData()->add()`.
    pub fn metadata_add(&self, metadata: Array) {
        let mut state = self.state.borrow_mut();
        state.metadata.loaded = true;
        let merged = typo3_php::array::array_merge(&[&state.metadata.data, &metadata]);
        state.metadata.data = merged;
    }

    /// `getMetaData()[$key] = $value`.
    pub fn metadata_set(&self, name: &str, value: Value) {
        let mut state = self.state.borrow_mut();
        state.metadata.loaded = true;
        state.metadata.data.insert(name, value);
    }

    /// `getMetaData()->save()`.
    pub fn metadata_save(&self, fal: &Fal) -> Result<(), Error> {
        let in_database = index::metadata_repository::find_by_file_uid(fal, self.uid())?;
        let data = self.state.borrow().metadata.data.clone();
        let saved = if in_database.is_empty() {
            index::metadata_repository::create_metadata_record(fal, self.uid(), &data)?
        } else {
            index::metadata_repository::update(fal, self.uid(), &data, Some(in_database))?
        };
        self.state.borrow_mut().metadata.data = saved;
        Ok(())
    }

    /// `getMetaData()->remove()`.
    pub fn metadata_remove(&self, fal: &Fal) -> Result<(), Error> {
        index::metadata_repository::remove_by_file_uid(fal, self.uid())?;
        self.state.borrow_mut().metadata.data = Array::new();
        Ok(())
    }

    /// `toArray()`.
    pub fn to_array(self: &Rc<Self>, fal: &Fal) -> Result<Array, Error> {
        let mut array = Array::new();
        array.insert("id", self.combined_identifier().as_str());
        array.insert("name", self.name().as_str());
        array.insert("extension", self.extension().as_str());
        array.insert("type", self.file_type_value(fal)?);
        array.insert("mimetype", self.mime_type(fal)?.as_str());
        array.insert("size", self.size(fal)?);
        array.insert(
            "url",
            self.public_url(fal)?.map_or(Value::Null, Value::from),
        );
        array.insert("indexed", true);
        array.insert("uid", self.uid());
        let permissions: Array = [
            ("read", self.check_action_permission(fal, "read")?),
            ("write", self.check_action_permission(fal, "write")?),
            ("delete", self.check_action_permission(fal, "delete")?),
        ]
        .into_iter()
        .collect();
        array.insert("permissions", permissions);
        array.insert("checksum", self.calculate_checksum(fal)?.as_str());
        for (name, value) in self.raw_properties().iter() {
            array.insert(name.clone(), value.clone());
        }
        for (name, value) in self
            .storage()
            .file_info(fal, &AnyFile::File(self.clone()))?
            .iter()
        {
            array.insert(name.clone(), value.clone());
        }
        Ok(array)
    }
}

/// `GeneralUtility::inList()`.
pub(crate) fn in_list(list: &str, item: &str) -> bool {
    !item.contains(',') && list.split(',').any(|entry| entry == item)
}

/// A file object as `FileInterface`: a file or a processed file.
#[derive(Debug, Clone)]
pub enum AnyFile {
    File(Rc<File>),
    Processed(Rc<ProcessedFile>),
}

impl AnyFile {
    pub fn into_file(self) -> Option<Rc<File>> {
        match self {
            AnyFile::File(file) => Some(file),
            AnyFile::Processed(_) => None,
        }
    }

    pub fn identifier(&self) -> String {
        match self {
            AnyFile::File(file) => file.identifier(),
            AnyFile::Processed(file) => file.identifier(),
        }
    }

    pub fn name(&self) -> String {
        match self {
            AnyFile::File(file) => file.name(),
            AnyFile::Processed(file) => file.name(),
        }
    }

    pub fn uid(&self) -> i64 {
        match self {
            AnyFile::File(file) => file.uid(),
            AnyFile::Processed(file) => file.uid(),
        }
    }

    pub fn storage(&self) -> Rc<ResourceStorage> {
        match self {
            AnyFile::File(file) => file.storage(),
            AnyFile::Processed(file) => file.storage(),
        }
    }

    pub fn extension(&self) -> String {
        pathinfo(&self.name())
            .extension
            .unwrap_or_default()
            .to_ascii_lowercase()
    }

    pub fn mime_type(&self, fal: &Fal) -> Result<String, Error> {
        match self {
            AnyFile::File(file) => file.mime_type(fal),
            AnyFile::Processed(file) => file.mime_type(fal),
        }
    }

    pub fn size(&self, fal: &Fal) -> Result<i64, Error> {
        match self {
            AnyFile::File(file) => file.size(fal),
            AnyFile::Processed(file) => file.size(fal),
        }
    }

    pub fn combined_identifier(&self) -> String {
        match self {
            AnyFile::File(file) => file.combined_identifier(),
            AnyFile::Processed(file) => file.combined_identifier(),
        }
    }

    pub fn parent_folder(&self, fal: &Fal) -> Result<Folder, Error> {
        match self {
            AnyFile::File(file) => file.parent_folder(fal),
            AnyFile::Processed(file) => file.parent_folder(fal),
        }
    }

    pub fn set_deleted(&self) {
        match self {
            AnyFile::File(file) => file.set_deleted(),
            AnyFile::Processed(file) => file.set_deleted(),
        }
    }

    pub fn update_properties(&self, fal: &Fal, properties: &Array) -> Result<(), Error> {
        match self {
            AnyFile::File(file) => file.update_properties(fal, properties),
            AnyFile::Processed(file) => file.update_properties(fal, properties),
        }
    }

    pub fn for_local_processing(&self, fal: &Fal, writable: bool) -> Result<String, Error> {
        match self {
            AnyFile::File(file) => file.for_local_processing(fal, writable),
            AnyFile::Processed(file) => file.for_local_processing(fal, writable),
        }
    }

    pub fn public_url(&self, fal: &Fal) -> Result<Option<String>, Error> {
        match self {
            AnyFile::File(file) => file.public_url(fal),
            AnyFile::Processed(file) => file.public_url(fal),
        }
    }

    pub fn ptr_eq(&self, other: &AnyFile) -> bool {
        match (self, other) {
            (AnyFile::File(a), AnyFile::File(b)) => Rc::ptr_eq(a, b),
            (AnyFile::Processed(a), AnyFile::Processed(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}
