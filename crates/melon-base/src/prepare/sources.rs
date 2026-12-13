//! Where a client jar of a Minecraft version already lives.

use crate::home::VERSION;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// A client jar plus optional asset index/objects from an official layout.
#[derive(Clone, Debug)]
pub struct Found {
    pub label: String,
    pub jar: PathBuf,
    /// The Minecraft version the jar is, by its path or the `version.json` inside it; `None`
    /// when neither tells.
    pub version: Option<String>,
    pub asset_index: Option<PathBuf>,
    pub objects: PathBuf,
}

/// [`scan_release`] of [`VERSION`], the version this client reads.
#[must_use]
pub fn scan(home: &Path) -> Option<Found> {
    scan_release(home, VERSION)
}

/// The best client jar of `version` we can see, official layout preferred (it has the index);
/// else a jar that names no version (its hash decides what it is). Never another version's.
#[must_use]
pub fn scan_release(home: &Path, version: &str) -> Option<Found> {
    scan_for(home, version).or_else(|| unnamed(home).into_iter().find(|f| f.version.is_none()))
}

/// The best client jar of `version` we can see, official layout preferred (it has the index).
#[must_use]
pub fn scan_for(home: &Path, version: &str) -> Option<Found> {
    let mut hits = beside_melon(home, version);
    hits.extend(
        unnamed(home)
            .into_iter()
            .filter(|f| f.version.as_deref() == Some(version)),
    );
    hits.extend(known_installs(version));
    hits.sort_by_key(|f| {
        let stem = f.jar.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        (f.asset_index.is_none(), stem != version)
    });
    hits.into_iter().next()
}

/// The Minecraft releases whose client jar is on this computer, beside Melon, in its cache or
/// in a launcher's folder, newest first: what [`scan_for`] would find a jar of. Releases only
/// (`26.4`, `1.21.1`), no snapshots. Reads many folders: not for every frame.
#[must_use]
pub fn local_releases(home: &Path) -> Vec<String> {
    let mut folders = melon_folders(home).to_vec();
    folders.push(crate::home::minecraft_cache(home));
    let roots: Vec<PathBuf> = launcher_roots().into_iter().map(|(_, root)| root).collect();
    releases_in(&folders, &roots)
}

/// The releases with a client jar loose in or in the official layout of `folders`, or in any
/// layout a launcher keeps under `roots`; newest first, each once.
fn releases_in(folders: &[PathBuf], roots: &[PathBuf]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for folder in folders {
        found.extend(loose_releases(folder));
        found.extend(versions_in(folder));
    }
    for root in roots {
        found.extend(versions_in(root));
        found.extend(versions_in(&root.join("meta")));
        for instance in children(&root.join("instances")) {
            for dir in [
                instance.join(".minecraft"),
                instance.join("minecraft"),
                instance,
            ] {
                found.extend(versions_in(&dir));
            }
        }
        let libraries = root.join("libraries");
        for (dir, jar) in [
            ("com/mojang/minecraft", "minecraft-{}-client.jar"),
            ("net/minecraft/client", "client-{}.jar"),
        ] {
            for path in children(&libraries.join(dir)) {
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if path.join(jar.replace("{}", name)).is_file() {
                    found.push(name.to_owned());
                }
            }
        }
    }
    found.retain(|name| crate::home::release_folder(name).is_some());
    found.sort_by_key(|name| std::cmp::Reverse(release_order(name)));
    found.dedup();
    found
}

/// `26.4.jar`, `minecraft-26.4-client.jar` and the `client.jar` whose `version.json` names a
/// release, in `folder`.
fn loose_releases(folder: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for path in children(folder) {
        let Some(stem) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|_| path.extension().is_some_and(|e| e == "jar") && path.is_file())
        else {
            continue;
        };
        let named = stem
            .strip_prefix("minecraft-")
            .and_then(|rest| rest.strip_suffix("-client"))
            .unwrap_or(stem);
        if crate::home::release_folder(named).is_some() {
            out.push(named.to_owned());
        } else if stem == "client" {
            out.extend(version_inside(&path));
        }
    }
    out
}

