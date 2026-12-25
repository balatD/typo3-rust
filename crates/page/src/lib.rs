//! Page records for the frontend, ported from `typo3/sysext/core`: `PageRepository`
//! (pages with enable fields, language and workspace overlays, menus, shortcuts, links,
//! mount points) and `RootlineUtility`. The `Context` aspects they read are plain structs.

mod context;
pub mod event;
mod link;
mod record;
mod repository;
mod rootline;

pub use context::{
    Context, DateTimeAspect, FallbackEntry, Globals, LanguageAspect, OverlayType, UserAspect,
    VisibilityAspect, WorkspaceAspect,
};
pub use record::{Field, Record, from_row};
pub use repository::{
    DOKTYPE_BE_USER_SECTION, DOKTYPE_DEFAULT, DOKTYPE_LINK, DOKTYPE_MOUNTPOINT, DOKTYPE_SHORTCUT,
    DOKTYPE_SPACER, DOKTYPE_SYSFOLDER, MountPoint, MountPointInfo, PageInput, PageRepository,
    SHORTCUT_MODE_FIRST_SUBPAGE, SHORTCUT_MODE_NONE, SHORTCUT_MODE_PARENT_PAGE, WorkspaceVersion,
};
pub use rootline::RootlineUtility;

/// An upstream exception, identified by its code.
#[derive(Debug)]
pub struct Error {
    pub code: u64,
    pub message: String,
}

impl Error {
    pub(crate) fn new(code: u64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl From<typo3_database::Error> for Error {
    fn from(error: typo3_database::Error) -> Self {
        Self {
            code: error.code,
            message: error.message,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for Error {}
