//! Embeds `data/` as `FILES`, a sorted list of paths and contents.

use std::fmt::Write;
use std::path::{Path, PathBuf};

fn collect(directory: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("readable directory") {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            collect(&path, files);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "yaml")
        {
            files.push(path);
        }
    }
}

fn main() {
    println!("cargo::rerun-if-changed=data");
    let data = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("data");
    let mut paths = Vec::new();
    collect(&data, &mut paths);
    let mut files: Vec<(&str, &Path)> = paths
        .iter()
        .map(|path| {
            (
                path.strip_prefix(&data).unwrap().to_str().unwrap(),
                path.as_path(),
            )
        })
        .collect();
    files.sort();
    let mut code = String::from("static FILES: &[(&str, &str)] = &[\n");
    for (name, path) in files {
        writeln!(code, "    ({name:?}, include_str!({path:?})),").unwrap();
    }
    code.push_str("];\n");
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("files.rs");
    std::fs::write(target, code).expect("writable output directory");
}
