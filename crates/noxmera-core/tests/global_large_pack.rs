//! Opt-in regression using read-only mod files from an existing large pack.
#![cfg(feature = "network")]

use noxmera_core::{Instance, InstanceStore, LauncherPaths, global, mod_catalog::DownloadControl};
use std::{fs, path::PathBuf};

#[test]
#[ignore = "Requires NOXMERA_GLOBAL_PACK_MODS; copies only JARs to an isolated temporary instance"]
fn real_large_pack_snapshot_streams_all_mods() {
    let source = PathBuf::from(
        std::env::var_os("NOXMERA_GLOBAL_PACK_MODS").expect("Set NOXMERA_GLOBAL_PACK_MODS"),
    );
    let temp = tempfile::tempdir().unwrap();
    let store = InstanceStore::new(LauncherPaths::new(temp.path()));
    store
        .create(&Instance::new("Large pack fixture".into(), "1.21.1".into()))
        .unwrap();
    let target = store.directory("Large pack fixture").unwrap().join("mods");
    fs::create_dir_all(&target).unwrap();
    let mut count = 0;
    let mut bytes = 0;
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.ends_with(".jar") && !name.ends_with(".jar.disabled") {
            continue;
        }
        let metadata = fs::symlink_metadata(entry.path()).unwrap();
        assert!(metadata.is_file() && !metadata.file_type().is_symlink());
        fs::copy(entry.path(), target.join(name)).unwrap();
        count += 1;
        bytes += metadata.len();
    }
    assert!(count > 0);
    let snapshot =
        global::snapshot(&store, "Large pack fixture", &DownloadControl::default()).unwrap();
    assert_eq!(snapshot.manifest.mods.len(), count);
    assert_eq!(
        snapshot
            .manifest
            .mods
            .iter()
            .map(|file| file.size)
            .sum::<u64>(),
        bytes
    );
    println!(
        "Global snapshot accepted {count} mods ({bytes} bytes); source read-only, no network or Minecraft launch"
    );
}
