//! FAL in templates: files, file references, processed files and folders of `typo3-resource`
//! as PHP objects (`TYPO3\CMS\Core\Resource\*`), and the FAL of the request that the
//! ViewHelpers and these objects work with.

use std::rc::Rc;

use typo3_php::{Array, Error as PhpError, Object, Value};
use typo3_resource::file::{File, FileType};
use typo3_resource::{Fal, FileReference, Folder, ProcessedFile};

use crate::{Exception, Result};

type FalResult<T> = std::result::Result<T, typo3_resource::Error>;

pub const FILE_CLASS: &str = "TYPO3\\CMS\\Core\\Resource\\File";
pub const FILE_REFERENCE_CLASS: &str = "TYPO3\\CMS\\Core\\Resource\\FileReference";
pub const PROCESSED_FILE_CLASS: &str = "TYPO3\\CMS\\Core\\Resource\\ProcessedFile";
pub const FOLDER_CLASS: &str = "TYPO3\\CMS\\Core\\Resource\\Folder";
pub const FILE_INTERFACE: &str = "TYPO3\\CMS\\Core\\Resource\\FileInterface";
const ABSTRACT_FILE_CLASS: &str = "TYPO3\\CMS\\Core\\Resource\\AbstractFile";
const RESOURCE_INTERFACE: &str = "TYPO3\\CMS\\Core\\Resource\\ResourceInterface";
const FOLDER_INTERFACE: &str = "TYPO3\\CMS\\Core\\Resource\\FolderInterface";
const FILE_TYPE_CLASS: &str = "TYPO3\\CMS\\Core\\Resource\\FileType";

/// FAL of the current request. Every call gives a fresh `Fal` on the request's database,
/// configuration and context; the objects it returns outlive it.
pub trait FalProvider {
    fn fal(&self) -> Fal<'_>;

    /// `currentRecord` of the content object renderer whose view is rendered, for the
    /// messages of exceptions.
    fn current_record(&self) -> Option<String> {
        None
    }
}

/// The rendering context attribute through which the ViewHelpers reach FAL.
pub struct Files(pub Rc<dyn FalProvider>);

/// The FAL of a rendering context; without one, FAL is not available.
pub fn files_of(context: &typo3_fluid::RenderingContext) -> Result<Rc<dyn FalProvider>> {
    context
        .attribute::<Files>()
        .map(|files| files.0.clone())
        .ok_or_else(|| crate::unsupported("FAL in a rendering context without files"))
}

/// A resource of FAL.
#[derive(Clone, Debug)]
pub enum Resource {
    File(Rc<File>),
    Reference(Rc<FileReference>),
    Processed(Rc<ProcessedFile>),
    Folder(Folder),
}

impl Resource {
    /// The file a file reference points to, the file itself otherwise.
    pub fn original_file(&self) -> Option<Rc<File>> {
        match self {
            Resource::File(file) => Some(file.clone()),
            Resource::Reference(reference) => Some(reference.original_file()),
            Resource::Processed(_) | Resource::Folder(_) => None,
        }
    }

    pub fn is_file_interface(&self) -> bool {
        !matches!(self, Resource::Folder(_))
    }

    /// `FileInterface::hasProperty()`.
    pub fn has_property(&self, fal: &Fal, name: &str) -> FalResult<bool> {
        match self {
            Resource::File(file) => file.has_property(fal, name),
            Resource::Reference(reference) => reference.has_property(fal, name),
            Resource::Processed(processed) => processed_has_property(processed, name),
            Resource::Folder(_) => Ok(false),
        }
    }

    /// `FileInterface::getProperty()`.
    pub fn property(&self, fal: &Fal, name: &str) -> FalResult<Value> {
        match self {
            Resource::File(file) => file.property(fal, name),
            Resource::Reference(reference) => reference.property(fal, name),
            Resource::Processed(processed) => processed.property(fal, name),
            Resource::Folder(_) => Ok(Value::Null),
        }
    }

    /// `getPublicUrl()`.
    pub fn public_url(&self, fal: &Fal) -> FalResult<Option<String>> {
        match self {
            Resource::File(file) => file.public_url(fal),
            Resource::Reference(reference) => reference.public_url(fal),
            Resource::Processed(processed) => processed.public_url(fal),
            Resource::Folder(folder) => folder.public_url(fal),
        }
    }

