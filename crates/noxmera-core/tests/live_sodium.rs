//! Opt-in, read-only inspection of user-selected local Sodium examples. Never launches Java.
#![cfg(feature = "mods")]
use noxmera_core::sodium_settings::{Profile, installed_minor};
use std::{fs, io::Read, path::PathBuf};

#[test]
#[ignore = "requires NOXMERA_SODIUM_INSTANCES pointing to a user-authorized local instances folder"]
fn inspect_local_sodium_versions_without_writing() {
    let root = PathBuf::from(
        std::env::var_os("NOXMERA_SODIUM_INSTANCES").expect("explicit reference folder required"),
    );
    let mut count = 0;
    for item in fs::read_dir(&root).unwrap() {
        let directory = item.unwrap().path();
        if !directory.is_dir() {
            continue;
        }
        let Some(minor) = installed_minor(&directory).unwrap() else {
            continue;
        };
        let path = directory.join("config/sodium-options.json");
        let previous = if path.is_file() {
            let mut bytes = Vec::new();
            fs::File::open(&path)
                .unwrap()
                .take(256 * 1024 + 1)
                .read_to_end(&mut bytes)
                .unwrap();
            Some(bytes)
        } else {
            None
        };
        let profile = previous
            .as_deref()
            .map(Profile::from_config)
            .transpose()
            .unwrap()
            .unwrap_or_default();
        let merged = profile
            .merge(previous.as_deref().unwrap_or_default(), minor)
            .unwrap();
        assert!(
            serde_json::from_slice::<serde_json::Value>(&merged)
                .unwrap()
                .is_object()
        );
        assert_eq!(previous, path.is_file().then(|| fs::read(&path).unwrap()));
        eprintln!(
            "{}: Sodium 0.{minor}, existing config={}",
            directory.file_name().unwrap().to_string_lossy(),
            previous.is_some()
        );
        count += 1;
    }
    assert!(
        count >= 7,
        "expected the seven prepared examples, found {count}"
    );
}
