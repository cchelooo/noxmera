use super::*;
use ed25519_dalek::{Signer, SigningKey};

fn signed(mut alter: impl FnMut(&mut Manifest)) -> (AvailableUpdate, String) {
    let key = SigningKey::from_bytes(&[17u8; 32]);
    let mut manifest = Manifest {
        schema: 1,
        version: "0.1.2".into(),
        target: "windows-x86_64".into(),
        installer: "Noxmera-Setup-0.1.2-windows-x64.exe".into(),
        size: 4,
        sha256: hex::encode(Sha256::digest(b"TEST")),
        notes: "Test release".into(),
    };
    alter(&mut manifest);
    let bytes = serde_json::to_vec(&manifest).unwrap();
    let signature = hex::encode(key.sign(&bytes).to_bytes()).into_bytes();
    (
        AvailableUpdate {
            url: asset_url(&manifest.version, &manifest.installer),
            manifest,
            manifest_bytes: bytes,
            signature,
        },
        hex::encode(key.verifying_key().to_bytes()),
    )
}

#[test]
fn signatures_bind_the_exact_metadata_and_reject_other_keys() {
    let (mut update, public) = signed(|_| {});
    assert_eq!(
        verify_manifest(&update.manifest_bytes, &update.signature, &public).unwrap(),
        update.manifest
    );
    update.manifest_bytes.push(b' ');
    assert!(verify_manifest(&update.manifest_bytes, &update.signature, &public).is_err());
    let (update, _) = signed(|_| {});
    let other = hex::encode(
        SigningKey::from_bytes(&[18u8; 32])
            .verifying_key()
            .to_bytes(),
    );
    assert!(verify_manifest(&update.manifest_bytes, &update.signature, &other).is_err());
    assert!(verify_manifest(&update.manifest_bytes, b"bad", &public).is_err());
    assert!(verify_manifest(&vec![0; MAX_MANIFEST + 1], &update.signature, &public).is_err());
}

#[test]
fn signed_but_unsupported_or_unsafe_values_are_rejected() {
    for mutation in [0usize, 1, 2, 3, 4, 5, 6, 7] {
        let (update, public) = signed(|m| match mutation {
            0 => m.schema = 2,
            1 => m.target = "linux".into(),
            2 => m.installer = "../../unsafe.exe".into(),
            3 => m.size = MAX_INSTALLER + 1,
            4 => m.size = 0,
            5 => m.sha256 = "g".repeat(64),
            6 => m.version = "0.2.0-beta".into(),
            _ => m.notes = "a".repeat(8193),
        });
        assert!(verify_manifest(&update.manifest_bytes, &update.signature, &public).is_err());
    }
    assert!(version("0.1.10").unwrap() > version("0.1.9").unwrap());
    assert!(version("0.1.1+other").is_err());
}

#[test]
fn release_assets_must_be_unique_and_from_the_exact_repository_and_tag() {
    let mut release = Release {
        tag_name: "v0.1.2".into(),
        draft: false,
        prerelease: false,
        assets: vec![Asset {
            name: MANIFEST_NAME.into(),
            size: 100,
            browser_download_url: asset_url("0.1.2", MANIFEST_NAME),
        }],
    };
    assert!(asset(&release, MANIFEST_NAME, "0.1.2").is_ok());
    for url in [
        format!("{}?changed=1", asset_url("0.1.2", MANIFEST_NAME)),
        asset_url("0.1.3", MANIFEST_NAME),
        format!(
            "https://github.com/other/noxmera-downloads/releases/download/v0.1.2/{MANIFEST_NAME}"
        ),
        "file:///tmp/unsafe".into(),
        "https://github.com.attacker.example/file".into(),
    ] {
        release.assets[0].browser_download_url = url;
        assert!(asset(&release, MANIFEST_NAME, "0.1.2").is_err());
    }
    release.assets[0].browser_download_url = asset_url("0.1.2", MANIFEST_NAME);
    release.assets.push(Asset {
        name: MANIFEST_NAME.into(),
        size: 100,
        browser_download_url: asset_url("0.1.2", MANIFEST_NAME),
    });
    assert!(asset(&release, MANIFEST_NAME, "0.1.2").is_err());
}

#[test]
fn prepared_installers_are_rechecked_and_downgrades_or_tampering_fail() {
    let root = tempfile::tempdir().unwrap();
    let (update, public) = signed(|_| {});
    std::fs::write(root.path().join(MANIFEST_NAME), &update.manifest_bytes).unwrap();
    std::fs::write(root.path().join(SIGNATURE_NAME), &update.signature).unwrap();
    std::fs::write(root.path().join("installer.exe"), b"TEST").unwrap();
    assert!(verify_prepared_with_key(root.path(), "0.1.1", &public).is_ok());
    assert!(verify_prepared_with_key(root.path(), "0.1.2", &public).is_err());
    assert!(verify_prepared_with_key(root.path(), "0.1.3", &public).is_err());
    std::fs::write(root.path().join("installer.exe"), b"FAIL").unwrap();
    assert!(verify_prepared_with_key(root.path(), "0.1.1", &public).is_err());
    std::fs::write(root.path().join("installer.exe"), b"TESTEXTRA").unwrap();
    assert!(verify_prepared_with_key(root.path(), "0.1.1", &public).is_err());
}