    pub fn name(&self) -> String {
        match self {
            Resource::File(file) => file.name(),
            Resource::Reference(reference) => reference.name(),
            Resource::Processed(processed) => processed.name(),
            Resource::Folder(folder) => folder.name().to_string(),
        }
    }

    pub fn identifier(&self) -> String {
        match self {
            Resource::File(file) => file.identifier(),
            Resource::Reference(reference) => reference.identifier(),
            Resource::Processed(processed) => processed.identifier(),
            Resource::Folder(folder) => folder.identifier().to_string(),
        }
    }

    /// `getUid()`; folders have none.
    pub fn uid(&self) -> i64 {
        match self {
            Resource::File(file) => file.uid(),
            Resource::Reference(reference) => reference.uid(),
            Resource::Processed(processed) => processed.uid(),
            Resource::Folder(_) => 0,
        }
    }

    pub fn extension(&self) -> String {
        match self {
            Resource::File(file) => file.extension(),
            Resource::Reference(reference) => reference.extension(),
            Resource::Processed(processed) => processed.extension(),
            Resource::Folder(_) => String::new(),
        }
    }

    pub fn mime_type(&self, fal: &Fal) -> FalResult<String> {
        match self {
            Resource::File(file) => file.mime_type(fal),
            Resource::Reference(reference) => reference.mime_type(fal),
            Resource::Processed(processed) => processed.mime_type(fal),
            Resource::Folder(_) => Ok(String::new()),
        }
    }

    pub fn size(&self, fal: &Fal) -> FalResult<i64> {
        match self {
            Resource::File(file) => file.size(fal),
            Resource::Reference(reference) => reference.size(fal),
            Resource::Processed(processed) => processed.size(fal),
            Resource::Folder(_) => Ok(0),
        }
    }

    /// `getFileType()`.
    pub fn file_type(&self, fal: &Fal) -> FalResult<FileType> {
        match self {
            Resource::File(file) => file.file_type(fal),
            Resource::Reference(reference) => reference.file_type(fal),
            Resource::Processed(processed) => processed.original_file().file_type(fal),
            Resource::Folder(_) => Ok(FileType::Unknown),
        }
    }

    pub fn combined_identifier(&self) -> String {
        match self {
            Resource::File(file) => file.combined_identifier(),
            Resource::Reference(reference) => reference.combined_identifier(),
            Resource::Processed(processed) => processed.combined_identifier(),
            Resource::Folder(folder) => folder.combined_identifier(),
        }
    }

    /// `getContents()`.
    pub fn contents(&self, fal: &Fal) -> FalResult<Vec<u8>> {
        match self {
            Resource::File(file) => file.contents(fal),
            Resource::Reference(reference) => reference.original_file().contents(fal),
            Resource::Processed(processed) => processed
                .storage()
                .file_contents(fal, &typo3_resource::AnyFile::Processed(processed.clone())),
            Resource::Folder(_) => Ok(Vec::new()),
        }
    }

    pub fn class_name(&self) -> &'static str {
        match self {
            Resource::File(_) => FILE_CLASS,
            Resource::Reference(_) => FILE_REFERENCE_CLASS,
            Resource::Processed(_) => PROCESSED_FILE_CLASS,
            Resource::Folder(_) => FOLDER_CLASS,
        }
    }
}

/// `ProcessedFile::hasProperty()` (of `AbstractFile`).
fn processed_has_property(processed: &ProcessedFile, name: &str) -> FalResult<bool> {
    Ok(processed
        .properties()
        .contains_key(&typo3_php::Key::from(name)))
}

/// A resource of FAL as PHP object, with the FAL it reads from.
pub struct ResourceObject {
    pub resource: Resource,
    pub fal: Rc<dyn FalProvider>,
}

/// A resource as template value.
pub fn value(resource: Resource, fal: Rc<dyn FalProvider>) -> Value {
    Value::Object(Rc::new(ResourceObject { resource, fal }))
}

/// The resource of a template value that is a FAL object.
pub fn of_value(value: &Value) -> Option<(Resource, Rc<dyn FalProvider>)> {
    match value {
        Value::Object(object) => object
            .as_any()?
            .downcast_ref::<ResourceObject>()
            .map(|object| (object.resource.clone(), object.fal.clone())),
        _ => None,
    }
}

