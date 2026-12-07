//! Explicit Windows ZIP/JRE verification; uses disposable data and no Minecraft account.
#![cfg(all(feature = "network", target_os = "windows"))]
use noxmera_core::{
    LauncherPaths,
    java::{self, DownloadControl, JavaPhase, JavaProvider},
    minecraft::RuntimeRequirement,
};
use std::{
    os::windows::process::CommandExt,
    sync::{Arc, Mutex},
};

#[tokio::test]
#[ignore = "Downloads two Java 25 patches and runs -version in a disposable library"]
async fn live_windows_java_patch_selection_keeps_versions_independent() {
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let requirement = RuntimeRequirement {
        major: 25,
        architecture: std::env::consts::ARCH.into(),
    };
    let releases = java::available_releases(JavaProvider::Temurin, requirement)
        .await
        .unwrap();
    let latest = releases.first().unwrap().clone();
    let older = releases
        .iter()
        .find(|release| release.version.starts_with("25.0.1+"))
        .expect("Historical Temurin 25.0.1 should remain available")
        .clone();
    assert_ne!(latest.version, older.version);
    let mut executables = Vec::new();
    for release in [latest, older] {
        let version = release.version.clone();
        let installed = release
            .install(paths.clone(), DownloadControl::default(), Arc::new(|_| {}))
            .await
            .unwrap();
        let output = std::process::Command::new(&installed.executable)
            .arg("-version")
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(output.status.success());
        let reported = String::from_utf8_lossy(&output.stderr);
        assert!(
            reported.contains(version.split('+').next().unwrap()),
            "Selected {version}: {reported}"
        );
        println!(
            "Selected {version}: {}",
            reported.lines().next().unwrap_or_default()
        );
        executables.push(installed.executable);
    }
    assert_ne!(executables[0], executables[1]);
    let inventory = java::list_installations(&paths).unwrap();
    for executable in executables {
        assert!(executable.exists());
        assert!(
            inventory
                .iter()
                .any(|entry| entry.executable == executable && entry.managed_directory.is_some())
        );
    }
}

#[tokio::test]
#[ignore = "Contacts Mojang's official Windows Java 8 runtime catalog"]
async fn live_windows_mojang_legacy_java8_catalog() {
    let releases = java::available_releases(
        JavaProvider::Mojang,
        RuntimeRequirement {
            major: 8,
            architecture: "x86_64".into(),
        },
    )
    .await
    .unwrap();
    assert!(
        !releases.is_empty(),
        "Mojang Windows Java 8 must recognize legacy 8u version names"
    );
    assert!(
        releases
            .iter()
            .all(|release| release.package_type == "jre" && release.requirement.major == 8)
    );
    println!("Mojang Windows x64 Java 8: {} JRE releases", releases.len());
}

#[tokio::test]
#[ignore = "Downloads an official Windows JRE and runs java -version in a temporary folder"]
async fn live_windows_jre_install_inventory_execution_and_removal() {
    let root = tempfile::Builder::new()
        .prefix("noxmera Windows Java ")
        .tempdir()
        .unwrap();
    let paths = LauncherPaths::new(root.path());
    let requirement = RuntimeRequirement {
        major: 21,
        architecture: std::env::consts::ARCH.into(),
    };
    let releases = java::available_releases(JavaProvider::Temurin, requirement.clone())
        .await
        .unwrap();
    let release = releases
        .first()
        .expect("Temurin has no compatible Windows JRE")
        .clone();
    assert_eq!(release.package_type, "jre");
    let events = Arc::new(Mutex::new(Vec::new()));
    let capture = events.clone();
    let installed = release
        .install(
            paths.clone(),
            DownloadControl::default(),
            Arc::new(move |value| capture.lock().unwrap().push(value)),
        )
        .await
        .unwrap();
    assert_eq!(installed.executable.file_name().unwrap(), "java.exe");
    assert!(
        installed
            .executable
            .starts_with(std::fs::canonicalize(paths.java()).unwrap())
    );
    assert_eq!(
        java::discover(&paths, &requirement).unwrap().executable,
        installed.executable
    );
    assert!(
        java::list_installations(&paths)
            .unwrap()
            .iter()
            .any(|entry| entry.executable == installed.executable
                && entry.major == 21
                && entry.managed_directory.is_some())
    );
    {
        let events = events.lock().unwrap();
        assert!(
            events
                .iter()
                .any(|value| value.phase == JavaPhase::Downloading && value.downloaded_bytes > 0)
        );
        assert_eq!(events.last().unwrap().phase, JavaPhase::Installing);
    }
    let output = std::process::Command::new(&installed.executable)
        .arg("-version")
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    assert!(output.status.success());
    let version = String::from_utf8_lossy(&output.stderr);
    assert!(version.contains("21."), "unexpected Java version");
    println!(
        "Windows JRE ZIP installed, found, executed and removable: {}",
        version.lines().next().unwrap_or("")
    );
    java::remove_installation(&paths, &installed.executable).unwrap();
    assert!(!installed.executable.exists());
}
