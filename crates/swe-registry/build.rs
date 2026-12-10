//! Embed the tracked rule catalog files into the binary at build time.
//!
//! Reads `rules/*.toml` two levels above this crate, sorted by file
//! name, and generates `catalog.rs` in `OUT_DIR` holding
//! `EMBEDDED_CATALOG: &[(&str, &str)]` of (file name, file contents).
//! The catalog shipped in a binary is therefore always the catalog
//! tracked beside the code that built it. Std-only: no build deps.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let rules_dir = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("crate lives under crates/")
        .join("rules");

    println!("cargo:rerun-if-changed={}", rules_dir.display());

    let mut files: BTreeMap<String, String> = BTreeMap::new();
    match fs::read_dir(&rules_dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|e| e == "toml") {
                    let name = path
                        .file_name()
                        .expect("toml file name")
                        .to_string_lossy()
                        .into_owned();
                    println!("cargo:rerun-if-changed={}", path.display());
                    let text = fs::read_to_string(&path)
                        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
                    files.insert(name, text);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => panic!("read rules dir {}: {e}", rules_dir.display()),
    }

    let mut out = String::from("pub static EMBEDDED_CATALOG: &[(&str, &str)] = &[\n");
    for (name, text) in &files {
        out.push_str(&format!("    ({name:?}, {text:?}),\n"));
    }
    out.push_str("];\n");

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let target = out_dir.join("catalog.rs");
    fs::write(&target, out).unwrap_or_else(|e| panic!("write {}: {e}", target.display()));
}
