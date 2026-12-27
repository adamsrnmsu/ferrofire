//! Embeds `studio/web/dist` (the built editor) as `$OUT_DIR/assets.rs`: `ASSETS`, every file with its path under
//! `dist` and its bytes. The slice is empty when the editor has not been built, so `make check` needs no Node.

use std::path::{Path, PathBuf};
use std::{env, fs};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist = root.join("studio/web/dist");
    // the whole web directory, so building dist (it appears) or rebuilding it re-embeds
    println!("cargo:rerun-if-changed=studio/web");
    let mut all = Vec::new();
    files(&dist, &mut all);
    all.sort();
    let mut src = String::from("pub static ASSETS: &[(&str, &[u8])] = &[\n");
    for p in all {
        let rel = p
            .strip_prefix(&dist)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        // Relative to the crate, not absolute: cargo reuses this output when the crate moves (mutator's worker dirs).
        src.push_str(&format!(
            "    ({rel:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {:?}))),\n",
            format!("/studio/web/dist/{rel}")
        ));
    }
    src.push_str("];\n");
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("assets.rs"),
        src,
    )
    .unwrap();
}