/// The releases with a jar under `root/versions`: `<id>/<id>.jar`, and loader copies
/// `<id>-<loader>/<id>-<loader>.jar` for `<id>`.
fn versions_in(root: &Path) -> Vec<String> {
    children(&root.join("versions"))
        .into_iter()
        .filter_map(|dir| {
            let name = dir.file_name()?.to_str()?;
            dir.join(format!("{name}.jar")).is_file().then_some(())?;
            let release = name.split('-').next()?;
            crate::home::release_folder(release).map(str::to_owned)
        })
        .collect()
}

/// The entries of `dir`; none when it can't be read.
fn children(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect()
}

/// A release's numbers, to order releases (`26.10` after `26.4`).
fn release_order(name: &str) -> Vec<u64> {
    name.split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

/// The folders beside Melon: its home, its executable's and the current one.
fn melon_folders(home: &Path) -> [PathBuf; 3] {
    [
        home.to_path_buf(),
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from(".")),
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    ]
}

fn beside_melon(home: &Path, version: &str) -> Vec<Found> {
    let mut out = Vec::new();
    let names = [
        format!("{version}.jar"),
        format!("minecraft-{version}-client.jar"),
    ];
    let mut folders = melon_folders(home).to_vec();
    folders.insert(1, home.join("minecraft").join("versions").join(version));
    for folder in folders {
        for name in &names {
            let jar = folder.join(name);
            if jar.is_file() {
                out.push(loose(&folder, jar, version, "Melon folder"));
            }
        }
        if let Some(found) = official_version(&folder, version, "Melon folder") {
            out.push(found);
        }
    }
    out
}

/// `client.jar` beside Melon, with the version its `version.json` names.
fn unnamed(home: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    for folder in melon_folders(home) {
        let jar = folder.join("client.jar");
        if jar.is_file() {
            let version = version_inside(&jar);
            let mut found = loose(&folder, jar, "", "Melon folder");
            found.version = version;
            out.push(found);
        }
    }
    out
}

/// Where launchers keep their instances on this OS besides the XDG places.
#[cfg(target_os = "macos")]
fn platform_roots(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let support = home.join("Library/Application Support");
    vec![
        ("the official launcher", support.join("minecraft")),
        ("Prism Launcher", support.join("PrismLauncher")),
        ("Modrinth App", support.join("ModrinthApp")),
        ("XMCL", support.join("xmcl")),
    ]
}

/// Where launchers keep their instances on this OS besides the XDG places.
#[cfg(windows)]
fn platform_roots(_home: &Path) -> Vec<(&'static str, PathBuf)> {
    let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) else {
        return Vec::new();
    };
    vec![
        ("the official launcher", appdata.join(".minecraft")),
        ("Prism Launcher", appdata.join("PrismLauncher")),
        ("Modrinth App", appdata.join("ModrinthApp")),
        ("XMCL", appdata.join(".minecraftx")),
        ("XMCL", appdata.join("xmcl")),
    ]
}

/// Where launchers keep their instances on this OS besides the XDG places.
#[cfg(not(any(target_os = "macos", windows)))]
fn platform_roots(_home: &Path) -> Vec<(&'static str, PathBuf)> {
    Vec::new()
}

/// The folders of the launchers on this computer, each with its name.
fn launcher_roots() -> Vec<(&'static str, PathBuf)> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let Some(home) = home else {
        return Vec::new();
    };
    let data =
        std::env::var_os("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from);
    let config =
        std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    let mut roots: Vec<(&'static str, PathBuf)> = vec![
        ("the official launcher", home.join(".minecraft")),
        (
            "the official launcher",
            home.join(".var/app/com.mojang.Minecraft/.minecraft"),
        ),
        ("Prism Launcher", data.join("PrismLauncher")),
        (
            "Prism Launcher",
            home.join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher"),
        ),
        ("MultiMC", data.join("multimc")),
        ("Modrinth App", data.join("ModrinthApp")),
        ("Modrinth App", data.join("com.modrinth.theseus")),
        (
            "Modrinth App",
            home.join(".var/app/com.modrinth.ModrinthApp/data/ModrinthApp"),
        ),
        ("ATLauncher", data.join("atlauncher")),
        ("XMCL", home.join(".minecraftx")),
        ("XMCL", data.join("xmcl")),
        ("XMCL", config.join("xmcl")),
    ];
    roots.extend(platform_roots(&home));
    roots
}