/// An error of FAL as PHP exception.
pub fn php_error(error: typo3_resource::Error) -> PhpError {
    match error {
        typo3_resource::Error::Exception { class, message, .. } => PhpError::new(class, message),
        typo3_resource::Error::Result { message, .. } => {
            PhpError::new(typo3_resource::class::RESULT, message)
        }
        typo3_resource::Error::Database(message) => {
            PhpError::new("Doctrine\\DBAL\\Exception", message)
        }
        typo3_resource::Error::Unsupported(what) => PhpError::new(crate::UNSUPPORTED, what),
    }
}

/// An error of FAL as Fluid exception.
pub fn fluid_error(error: typo3_resource::Error) -> Exception {
    match error {
        typo3_resource::Error::Exception {
            class,
            code,
            message,
        } => Exception::new(class, message, code),
        typo3_resource::Error::Result { code, message, .. } => {
            Exception::new(typo3_resource::class::RESULT, message, code)
        }
        typo3_resource::Error::Database(message) => {
            Exception::new("Doctrine\\DBAL\\Exception", message, 0)
        }
        typo3_resource::Error::Unsupported(what) => crate::unsupported(what),
    }
}

fn unsupported_method(class: &str, name: &str) -> PhpError {
    PhpError::new(
        crate::UNSUPPORTED,
        format!("{class}::{name}() in templates"),
    )
}

fn optional_string(value: Option<String>) -> Value {
    value.map_or(Value::Null, Value::from)
}

fn file_type_value(file_type: FileType) -> Value {
    let name = match file_type {
        FileType::Unknown => "UNKNOWN",
        FileType::Text => "TEXT",
        FileType::Image => "IMAGE",
        FileType::Audio => "AUDIO",
        FileType::Video => "VIDEO",
        FileType::Application => "APPLICATION",
    };
    Value::object(crate::php::EnumCase {
        class: FILE_TYPE_CLASS,
        name,
        value: Value::Int(file_type as i64),
    })
}

/// The public methods of the classes, lower case; those the port leaves out fail.
const FILE_REFERENCE_METHODS: &[&str] = &[
    "hasproperty",
    "getproperty",
    "getreferenceproperty",
    "getproperties",
    "getreferenceproperties",
    "getname",
    "gettitle",
    "getalternative",
    "getdescription",
    "getlink",
    "getuid",
    "getsize",
    "getsha1",
    "getextension",
    "getnamewithoutextension",
    "getmimetype",
    "getmodificationtime",
    "getcreationtime",
    "gettype",
    "istype",
    "getfiletype",
    "ismissing",
    "getcontents",
    "setcontents",
    "getstorage",
    "getidentifier",
    "getcombinedidentifier",
    "delete",
    "rename",
    "getpublicurl",
    "isindexed",
    "getforlocalprocessing",
    "toarray",
    "getoriginalfile",
    "gethashedidentifier",
    "getparentfolder",
];

const ABSTRACT_FILE_METHODS: &[&str] = &[
    "hasproperty",
    "getproperty",
    "getproperties",
    "gethashedidentifier",
    "getname",
    "getnamewithoutextension",
    "getsize",
    "getuid",
    "getsha1",
    "getcreationtime",
    "getmodificationtime",
    "getextension",
    "getmimetype",
    "gettype",
    "istype",
    "getfiletype",
    "isimage",
    "ismediafile",
    "istextfile",
    "getcontents",
    "setcontents",
    "getstorage",
    "exists",
    "setstorage",
    "getcombinedidentifier",
    "delete",
    "setdeleted",
    "isdeleted",
    "getpublicurl",
    "getforlocalprocessing",
    "updateproperties",
    "getparentfolder",
    "getidentifier",
    "rename",
    "copyto",
    "moveto",
    "toarray",
    "isindexed",
];

const FILE_METHODS: &[&str] = &[
    "getupdatedproperties",
    "checkactionpermission",
    "calculatechecksum",
    "process",
    "ismissing",
    "setmissing",
    "_getpropertyraw",
    "getmetadata",
    "gethash",
    "getpublicuri",
    "ispublished",
    "getresourceidentifier",
    "getimagedimension",
];

const PROCESSED_FILE_METHODS: &[&str] = &[
    "updatewithlocalfile",
    "ispersisted",
    "isnew",
    "isupdated",
    "setname",
    "isprocessed",
    "getoriginalfile",
    "setidentifier",
    "setusesoriginalfile",
    "updateprocessingurl",
    "usesoriginalfile",
    "isoutdated",
    "needsreprocessing",
    "getprocessingconfiguration",
    "gettaskidentifier",
];

