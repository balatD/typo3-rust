use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use regex::Regex;

/// Gives every file a recording links with a `?<mtime>` version suffix the modification time
/// it had when the recording was made; a fresh checkout has other times. `directories` maps
/// the linked path prefixes to the directories holding those files.
pub fn restore_recorded_mtimes(recording: &str, directories: &[(&str, PathBuf)]) {
    let mut recording = recording.to_string();
    while recording.contains("\\/") {
        recording = recording.replace("\\/", "/");
    }
    let link = Regex::new(r"((?:typo3/sysext|typo3conf/ext)/[A-Za-z0-9_./-]+)\?([0-9]{10})\b")
        .expect("valid pattern");
    let mtimes: BTreeMap<&str, u64> = link
        .captures_iter(&recording)
        .map(|captures| {
            let path = captures.get(1).expect("path").as_str();
            (path, captures[2].parse().expect("mtime"))
        })
        .collect();
    for (path, mtime) in mtimes {
        let Some(file) = directories.iter().find_map(|(prefix, directory)| {
            path.strip_prefix(prefix).map(|rest| directory.join(rest))
        }) else {
            continue;
        };
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(file) {
            file.set_modified(UNIX_EPOCH + Duration::from_secs(mtime))
                .expect("set mtime");
        }
    }
}
