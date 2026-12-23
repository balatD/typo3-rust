//! File uploads of `#[FileUpload]` properties: `FileUploadConfiguration`,
//! `FileHandlingServiceConfiguration` and `Service\FileHandlingService`. Such a property is never
//! mapped, only these checks lead to a file reference in it.

use std::rc::Rc;

use typo3_authentication::php::random_bytes;
use typo3_authentication::security::HashAlgo;
use typo3_fluid_typo3::resource::{self, FalProvider, Resource};
use typo3_php::standard::pathinfo;
use typo3_php::{Array, Key, Object, Value};
use typo3_resource::mime::{ExceptionItem, ExceptionResource, add_exception_item};
use typo3_resource::{
    AnyFile, DuplicationBehavior, Fal, FileReference, Folder, UploadedFile, class, factory,
    storage_repository, values,
};

use super::PropertyMappingConfiguration;
use super::converter::class_name;
use super::trusted_properties::validate_and_strip_hmac;
use crate::domain::FILE_REFERENCE;
use crate::domain_object::DomainObject;
use crate::error::{ErrorResult, Message};
use crate::mvc::Request;
use crate::persistence::{OBJECT_STORAGE, ObjectStorage};
use crate::reflection::{FileUpload, ObjectAccess, Property};
use crate::validation::ConfiguredValidator;
use crate::{Error, Extbase, Result, translation};

pub const UPLOADED_FILE: &str = "TYPO3\\CMS\\Core\\Http\\UploadedFile";
/// `FileHandlingService::DELETE_IDENTIFIER`.
pub(crate) const DELETE_IDENTIFIER: &str = "@delete";

struct UploadedFileObject(UploadedFile);

impl Object for UploadedFileObject {
    fn class_name(&self) -> &str {
        UPLOADED_FILE
    }

    fn has_method(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        self.get(name).ok_or_else(|| {
            typo3_php::Error::new(
                typo3_fluid_typo3::UNSUPPORTED,
                format!("{UPLOADED_FILE}::{name}()"),
            )
        })
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(UPLOADED_FILE)
            || class.eq_ignore_ascii_case("Psr\\Http\\Message\\UploadedFileInterface")
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

impl UploadedFileObject {
    fn get(&self, method: &str) -> Option<Value> {
        let file = &self.0;
        Some(match method.to_ascii_lowercase().as_str() {
            "getclientfilename" => file.client_filename.as_str().into(),
            "getclientmediatype" => file.client_media_type.as_str().into(),
            "getsize" => file.size.into(),
            "geterror" => file.error.into(),
            "gettemporaryfilename" => file.temporary_path.as_str().into(),
            _ => return None,
        })
    }
}

/// An uploaded file as PHP value.
pub fn uploaded_file_value(file: UploadedFile) -> Value {
    Value::object(UploadedFileObject(file))
}

/// `ServerRequestFactory::normalizeUploadedFiles()`: the files as nested array by the names of
/// their form fields, e.g. "tx_blog_list[blog][image]" or "files[]".
pub fn uploaded_files<'a>(files: impl IntoIterator<Item = &'a (String, UploadedFile)>) -> Array {
    fn insert(target: &mut Array, path: &[&str], file: Value) {
        let [name, rest @ ..] = path else { return };
        let name = name.trim_end_matches(']');
        let key = (!name.is_empty()).then(|| Key::from(name));
        if rest.is_empty() {
            match key {
                Some(key) => target.insert(key, file),
                None => target.push(file),
            };
            return;
        }
        let mut nested = match key.as_ref().and_then(|key| target.get(key)) {
            Some(Value::Array(nested)) => nested.clone(),
            _ => Array::new(),
        };
        insert(&mut nested, rest, file);
        match key {
            Some(key) => target.insert(key, nested),
            None => target.push(nested),
        };
    }
    let mut all = Array::new();
    for (name, file) in files {
        let path: Vec<&str> = name.split('[').collect();
        insert(&mut all, &path, uploaded_file_value(file.clone()));
    }
    all
}

/// The uploaded file a value holds.
pub fn uploaded_file(value: &Value) -> Option<&UploadedFile> {
    match value {
        Value::Object(object) => Some(&object.as_any()?.downcast_ref::<UploadedFileObject>()?.0),
        _ => None,
    }
}

fn runtime(code: i64, message: &str) -> Error {
    Error::new("RuntimeException", code, message)
}

/// `Mvc\Controller\FileUploadConfiguration`: what may be uploaded for a property and where it
/// goes.
#[derive(Clone)]
pub struct FileUploadConfiguration {
    pub property_name: String,
    pub upload_folder: String,
    pub min_files: i64,
    pub max_files: i64,
    pub add_random_suffix: bool,
    pub create_upload_folder_if_not_exist: bool,
    pub duplication_behavior: DuplicationBehavior,
    pub validators: Vec<ConfiguredValidator>,
}

impl FileUploadConfiguration {
    pub fn new(property_name: &str) -> Self {
        Self {
            property_name: property_name.to_owned(),
            upload_folder: String::new(),
            min_files: 0,
            max_files: i64::MAX,
            add_random_suffix: true,
            create_upload_folder_if_not_exist: true,
            duplication_behavior: DuplicationBehavior::Rename,
            validators: Vec::new(),
        }
    }