fn known_installs(version: &str) -> Vec<Found> {
    let mut out = Vec::new();
    for (label, root) in launcher_roots() {
        out.extend(scan_root(&root, version, label));
    }
    out
}

/// Official `versions/<id>/<id>.jar`, Modrinth `meta/versions/` and Prism maven jars of
/// `version` under `root`.
fn scan_root(root: &Path, version: &str, label: &str) -> Vec<Found> {
    let mut out = version_jars(root, &[root], version, label);
    let meta = root.join("meta");
    out.extend(version_jars(&meta, &[&meta], version, label));
    let maven = root
        .join("libraries/com/mojang/minecraft")
        .join(version)
        .join(format!("minecraft-{version}-client.jar"));
    if maven.is_file() {
        out.push(loose(root, maven, version, label));
    }
    let atlauncher = root
        .join("libraries/net/minecraft/client")
        .join(version)
        .join(format!("client-{version}.jar"));
    if atlauncher.is_file() {
        out.push(loose(root, atlauncher, version, label));
    }
    out.extend(instance_jars(root, version, label));
    out
}

fn official_version(root: &Path, version: &str, label: &str) -> Option<Found> {
    let jar = root
        .join("versions")
        .join(version)
        .join(format!("{version}.jar"));
    jar.is_file()
        .then(|| found_at(&[root], jar, version, label))
}

/// Vanilla `versions/26.4/26.4.jar` and loader copies `26.4-<loader>/` under `root`, their
/// index from the first of `assets` that has one.
fn version_jars(root: &Path, assets: &[&Path], version: &str, label: &str) -> Vec<Found> {
    let mut out = Vec::new();
    let prefix = format!("{version}-");
    let Ok(entries) = fs::read_dir(root.join("versions")) else {
        return out;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name == version || name.starts_with(&prefix))
        .collect();
    // The vanilla folder before the loader copies.
    names.sort_by_key(|name| name != version);
    for name in names {
        let jar = root
            .join("versions")
            .join(&name)
            .join(format!("{name}.jar"));
        if jar.is_file() {
            out.push(found_at(assets, jar, version, label));
        }
    }
    out
}

/// Prism/MultiMC/XMCL: `instances/<id>/.minecraft`, the index from the instance or else the
/// launcher's shared `assets/`.
fn instance_jars(root: &Path, version: &str, label: &str) -> Vec<Found> {
    let Ok(entries) = fs::read_dir(root.join("instances")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        for dir in [path.join(".minecraft"), path.join("minecraft"), path] {
            out.extend(version_jars(&dir, &[&dir, root], version, label));
        }
    }
    out
}

/// `jar` of `version`, with the index of the first of `roots` that has one.
fn found_at(roots: &[&Path], jar: PathBuf, version: &str, label: &str) -> Found {
    let named = named_index(&jar);
    let indexed = roots.iter().find_map(|root| {
        let dir = root.join("assets/indexes");
        let index = named
            .as_ref()
            .map(|id| dir.join(format!("{id}.json")))
            .filter(|path| path.is_file())
            .or_else(|| newest_index(root))?;
        Some((index, root.join("assets/objects")))
    });
    let fallback = || {
        roots
            .first()
            .map_or_else(PathBuf::new, |r| r.join("assets/objects"))
    };
    let (asset_index, objects) = match indexed {
        Some((index, objects)) => (Some(index), objects),
        None => (None, fallback()),
    };
    Found {
        label: label.into(),
        jar,
        version: Some(version.into()),
        asset_index,
        objects,
    }
}

/// The asset index the version file beside `jar` names (`assetIndex.id`), through the
/// version a loader profile inherits from.
fn named_index(jar: &Path) -> Option<String> {
    let read = |path: PathBuf| -> Option<serde_json::Value> {
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    };
    let file = read(jar.with_extension("json"))?;
    if let Some(id) = file["assetIndex"]["id"].as_str() {
        return super::extract::contained(id)
            .is_some()
            .then(|| id.to_owned());
    }
    let parent = file["inheritsFrom"].as_str()?;
    super::extract::contained(parent)?;
    let versions = jar.parent()?.parent()?;
    let file = read(versions.join(parent).join(format!("{parent}.json")))?;
    let id = file["assetIndex"]["id"].as_str()?;
    super::extract::contained(id)
        .is_some()
        .then(|| id.to_owned())
}

