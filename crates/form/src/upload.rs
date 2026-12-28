//! `UploadedFileReferenceConverter`, `PseudoFileReference` and
//! `Mvc\Property\PropertyMappingConfiguration`: files visitors upload.
//!
//! A file is stored in a folder whose name comes from the session of the form, and the form
//! refers to it by its uid with a signature.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use typo3_authentication::security::{HashAlgo, HashService};
use typo3_extbase::error::Message;
use typo3_extbase::persistence::{OBJECT_STORAGE, ObjectStorage};
use typo3_extbase::property::file_upload::uploaded_file;
use typo3_extbase::property::{Converted, PropertyMappingConfiguration, TypeConverter};
use typo3_extbase::validation::ConfiguredValidator;
use typo3_extbase::{Error, Extbase, Result, is_php_error};
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_fluid_typo3::resource::{self, FalProvider, Resource, fluid_error};
use typo3_php::array::ArrayPath;
use typo3_php::standard::{basename, dirname, pathinfo};
use typo3_php::{Array, Object, Value};
use typo3_resource::mime::{ExceptionItem, ExceptionResource, add_exception_item};
use typo3_resource::{
    AnyFile, DuplicationBehavior, Fal, File, FileReference, Folder, UploadedFile, class, factory,
    storage_repository,
};

use crate::array::isset;
use crate::model::{FILE_UPLOAD, Renderable, type_error};
use crate::runtime::FormRuntime;
use crate::signature::{Scope, hash_service, verify};
use crate::translation_frontend::translate;
use crate::validation::MIME_TYPE;

const CONVERTER: &str =
    crate::class!("Mvc\\Property\\TypeConverter\\UploadedFileReferenceConverter");
pub(crate) const PSEUDO_FILE_REFERENCE: &str =
    crate::class!("Mvc\\Property\\TypeConverter\\PseudoFileReference");
const DEFAULT_FOLDER: &str = "1:/user_upload/";

fn fal_error(error: typo3_resource::Error) -> Error {
    fluid_error(error).into()
}

/// `PseudoFileReference`: a file of the form that has no record of its own.
pub struct PseudoFileReference {
    /// `None` when the file is gone.
    reference: Option<Rc<FileReference>>,
    uid_local: i64,
    is_missing: bool,
    files: Rc<dyn FalProvider>,
}

impl PseudoFileReference {
    fn new(file: &Rc<File>, files: Rc<dyn FalProvider>) -> Result<Rc<Self>> {
        let data = [("uid_local", Value::Int(file.uid())), ("uid", 0.into())];
        let reference = FileReference::new(&files.fal(), data.into_iter().collect());
        Ok(Rc::new(Self {
            reference: Some(Rc::new(reference.map_err(fal_error)?)),
            uid_local: file.uid(),
            is_missing: false,
            files,
        }))
    }

    /// `__wakeup()`.
    pub(crate) fn from_state(properties: &Array, extbase: &Extbase) -> Result<Value> {
        let Some(Value::Int(uid)) = properties.at(&[&private("_uidLocal")]) else {
            return Err(Error::unsupported(
                "the state of a form with a stored file reference",
            ));
        };
        let files = extbase.services().files()?;
        let file = {
            let fal = files.fal();
            match factory::get_file_object(&fal, *uid, None) {
                Ok(file) => Some((file.exists(&fal).map_err(fal_error)?, file)),
                Err(error) if is_gone(&error) => None,
                Err(error) => return Err(fal_error(error)),
            }
        };
        let reference = match file {
            Some((true, file)) => Self::new(&file, files)?,
            _ => Rc::new(Self {
                reference: None,
                uid_local: *uid,
                is_missing: true,
                files,
            }),
        };
        Ok(Value::Object(reference))
    }

    fn of(value: &Value) -> Option<&Self> {
        match value {
            Value::Object(object) => object.as_any()?.downcast_ref::<Self>(),
            _ => None,
        }
    }

    pub fn file(&self) -> Option<Rc<File>> {
        let reference = self.reference.as_ref();
        reference.map(|reference| reference.original_file())
    }

    /// What identifies the file in a form: "file:" and its uid.
    pub(crate) fn pointer(&self) -> String {
        format!("file:{}", self.uid_local)
    }

