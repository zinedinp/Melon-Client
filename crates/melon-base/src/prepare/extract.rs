//! The client jar's `assets/minecraft/` unzipped into Melon's tree.

use super::Progress;
use std::fs;
use std::io;
use std::path::{Component, Path};

/// `rel` as a path that stays inside the folder it is joined to: plain names only, no root,
/// drive, `.` or `..`.
pub(super) fn contained(rel: &str) -> Option<&Path> {
    let path = Path::new(rel);
    let plain = path.components().all(|c| matches!(c, Component::Normal(_)));
    (plain && path.components().next().is_some()).then_some(path)
}

/// Unzip `assets/minecraft/` from `jar` into `dest` (the minecraft assets tree).
///
/// # Errors
///
/// When the jar can't be read or a file can't be written.
pub fn extract_jar_assets(jar: &Path, dest: &Path, log: &dyn Fn(Progress)) -> Result<(), String> {
    unzip_minecraft_assets(jar, dest, None, log)
}

/// Each folder is made once, and entries outside `assets/minecraft/` are skipped by name,
/// unopened. Creating the files is what takes the time (on Windows, mostly the virus
/// scanner's; more threads don't help, it checks one file after another). The jar's root
/// `pack.png` (the vanilla pack's icon) goes to `icon`, if given.
pub(super) fn unzip_minecraft_assets(
    jar: &Path,
    dest: &Path,
    icon: Option<&Path>,
    log: &dyn Fn(Progress),
) -> Result<(), String> {
    let bytes = fs::read(jar).map_err(|e| format!("{}: {e}", jar.display()))?;
    let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes.as_slice()))
        .map_err(|e| format!("{}: {e}", jar.display()))?;
    let mut jobs = Vec::new();
    for (i, name) in zip.file_names().enumerate() {
        let name = name
            .map_err(|e| format!("jar entry {i}: {e}"))?
            .replace('\\', "/");
        if name == "pack.png" {
            if let Some(icon) = icon {
                jobs.push((i, icon.to_path_buf()));
            }
            continue;
        }
        let Some(rel) = name.strip_prefix("assets/minecraft/") else {
            continue;
        };
        if rel.ends_with('/') {
            continue;
        }
        if let Some(rel) = contained(rel) {
            jobs.push((i, dest.join(rel)));
        }
    }
    let mut dirs: Vec<&Path> = jobs.iter().filter_map(|(_, out)| out.parent()).collect();
    dirs.sort_unstable();
    dirs.dedup();
    for dir in dirs {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let total = jobs.len().max(1);
    for (done, (i, out)) in jobs.iter().enumerate() {
        let mut entry = zip
            .by_index(*i)
            .map_err(|e| format!("jar entry {i}: {e}"))?;
        let mut file = fs::File::create(out).map_err(|e| format!("{}: {e}", out.display()))?;
        io::copy(&mut entry, &mut file).map_err(|e| format!("{}: {e}", out.display()))?;
        if done % 200 == 0 {
            let rel = out.strip_prefix(dest).unwrap_or(out);
            log(Progress {
                done,
                total,
                message: format!("Extracting {}", rel.display()),
            });
        }
    }
    log(Progress {
        done: 2,
        total: 3,
        message: "Client jar extracted.".into(),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn only_plain_relative_paths_are_contained() {
        for ok in [
            "lang/en_us.json",
            "a//b.png",
            "foo..png",
            "textures/block/stone.png",
        ] {
            assert!(contained(ok).is_some(), "{ok}");
        }
        for bad in ["", "/home/user/.bashrc", "../x", "a/../../x", ".."] {
            assert!(contained(bad).is_none(), "{bad}");
        }
        #[cfg(windows)]
        for bad in ["C:/Windows/x", "C:x", "//server/share/x"] {
            assert!(contained(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_jar_entry_with_an_absolute_path_stays_out() {
        let dir = std::env::temp_dir().join(format!("melon-extract-abs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let outside = dir.join("outside.txt");
        let jar = dir.join("evil.jar");
        {
            let file = fs::File::create(&jar).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let opt = zip::write::SimpleFileOptions::default();
            let evil = format!(
                "assets/minecraft/{}",
                outside.to_string_lossy().replace('\\', "/")
            );
            zip.start_file(evil, opt).unwrap();
            zip.write_all(b"escaped").unwrap();
            zip.start_file("assets/minecraft/lang/en_us.json", opt)
                .unwrap();
            zip.write_all(b"{}").unwrap();
            zip.finish().unwrap();
        }
        let dest = dir.join("dest");
        fs::create_dir_all(&dest).unwrap();
        extract_jar_assets(&jar, &dest, &|_| {}).unwrap();
        assert!(
            !outside.exists(),
            "an entry was written outside the destination"
        );
        assert!(dest.join("lang/en_us.json").is_file());
        let _ = fs::remove_dir_all(dir);
    }
}
