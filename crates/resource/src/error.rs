//! Exceptions of FAL by class and upstream code, with the class hierarchy the `catch` blocks of
//! upstream rely on.

use std::fmt;

/// The PHP exception classes FAL throws and catches.
pub mod class {
    pub const EXCEPTION: &str = "Exception";
    pub const RUNTIME: &str = "RuntimeException";
    pub const INVALID_ARGUMENT: &str = "InvalidArgumentException";
    pub const LOGIC: &str = "LogicException";
    pub const UNEXPECTED_VALUE: &str = "UnexpectedValueException";
    pub const CORE: &str = "TYPO3\\CMS\\Core\\Exception";
    pub const NOT_IMPLEMENTED_METHOD: &str =
        "TYPO3\\CMS\\Core\\Utility\\Exception\\NotImplementedMethodException";
    pub const RESULT: &str = "TYPO3\\CMS\\Core\\Validation\\ResultException";
    pub const RESOURCE: &str = "TYPO3\\CMS\\Core\\Resource\\Exception";
    /// Thrown by a listener of EXT:form.
    pub const FORM_DEFINITION_PERSISTENCE: &str =
        "TYPO3\\CMS\\Form\\Slot\\FormDefinitionPersistenceException";
    pub const ABSTRACT_FILE_OPERATION: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\AbstractFileOperationException";
    pub const EXISTING_TARGET_FILE_NAME: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\ExistingTargetFileNameException";
    pub const EXISTING_TARGET_FOLDER: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\ExistingTargetFolderException";
    pub const FILE_ALREADY_PROCESSED: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\FileAlreadyProcessedException";
    pub const ILLEGAL_FILE_EXTENSION: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\IllegalFileExtensionException";
    pub const RESOURCE_DOES_NOT_EXIST: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\ResourceDoesNotExistException";
    pub const FILE_DOES_NOT_EXIST: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\FileDoesNotExistException";
    pub const FOLDER_DOES_NOT_EXIST: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\FolderDoesNotExistException";
    pub const FILE_OPERATION_ERROR: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\FileOperationErrorException";
    pub const INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InsufficientFolderAccessPermissionsException";
    pub const INSUFFICIENT_FOLDER_READ_PERMISSIONS: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InsufficientFolderReadPermissionsException";
    pub const INSUFFICIENT_FOLDER_WRITE_PERMISSIONS: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InsufficientFolderWritePermissionsException";
    pub const INSUFFICIENT_FILE_ACCESS_PERMISSIONS: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InsufficientFileAccessPermissionsException";
    pub const INSUFFICIENT_FILE_READ_PERMISSIONS: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InsufficientFileReadPermissionsException";
    pub const INSUFFICIENT_FILE_WRITE_PERMISSIONS: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InsufficientFileWritePermissionsException";
    pub const INSUFFICIENT_USER_PERMISSIONS: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InsufficientUserPermissionsException";
    pub const INVALID_CONFIGURATION: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InvalidConfigurationException";
    pub const INVALID_HASH: &str = "TYPO3\\CMS\\Core\\Resource\\Exception\\InvalidHashException";
    pub const INVALID_FILE: &str = "TYPO3\\CMS\\Core\\Resource\\Exception\\InvalidFileException";
    pub const INVALID_FOLDER: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InvalidFolderException";
    pub const INVALID_FILE_NAME: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InvalidFileNameException";
    pub const INVALID_PATH: &str = "TYPO3\\CMS\\Core\\Resource\\Exception\\InvalidPathException";
    pub const INVALID_TARGET_FOLDER: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\InvalidTargetFolderException";
    pub const INVALID_UID: &str = "TYPO3\\CMS\\Core\\Resource\\Exception\\InvalidUidException";
    pub const NOT_IN_MOUNT_POINT: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\NotInMountPointException";
    pub const RESOURCE_PERMISSIONS_UNAVAILABLE: &str =
        "TYPO3\\CMS\\Core\\Resource\\Exception\\ResourcePermissionsUnavailableException";
    pub const UPLOAD: &str = "TYPO3\\CMS\\Core\\Resource\\Exception\\UploadException";
    pub const UPLOAD_SIZE: &str = "TYPO3\\CMS\\Core\\Resource\\Exception\\UploadSizeException";
    pub const IMAGING: &str = "TYPO3\\CMS\\Core\\Imaging\\Exception";
    pub const ZERO_IMAGE_DIMENSION: &str =
        "TYPO3\\CMS\\Core\\Imaging\\Exception\\ZeroImageDimensionException";
    pub const UNSUPPORTED_FILE: &str =
        "TYPO3\\CMS\\Core\\Imaging\\Exception\\UnsupportedFileException";
    pub const CROP_INVALID_CONFIGURATION: &str =
        "TYPO3\\CMS\\Core\\Imaging\\ImageManipulation\\InvalidConfigurationException";
}