    /// Size, MIME type and extension.
    pub(crate) fn value(&self) -> Result<Option<(i64, String, String)>> {
        let Some(file) = self.file() else {
            return Ok(None);
        };
        let fal = self.files.fal();
        let size = file.size(&fal).map_err(fal_error)?;
        let mime_type = file.mime_type(&fal).map_err(fal_error)?;
        Ok(Some((size, mime_type, file.extension())))
    }

    pub(crate) fn uid_local(&self) -> i64 {
        self.uid_local
    }
}

/// The name of a private property in PHP's `serialize()`.
fn private(name: &str) -> String {
    format!("\0{PSEUDO_FILE_REFERENCE}\0{name}")
}

impl Object for PseudoFileReference {
    fn class_name(&self) -> &str {
        PSEUDO_FILE_REFERENCE
    }

    fn instance_of(&self, name: &str) -> bool {
        [
            PSEUDO_FILE_REFERENCE,
            typo3_extbase::domain::FILE_REFERENCE,
            "TYPO3\\CMS\\Extbase\\DomainObject\\AbstractEntity",
            "TYPO3\\CMS\\Extbase\\DomainObject\\AbstractDomainObject",
            "TYPO3\\CMS\\Extbase\\DomainObject\\DomainObjectInterface",
        ]
        .iter()
        .any(|known| known.eq_ignore_ascii_case(name.trim_start_matches('\\')))
    }

    /// `__sleep()`.
    fn serialized_properties(&self) -> Option<Array> {
        let properties = [(private("_uidLocal"), Value::Int(self.uid_local))];
        Some(
            properties
                .iter()
                .map(|(name, value)| (name.as_str(), value.clone()))
                .collect(),
        )
    }

    fn has_method(&self, name: &str) -> bool {
        [
            "getOriginalResource",
            "getUid",
            "getPid",
            "isResourceMissing",
        ]
        .iter()
        .any(|method| method.eq_ignore_ascii_case(name))
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        Ok(match name.to_ascii_lowercase().as_str() {
            "getoriginalresource" => match &self.reference {
                Some(reference) => {
                    resource::value(Resource::Reference(reference.clone()), self.files.clone())
                }
                None => Value::Null,
            },
            "isresourcemissing" => self.is_missing.into(),
            _ => Value::Null,
        })
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

/// The files of a value: one, or those of an object storage.
pub(crate) fn files_of(value: &Value) -> Result<Vec<Value>> {
    if let Some(storage) = ObjectStorage::from_value(value) {
        return storage.to_vec();
    }
    Ok(match PseudoFileReference::of(value) {
        Some(_) => vec![value.clone()],
        None => Vec::new(),
    })
}

pub(crate) fn reference(value: &Value) -> Option<&PseudoFileReference> {
    PseudoFileReference::of(value)
}

/// `removeMissingFiles()` of a state: the paths of the values that lost a file.
pub(crate) fn remove_missing_files(values: &mut Array, parent: &str) -> Result<Vec<String>> {
    let mut paths = Vec::new();
    for (key, value) in values.clone().iter() {
        let path = format!("{parent}{}", crate::array::key_string(key));
        let is_missing = |value: &Value| reference(value).is_some_and(|file| file.is_missing);
        if is_missing(value) {
            values.insert(key.clone(), Value::Null);
            paths.push(path);
        } else if let Some(storage) = ObjectStorage::from_value(value) {
            let files = storage.to_vec()?;
            let existing: Vec<&Value> = files.iter().filter(|file| !is_missing(file)).collect();
            if existing.len() != files.len() {
                values.insert(key.clone(), storage_of(existing)?);
                paths.push(path);
            }
        } else if let Value::Array(nested) = value {
            let mut nested = nested.clone();
            paths.extend(remove_missing_files(&mut nested, &format!("{path}."))?);
            values.insert(key.clone(), nested);
        }
    }
    Ok(paths)
}

fn storage_of<'v>(values: impl IntoIterator<Item = &'v Value>) -> Result<Value> {
    let storage = ObjectStorage::new();
    for value in values {
        storage.attach(value, Value::Null)?;
    }
    Ok(storage.to_value())
}

/// `ObjectStorage` with the properties PHP writes. The keys are ids of PHP's objects, which mean
/// nothing when the state is read again.
struct SerializedStorage(Vec<Value>);

impl Object for SerializedStorage {
    fn class_name(&self) -> &str {
        OBJECT_STORAGE
    }