const FOLDER_METHODS: &[&str] = &[
    "getname",
    "getreadablepath",
    "setname",
    "getstorage",
    "getidentifier",
    "gethashedidentifier",
    "getcombinedidentifier",
    "getpublicurl",
    "getfiles",
    "searchfiles",
    "getfilecount",
    "getsubfolder",
    "getsubfolders",
    "addfile",
    "adduploadedfile",
    "rename",
    "delete",
    "createfile",
    "createfolder",
    "copyto",
    "moveto",
    "hasfile",
    "getfile",
    "hasfolder",
    "checkactionpermission",
    "updateproperties",
    "setfileandfoldernamefilters",
    "getrole",
    "getparentfolder",
    "getmodificationtime",
    "getcreationtime",
];

impl ResourceObject {
    fn call(&self, name: &str, arguments: &[Value]) -> Result<Value, PhpError> {
        let fal = self.fal.fal();
        let fal = &fal;
        let argument = |index: usize| arguments.get(index).cloned().unwrap_or(Value::Null);
        let argument_string = |index: usize| crate::php::value_to_string(&argument(index));
        let class = self.resource.class_name();
        let unsupported = || Err(unsupported_method(class, name));
        let result = match (&self.resource, name) {
            (Resource::Folder(folder), "getname") => Ok(Value::from(folder.name())),
            (Resource::Folder(folder), "getidentifier") => Ok(Value::from(folder.identifier())),
            (Resource::Folder(folder), "getcombinedidentifier") => {
                Ok(Value::from(folder.combined_identifier()))
            }
            (Resource::Folder(folder), "gethashedidentifier") => {
                folder.hashed_identifier().map(Value::from)
            }
            (Resource::Folder(folder), "getpublicurl") => {
                folder.public_url(fal).map(optional_string)
            }
            (Resource::Folder(folder), "getparentfolder") => folder
                .parent_folder(fal)
                .map(|parent| value(Resource::Folder(parent), self.fal.clone())),
            (Resource::Folder(_), _) => return unsupported(),
            (_, "getproperty") => {
                let key = argument_string(0)
                    .map_err(|e| PhpError::new(e.class.to_string(), e.message))?;
                match &self.resource {
                    Resource::Processed(processed) => processed.property(fal, &key),
                    other => other.property(fal, &key),
                }
            }
            (_, "hasproperty") => {
                let key = argument_string(0)
                    .map_err(|e| PhpError::new(e.class.to_string(), e.message))?;
                self.resource.has_property(fal, &key).map(Value::Bool)
            }
            (_, "getpublicurl") => self.resource.public_url(fal).map(optional_string),
            (_, "getname") => Ok(Value::from(self.resource.name())),
            (_, "getidentifier") => Ok(Value::from(self.resource.identifier())),
            (_, "getcombinedidentifier") => Ok(Value::from(self.resource.combined_identifier())),
            (_, "getuid") => Ok(Value::Int(self.resource.uid())),
            (_, "getextension") => Ok(Value::from(self.resource.extension())),
            (_, "getmimetype") => self.resource.mime_type(fal).map(Value::from),
            (_, "getsize") => self.resource.size(fal).map(Value::Int),
            (_, "gettype") => self
                .resource
                .file_type(fal)
                .map(|file_type| Value::Int(file_type as i64)),
            (_, "getfiletype") => self.resource.file_type(fal).map(file_type_value),
            (_, "getcontents") => self.resource.contents(fal).map(Value::String),
            (Resource::Reference(reference), "getproperties") => {
                reference.properties(fal).map(Value::Array)
            }
            (Resource::Reference(reference), "getreferenceproperty") => {
                let key = argument_string(0)
                    .map_err(|e| PhpError::new(e.class.to_string(), e.message))?;
                reference.reference_property(&key)
            }
            (Resource::Reference(reference), "getreferenceproperties") => {
                Ok(Value::Array(reference.reference_properties()))
            }
            (Resource::Reference(reference), "gettitle") => reference.title(fal).map(Value::from),
            (Resource::Reference(reference), "getalternative") => {
                reference.alternative(fal).map(Value::from)
            }
            (Resource::Reference(reference), "getdescription") => {
                reference.description(fal).map(Value::from)
            }
            (Resource::Reference(reference), "getlink") => Ok(Value::from(reference.link())),
            (Resource::Reference(reference), "getsha1") => {
                reference.original_file().sha1(fal).map(Value::from)
            }
            (Resource::Reference(reference), "getnamewithoutextension") => Ok(Value::from(
                reference.original_file().name_without_extension(),
            )),
            (Resource::Reference(reference), "getmodificationtime") => reference
                .original_file()
                .modification_time(fal)
                .map(Value::Int),
            (Resource::Reference(reference), "getcreationtime") => {
                reference.original_file().creation_time(fal).map(Value::Int)
            }
            (Resource::Reference(reference), "ismissing") => {
                reference.is_missing(fal).map(Value::Bool)
            }
            (Resource::Reference(_), "isindexed") => Ok(Value::Bool(true)),
            (Resource::Reference(reference), "getoriginalfile") => Ok(value(
                Resource::File(reference.original_file()),
                self.fal.clone(),
            )),
            (Resource::Reference(reference), "gethashedidentifier") => {
                let original = reference.original_file();
                original
                    .storage()
                    .hash_file_identifier(&original.identifier())
                    .map(Value::from)
            }
            (Resource::Reference(reference), "getparentfolder") => reference
                .parent_folder(fal)
                .map(|folder| value(Resource::Folder(folder), self.fal.clone())),
            (Resource::Reference(reference), "toarray") => {
                let mut array = reference.original_file().to_array(fal).map_err(php_error)?;
                for (key, value) in reference.reference_properties().iter() {
                    array.insert(key.clone(), value.clone());
                }
                Ok(Value::Array(array))
            }
            (Resource::File(file), "getproperties") => file.properties(fal).map(Value::Array),
            (Resource::File(file), "getsha1" | "gethash") => file.sha1(fal).map(Value::from),
            (Resource::File(file), "gethashedidentifier") => {
                Ok(Value::from(file.hashed_identifier()))
            }
            (Resource::File(file), "getnamewithoutextension") => {
                Ok(Value::from(file.name_without_extension()))
            }
            (Resource::File(file), "getmodificationtime") => {
                file.modification_time(fal).map(Value::Int)
            }
            (Resource::File(file), "getcreationtime") => file.creation_time(fal).map(Value::Int),
            (Resource::File(file), "ismissing") => file.is_missing(fal).map(Value::Bool),
            (Resource::File(file), "isdeleted") => Ok(Value::Bool(file.is_deleted())),
            (Resource::File(file), "isimage") => file.is_image(fal).map(Value::Bool),
            (Resource::File(file), "ismediafile") => file.is_media_file(fal).map(Value::Bool),
            (Resource::File(file), "istextfile") => Ok(Value::Bool(file.is_text_file(fal))),
            (Resource::File(file), "exists") => file.exists(fal).map(Value::Bool),
            (Resource::File(_), "isindexed") => Ok(Value::Bool(true)),
            (Resource::File(file), "ispublished") => Ok(Value::Bool(file.storage().is_public())),
            (Resource::File(file), "getresourceidentifier") => {
                Ok(Value::from(resource_identifier(file)))
            }
            (Resource::File(file), "calculatechecksum") => {
                file.calculate_checksum(fal).map(Value::from)
            }
            (Resource::File(file), "getparentfolder") => file
                .parent_folder(fal)
                .map(|folder| value(Resource::Folder(folder), self.fal.clone())),
            (Resource::File(file), "toarray") => file.to_array(fal).map(Value::Array),
            (Resource::Processed(processed), "getoriginalfile") => Ok(value(
                Resource::File(processed.original_file()),
                self.fal.clone(),
            )),
            (Resource::Processed(processed), "isprocessed") => {
                processed.is_processed(fal).map(Value::Bool)
            }
            (Resource::Processed(processed), "usesoriginalfile") => {
                Ok(Value::Bool(processed.uses_original_file()))
            }
            (Resource::Processed(processed), "isnew") => Ok(Value::Bool(processed.is_new())),
            (Resource::Processed(processed), "isupdated") => {
                Ok(Value::Bool(processed.is_updated()))
            }
            (Resource::Processed(processed), "ispersisted") => {
                Ok(Value::Bool(processed.is_persisted()))
            }
            (Resource::Processed(processed), "isdeleted") => {
                Ok(Value::Bool(processed.is_deleted()))
            }
            (Resource::Processed(processed), "gettaskidentifier") => {
                Ok(Value::from(processed.task_identifier()))
            }
            (Resource::Processed(processed), "getprocessingconfiguration") => {
                Ok(Value::Array(processed.processing_configuration()))
            }
            (Resource::Processed(processed), "toarray") => {
                processed.to_array(fal).map(Value::Array)
            }
            _ => return unsupported(),
        };
        result.map_err(php_error)
    }
}

