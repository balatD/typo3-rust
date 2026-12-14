//! `OnlineMedia` as far as FAL needs it: the files the online media helpers are responsible for.

use crate::Fal;
use crate::file::File;

/// `OnlineMediaHelperRegistry::getOnlineMediaHelper($file) !== false`: files with the extension
/// of a registered helper (`youtube`, `vimeo`).
pub fn is_online_media(_fal: &Fal, file: &File) -> bool {
    matches!(file.extension().as_str(), "youtube" | "vimeo")
}