    fn serialized_properties(&self) -> Option<Array> {
        let entries = (1..).zip(&self.0);
        let mut storage = Array::new();
        let mut positions = Array::new();
        for (id, object) in entries {
            let entry = [("obj", object.clone()), ("inf", Value::Null)];
            storage.insert(id, entry.into_iter().collect::<Array>());
            positions.insert(id, id);
        }
        let count = self.0.len() as i64;
        let warning = "You should never see this warning. If you do, you probably used PHP array functions like current() on the TYPO3\\CMS\\Extbase\\Persistence\\ObjectStorage. To retrieve the first result, you can use the rewind() and current() methods.";
        let warning_name = format!("\0{OBJECT_STORAGE}\0warning");
        let properties: [(&str, Value); 6] = [
            (&warning_name, warning.into()),
            ("\0*\0storage", storage.into()),
            ("\0*\0isModified", (count > 0).into()),
            ("\0*\0addedObjectsPositions", positions.into()),
            ("\0*\0removedObjectsPositions", Array::new().into()),
            ("\0*\0positionCounter", count.into()),
        ];
        Some(properties.into_iter().collect())
    }
}

/// The values of a state with object storages as `serialize()` takes them.
pub(crate) fn serializable(values: &Array) -> Result<Array> {
    let mut result = values.clone();
    for (key, value) in values.iter() {
        if let Some(storage) = ObjectStorage::from_value(value) {
            let files = SerializedStorage(storage.to_vec()?);
            result.insert(key.clone(), Value::object(files));
        } else if let Value::Array(nested) = value {
            result.insert(key.clone(), serializable(nested)?);
        }
    }
    Ok(result)
}

/// The object storage of its serialized properties.
pub(crate) fn storage_from_state(properties: &Array) -> Result<Value> {
    let entries = properties.array_at(&["\0*\0storage"]);
    let objects = entries.into_iter().flat_map(Array::values);
    storage_of(objects.filter_map(|entry| match entry {
        Value::Array(entry) => entry.at(&["obj"]),
        _ => None,
    }))
}

/// `PseudoFile`: an upload before it is stored, for the validators.
pub(crate) struct PseudoFile {
    pub name: String,
    pub size: i64,
    pub mime_type: Option<String>,
}

impl PseudoFile {
    pub(crate) fn of(value: &Value) -> Option<&Self> {
        match value {
            Value::Object(object) => object.as_any()?.downcast_ref::<Self>(),
            _ => None,
        }
    }
}

impl Object for PseudoFile {
    fn class_name(&self) -> &str {
        crate::class!("Mvc\\Property\\TypeConverter\\PseudoFile")
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

/// `UploadedFileReferenceConverter` with its options for one element.
#[derive(Default)]
pub(crate) struct UploadedFileReferenceConverter {
    folder: RefCell<Option<String>>,
    seed: RefCell<String>,
    allows_removal: Cell<bool>,
    /// They see a file before it is stored.
    validators: RefCell<Vec<ConfiguredValidator>>,
}

/// What a file comes from.
enum Source<'a> {
    Upload(&'a UploadedFile),
    /// What the form gave the browser for a file it has already.
    Submitted(&'a Array),
}

impl TypeConverter for UploadedFileReferenceConverter {
    fn source_types(&self) -> &[&str] {
        &["array"]
    }

    fn target_type(&self) -> &str {
        typo3_extbase::domain::FILE_REFERENCE
    }

    fn priority(&self) -> i64 {
        10
    }

    fn convert_from(
        &self,
        source: &Value,
        target_type: &str,
        _: &Array,
        _: &PropertyMappingConfiguration,
        extbase: &Extbase,
    ) -> Result<Converted> {
        if let Some(file) = uploaded_file(source) {
            return self.convert_one(Source::Upload(file), extbase);
        }
        let Value::Array(source) = source else {
            return Ok(Converted::Value(Value::Null));
        };
        if source.is_empty() {
            return Ok(Converted::Value(Value::Null));
        }
        let mut deletions = Deletions::default();
        if self.allows_removal.get() {
            deletions = Deletions::new(source, extbase)?;
            for uid in &deletions.files {
                delete_file(*uid, extbase)?;
            }
        }
        let mut source = source.clone();
        source.remove(&"__deleteFile".into());
        if is_multiple(&source, target_type)? {
            self.convert_all(&source, &deletions, extbase)
        } else {
            self.convert_single(source, !deletions.files.is_empty(), extbase)
        }
    }
}

/// `isMultiUploadTarget()`.
fn is_multiple(source: &Array, target_type: &str) -> Result<bool> {
    if target_type.trim_start_matches('\\') == OBJECT_STORAGE {
        return Ok(true);
    }
    match isset(source, "__submittedFiles") {
        Some(Value::Array(files)) => Ok(files.len() > 1),
        Some(value) => Err(type_error("count()", 1, "value", "Countable|array", value)),
        None => {
            Ok(!source.contains_key(&"error".into()) && isset(source, "submittedFile").is_none())
        }
    }
}

/// `extractFileDeletionData()`: the files whose signed checkboxes were sent.
#[derive(Default)]
struct Deletions {
    indices: Vec<i64>,
    files: Vec<i64>,
}

impl Deletions {
    fn new(source: &Array, extbase: &Extbase) -> Result<Self> {
        let mut deletions = Self::default();
        let signed = source.array_at(&["__deleteFile"]);
        for signed in signed.into_iter().flat_map(Array::values) {
            let Some(text) = verified(signed, Scope::DeleteFile, extbase)? else {
                continue;
            };
            let Some(Value::Array(data)) = typo3_datahandler::php::json_decode(&text) else {
                continue;
            };
            if let Some(index) = isset(&data, "fileIndex") {
                deletions.indices.push(to_int(index));
            }
            if let Some(uid) = isset(&data, "fileUid") {
                deletions.files.push(to_int(uid));
            }
        }
        Ok(deletions)
    }
}

fn signed_text(signed: &Value) -> Result<String> {
    let method = "TYPO3\\CMS\\Core\\Crypto\\HashService::validateAndStripHmac()";
    match signed {
        Value::String(signed) => Ok(String::from_utf8_lossy(signed).into_owned()),
        signed => Err(type_error(method, 1, "string", "string", signed)),
    }
}

/// The text of a signed value, `None` with a wrong signature.
fn verified(signed: &Value, scope: Scope, extbase: &Extbase) -> Result<Option<String>> {
    match verify(extbase, &signed_text(signed)?, scope) {
        Ok(text) => Ok(Some(text.to_owned())),
        Err(Error::Exception(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether `catch (\Exception)` takes an error.
fn is_exception(error: &Error) -> bool {
    matches!(error, Error::Exception(exception) if !is_php_error(&exception.class))
}

fn is_gone(error: &typo3_resource::Error) -> bool {
    [
        class::RESOURCE_DOES_NOT_EXIST,
        class::FILE_DOES_NOT_EXIST,
        class::FOLDER_DOES_NOT_EXIST,
        class::INVALID_ARGUMENT,
    ]
    .contains(&error.class().unwrap_or_default())
}

/// `deleteUploadedFiles()`: a file that cannot be deleted stays.
fn delete_file(uid: i64, extbase: &Extbase) -> Result<()> {
    let files = extbase.services().files()?;
    let fal = files.fal();
    let delete = || -> std::result::Result<(), typo3_resource::Error> {
        let file = factory::get_file_object(&fal, uid, None)?;
        let folder = file.parent_folder(&fal)?;
        file.delete(&fal)?;
        if folder.name().starts_with("form_") {
            delete_if_empty(&fal, &folder)?;
        }
        Ok(())
    };
    match delete().map_err(fal_error) {
        Err(error) if !is_exception(&error) => Err(error),
        _ => Ok(()),
    }
}

fn delete_if_empty(fal: &Fal, folder: &Folder) -> std::result::Result<(), typo3_resource::Error> {
    let folders = folder
        .storage()
        .count_folders_in_folder(fal, folder, true, false)?;
    if folder.file_count(fal, false)? == 0 && folders == 0 {
        folder.delete(fal, true)?;
    }
    Ok(())
}

/// An error with the message of a label of the form framework.
fn failure(extbase: &Extbase, label: &str, code: i64) -> Result<Converted> {
    let label = format!("EXT:form/Resources/Private/Language/locallang.xlf:{label}");
    let message = translate(extbase, &label, None, None)?.unwrap_or_default();
    Ok(Converted::Error(Rc::new(Message::error(message, code))))
}

impl UploadedFileReferenceConverter {
    /// `handleSingleUploadSource()`.
    fn convert_single(
        &self,
        mut source: Array,
        is_deleted: bool,
        extbase: &Extbase,
    ) -> Result<Converted> {
        let submitted = source.array_at(&["__submittedFiles"]);
        let submitted = submitted.and_then(|files| files.values().next().cloned());
        source.remove(&"__submittedFiles".into());
        let path = ["submittedFile", "resourcePointer"];
        let pointer = match &submitted {
            Some(Value::Array(file)) => file.at(&path).filter(|pointer| !pointer.is_null()),
            _ => None,
        };
        if let Some(pointer) = pointer {
            source.set_at(&path, pointer.clone());
        }
        if is_deleted {
            source.remove(&"submittedFile".into());
        }
        self.convert_one(Source::Submitted(&source), extbase)
    }

    /// `handleMultiUploadSource()`: the files the form has, then the new ones.
    fn convert_all(
        &self,
        source: &Array,
        deletions: &Deletions,
        extbase: &Extbase,
    ) -> Result<Converted> {
        let submitted = source.array_at(&["__submittedFiles"]);
        let submitted = submitted.into_iter().flat_map(Array::values);
        let submitted = (0..)
            .zip(submitted)
            .filter(|(index, _)| !deletions.indices.contains(index))
            .map(|(_, file)| file);
        let new = source
            .iter()
            .filter(|(key, _)| **key != "__submittedFiles".into())
            .map(|(_, file)| file);
        let mut files = Vec::new();
        for file in submitted.chain(new) {
            let source = match (uploaded_file(file), file) {
                (Some(file), _) => Source::Upload(file),
                (None, Value::Array(file)) => Source::Submitted(file),
                _ => continue,
            };
            match self.convert_one(source, extbase)? {
                Converted::Value(Value::Null) => {}
                Converted::Value(file) => files.push(file),
                error => return Ok(error),
            }
        }
        Ok(Converted::Value(storage_of(&files)?))
    }

    /// `convertSingleUpload()`.
    fn convert_one(&self, source: Source, extbase: &Extbase) -> Result<Converted> {
        let upload = match source {
            Source::Upload(upload) => upload,
            Source::Submitted(file) => {
                // Only PHP itself has the error of an upload as number; a submitted one is a text.
                if let Some(error) = isset(file, "error") {
                    let method = format!("{CONVERTER}::getUploadErrorMessage()");
                    return Err(type_error(&method, 1, "errorCode", "int", error));
                }
                let pointer = file.at(&["submittedFile", "resourcePointer"]);
                let pointer = pointer.filter(|pointer| !pointer.is_null());
                let file = pointer.map(|pointer| submitted_file(pointer, extbase));
                let file = file.transpose()?.flatten();
                return Ok(Converted::Value(file.unwrap_or(Value::Null)));
            }
        };
        match upload.error {
            0 => {}
            4 => return Ok(Converted::Value(Value::Null)),
            1 | 2 => return failure(extbase, "upload.error.150530345", 1471715915),
            3 => return failure(extbase, "upload.error.150530346", 1471715915),
            _ => return failure(extbase, "upload.error.150530348", 1471715915),
        }
        match self.import(upload, extbase) {
            Err(error) if is_exception(&error) => {
                failure(extbase, "upload.error.150530348", 1793200460)
            }
            result => result,
        }
    }

    /// `importUploadedResource()`.
    fn import(&self, upload: &UploadedFile, extbase: &Extbase) -> Result<Converted> {
        let files = extbase.services().files()?;
        let fal = files.fal();
        if !typo3_resource::file_name_validator(&fal).is_valid(&upload.client_filename) {
            let message = "Uploading files with PHP file extensions is not allowed!";
            return Ok(Converted::Error(Rc::new(Message {
                arguments: [Value::Null].into_iter().collect(),
                ..Message::error(message, 1471710357)
            })));
        }
        let path = &upload.temporary_path;
        let mime_type = typo3_resource::mime::file_info_mime_type(&fal, path, "");
        let size = std::fs::metadata(fal.environment.real_path(path)).map_or(0, |file| file.len());
        let pseudo_file = Value::object(PseudoFile {
            name: basename(&upload.client_filename).to_owned(),
            size: size as i64,
            mime_type: mime_type.map_err(fal_error)?,
        });
        for validator in self.validators.borrow().iter() {
            let result = validator.validate(&pseudo_file, extbase)?;
            if let Some(error) = result.errors().first() {
                return Ok(Converted::Error(error.clone()));
            }
        }
        let name = upload_folder_name(&hash_service(extbase)?, &self.seed.borrow());
        let folder = self.folder.borrow().clone();
        let folder = folder.as_deref().unwrap_or(DEFAULT_FOLDER);
        let file = store(&fal, folder, &name, upload).map_err(fal_error)?;
        fal.stream_public_url(&file.identifier());
        drop(fal);
        let reference = PseudoFileReference::new(&file, files)?;
        Ok(Converted::Value(Value::Object(reference)))
    }
}

/// The file of a signed pointer, `None` if it is not there.
fn submitted_file(pointer: &Value, extbase: &Extbase) -> Result<Option<Value>> {
    // A wrong signature ends the request, other than with the checkboxes for a removal.
    let pointer = signed_text(pointer)?;
    let pointer = verify(extbase, &pointer, Scope::ResourcePointer)?.to_owned();
    let Some(uid) = pointer.strip_prefix("file:") else {
        return Err(Error::unsupported(
            "a form with a stored file reference as value",
        ));
    };
    let files = extbase.services().files()?;
    let file = {
        let fal = files.fal();
        let file = match factory::get_file_object(&fal, to_int(&uid.into()), None) {
            Err(error) if is_gone(&error) => return Ok(None),
            file => file.map_err(fal_error)?,
        };
        if !file.exists(&fal).map_err(fal_error)? {
            return Ok(None);
        }
        fal.stream_public_url(&file.identifier());
        file
    };
    let reference = PseudoFileReference::new(&file, files)?;
    Ok(Some(Value::Object(reference)))
}

/// The folder of a visitor: nobody can derive it from the public parts of the form.
pub fn upload_folder_name(service: &HashService, session: &str) -> String {
    let hash = service.hmac(session, CONVERTER, HashAlgo::Sha1);
    format!("form_{hash}")
}

fn target_folder(
    fal: &Fal,
    parent: &Folder,
    name: &str,
) -> std::result::Result<Folder, typo3_resource::Error> {
    if parent.has_folder(fal, name)? {
        parent.subfolder(fal, name)
    } else {
        parent.create_folder(fal, name)
    }
}

/// `provideUploadFolder()`: a missing folder is created with an empty index.html.
fn upload_folder(
    fal: &Fal,
    identifier: &str,
) -> std::result::Result<Folder, typo3_resource::Error> {
    match factory::get_folder_object_from_combined_identifier(fal, identifier) {
        Err(error) if error.class() == Some(class::FOLDER_DOES_NOT_EXIST) => {}
        result => return result,
    }
    let (storage, path) = identifier.split_once(':').unwrap_or((identifier, ""));
    let uid = to_int(&storage.into());
    let storage = storage_repository::get_storage_object(fal, uid, Array::new(), None)?;
    let root = storage.root_level_folder(true);
    // The original hands all names of the path over but takes the first one only.
    let name = path.split('/').map(str::trim).find(|name| !name.is_empty());
    let folder = target_folder(fal, &root, name.unwrap_or_default())?;
    if !folder.has_file(fal, "index.html")? {
        folder.create_file(fal, "index.html")?;
    }
    Ok(folder)
}

fn store(
    fal: &Fal,
    folder: &str,
    name: &str,
    upload: &UploadedFile,
) -> std::result::Result<Rc<File>, typo3_resource::Error> {
    let folder = target_folder(fal, &upload_folder(fal, folder)?, name)?;
    let storage = folder.storage();
    // As `$_FILES` entry, whose name is normalized.
    let upload = UploadedFile {
        is_array: true,
        ..upload.clone()
    };
    // The validators have seen the file already.
    let item = ExceptionItem {
        storage: storage.clone(),
        resource: ExceptionResource::Path(upload.temporary_path.clone()),
        target_file_name: storage.uploaded_target_file_name(fal, &upload, None)?,
    };
    add_exception_item(fal, item);
    let file = storage.add_uploaded_file(
        fal,
        &upload,
        Some(&folder),
        None,
        DuplicationBehavior::Rename,
    )?;
    match file {
        AnyFile::File(file) => Ok(file),
        AnyFile::Processed(_) => Err(typo3_resource::Error::Unsupported(
            "an upload that is a processed file".into(),
        )),
    }
}

fn is_accessible_folder(fal: &Fal, identifier: &str) -> Result<bool> {
    if identifier.is_empty() || identifier.starts_with("EXT:") {
        return Ok(false);
    }
    match factory::get_folder_object_from_combined_identifier(fal, identifier) {
        Ok(_) => Ok(true),
        Err(error)
            if [
                class::INVALID_ARGUMENT,
                class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS,
                class::FOLDER_DOES_NOT_EXIST,
            ]
            .contains(&error.class().unwrap_or_default()) =>
        {
            Ok(false)
        }
        Err(error) => Err(fal_error(error)),
    }
}

/// `resolveUploadFolder()`: that of the element, else the one of the form definition.
fn folder_of(element: &Renderable, extbase: &Extbase) -> Result<Option<String>> {
    let form = element.root_form()?;
    let options = form.rendering_options();
    if isset(&options, "previewMode").is_some_and(Value::to_bool) {
        return Ok(None);
    }
    let files = extbase.services().files()?;
    let fal = files.fal();
    let folder = isset(&element.properties(), "saveToFileMount").map(value_to_string);
    let folder = folder.transpose()?.unwrap_or_default();
    let of_form = dirname(form.persistence_identifier());
    for folder in [folder, of_form.to_owned()] {
        if is_accessible_folder(&fal, &folder)? {
            return Ok(Some(folder));
        }
    }
    Ok(None)
}

/// `initializeFormElement()` of `FileUpload`.
pub(crate) fn initialize_element(element: &Renderable) -> Result<()> {
    element.set_data_type(typo3_extbase::domain::FILE_REFERENCE)?;
    let rule = element.processing_rule()?;
    let converter = Rc::new(UploadedFileReferenceConverter::default());
    rule.configuration
        .borrow_mut()
        .set_type_converter(converter.clone());
    *rule.uploads.borrow_mut() = Some(converter);
    Ok(())
}

/// `afterFormStateInitialized()`: what the elements for uploads need of the submission.
pub(crate) fn configure_elements(runtime: &FormRuntime) -> Result<()> {
    if !runtime.can_process_form_submission()? {
        return Ok(());
    }
    let Some(session) = runtime.session() else {
        return Ok(());
    };
    let extbase = runtime.extbase();
    let elements = runtime.form().root().renderables_recursively();
    for element in elements.iter().filter(|element| is_upload(element)) {
        let rule = element.processing_rule()?;
        let properties = element.properties();
        let flag = |name: &str| isset(&properties, name).is_some_and(Value::to_bool);
        if flag("multiple") {
            element.set_data_type(OBJECT_STORAGE)?;
        }
        require_mime_types(element, extbase)?;
        let converter = rule.uploads.borrow().clone();
        let Some(converter) = converter else {
            continue;
        };
        *converter.validators.borrow_mut() = rule.validators.borrow().clone();
        *converter.folder.borrow_mut() = folder_of(element, extbase)?;
        converter.seed.borrow_mut().clone_from(&session.identifier);
        converter.allows_removal.set(flag("allowRemoval"));
    }
    Ok(())
}

pub(crate) fn is_upload(element: &Renderable) -> bool {
    element.class().class_name() == FILE_UPLOAD
}

/// `registerMimeTypeValidator()`: without a list no file is accepted.
fn require_mime_types(element: &Renderable, extbase: &Extbase) -> Result<()> {
    let properties = element.properties();
    let allowed: Array = match properties.array_at(&["allowedMimeTypes"]) {
        Some(types) => types
            .iter()
            .filter(|(_, r#type)| r#type.to_bool())
            .map(|(key, r#type)| (key.clone(), r#type.clone()))
            .collect(),
        None => Array::new(),
    };
    let variables = extbase.services().configuration_variables();
    let feature = "security.form.allowUnrestrictedFileUploadMimeTypes";
    let is_unrestricted = variables.at(&["SYS", "features", feature]);
    if allowed.is_empty() && is_unrestricted.is_some_and(Value::to_bool) {
        return Ok(());
    }
    let rule = element.processing_rule()?;
    if rule.has_validator(MIME_TYPE) {
        return Ok(());
    }
    let options = [("allowedMimeTypes", allowed)].into_iter().collect();
    let resolver = extbase.validator_resolver();
    rule.add_validator(resolver.create_validator(MIME_TYPE, &options)?);
    Ok(())
}

/// The files of all elements for uploads, for a mail.
pub(crate) fn attachments(runtime: &FormRuntime) -> Result<Vec<typo3_mail::Attachment>> {
    let mut attachments = Vec::new();
    for element in runtime.form().root().renderables_recursively() {
        if !is_upload(&element) {
            continue;
        }
        for value in files_of(&runtime.value(element.identifier())?)? {
            if let Some(reference) = reference(&value)
                && let Some(file) = reference.file()
            {
                let fal = reference.files.fal();
                attachments.push(typo3_mail::Attachment {
                    body: file.contents(&fal).map_err(fal_error)?,
                    name: file.name(),
                    content_type: file.mime_type(&fal).map_err(fal_error)?,
                });
            }
        }
    }
    Ok(attachments)
}

/// The files of a value as a column has them: their uids or identifiers.
pub(crate) fn database_value(configuration: &Array, value: &Value) -> Result<Value> {
    let has_identifiers = isset(configuration, "saveFileIdentifierInsteadOfUid");
    let has_identifiers = has_identifiers.is_some_and(Value::to_bool);
    let files = files_of(value)?;
    let files = files.iter().filter_map(reference);
    let mut values = files.map(|reference| match reference.file() {
        Some(file) if has_identifiers => file.combined_identifier().into(),
        _ => Value::Int(reference.uid_local),
    });
    if ObjectStorage::from_value(value).is_none() {
        return values.next().ok_or_else(|| {
            Error::unsupported(format!(
                "a value of the type {} for a column",
                crate::validation::gettype(value)
            ))
        });
    }
    let texts = values.map(|value| value_to_string(&value));
    let texts = texts.collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(texts.join(",").into())
}

/// `DeleteUploadsFinisher`: deletes the files of the form and the folders that are empty then.
pub(crate) fn delete_uploads(runtime: &FormRuntime) -> Result<()> {
    let files = runtime.extbase().services().files()?;
    let fal = files.fal();
    let mut folders: Vec<Folder> = Vec::new();
    for element in runtime.form().root().renderables_recursively() {
        if !is_upload(&element) {
            continue;
        }
        for value in files_of(&runtime.value(element.identifier())?)? {
            let Some(file) = reference(&value).and_then(PseudoFileReference::file) else {
                continue;
            };
            let folder = file.parent_folder(&fal).map_err(fal_error)?;
            let identifier = folder.combined_identifier();
            if !folders
                .iter()
                .any(|known| known.combined_identifier() == identifier)
            {
                folders.push(folder);
            }
            let storage = file.storage();
            storage
                .delete_file(&fal, &AnyFile::File(file))
                .map_err(fal_error)?;
        }
    }
    for folder in folders {
        delete_if_empty(&fal, &folder).map_err(fal_error)?;
    }
    Ok(())
}

pub(crate) fn extension_of(name: &str) -> String {
    pathinfo(name).extension.unwrap_or_default()
}
