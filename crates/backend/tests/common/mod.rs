use regex::Regex;
use serde_json::Value as Json;

/// A recording with `environment.mtimes`: every file below `typo3/sysext` it links with a
/// `?<mtime>` version suffix, and the modification time the file had when the recording was
/// made. A checkout has other times, and no test may change them.
pub fn recording(text: &str) -> Json {
    let mut recording: Json = serde_json::from_str(text).expect("valid JSON");
    recording["environment"]["mtimes"] =
        recorded_mtimes(text, &[("typo3/sysext/", "/repository/")]);
    recording
}

/// The files a recording links with a version suffix by their path in the recorded instance:
/// `directories` maps the prefixes of linked paths to the directories they are below.
pub fn recorded_mtimes(recording: &str, directories: &[(&str, &str)]) -> Json {
    let mut recording = recording.to_string();
    while recording.contains("\\/") {
        recording = recording.replace("\\/", "/");
    }
    let link = Regex::new(r"((?:typo3/sysext|typo3conf/ext)/[A-Za-z0-9_./-]+)\?([0-9]{10})\b")
        .expect("valid pattern");
    let mut mtimes = serde_json::Map::new();
    for captures in link.captures_iter(&recording) {
        let path = &captures[1];
        let directory = directories
            .iter()
            .find(|(prefix, _)| path.starts_with(prefix));
        if let Some((_, directory)) = directory {
            let mtime: u64 = captures[2].parse().expect("mtime");
            mtimes.insert(format!("{directory}{path}"), mtime.into());
        }
    }
    Json::Object(mtimes)
}