/// The `id` of the `version.json` Mojang puts in every client jar.
fn version_inside(jar: &Path) -> Option<String> {
    let mut zip = zip::ZipArchive::new(fs::File::open(jar).ok()?).ok()?;
    let mut text = String::new();
    zip.by_name("version.json")
        .ok()?
        .take(64 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    let file: serde_json::Value = serde_json::from_str(&text).ok()?;
    file["id"].as_str().map(str::to_owned)
}

/// The release a jar's name says it is: `26.4.jar`, `minecraft-26.4-client.jar`,
/// `client-26.4.jar`, or `26.4-<loader>.jar` of a loader copy.
fn named_version(jar: &Path) -> Option<&str> {
    let stem = jar.file_stem()?.to_str()?;
    let name = stem
        .strip_prefix("minecraft-")
        .and_then(|rest| rest.strip_suffix("-client"))
        .or_else(|| stem.strip_prefix("client-"))
        .unwrap_or_else(|| stem.split('-').next().unwrap_or(stem));
    crate::home::release_folder(name)
}

/// The newest index in `root/assets/indexes`: the highest number (`34`
/// after `5`), names like `1.12` or `legacy` before any.
fn newest_index(root: &Path) -> Option<PathBuf> {
    let dir = root.join("assets/indexes");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort_by_key(|p| index_order(p));
    files.pop()
}

fn index_order(path: &Path) -> (Option<u32>, String) {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    (stem.parse().ok(), stem.to_owned())
}

/// A jar the player picked: look for an official `assets/` tree next to it.
#[must_use]
pub fn from_jar(jar: PathBuf) -> Found {
    let folder = jar.parent().unwrap_or(Path::new(".")).to_path_buf();
    let root = folder
        .parent()
        .and_then(|versions| {
            versions
                .file_name()
                .is_some_and(|n| n == "versions")
                .then(|| versions.parent().unwrap_or(versions).to_path_buf())
        })
        .unwrap_or(folder.clone());
    let version = version_inside(&jar).or_else(|| named_version(&jar).map(str::to_owned));
    let mut found = found_at(&[&root, &folder], jar, "", "chosen file");
    found.version = version;
    found.objects = root.join("assets/objects");
    found
}

/// The `assets/` folders of `found`'s launcher and the others on this computer, whichever
/// version they have: their objects need not be downloaded again.
pub(super) fn asset_dirs(found: Option<&Found>) -> Vec<PathBuf> {
    let launchers = launcher_roots()
        .into_iter()
        .flat_map(|(_, root)| [root.join("assets"), root.join("meta/assets")]);
    found
        .and_then(|f| f.objects.parent().map(Path::to_path_buf))
        .into_iter()
        .chain(launchers)
        .collect()
}

fn loose(folder: &Path, jar: PathBuf, version: &str, label: &str) -> Found {
    Found {
        label: label.into(),
        jar,
        version: Some(version.into()),
        asset_index: newest_index(folder),
        objects: folder.join("assets/objects"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::VERSION;
    use std::fs;
    use std::io::Write;

    #[test]
    fn the_newest_index_is_the_highest_number() {
        let root = scratch("indexes");
        let dir = root.join("assets/indexes");
        fs::create_dir_all(&dir).unwrap();
        for name in ["5", "34", "1.12", "legacy", "29"] {
            fs::write(dir.join(format!("{name}.json")), "{}").unwrap();
        }
        assert_eq!(newest_index(&root), Some(dir.join("34.json")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_jar_next_to_home_is_found() {
        let dir = scratch("beside");
        let jar = dir.join(format!("{VERSION}.jar"));
        fs::write(&jar, b"pk").unwrap();
        let hits = beside_melon(&dir, VERSION);
        assert!(hits.iter().any(|f| f.jar == jar));
        let _ = fs::remove_dir_all(dir);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "melon-src-{name}-{}-{}",
            std::process::id(),
            name.len()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_version(root: &Path, id: &str) -> PathBuf {
        write_version_file(root, id, &serde_json::json!({"id": id}))
    }

    fn write_version_file(root: &Path, id: &str, file: &serde_json::Value) -> PathBuf {
        let dir = root.join("versions").join(id);
        fs::create_dir_all(&dir).unwrap();
        let jar = dir.join(format!("{id}.jar"));
        fs::write(&jar, b"pk").unwrap();
        fs::write(dir.join(format!("{id}.json")), file.to_string()).unwrap();
        jar
    }

    fn write_indexes(root: &Path, names: &[&str]) {
        let dir = root.join("assets/indexes");
        fs::create_dir_all(&dir).unwrap();
        for name in names {
            fs::write(dir.join(format!("{name}.json")), b"{}").unwrap();
        }
    }

    #[test]
    fn the_modrinth_app_keeps_jars_under_meta_versions() {
        let root = scratch("modrinth");
        let jar = write_version(&root.join("meta"), VERSION);
        fs::create_dir_all(root.join("meta/assets/indexes")).unwrap();
        fs::write(root.join("meta/assets/indexes/26.json"), b"{}").unwrap();
        let hits = scan_root(&root, VERSION, "Modrinth App");
        assert!(
            hits.iter().any(|f| f.jar == jar && f.asset_index.is_some()),
            "{hits:?}"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_modrinth_loader_profile_is_found_when_vanilla_is_missing() {
        let root = scratch("modrinth-loader");
        let jar = write_version(&root.join("meta"), &format!("{VERSION}-0.19.5"));
        let hits = scan_root(&root, VERSION, "Modrinth App");
        assert!(hits.iter().any(|f| f.jar == jar), "{hits:?}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn xmcl_uses_the_official_versions_layout() {
        let root = scratch("xmcl");
        let jar = write_version(&root, VERSION);
        let hits = scan_root(&root, VERSION, "XMCL");
        assert!(hits.iter().any(|f| f.jar == jar), "{hits:?}");
        let instance = write_version(&root.join("instances/Minecraft"), VERSION);
        let hits = scan_root(&root, VERSION, "XMCL");
        assert!(hits.iter().any(|f| f.jar == instance), "{hits:?}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_chosen_jar_uses_the_versions_tree_beside_it() {
        let root = scratch("picked");
        fs::create_dir_all(root.join("assets/indexes")).unwrap();
        fs::write(root.join("assets/indexes/26.json"), b"{}").unwrap();
        let jar = write_version(&root, VERSION);
        let found = from_jar(jar.clone());
        assert_eq!(found.jar, jar);
        assert_eq!(found.label, "chosen file");
        assert!(found.asset_index.is_some(), "{found:?}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn each_version_takes_the_index_its_version_file_names() {
        let root = scratch("two-versions");
        write_indexes(&root, &["34", "36"]);
        let index = |id: &str| serde_json::json!({"id": id, "assetIndex": {"id": id}});
        let old = write_version_file(&root, "26.3", &index("34"));
        let new = write_version_file(&root, "26.4", &index("36"));
        let hits = scan_root(&root, "26.3", "XMCL");
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].jar, old);
        assert_eq!(hits[0].version.as_deref(), Some("26.3"));
        assert_eq!(
            hits[0].asset_index,
            Some(root.join("assets/indexes/34.json"))
        );
        let hits = scan_root(&root, "26.4", "XMCL");
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].jar, new);
        assert_eq!(
            hits[0].asset_index,
            Some(root.join("assets/indexes/36.json"))
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_loader_copy_takes_the_index_of_the_version_it_inherits() {
        let root = scratch("loader-index");
        write_indexes(&root, &["34", "36"]);
        write_version_file(
            &root,
            "26.3",
            &serde_json::json!({"id": "26.3", "assetIndex": {"id": "34"}}),
        );
        let fabric = write_version_file(
            &root,
            "26.3-fabric",
            &serde_json::json!({"id": "26.3-fabric", "inheritsFrom": "26.3"}),
        );
        fs::remove_file(root.join("versions/26.3/26.3.jar")).unwrap();
        let hits = scan_root(&root, "26.3", "Modrinth App");
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].jar, fabric);
        assert_eq!(
            hits[0].asset_index,
            Some(root.join("assets/indexes/34.json"))
        );
        assert!(
            scan_root(&root, "26.30", "Modrinth App").is_empty(),
            "26.3- is no 26.30"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_instance_uses_the_launchers_shared_assets() {
        let root = scratch("xmcl-shared");
        write_indexes(&root, &["36"]);
        let jar = write_version_file(
            &root.join("instances/Minecraft"),
            "26.4",
            &serde_json::json!({"id": "26.4", "assetIndex": {"id": "36"}}),
        );
        let hits = scan_root(&root, "26.4", "XMCL");
        let hit = hits.iter().find(|f| f.jar == jar).expect("instance jar");
        assert_eq!(hit.asset_index, Some(root.join("assets/indexes/36.json")));
        assert_eq!(hit.objects, root.join("assets/objects"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_name_or_the_version_json_inside_says_the_version() {
        for (name, version) in [
            ("26.4.jar", Some("26.4")),
            ("26.3.jar", Some("26.3")),
            ("minecraft-26.4-client.jar", Some("26.4")),
            ("client-26.3.jar", Some("26.3")),
            ("26.4-fabric.jar", Some("26.4")),
            ("1.19.1.jar", Some("1.19.1")),
            ("client.jar", None),
            ("minecraft-client.jar", None),
            ("my-26.4.jar", None),
        ] {
            assert_eq!(named_version(Path::new(name)), version, "{name}");
        }
        let dir = scratch("inside");
        let jar = dir.join("client.jar");
        let mut zip = zip::ZipWriter::new(fs::File::create(&jar).unwrap());
        zip.start_file("version.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(br#"{"id": "26.3", "protocol_version": 775}"#)
            .unwrap();
        zip.finish().unwrap();
        assert_eq!(version_inside(&jar).as_deref(), Some("26.3"));
        assert_eq!(from_jar(jar).version.as_deref(), Some("26.3"));
        let named = write_version(&dir, "26.4");
        assert_eq!(from_jar(named).version.as_deref(), Some("26.4"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_releases_found_here_are_listed_newest_first() {
        let melon = scratch("local-melon");
        let launcher = scratch("local-launcher");
        fs::write(melon.join("26.3.jar"), b"pk").unwrap();
        fs::write(melon.join("minecraft-1.21.1-client.jar"), b"pk").unwrap();
        fs::write(melon.join("notes-26.9.jar"), b"pk").unwrap();
        fs::write(melon.join("26.8.txt"), b"x").unwrap();
        write_version(&launcher, "26.4");
        write_version(&launcher, "26.10-fabric");
        write_version(&launcher, "26w14a");
        write_version(&launcher.join("instances/Survival/.minecraft"), "26.2");
        // A version folder without its jar holds no client.
        fs::create_dir_all(launcher.join("versions/26.9")).unwrap();
        let maven = launcher.join("libraries/com/mojang/minecraft/26.1");
        fs::create_dir_all(&maven).unwrap();
        fs::write(maven.join("minecraft-26.1-client.jar"), b"pk").unwrap();
        // Found twice: listed once.
        write_version(&launcher.join("meta"), "26.4");
        let found = releases_in(
            std::slice::from_ref(&melon),
            std::slice::from_ref(&launcher),
        );
        assert_eq!(
            found,
            ["26.10", "26.4", "26.3", "26.2", "26.1", "1.21.1"],
            "no snapshot, no folder without a jar"
        );
        assert_eq!(releases_in(&[], &[]), Vec::<String>::new());
        let _ = fs::remove_dir_all(melon);
        let _ = fs::remove_dir_all(launcher);
    }

    #[test]
    fn a_loose_jar_counts_only_for_its_version() {
        let dir = scratch("loose-versions");
        let old = dir.join("26.3.jar");
        fs::write(&old, b"pk").unwrap();
        let new = dir.join("minecraft-26.4-client.jar");
        fs::write(&new, b"pk").unwrap();
        let hits = beside_melon(&dir, "26.3");
        assert!(hits.iter().any(|f| f.jar == old), "{hits:?}");
        assert!(hits.iter().all(|f| f.jar != new), "{hits:?}");
        let hits = beside_melon(&dir, "26.4");
        assert!(
            hits.iter()
                .any(|f| f.jar == new && f.version.as_deref() == Some("26.4")),
            "{hits:?}"
        );
        assert!(hits.iter().all(|f| f.jar != old), "{hits:?}");
        let _ = fs::remove_dir_all(dir);
    }
}
