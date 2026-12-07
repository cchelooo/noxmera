//! Opt-in verification against official catalogs; downloads one runtime into a temporary directory.
#![cfg(feature = "network")]
use noxmera_core::{
    LauncherPaths, java,
    loaders::{self, Loader},
    minecraft,
};

#[tokio::test]
#[ignore = "Contacts production catalogs and downloads ~50 MB of Java; run explicitly"]
async fn live_creation_catalog_and_java_install() {
    let versions = minecraft::all_versions().await.unwrap();
    for (version, expected_java) in [("1.16.5", 8), ("1.21.1", 21), ("26.3", 25)] {
        let entry = versions.iter().find(|entry| entry.id == version).unwrap();
        let requirement = minecraft::runtime_requirement(entry).await.unwrap();
        assert_eq!(requirement.major, expected_java);
        println!(
            "Minecraft {version}: Java {} / {}",
            requirement.major, requirement.architecture
        );
    }
    for loader in [
        Loader::Fabric,
        Loader::Forge,
        Loader::NeoForge,
        Loader::Quilt,
    ] {
        let versions = loaders::versions(loader, "1.21.1").await.unwrap();
        assert!(
            versions.len() > 1,
            "{} should expose historical versions",
            loader.label()
        );
        println!("{}: {} compatible versions", loader.label(), versions.len());
    }
    assert!(
        loaders::versions(Loader::NeoForge, "1.16.5")
            .await
            .unwrap()
            .is_empty()
    );
    let entry = versions.iter().find(|entry| entry.id == "1.21.1").unwrap();
    let requirement = minecraft::runtime_requirement(entry).await.unwrap();
    let packages = java::available_packages(&requirement).await.unwrap();
    // Provider availability differs by OS/version and changes in the live API.
    assert!(
        !packages.is_empty(),
        "No compatible Java package was returned"
    );
    for package in &packages {
        println!(
            "{}: {} {} ({:.1} MiB)",
            package.label(),
            package.java_version,
            package.package_type,
            package.size as f64 / 1048576.0
        );
    }
    let package = packages
        .iter()
        .find(|package| package.distribution == "zulu")
        .unwrap_or(&packages[0])
        .clone();
    let root = tempfile::tempdir().unwrap();
    let paths = LauncherPaths::new(root.path());
    let installed = java::install(paths.clone(), requirement.clone(), package)
        .await
        .unwrap();
    assert!(
        installed
            .executable
            .starts_with(std::fs::canonicalize(root.path()).unwrap())
    );
    let detected = java::discover(&paths, &requirement).unwrap();
    assert_eq!(detected.executable, installed.executable);
    let output = std::process::Command::new(installed.executable)
        .arg("-version")
        .output()
        .unwrap();
    assert!(output.status.success());
    println!(
        "Installed and executed Java: {}",
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .next()
            .unwrap_or("")
    );
}