    /// `initializeWithConfiguration()` with the attribute of the property.
    pub fn of_attribute(
        property_name: &str,
        upload: &FileUpload,
        extbase: &Extbase,
    ) -> Result<Self> {
        if upload.validation.is_empty() {
            return Err(runtime(
                1711947120,
                "Extbase file upload must at least define one validation rule.",
            ));
        }
        let mut configuration = Self {
            upload_folder: upload.upload_folder.clone(),
            add_random_suffix: upload.add_random_suffix,
            create_upload_folder_if_not_exist: upload.create_upload_folder_if_not_exist,
            duplication_behavior: upload.duplication_behavior,
            ..Self::new(property_name)
        };
        configuration.initialize_validation(&upload.validation, extbase)?;
        Ok(configuration)
    }

    /// `initializeUploadValidation()`.
    fn initialize_validation(&mut self, validation: &Array, extbase: &Extbase) -> Result<()> {
        let rule = |name: &str| validation.get(&Key::from(name)).filter(|v| !v.is_null());
        let count = |name: &str| rule(name).map(values::int).filter(|c| *c < i64::MAX);
        if rule("required").is_some_and(Value::to_bool) {
            self.min_files = 1;
        }
        if let Some(count) = count("minFiles") {
            self.min_files = count;
        }
        if let Some(count) = count("maxFiles") {
            self.max_files = count;
        }
        let options = |name: &str| match rule(name) {
            Some(Value::Array(options)) if !options.is_empty() => Some(options.clone()),
            _ => None,
        };
        let mime_type = match (rule("mimeType"), options("allowedMimeTypes")) {
            (None, Some(allowed)) => Some([("allowedMimeTypes", allowed)].into_iter().collect()),
            _ => options("mimeType"),
        };
        for (validator, options) in [
            ("MimeType", mime_type),
            ("FileExtension", options("fileExtension")),
            ("FileSize", options("fileSize")),
            ("ImageDimensions", options("imageDimensions")),
        ] {
            if let Some(options) = options {
                let resolver = extbase.validator_resolver();
                self.validators
                    .push(resolver.create_validator(validator, &options)?);
            }
        }
        Ok(())
    }

