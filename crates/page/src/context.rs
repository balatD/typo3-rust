//! The `Context` aspects (`core/Classes/Context`) PageRepository and RootlineUtility read,
//! and the `$GLOBALS` values they depend on.

use typo3_core::Events;
use typo3_database::Visibility;

/// `Context`: one value per aspect.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Context {
    pub date: DateTimeAspect,
    pub visibility: VisibilityAspect,
    pub workspace: WorkspaceAspect,
    pub language: LanguageAspect,
    pub frontend_user: UserAspect,
    /// The listeners of the extensions; the events have the `Context`, which carries them.
    pub events: Events,
}

/// `DateTimeAspect`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DateTimeAspect {
    pub timestamp: i64,
}

impl DateTimeAspect {
    /// The `accessTime` property: the timestamp rounded down to the minute.
    pub fn access_time(&self) -> i64 {
        self.timestamp - self.timestamp % 60
    }
}

/// `VisibilityAspect`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VisibilityAspect {
    pub include_hidden_pages: bool,
    pub include_hidden_content: bool,
    pub include_deleted_records: bool,
    pub include_scheduled_records: bool,
}

impl VisibilityAspect {
    pub(crate) fn restriction_visibility(&self) -> Visibility {
        Visibility {
            include_hidden_pages: self.include_hidden_pages,
            include_hidden_content: self.include_hidden_content,
            include_scheduled_records: self.include_scheduled_records,
        }
    }
}

/// `WorkspaceAspect`: 0 is the live workspace.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkspaceAspect {
    pub id: i64,
}

/// `UserAspect` of the frontend user, as far as group access is concerned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserAspect {
    pub group_ids: Vec<i64>,
}

/// `LanguageAspect::OVERLAYS_*`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OverlayType {
    /// `off`: free mode, records are selected in the requested language.
    Off,
    /// `mixed`: overlays, keeping records without translation.
    Mixed,
    /// `on`: overlays, dropping records without translation.
    On,
    /// `includeFloating`: like `on`, plus records only existing in the requested language.
    #[default]
    OnWithFloating,
}

impl OverlayType {
    /// The PHP constant value, e.g. `includeFloating`.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "off" => Self::Off,
            "mixed" => Self::Mixed,
            "on" => Self::On,
            "includeFloating" => Self::OnWithFloating,
            _ => return None,
        })
    }
}

/// An entry of the fallback chain: a language id or a marker like `pageNotFound`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FallbackEntry {
    Language(i64),
    Other(String),
}

/// `LanguageAspect`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageAspect {
    pub id: i64,
    pub content_id: Option<i64>,
    pub overlay_type: OverlayType,
    pub fallback_chain: Vec<FallbackEntry>,
}

impl LanguageAspect {
    /// `new LanguageAspect($id, $id)`, what PageRepository creates from a language id.
    pub fn new(id: i64) -> Self {
        Self {
            id,
            content_id: Some(id),
            ..Self::default()
        }
    }

    /// `getContentId()`.
    pub fn content_id(&self) -> i64 {
        self.content_id.unwrap_or(self.id)
    }

    /// `doOverlays()`.
    pub fn do_overlays(&self) -> bool {
        self.content_id() > 0 && self.overlay_type != OverlayType::Off
    }

    /// The fallback languages without markers (`getLanguageFallbackChain()`).
    pub(crate) fn fallback_languages(&self) -> Vec<i64> {
        self.fallback_chain
            .iter()
            .filter_map(|entry| match entry {
                FallbackEntry::Language(id) => Some(*id),
                FallbackEntry::Other(_) => None,
            })
            .collect()
    }
}

/// The `$GLOBALS` values the ported code reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Globals {
    /// `$GLOBALS['SIM_EXEC_TIME']`.
    pub sim_exec_time: i64,
    /// `$GLOBALS['SIM_ACCESS_TIME']`, used by the time restrictions and access checks.
    pub sim_access_time: i64,
    /// `$GLOBALS['TYPO3_CONF_VARS']['FE']['enable_mount_pids']`.
    pub enable_mount_pids: bool,
    /// `$GLOBALS['TYPO3_CONF_VARS']['FE']['hidePagesIfNotTranslatedByDefault']`.
    pub hide_pages_if_not_translated_by_default: bool,
}