/// The parent class of an exception class, as far as FAL needs the hierarchy.
fn parent(class: &str) -> Option<&'static str> {
    use class::*;
    Some(match class {
        EXCEPTION | "Error" => return None,
        "TypeError" | "ValueError" | "ArithmeticError" => "Error",
        "ArgumentCountError" => "TypeError",
        "DivisionByZeroError" => "ArithmeticError",
        RUNTIME | LOGIC | CORE | CROP_INVALID_CONFIGURATION => EXCEPTION,
        INVALID_ARGUMENT => LOGIC,
        UNEXPECTED_VALUE | NOT_IMPLEMENTED_METHOD | FORM_DEFINITION_PERSISTENCE => RUNTIME,
        RESULT | RESOURCE | IMAGING => CORE,
        FILE_DOES_NOT_EXIST | FOLDER_DOES_NOT_EXIST => RESOURCE_DOES_NOT_EXIST,
        FILE_OPERATION_ERROR | UPLOAD | UPLOAD_SIZE => ABSTRACT_FILE_OPERATION,
        INSUFFICIENT_FILE_WRITE_PERMISSIONS | INSUFFICIENT_FILE_READ_PERMISSIONS => {
            INSUFFICIENT_FILE_ACCESS_PERMISSIONS
        }
        INSUFFICIENT_FOLDER_READ_PERMISSIONS | INSUFFICIENT_FOLDER_WRITE_PERMISSIONS => {
            INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS
        }
        ZERO_IMAGE_DIMENSION | UNSUPPORTED_FILE => IMAGING,
        c if c.starts_with("TYPO3\\CMS\\Core\\Resource\\Exception\\") => RESOURCE,
        _ => EXCEPTION,
    })
}

/// `instanceof` for exception classes.
pub fn is_a(class: &str, ancestor: &str) -> bool {
    let mut current = class;
    loop {
        if current == ancestor {
            return true;
        }
        match parent(current) {
            Some(next) => current = next,
            None => return false,
        }
    }
}

/// A message of a `ResultException` with its label (`LabelBag`).
#[derive(Debug, Clone, PartialEq)]
pub struct ResultMessage {
    pub message: String,
    pub label: String,
    pub arguments: Vec<String>,
}

impl ResultMessage {
    /// `LabelBag::compile()`.
    pub fn compile(&self, translate: &dyn Fn(&str) -> String) -> String {
        let label = match translate(&self.label) {
            label if label.is_empty() => self.label.clone(),
            label => label,
        };
        let arguments: Vec<typo3_php::Value> = self
            .arguments
            .iter()
            .map(|argument| argument.as_str().into())
            .collect();
        let message = typo3_php::format::sprintf(
            label.as_bytes(),
            &arguments,
            typo3_php::format::FormatArguments::Array,
            &mut typo3_php::Warnings(&mut Vec::new()),
        );
        match message {
            Ok(message) => String::from_utf8_lossy(&message).into_owned(),
            Err(_) => format!(
                "Error: could not translate key \"{}\" and {} argument(s)!",
                self.label,
                arguments.len()
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// An exception with its class and upstream code.
    Exception {
        class: String,
        code: i64,
        message: String,
    },
    /// `Validation\ResultException` with its messages.
    Result {
        code: i64,
        message: String,
        messages: Vec<ResultMessage>,
    },
    /// A database error (`Doctrine\DBAL\Exception`).
    Database(String),
    /// Upstream behaviour this port does not provide.
    Unsupported(String),
}

impl Error {
    pub fn exception(class: &str, code: i64, message: impl Into<String>) -> Self {
        Error::Exception {
            class: class.to_string(),
            code,
            message: message.into(),
        }
    }

    pub fn unsupported(what: impl Into<String>) -> Self {
        Error::Unsupported(what.into())
    }

    /// The exception class, `None` for database errors and unsupported behaviour.
    pub fn class(&self) -> Option<&str> {
        match self {
            Error::Exception { class, .. } => Some(class),
            Error::Result { .. } => Some(class::RESULT),
            _ => None,
        }
    }

    pub fn code(&self) -> i64 {
        match self {
            Error::Exception { code, .. } | Error::Result { code, .. } => *code,
            _ => 0,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Error::Exception { message, .. } | Error::Result { message, .. } => message,
            Error::Database(message) | Error::Unsupported(message) => message,
        }
    }

    /// Whether a `catch (Ancestor $e)` catches this error.
    pub fn is(&self, ancestor: &str) -> bool {
        self.class().is_some_and(|class| is_a(class, ancestor))
    }
}

impl From<typo3_database::Error> for Error {
    fn from(error: typo3_database::Error) -> Self {
        Error::Database(error.to_string())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Exception {
                class,
                code,
                message,
            } => write!(f, "{class} ({code}): {message}"),
            Error::Result { code, message, .. } => {
                write!(f, "{} ({code}): {message}", class::RESULT)
            }
            Error::Database(message) => write!(f, "database error: {message}"),
            Error::Unsupported(what) => write!(f, "not supported by the port: {what}"),
        }
    }
}

impl std::error::Error for Error {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hierarchy_follows_upstream() {
        assert!(is_a(
            class::FILE_DOES_NOT_EXIST,
            class::RESOURCE_DOES_NOT_EXIST
        ));
        assert!(is_a(class::FILE_DOES_NOT_EXIST, class::CORE));
        assert!(is_a(class::INVALID_ARGUMENT, class::EXCEPTION));
        assert!(!is_a(class::INVALID_ARGUMENT, class::RUNTIME));
        assert!(is_a(class::NOT_IMPLEMENTED_METHOD, class::RUNTIME));
        assert!(is_a(class::INVALID_PATH, class::RESOURCE));
        assert!(!is_a(class::RESOURCE, class::RUNTIME));
    }

    #[test]
    fn php_errors_are_no_exceptions() {
        assert!(!is_a("TypeError", class::EXCEPTION));
        assert!(!is_a("DivisionByZeroError", class::EXCEPTION));
        assert!(is_a("ArgumentCountError", "Error"));
        assert!(is_a("UnknownException", class::EXCEPTION));
    }
}