    /// `ensureValidConfiguration()`.
    pub fn ensure_valid(&self, target_type: &str) -> Result<()> {
        let (code, message) = if target_type != FILE_REFERENCE {
            (
                1721623184,
                "The FileUploadConfiguration can only be used for properties of type FileReference.",
            )
        } else if self.property_name.contains('.') {
            (
                1724585391,
                "The property name for the FileUploadConfiguration must not contain any dot.",
            )
        } else if self.upload_folder.is_empty() {
            (
                1711799735,
                "An upload folder must be defined for the FileUploadConfiguration.",
            )
        } else if !is_combined_identifier(&self.upload_folder) {
            (
                1711801071,
                "The upload folder must be a combined identifier - e.g. 1:/user_upload/",
            )
        } else if self.max_files < self.min_files {
            (
                1711799765,
                "Maximum number of files cannot be less than minimum number of files.",
            )
        } else {
            return Ok(());
        };
        Err(runtime(code, message))
    }
}

/// `isCombinedStoragePathIdentifier()`.
fn is_combined_identifier(identifier: &str) -> bool {
    identifier.split_once(':').is_some_and(|(storage, _)| {
        !storage.is_empty()
            && !identifier.ends_with(':')
            && values::can_be_interpreted_as_integer(&Value::from(storage))
    })
}

/// `Mvc\Controller\FileHandlingServiceConfiguration` of an action argument.
#[derive(Clone, Default)]
pub struct FileHandlingServiceConfiguration {
    pub uploads: Vec<FileUploadConfiguration>,
    /// Property paths with the uids of the file references to delete.
    deletions: Vec<(String, Vec<i64>)>,
}

impl FileHandlingServiceConfiguration {
    /// `getFileUploadConfigurationForProperty()`.
    pub fn upload_for_property(&mut self, name: &str) -> Option<&mut FileUploadConfiguration> {
        self.uploads.iter_mut().find(|u| u.property_name == name)
    }

    /// `registerFileDeletion()`.
    pub fn register_file_deletion(&mut self, property: &str, uid: i64) {
        match self.deletions.iter_mut().find(|(p, _)| p == property) {
            Some((_, uids)) => uids.push(uid),
            None => self.deletions.push((property.to_owned(), vec![uid])),
        }
    }

    /// `getFileUploadDeletionConfigurations()`.
    pub fn deletions(&self) -> &[(String, Vec<i64>)] {
        &self.deletions
    }

