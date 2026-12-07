//! Local release tooling. Private keys are never included in builds or bundles.
#[cfg(feature = "network")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use ed25519_dalek::{Signer, SigningKey};
    use noxmera_core::updater::{MANIFEST_NAME, Manifest, PUBLIC_KEY, SIGNATURE_NAME};
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        io::{Read, Write},
        path::Path,
    };
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("generate") && args.len() == 3 {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| "Random generator unavailable")?;
        let key = SigningKey::from_bytes(&bytes);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(&args[1])?.write_all(&bytes)?;
        fs::write(
            &args[2],
            format!("{}\n", hex::encode(key.verifying_key().to_bytes())),
        )?;
        println!("Publisher key created; only its public key was written to the repository.");
    } else if args.first().map(String::as_str) == Some("manifest") && args.len() == 6 {
        let key_bytes: [u8; 32] = fs::read(&args[1])?
            .try_into()
            .map_err(|_| "Invalid signing key")?;
        let key = SigningKey::from_bytes(&key_bytes);
        if hex::encode(key.verifying_key().to_bytes()) != PUBLIC_KEY.trim() {
            return Err("Signing key does not match the pinned public key".into());
        }
        let installer = Path::new(&args[2]);
        let meta = fs::symlink_metadata(installer)?;
        if !meta.is_file()
            || meta.file_type().is_symlink()
            || meta.len() > noxmera_core::updater::MAX_INSTALLER
        {
            return Err("Invalid installer".into());
        }
        let mut file = fs::File::open(installer)?;
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
        }
        let notes = fs::read_to_string(&args[5])?;
        let manifest = Manifest {
            schema: 1,
            version: args[3].clone(),
            target: "windows-x86_64".into(),
            installer: installer
                .file_name()
                .ok_or("No installer name")?
                .to_string_lossy()
                .into_owned(),
            size: meta.len(),
            sha256: hex::encode(digest.finalize()),
            notes,
        };
        let bytes = serde_json::to_vec_pretty(&manifest)?;
        let signature = hex::encode(key.sign(&bytes).to_bytes());
        noxmera_core::updater::verify_manifest(&bytes, signature.as_bytes(), PUBLIC_KEY)?;
        fs::create_dir_all(&args[4])?;
        fs::write(Path::new(&args[4]).join(MANIFEST_NAME), bytes)?;
        fs::write(
            Path::new(&args[4]).join(SIGNATURE_NAME),
            format!("{signature}\n"),
        )?;
        println!(
            "Signed release metadata prepared for version {}",
            manifest.version
        );
    } else {
        return Err("Usage: update_publisher generate PRIVATE_KEY PUBLIC_FILE | manifest PRIVATE_KEY INSTALLER VERSION OUTPUT_DIR NOTES_FILE".into());
    }
    Ok(())
}
#[cfg(not(feature = "network"))]
fn main() {
    eprintln!("Requires --features network");
}
