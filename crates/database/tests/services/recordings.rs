//! Recordings on the other database systems. A fixture holds the SQLite recording; beside it,
//! `<fixture>.systems.json` lists the servers it was recorded on as well and what each of them
//! answers differently (`Build/Scripts/rustRecordingDifferences.py store`). Included as
//! `#[path = "../../database/tests/services/recordings.rs"] mod recordings;`

#![allow(dead_code)]

use std::path::Path;

use serde_json::Value as Json;

/// The recording of a server (named like `mariadb-10.4`): the SQLite recording with the
/// differences of the server applied and `environment.schema` replaced by its statements.
/// `None` when the fixture was not recorded on that server.
pub fn of_server(fixture: &Path, sqlite: &Json, server: &str) -> Option<Json> {
    let file = fixture.with_extension("systems.json");
    let systems: Json = serde_json::from_str(&std::fs::read_to_string(file).ok()?).expect("JSON");
    let entry = systems.as_array()?.iter().find(|entry| {
        let mut servers = entry["systems"].as_array().into_iter().flatten();
        servers.any(|name| name == server)
    })?;
    let mut recording = sqlite.clone();
    for difference in entry["differences"].as_array().expect("differences") {
        apply(&mut recording, difference);
    }
    if let Some(schema) = entry["schemas"][server].as_str() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../schema/tests/fixtures/systems")
            .join(server)
            .join(format!("{schema}.json"));
        let schema = std::fs::read_to_string(&file)
            .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
        let mut schema: Json = serde_json::from_str(&schema).expect("JSON");
        recording["environment"]["schema"] = schema["statements"].take();
    }
    Some(recording)
}

/// One difference: `{"at": [<key or index>...]}` with `"value"` (the value there), `"edits"`
/// (`[offset, removed, inserted]` in characters of the text there, last first) or `"remove"`.
fn apply(recording: &mut Json, difference: &Json) {
    let path = difference["at"].as_array().expect("path");
    let (last, parents) = path.split_last().expect("a path");
    let mut target = recording;
    for part in parents {
        target = match part {
            Json::String(key) => &mut target[key.as_str()],
            index => &mut target[index.as_u64().expect("index") as usize],
        };
    }
    if difference["remove"] == true {
        let key = last.as_str().expect("key");
        target
            .as_object_mut()
            .expect("object")
            .retain(|name, _| name != key);
        return;
    }
    let target = match last {
        Json::String(key) => &mut target[key.as_str()],
        index => &mut target[index.as_u64().expect("index") as usize],
    };
    let Some(edits) = difference["edits"].as_array() else {
        *target = difference["value"].clone();
        return;
    };
    let mut text: Vec<char> = target.as_str().expect("text").chars().collect();
    for edit in edits {
        let offset = edit[0].as_u64().expect("offset") as usize;
        let removed = edit[1].as_u64().expect("length") as usize;
        text.splice(
            offset..offset + removed,
            edit[2].as_str().expect("text").chars(),
        );
    }
    *target = Json::String(text.into_iter().collect());
}