    /// `validateFileOperations()`: `value` is the converted argument, `uploaded` its files by
    /// property.
    pub fn validate(
        &self,
        value: &Value,
        uploaded: &Array,
        extbase: &Extbase,
    ) -> Result<Rc<ErrorResult>> {
        let results = ErrorResult::new();
        for upload in &self.uploads {
            let name = &upload.property_name;
            let current = if value.to_bool() {
                ObjectAccess::get_property_path(value, name)?
            } else {
                Value::Null
            };
            let deletions = self.deletions.iter().find(|(property, _)| property == name);
            let result = validate_property(
                upload,
                &current,
                &uploaded_files_for_property(uploaded, name),
                deletions.map_or(0, |(_, uids)| uids.len() as i64),
                extbase,
            )?;
            results.merge(&result);
        }
        Ok(results)
    }
}

/// `Argument::getUploadedFilesForProperty()`.
fn uploaded_files_for_property(uploaded: &Array, property: &str) -> Vec<Value> {
    let mut found = Value::Array(uploaded.clone());
    for name in property.split('.') {
        let next = match &found {
            Value::Array(files) => files.get(&Key::from(name)).cloned(),
            _ => None,
        };
        match next {
            Some(next) => found = next,
            None => return Vec::new(),
        }
    }
    match &found {
        Value::Array(files) => files.values().cloned().collect(),
        file if uploaded_file(file).is_some() => vec![found],
        _ => Vec::new(),
    }
}

fn is_file_reference(value: &Value) -> bool {
    DomainObject::from_value(value).is_some_and(|object| object.schema().is_a(FILE_REFERENCE))
}

/// `getValidationResultsForProperty()`.
fn validate_property(
    configuration: &FileUploadConfiguration,
    current: &Value,
    uploaded: &[Value],
    deletions: i64,
    extbase: &Extbase,
) -> Result<Rc<ErrorResult>> {
    let results = ErrorResult::new();
    let add = |key: &str, code: i64, arguments: &[i64]| -> Result<()> {
        let arguments = arguments.iter().copied().collect();
        let key = format!("filehandlingserviceconfiguration.{key}.notvalid");
        let message = translation::translate(extbase, &key, "extbase", &arguments)?;
        results
            .for_property(&configuration.property_name)
            .add_error(Message::error(message.unwrap_or_default(), code));
        Ok(())
    };
    let is_reference = is_file_reference(current);
    let storage = ObjectStorage::from_value(current);
    let amount = match &storage {
        Some(storage) => storage.len()? as i64,
        None => i64::from(is_reference),
    };
    let new = uploaded.len() as i64;
    if deletions > 0
        && (is_reference || storage.is_some())
        && amount - deletions + new < configuration.min_files
    {
        add("minfiles.delete", 1714557062, &[])?;
    }
    if new == 0 && amount > 0 {
        return Ok(results);
    }
    if new < configuration.min_files {
        add("minfiles", 1708596527, &[configuration.min_files])?;
    }
    if new + amount - deletions > configuration.max_files {
        add("maxfiles", 1708596528, &[configuration.max_files])?;
    }
    for validator in with_default_validators(&configuration.validators, extbase)? {
        for file in uploaded {
            let result = validator.validate(file, extbase)?;
            if result.has_errors() {
                results
                    .for_property(&configuration.property_name)
                    .merge(&result);
            }
        }
    }
    Ok(results)
}

/// `enforceDefaultValidators()`: no configuration gets around the check of the file name and of
/// the type its extension promises.
fn with_default_validators(
    validators: &[ConfiguredValidator],
    extbase: &Extbase,
) -> Result<Vec<ConfiguredValidator>> {
    let mut validators = validators.to_vec();
    for name in ["FileName", "FileExtensionMimeTypeConsistency"] {
        let validator = extbase
            .validator_resolver()
            .create_validator(name, &Array::new())?;
        if !validators
            .iter()
            .any(|known| known.class_name == validator.class_name)
        {
            validators.push(validator);
        }
    }
    Ok(validators)
}

/// `initializeFileUploadConfigurationsFromRequest()` for one argument: its `#[FileUpload]`
/// properties get a configuration and are skipped by the property mapping. The caller leaves out
/// arguments without validator (`#[IgnoreValidation]`).
pub fn initialize_uploads(
    method: &str,
    data_type: &str,
    mapping: &mut PropertyMappingConfiguration,
    configuration: &mut FileHandlingServiceConfiguration,
    extbase: &Extbase,
) -> Result<()> {
    if method != "POST" {
        return Ok(());
    }
    let class = class_name(data_type, extbase)?;
    if !extbase.registry().has_class(&class) {
        return Ok(());
    }
    for property in extbase.class_schema(&class)?.properties() {
        let Some(primary) = property.primary_type() else {
            return Err(Error::new(
                "InvalidArgumentException",
                1712309171,
                format!(
                    "There is no @var annotation or type declaration for file upload property \"{}\" in class \"{data_type}\".",
                    property.name()
                ),
            ));
        };
        let target = property
            .primary_collection_value_type()
            .filter(|_| primary.name() == OBJECT_STORAGE)
            .unwrap_or(primary);
        let Some(upload) = property
            .file_upload_configuration()
            .filter(|_| target.name() == FILE_REFERENCE)
        else {
            continue;
        };
        let upload = FileUploadConfiguration::of_attribute(property.name(), upload, extbase)?;
        upload.ensure_valid(target.name())?;
        configuration.uploads.push(upload);
        mapping.skip_properties(&[property.name()]);
    }
    Ok(())
}

/// `initializeFileUploadDeletionConfigurationsFromRequest()` for one argument with its converted
/// value: the files whose deletion the signed data of the form allows, if the argument refers to
/// them.
pub fn initialize_deletions(
    method: &str,
    request: &Request,
    plugin_namespace: &str,
    argument: &str,
    value: &Value,
    configuration: &mut FileHandlingServiceConfiguration,
    extbase: &Extbase,
) -> Result<()> {
    // After validation errors the original request comes with the forwarded one.
    if method != "POST" || request.original_request.is_some() {
        return Ok(());
    }
    let mut data = extbase.services().request().parsed_body;
    for name in [plugin_namespace, DELETE_IDENTIFIER, argument] {
        data = match data.as_ref().and_then(|data| data.get(&Key::from(name))) {
            Some(Value::Array(child)) => Some(child.clone()),
            _ => return Ok(()),
        };
    }
    for signed in data.iter().flat_map(Array::values) {
        let Value::String(signed) = signed else {
            return Err(Error::new(
                typo3_php::Error::TYPE_ERROR,
                0,
                "TYPO3\\CMS\\Core\\Crypto\\HashService::validateAndStripHmac(): Argument #1 ($string) must be of type string",
            ));
        };
        let json = validate_and_strip_hmac(extbase, signed, DELETE_IDENTIFIER, HashAlgo::Sha1)?;
        let decoded: serde_json::Value = serde_json::from_str(&json)
            .map_err(|_| Error::new("JsonException", 4, "Syntax error"))?;
        let uid = values::int(&typo3_fluid_typo3::php::json_to_value(
            &decoded["fileReference"],
        ));
        let property = decoded["property"].as_str().unwrap_or_default();
        let current = ObjectAccess::get_property_path(value, property)?;
        let references = match ObjectStorage::from_value(&current) {
            Some(storage) => storage.to_vec()?,
            None => vec![current],
        };
        for reference in references.iter().filter(|r| is_file_reference(r)) {
            if DomainObject::from_value(reference).and_then(|r| r.uid()) == Some(uid) {
                configuration.register_file_deletion(property, uid);
            }
        }
    }
    Ok(())
}

/// `applyDeletionsToArgument()`: deletes the registered file references with their files.
pub fn apply_deletions(
    value: &Value,
    configuration: &FileHandlingServiceConfiguration,
    extbase: &Rc<Extbase>,
) -> Result<()> {
    for (property, uids) in &configuration.deletions {
        for uid in uids {
            let current = ObjectAccess::get_property_path(value, property)?;
            let is_deleted = |reference: &Value| {
                is_file_reference(reference)
                    && DomainObject::from_value(reference).and_then(|r| r.uid()) == Some(*uid)
            };
            if let Some(storage) = ObjectStorage::from_value(&current) {
                for reference in storage.to_vec()?.iter().filter(|r| is_deleted(r)) {
                    storage.detach(reference)?;
                    delete_reference(reference, extbase)?;
                }
                ObjectAccess::set_property(value, property, current)?;
            } else if is_deleted(&current) {
                delete_reference(&current, extbase)?;
                ObjectAccess::set_property(value, property, Value::Null)?;
            }
        }
    }
    Ok(())
}

/// `getOriginalFile()->delete()` and `FileReference::delete()` of the original resource.
fn delete_reference(reference: &Value, extbase: &Rc<Extbase>) -> Result<()> {
    let object = DomainObject::from_value(reference)
        .ok_or_else(|| Error::unsupported("deleting a foreign file reference"))?;
    let original = object.call("getOriginalResource", Vec::new())?;
    let Some((Resource::Reference(reference), provider)) = resource::of_value(&original) else {
        return Err(Error::unsupported("deleting a file reference without file"));
    };
    reference.original_file().delete(&provider.fal())?;
    crate::persistence::delete_file_reference(extbase, &reference)
}

/// `mapUploadedFilesToArgument()`: stores the validated files and puts references to them into
/// the properties.
pub fn map_uploaded_files(
    value: &Value,
    mapping: &PropertyMappingConfiguration,
    configuration: &FileHandlingServiceConfiguration,
    uploaded: &Array,
    extbase: &Extbase,
) -> Result<()> {
    for upload in &configuration.uploads {
        let name = &upload.property_name;
        if name.is_empty() || !mapping.should_map(name) {
            continue;
        }
        let files = uploaded_files_for_property(uploaded, name);
        let Some(object) = DomainObject::from_value(value).filter(|_| !files.is_empty()) else {
            continue;
        };
        if !ObjectAccess::is_property_gettable(value, name)?
            || !ObjectAccess::is_property_settable(&object, name)
        {
            continue;
        }
        let property = object.schema().get_property(name)?;
        let files: Vec<&UploadedFile> = files.iter().filter_map(uploaded_file).collect();
        store_files(value, property, upload, &files, extbase)?;
    }
    Ok(())
}

/// `persistUploadedFilesAndMapAsFileReferencesToProperty()`.
fn store_files(
    value: &Value,
    property: &Property,
    configuration: &FileUploadConfiguration,
    files: &[&UploadedFile],
    extbase: &Extbase,
) -> Result<()> {
    let is_storage = property.is_object_storage_type();
    let target = if is_storage {
        property.primary_collection_value_type()
    } else {
        property.primary_type()
    };
    if target.is_none_or(|t| t.name() != FILE_REFERENCE) {
        return Ok(());
    }
    configuration.ensure_valid(FILE_REFERENCE)?;
    let provider = extbase.services().files()?;
    let fal = provider.fal();
    let folder = upload_folder(&fal, configuration)?;
    let mut current = ObjectAccess::get_property(value, property.name())?;
    let files = if is_storage {
        files
    } else {
        &files[..files.len().min(1)]
    };
    for file in files {
        let name = target_file_name(&file.client_filename, configuration, extbase)?;
        let resource = store_file(&fal, &folder, file, &name, configuration, &provider)?;
        if is_storage {
            let reference = extbase.create(FILE_REFERENCE, Vec::new())?;
            reference.call("setOriginalResource", vec![resource])?;
            ObjectStorage::expect(&current)?.attach(&reference.to_value(), Value::Null)?;
        } else {
            let reference = match DomainObject::from_value(&current) {
                Some(reference) => reference,
                None => extbase.create(FILE_REFERENCE, Vec::new())?,
            };
            reference.call("setOriginalResource", vec![resource])?;
            current = reference.to_value();
        }
    }
    ObjectAccess::set_property(value, property.name(), current)?;
    Ok(())
}

/// Adds a file to the folder and creates a file reference that is not persisted yet.
fn store_file(
    fal: &Fal,
    folder: &Folder,
    file: &UploadedFile,
    name: &str,
    configuration: &FileUploadConfiguration,
    provider: &Rc<dyn FalProvider>,
) -> Result<Value> {
    let storage = folder.storage();
    // skipResourceConsistencyCheckForUploads()
    let item = ExceptionItem {
        storage: storage.clone(),
        resource: ExceptionResource::Path(file.temporary_path.clone()),
        target_file_name: storage.uploaded_target_file_name(fal, file, Some(name))?,
    };
    add_exception_item(fal, item);
    let stored = storage.add_uploaded_file(
        fal,
        file,
        Some(folder),
        Some(name),
        configuration.duplication_behavior,
    )?;
    let AnyFile::File(stored) = stored else {
        return Err(runtime(
            1712062607,
            "Given file must be a TYPO3\\CMS\\Core\\Resource.",
        ));
    };
    let new_id = || Value::from(format!("NEW_{}", random_hex(11)));
    let reference: Array = [
        ("uid_local", Value::Int(stored.uid())),
        ("uid_foreign", new_id()),
        ("uid", new_id()),
    ]
    .into_iter()
    .collect();
    let reference = Rc::new(FileReference::new(fal, reference)?);
    Ok(resource::value(
        Resource::Reference(reference),
        provider.clone(),
    ))
}

fn random_hex(bytes: usize) -> String {
    random_bytes(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `getTargetFilename()`.
fn target_file_name(
    client_filename: &str,
    configuration: &FileUploadConfiguration,
    extbase: &Extbase,
) -> Result<String> {
    let mut name = client_filename.to_owned();
    if configuration.add_random_suffix {
        let info = pathinfo(client_filename);
        let extension = info.extension.map(|e| format!(".{e}")).unwrap_or_default();
        name = format!("{}-{}{extension}", info.filename, random_hex(8));
    }
    let event = extbase.dispatch(|| crate::event::ModifyUploadedFileTargetFilenameEvent {
        target_filename: name.clone(),
        configuration: configuration.clone(),
    })?;
    Ok(event.map_or(name, |event| event.target_filename))
}

/// `provideUploadFolder()`.
fn upload_folder(fal: &Fal, configuration: &FileUploadConfiguration) -> Result<Folder> {
    let identifier = &configuration.upload_folder;
    match factory::get_folder_object_from_combined_identifier(fal, identifier) {
        Err(error)
            if error.class() == Some(class::FOLDER_DOES_NOT_EXIST)
                && configuration.create_upload_folder_if_not_exist =>
        {
            let (storage, path) = identifier.split_once(':').unwrap_or(("0", identifier));
            let uid = values::int(&Value::from(storage));
            let storage = storage_repository::get_storage_object(fal, uid, Array::new(), None)?;
            if storage.has_folder(fal, path)? {
                return Ok(storage.get_folder(fal, path, false)?);
            }
            Ok(storage.create_folder(fal, path, None)?)
        }
        other => Ok(other?),
    }
}