#[test]
fn cache_cleanup_only_removes_finished_owned_files() {
    let root = tempfile::tempdir().unwrap();
    for name in [
        "noxmera-update-finished",
        "noxmera-update-with-user-file",
        "noxmera-update-pending",
    ] {
        let folder = root.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("installer.exe"), b"TEST").unwrap();
        if name != "noxmera-update-pending" {
            std::fs::write(folder.join("result.txt"), b"done").unwrap();
        }
        if name == "noxmera-update-with-user-file" {
            std::fs::write(folder.join("keep.txt"), b"user").unwrap();
        }
    }
    prune_finished(root.path());
    assert!(!root.path().join("noxmera-update-finished").exists());
    assert!(
        root.path()
            .join("noxmera-update-pending/installer.exe")
            .is_file()
    );
    assert!(
        root.path()
            .join("noxmera-update-with-user-file/keep.txt")
            .is_file()
    );
    assert!(
        root.path()
            .join("noxmera-update-with-user-file/installer.exe")
            .is_file()
    );
}

async fn local_response(
    body: &'static [u8],
    claimed: usize,
) -> (String, tokio::task::JoinHandle<()>) {
    use tokio::{io::AsyncReadExt, net::TcpListener};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/file", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buffer = [0; 4096];
        let _ = stream.read(&mut buffer).await;
        let header =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {claimed}\r\nConnection: close\r\n\r\n");
        let _ = stream.write_all(header.as_bytes()).await;
        let _ = stream.write_all(body).await;
    });
    (url, task)
}

#[tokio::test]
async fn downloads_report_progress_and_reject_corrupt_truncated_or_extra_bytes() {
    for (body, claimed, success) in [
        (b"TEST".as_slice(), 4, true),
        (b"FAIL".as_slice(), 4, false),
        (b"TE".as_slice(), 4, false),
        (b"TESTX".as_slice(), 5, false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let (mut update, public) = signed(|_| {});
        let (url, server) = local_response(body, claimed).await;
        update.url = url;
        let mut seen = vec![];
        let result = download_with_client(
            root.path(),
            update,
            reqwest::Client::new(),
            &mut |done, total| seen.push((done, total)),
        )
        .await;
        server.await.unwrap();
        assert_eq!(result.is_ok(), success);
        if let Ok(prepared) = result {
            assert_eq!(seen.last(), Some(&(4, 4)));
            assert!(verify_prepared_with_key(prepared.directory(), "0.1.1", &public).is_ok());
            let directory = prepared.directory().to_owned();
            drop(prepared);
            assert!(!directory.exists());
        }
        assert_eq!(
            std::fs::read_dir(root.path().join("updates"))
                .unwrap()
                .count(),
            0
        );
    }
}

#[tokio::test]
async fn oversized_metadata_and_cancelled_downloads_never_publish_an_installer() {
    let (url, server) = local_response(b"body", MAX_MANIFEST + 1).await;
    assert!(
        bounded(reqwest::Client::new().get(url), MAX_MANIFEST)
            .await
            .is_err()
    );
    server.await.unwrap();
    use tokio::{io::AsyncReadExt, net::TcpListener};
    let root = tempfile::tempdir().unwrap();
    let (mut update, _) = signed(|_| {});
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    update.url = format!("http://{}/file", listener.local_addr().unwrap());
    let (started, wait) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buffer = [0; 4096];
        let _ = stream.read(&mut buffer).await;
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n")
            .await
            .unwrap();
        let _ = started.send(());
        std::future::pending::<()>().await;
    });
    let path = root.path().to_owned();
    let task = tokio::spawn(async move {
        download_with_client(&path, update, reqwest::Client::new(), &mut |_, _| {}).await
    });
    wait.await.unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    server.abort();
    assert_eq!(
        std::fs::read_dir(root.path().join("updates"))
            .unwrap()
            .count(),
        0
    );
}

/// Reads the published release and its signed manifest; the installer is not downloaded.
#[tokio::test]
#[ignore = "Contacts GitHub's public release"]
async fn live_an_older_version_finds_the_signed_release() {
    let CheckResult::Available(update) = check("1.0.0").await.unwrap() else {
        panic!("1.0.0 must find a newer release");
    };
    println!(
        "{} ({})",
        update.manifest.version, update.manifest.installer
    );
    let published = check(&update.manifest.version).await.unwrap();
    assert!(matches!(published, CheckResult::UpToDate));
}