/// `File::getResourceIdentifier()` (`FalResourceIdentifier`), also its string form.
pub fn resource_identifier(file: &File) -> String {
    format!("FAL:{}:{}", file.storage().uid(), file.identifier())
}

impl Object for ResourceObject {
    fn class_name(&self) -> &str {
        self.resource.class_name()
    }

    fn instance_of(&self, class: &str) -> bool {
        let class = class.trim_start_matches('\\');
        let parents: &[&str] = match self.resource {
            Resource::File(_) => &[
                FILE_CLASS,
                ABSTRACT_FILE_CLASS,
                FILE_INTERFACE,
                RESOURCE_INTERFACE,
                "TYPO3\\CMS\\Core\\SystemResource\\Type\\PublicResourceInterface",
                "TYPO3\\CMS\\Core\\SystemResource\\Type\\SystemResourceInterface",
                "Stringable",
            ],
            Resource::Reference(_) => &[FILE_REFERENCE_CLASS, FILE_INTERFACE, RESOURCE_INTERFACE],
            Resource::Processed(_) => &[
                PROCESSED_FILE_CLASS,
                ABSTRACT_FILE_CLASS,
                FILE_INTERFACE,
                RESOURCE_INTERFACE,
            ],
            Resource::Folder(_) => &[FOLDER_CLASS, FOLDER_INTERFACE, RESOURCE_INTERFACE],
        };
        parents
            .iter()
            .any(|parent| parent.eq_ignore_ascii_case(class))
    }

