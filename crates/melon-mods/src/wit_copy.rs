//! `wit/client/` is a generated copy of pumpkin-mod's: this test keeps it
//! in step, and `MELON_BLESS_WIT=1` writes it anew.

use std::path::{Path, PathBuf};

fn wit_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            wit_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "wit") {
            out.push(path);
        }
    }
}

/// The file as copied: pumpkin-mod's text, then the marker (at the end:
/// WIT takes comments before `package` as its docs).
fn copied(path: &str, text: &str) -> String {
    format!(
        "{}\n\n// GENERATED from pumpkin-mod wit/{path}: edit it there, then run\n\
         // `MELON_BLESS_WIT=1 cargo test -p melon-mods --profile fast wit_copy`.\n",
        text.trim_end_matches(['\r', '\n'])
    )
}

#[test]
fn wit_copy_matches_pumpkin_mod() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("wit");
    let bless = std::env::var_os("MELON_BLESS_WIT").is_some();
    let mut stale = Vec::new();
    for (path, text) in pumpkin_mod::wit::CLIENT {
        let want = copied(path, text);
        let file = root.join(path);
        let have = std::fs::read_to_string(&file).unwrap_or_default();
        if have.replace("\r\n", "\n") == want.replace("\r\n", "\n") {
            continue;
        }
        if bless {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir).expect("wit dir");
            }
            std::fs::write(&file, want).expect("wit file");
        } else {
            stale.push(*path);
        }
    }
    // Files pumpkin-mod no longer has.
    let mut on_disk = Vec::new();
    wit_files(&root, &mut on_disk);
    let mut dropped = Vec::new();
    for file in on_disk {
        if pumpkin_mod::wit::CLIENT
            .iter()
            .any(|(path, _)| root.join(path) == file)
        {
            continue;
        }
        if bless {
            std::fs::remove_file(&file).expect("remove a dropped wit file");
        } else {
            dropped.push(file.display().to_string());
        }
    }
    assert!(
        stale.is_empty() && dropped.is_empty(),
        "wit/ differs from pumpkin-mod in {stale:?}, and has {dropped:?} it dropped; \
         run with MELON_BLESS_WIT=1"
    );
}
