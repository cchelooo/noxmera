//! Opt-in read-only provider contract check; installations are tested separately with disposable data.
#![cfg(feature = "network")]
use noxmera_core::{
    java::{self, JavaProvider},
    minecraft::RuntimeRequirement,
};
#[tokio::test]
#[ignore = "Contacts production Java catalogs; no installation"]
async fn live_java_catalogs() {
    let majors = java::available_majors().await.unwrap();
    for major in [8, 16, 17, 21, 25] {
        assert!(majors.contains(&major));
    }
    for provider in JavaProvider::ALL {
        let releases = java::available_releases(
            provider,
            RuntimeRequirement {
                major: 21,
                architecture: std::env::consts::ARCH.into(),
            },
        )
        .await
        .unwrap();
        assert!(
            provider == JavaProvider::Mojang || !releases.is_empty(),
            "{} has no compatible Java 21",
            provider.label()
        );
        for release in &releases {
            assert_eq!(release.requirement.major, 21);
            assert_eq!(release.package_type, "jre");
        }
        println!("{}: {} JRE releases", provider.label(), releases.len());
    }
}

#[tokio::test]
#[ignore = "Reads historical stable JRE catalogs for Java 8 and 25; no installation"]
async fn live_java_patch_history() {
    for provider in [
        JavaProvider::Temurin,
        JavaProvider::Zulu,
        JavaProvider::Semeru,
    ] {
        for major in [8, 25] {
            let releases = java::available_releases(
                provider,
                RuntimeRequirement {
                    major,
                    architecture: std::env::consts::ARCH.into(),
                },
            )
            .await
            .unwrap();
            assert!(releases.len() <= 200);
            if provider == JavaProvider::Temurin && major == 25 {
                assert!(
                    releases.len() > 1,
                    "Temurin must expose earlier Java 25 updates"
                );
            }
            let mut versions = std::collections::HashSet::new();
            for release in &releases {
                assert_eq!(release.package_type, "jre");
                assert_eq!(release.requirement.major, major);
                assert!(versions.insert(&release.version));
            }
            println!(
                "{} / Java {}: {} stable updates; first={:?}",
                provider.label(),
                major,
                releases.len(),
                releases
                    .iter()
                    .take(6)
                    .map(|release| release.version.as_str())
                    .collect::<Vec<_>>()
            );
        }
    }
}