    fn has_method(&self, name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        let lists: &[&[&str]] = match self.resource {
            Resource::File(_) => &[ABSTRACT_FILE_METHODS, FILE_METHODS],
            Resource::Reference(_) => &[FILE_REFERENCE_METHODS],
            Resource::Processed(_) => &[ABSTRACT_FILE_METHODS, PROCESSED_FILE_METHODS],
            Resource::Folder(_) => &[FOLDER_METHODS],
        };
        lists.iter().any(|list| list.contains(&name.as_str()))
    }

    fn call_method(&self, name: &str, arguments: Vec<Value>) -> Result<Value, PhpError> {
        self.call(&name.to_ascii_lowercase(), &arguments)
    }

    fn to_php_string(&self) -> Option<Vec<u8>> {
        match &self.resource {
            Resource::File(file) => Some(resource_identifier(file).into_bytes()),
            _ => None,
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

impl std::fmt::Debug for ResourceObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.resource)
    }
}

/// `ImageResource`: a processed image with its dimensions and URL.
#[derive(Debug, Clone)]
pub struct ImageResource {
    pub width: i64,
    pub height: i64,
    pub extension: String,
    pub full_path: String,
    pub public_url: Option<String>,
    pub original_file: Option<Rc<File>>,
    pub processed_file: Option<Rc<ProcessedFile>>,
}

impl ImageResource {
    /// `ImageResource::createFromProcessedFile()`.
    pub fn from_processed_file(
        fal: &Fal,
        processed: &Rc<ProcessedFile>,
    ) -> FalResult<ImageResource> {
        Ok(ImageResource {
            width: typo3_resource::values::int(&processed.property(fal, "width")?),
            height: typo3_resource::values::int(&processed.property(fal, "height")?),
            extension: processed.extension(),
            full_path: processed.for_local_processing(fal, false)?,
            public_url: processed.public_url(fal)?,
            original_file: Some(processed.original_file()),
            processed_file: Some(processed.clone()),
        })
    }

    /// `getLegacyImageResourceInformation()`.
    pub fn legacy_information(&self, fal: &Fal) -> FalResult<Array> {
        let mut information = Array::new();
        information.insert(0, self.width);
        information.insert(1, self.height);
        information.insert(2, self.extension.as_str());
        information.insert(3, self.full_path.as_str());
        information.insert(
            "origFile",
            self.public_url.as_deref().map_or(Value::Null, Value::from),
        );
        information.insert(
            "origFile_mtime",
            match &self.original_file {
                Some(file) => Value::Int(file.modification_time(fal)?),
                None => Value::Null,
            },
        );
        Ok(information)
    }
}

/// The values of an array of resources, as template values.
pub fn values(resources: Vec<Resource>, fal: &Rc<dyn FalProvider>) -> Array {
    resources
        .into_iter()
        .map(|resource| value(resource, fal.clone()))
        .collect()
}
