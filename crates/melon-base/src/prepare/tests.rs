use super::*;
use crate::util::crypto::hash::sha1_hex;
use std::io::Write;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("melon-prepare-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A jar with English, one texture and the pack icon; its SHA-1.
fn small_jar(path: &Path) -> String {
    let file = fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let opt = zip::write::SimpleFileOptions::default();
    zip.start_file("assets/minecraft/lang/en_us.json", opt)
        .unwrap();
    zip.write_all(br#"{"menu.game":"Game"}"#).unwrap();
    zip.start_file("assets/minecraft/textures/block/stone.png", opt)
        .unwrap();
    zip.write_all(&[0u8; 8]).unwrap();
    zip.start_file("pack.png", opt).unwrap();
    zip.write_all(b"icon").unwrap();
    zip.finish().unwrap();
    sha1_file(path).unwrap()
}

/// An object store under `dir` with `files`, and the index naming them plus
/// one more it lacks.
fn store_with(dir: &Path, files: &[(&str, &[u8])], lacking: &str) -> (Stores, Index) {
    let mut objects = serde_json::Map::new();
    for (name, bytes) in files {
        let hash = sha1_hex(bytes);
        let path = dir.join("objects").join(&hash[..2]).join(&hash);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        objects.insert(
            format!("minecraft/{name}"),
            serde_json::json!({"hash": hash, "size": bytes.len()}),
        );
    }
    objects.insert(
        format!("minecraft/{lacking}"),
        serde_json::json!({"hash": "f".repeat(40), "size": 9}),
    );
    let index = dir.join("indexes/34.json");
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    fs::write(
        &index,
        serde_json::json!({ "objects": objects }).to_string(),
    )
    .unwrap();
    (
        Stores::new(dir.join("cache"), [dir.to_path_buf()]),
        Index::read(&index).unwrap(),
    )
}

#[test]
fn a_jar_with_one_texture_extracts_into_assets() {
    let dir = scratch("jar");
    let jar = dir.join("26.3.jar");
    let sha = small_jar(&jar);
    let assets = dir.join("assets");
    let missing = finish(&jar, &sha, VERSION, None, &Located::new(), &assets, &|_| {}).unwrap();
    assert_eq!(missing, None);
    assert!(
        assets.join("minecraft/lang/en_us.json").is_file(),
        "lang missing"
    );
    assert!(home::is_prepared_at(&assets));
    assert_eq!(
        fs::read(home::vanilla_icon(&assets)).unwrap(),
        b"icon",
        "the jar's root pack.png beside the tree"
    );
    assert!(!assets.join("minecraft/pack.png").exists());
    assert!(!is_complete(&assets), "no index: the sounds are missing");
    assert_eq!(prepared_jar(&assets), Some(jar));
    assert!(!is_stale_for(&assets, Some(&sha)));
    assert!(is_stale_for(&assets, Some(&"0".repeat(40))));
    let _ = fs::remove_dir_all(dir);
}

/// A download that stopped half way leaves a playable tree the launcher
/// must still prepare again (the 26.3 sounds were silent for that).
#[test]
fn a_tree_with_objects_missing_is_not_complete() {
    let dir = scratch("partial");
    let jar = dir.join("client.jar");
    let sha = small_jar(&jar);
    let (stores, index) = store_with(
        &dir.join("launcher"),
        &[("sounds/random/click_stereo.ogg", b"click")],
        "sounds/step/grass1.ogg",
    );
    let located = stores.locate(&index);
    let assets = dir.join("assets");
    let missing = finish(
        &jar,
        &sha,
        VERSION,
        Some(&index),
        &located,
        &assets,
        &|_| {},
    )
    .unwrap();
    assert_eq!(missing, Some(1));
    assert!(home::is_prepared_at(&assets));
    assert!(!is_complete(&assets), "step/grass1 is not there");
    assert_eq!(
        fs::read(assets.join("minecraft/sounds/random/click_stereo.ogg")).unwrap(),
        b"click"
    );
    let _ = fs::remove_dir_all(dir);
}

/// Preparing again from the same jar adds what was missing without
/// unzipping the jar again.
#[test]
fn a_tree_from_the_same_jar_is_kept_and_completed() {
    let dir = scratch("keep");
    let jar = dir.join("client.jar");
    let sha = small_jar(&jar);
    let launcher = dir.join("launcher");
    let (stores, index) = store_with(&launcher, &[("sounds.json", b"{}")], "sounds/a.ogg");
    let assets = dir.join("assets");
    let first = finish(
        &jar,
        &sha,
        VERSION,
        Some(&index),
        &stores.locate(&index),
        &assets,
        &|_| {},
    );
    assert_eq!(first.unwrap(), Some(1));
    let left_over = assets.join("minecraft/kept.txt");
    fs::write(&left_over, b"x").unwrap();

    let (stores, index) = store_with(
        &launcher,
        &[("sounds.json", b"{}"), ("sounds/a.ogg", b"ogg-data!")],
        "sounds/never.ogg",
    );
    let index = Index {
        objects: index
            .objects
            .into_iter()
            .filter(|o| o.rel != Path::new("sounds/never.ogg"))
            .collect(),
    };
    let again = finish(
        &jar,
        &sha,
        VERSION,
        Some(&index),
        &stores.locate(&index),
        &assets,
        &|_| {},
    );
    assert_eq!(again.unwrap(), Some(0));
    assert!(is_complete(&assets));
    assert!(left_over.is_file(), "the tree was unzipped again");
    assert!(assets.join("minecraft/sounds/a.ogg").is_file());

    // Another jar: the tree is made anew.
    let other = dir.join("other.jar");
    small_jar(&other);
    let other_sha = sha1_hex(b"another jar");
    finish(
        &other,
        &other_sha,
        VERSION,
        Some(&index),
        &stores.locate(&index),
        &assets,
        &|_| {},
    )
    .unwrap();
    assert!(!left_over.exists());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_jar_that_matches_mojangs_hash_is_used_and_offline_one_unchecked() {
    let dir = scratch("settle");
    let jar = dir.join("client.jar");
    let sha = small_jar(&jar);
    let version = |client_sha: &str| -> meta::Version {
        serde_json::from_value(serde_json::json!({
            "downloads": {"client": {"url": "http://127.0.0.1:1/jar", "sha1": client_sha}},
            "assetIndex": {"id": "34", "url": "http://127.0.0.1:1/i", "sha1": "a".repeat(40)},
        }))
        .unwrap()
    };
    let found = || Some(from_jar(jar.clone()));
    let (used, used_sha) =
        settle_jar(&dir, found(), VERSION, Some(&version(&sha)), &|_| {}).unwrap();
    assert_eq!((used.jar, used_sha), (jar.clone(), sha.clone()));
    let (used, _) = settle_jar(&dir, found(), VERSION, None, &|_| {}).unwrap();
    assert_eq!(used.jar, jar);
    // Not Mojang's, and Mojang's can't be fetched here.
    assert!(
        settle_jar(
            &dir,
            found(),
            VERSION,
            Some(&version(&"0".repeat(40))),
            &|_| {}
        )
        .is_err()
    );
    assert!(settle_jar(&dir, None, VERSION, None, &|_| {}).is_err());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn extracting_one_version_leaves_a_sibling_version() {
    let dir = scratch("jar-sib");
    let jar = dir.join("client.jar");
    let sha = small_jar(&jar);
    let base = scratch("assets-sib");
    let v263 = home::version_assets(&base, "26.3");
    let current = home::version_assets(&base, home::VERSION);
    let v119 = home::version_assets(&base, "1.19.1");
    let none = Located::new();
    finish(&jar, &sha, "26.3", None, &none, &v263, &|_| {}).unwrap();
    let kept = v263.join("minecraft/textures/block/kept.png");
    fs::write(&kept, b"26.3").unwrap();
    fs::create_dir_all(v119.join("minecraft/textures")).unwrap();
    fs::create_dir_all(v119.join("minecraft/lang")).unwrap();
    fs::write(v119.join("minecraft/lang/en_us.json"), "{}").unwrap();
    fs::write(home::prepared_marker(&v119), "1.19.1").unwrap();
    finish(&jar, &sha, home::VERSION, None, &none, &current, &|_| {}).unwrap();
    assert!(
        home::is_prepared_at(&v263),
        "26.3 must stay after this version's extract"
    );
    assert_eq!(fs::read(&kept).unwrap(), b"26.3", "26.3's tree untouched");
    assert!(home::is_prepared_at(&current));
    assert!(
        home::is_prepared_at(&v119),
        "1.19.1 must stay after this version's extract"
    );
    assert_ne!(v263, current);
    // Each folder is checked against its own release, known to this client or not.
    assert!(!is_stale_for(&v263, Some(&sha)), "26.3 is still recognized");
    assert!(!is_stale_for(&current, Some(&sha)));
    // The client reads its own version's tree only.
    assert_eq!(home::prepared_assets(&base), current);
    let _ = fs::remove_dir_all(dir);
    let _ = fs::remove_dir_all(base);
}

/// A jar of one version never lands in another version's folder.
#[test]
fn a_tree_goes_to_its_versions_folder() {
    let base = Path::new("/tmp/melon-assets");
    let v264 = home::version_assets(base, "26.4");
    let v263 = home::version_assets(base, "26.3");
    assert_eq!(version_dir(&v264, "26.4"), v264);
    assert_eq!(version_dir(&v263, "26.3"), v263);
    assert_eq!(version_dir(&v264, "26.3"), v263);
    assert_eq!(version_dir(&v263, "26.4"), v264);
    assert_eq!(version_dir(&base.join("1.19.1"), "26.3"), v263);
    // A folder named for no version is the player's own: used as it is.
    assert_eq!(version_dir(base, "26.3"), base);
    assert_eq!(version_dir(&base.join("mine"), "26.4"), base.join("mine"));
}

#[test]
fn a_tree_of_another_version_than_its_folder_is_stale() {
    let dir = scratch("marker-version");
    let jar = dir.join("client.jar");
    let sha = small_jar(&jar);
    let base = dir.join("assets");
    let v264 = home::version_assets(&base, "26.4");
    let v263 = home::version_assets(&base, "26.3");
    finish(&jar, &sha, "26.3", None, &Located::new(), &v264, &|_| {}).unwrap();
    assert!(
        is_stale_for(&v264, Some(&sha)),
        "26.3 tree in the 26.4 folder"
    );
    finish(&jar, &sha, "26.3", None, &Located::new(), &v263, &|_| {}).unwrap();
    assert!(!is_stale_for(&v263, Some(&sha)), "26.3 in its own folder");
    assert_eq!(prepared_version(&v263).as_deref(), Some("26.3"));
    assert_eq!(prepared_version(&dir.join("none")), None);
    // Another version's tree never counts as this version's.
    assert!(!is_prepared_for(&v263, VERSION));
    assert!(!is_prepared_for(&dir.join("none"), "26.3"));
    assert_eq!(
        is_prepared_for(&v263, "26.3"),
        home::is_prepared_at(&v263),
        "its own version, once complete"
    );
    // A folder named for no release is the one this client reads: its version only.
    let flat = dir.join("flat");
    finish(&jar, &sha, VERSION, None, &Located::new(), &flat, &|_| {}).unwrap();
    assert!(!is_stale_for(&flat, Some(&sha)));
    finish(&jar, &sha, "26.3", None, &Located::new(), &flat, &|_| {}).unwrap();
    assert!(
        is_stale_for(&flat, Some(&sha)),
        "not what this client reads"
    );
    let _ = fs::remove_dir_all(dir);
}

/// Preparing again for another version never keeps the tree of the first.
#[test]
fn a_tree_of_another_version_is_made_anew() {
    let dir = scratch("anew");
    let jar = dir.join("client.jar");
    let sha = small_jar(&jar);
    let flat = dir.join("flat");
    finish(&jar, &sha, "26.3", None, &Located::new(), &flat, &|_| {}).unwrap();
    let left_over = flat.join("minecraft/kept.txt");
    fs::write(&left_over, b"x").unwrap();
    finish(&jar, &sha, "26.3", None, &Located::new(), &flat, &|_| {}).unwrap();
    assert!(left_over.is_file(), "same version and jar: kept");
    finish(&jar, &sha, "26.4", None, &Located::new(), &flat, &|_| {}).unwrap();
    assert!(!left_over.exists(), "26.3's tree kept for 26.4");
    let _ = fs::remove_dir_all(dir);
}

/// A chosen or found jar that names another version is not prepared as this one.
#[test]
fn a_jar_of_another_version_is_not_used() {
    let found = |version: Option<&str>| Found {
        label: "chosen file".into(),
        jar: PathBuf::from("/x/client.jar"),
        version: version.map(str::to_owned),
        asset_index: None,
        objects: PathBuf::new(),
    };
    let said = std::cell::RefCell::new(Vec::new());
    let say = |line: String| said.borrow_mut().push(line);
    assert!(of_version(Some(found(Some("26.3"))), "26.4", &say).is_none());
    assert!(said.borrow()[0].contains("not 26.4"), "{said:?}");
    assert!(of_version(Some(found(Some("26.4"))), "26.4", &say).is_some());
    assert!(of_version(Some(found(Some("26.3"))), "26.3", &say).is_some());
    // Naming no version, its hash decides.
    assert!(of_version(Some(found(None)), "26.4", &say).is_some());
    assert!(of_version(None, "26.4", &say).is_none());
}

/// A version that is no folder name is refused before anything is fetched.
#[test]
fn a_version_that_is_no_folder_is_refused() {
    let dir = scratch("bad-version");
    for version in ["", "..", "26.4/../x"] {
        let result = gather_version(&dir, &dir.join("assets"), version, None, &|_| {});
        assert!(result.is_err(), "{version:?}");
    }
    assert!(!dir.join("assets").exists());
    let _ = fs::remove_dir_all(dir);
}

/// `complete` works on any release's folder, and refuses a tree of another version than its
/// folder's.
#[test]
fn completing_checks_the_folders_release() {
    let dir = scratch("complete-release");
    let jar = dir.join("client.jar");
    let sha = small_jar(&jar);
    let base = dir.join("assets");
    let v264 = home::version_assets(&base, "26.4");
    finish(&jar, &sha, "26.3", None, &Located::new(), &v264, &|_| {}).unwrap();
    let error = complete(&dir, &v264, &|_| {}).unwrap_err();
    assert!(error.contains("26.3"), "{error}");
    assert!(
        complete(&dir, &home::version_assets(&base, "26.2"), &|_| {}).is_err(),
        "not prepared"
    );
    let _ = fs::remove_dir_all(dir);
}

/// Every version's songs go to one folder beside the trees, from a store when it has them.
#[test]
fn songs_go_to_the_folder_all_versions_share() {
    let dir = scratch("songs");
    let (song, record) = ("sounds/music/game/ebb.ogg", "sounds/records/cat.ogg");
    let (stores, index) = store_with(&dir, &[(song, b"ogg")], record);
    assert!(index.objects.is_empty(), "no prepare takes them");
    let path = dir.join("indexes/34.json");
    assert!(Index::find(&path, song).unwrap().is_some());
    let songs = Index::music(&path).unwrap();
    let trees = ["26.3", "26.4.1"].map(|v| dir.join("assets").join(v));
    let files = trees.map(|tree| music_file(&tree, song).unwrap());
    assert_eq!(files[0], dir.join("assets/music").join(song));
    assert_eq!(files[0], files[1]);
    assert_eq!(music_file(&dir, "sounds/random/click.ogg"), None);
    let copy = || music::copy_music(&stores, &songs, &dir.join("assets/music")).unwrap();
    let (copied, left) = copy();
    assert_eq!((copied, left.len()), (1, 1));
    assert_eq!(fs::read(&files[0]).unwrap(), b"ogg");
    assert_eq!(copy().0, 0, "it is there");
    let _ = fs::remove_dir_all(dir);
}

/// Downloads ~230 MB: `cargo test -- --ignored gathers_a_real_client`.
#[test]
#[ignore = "downloads ~230 MB from Mojang"]
fn gathers_a_real_client() {
    let home = std::env::temp_dir().join("melon-gather-test");
    let out = home.join("assets").join(VERSION);
    let report = gather(&home, &out, None, &|p| eprintln!("{}", p.message)).expect("gather");
    assert_eq!(report.missing, Some(0));
    assert!(is_complete(&out));
    for rel in [
        "sounds.json",
        "sounds/random/click_stereo.ogg",
        "lang/de_de.json",
        "font/unifont.zip",
        "textures/gui/title/background/panorama_0.png",
    ] {
        assert!(out.join("minecraft").join(rel).is_file(), "{rel}");
    }
}
