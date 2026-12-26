//! Recordings on the other database systems. A fixture holds the SQLite recording; beside it,
//! `<fixture>.systems.json` lists the servers it was recorded on as well (with the file of
//! their schema) and the changes groups of servers share: what they answer differently
//! (`Build/Scripts/rustRecordingDifferences.py store`). Included as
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
    let schema = systems["servers"].as_object()?.get(server)?;
    let mut recording = sqlite.clone();
    for group in systems["differences"].as_array().expect("differences") {
        let mut servers = group["servers"].as_array().expect("servers").iter();
        if servers.any(|name| name == server) {
            for change in group["changes"].as_array().expect("changes") {
                apply(&mut recording, change);
            }
        }
    }
    if let Some(schema) = schema.as_str() {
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

/// One change: `{"at": [<key or index>...]}` with `"value"` (the value there), `"edits"`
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

/// The recordings of a fixture on the servers named, each with the name of its server in
/// `environment.server`. Says so where a server has no recording, past the capture of the
/// test, which hides the output of a passing test; `Build/Scripts/rustTest.sh` lists them.
pub fn of_servers<'a>(
    fixture: &Path,
    sqlite: &Json,
    servers: impl Iterator<Item = &'a str>,
) -> Vec<Json> {
    use std::io::Write;
    let name = fixture.file_name().expect("file").to_string_lossy();
    let mut recordings = Vec::new();
    for server in servers {
        match of_server(fixture, sqlite, server) {
            Some(mut recording) => {
                recording["environment"]["server"] = server.into();
                recordings.push(recording);
            }
            None => std::io::stderr()
                .write_all(format!("{name}: not recorded on {server}\n").as_bytes())
                .unwrap(),
        }
    }
    recordings
}

/// Replays the SQLite recording and then, side by side on a thread each, the recordings of
/// the servers named. `replay` returns what differs; the messages of all of them.
pub fn replayed<'a>(
    fixture: &Path,
    sqlite: &Json,
    servers: impl Iterator<Item = &'a str>,
    replay: impl Fn(&Json) -> Option<String> + Sync,
) -> Vec<String> {
    let mut failures: Vec<String> = replay(sqlite).into_iter().collect();
    let recordings = of_servers(fixture, sqlite, servers);
    failures.extend(std::thread::scope(|scope| {
        let threads: Vec<_> = recordings
            .iter()
            .map(|recording| scope.spawn(|| replay(recording)))
            .collect();
        let results = threads
            .into_iter()
            .map(|thread| thread.join().expect("replay"));
        results.flatten().collect::<Vec<String>>()
    }));
    failures
}
