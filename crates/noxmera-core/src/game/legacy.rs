//! Profiles embedded in Forge installers before the processor-based format.
use super::{arguments::maven_to_path, models::VersionDetails};
use crate::storage::{safe_relative, validate_portable_name};
use sha1::{Digest, Sha1};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

const PROFILE_LIMIT: u64 = 2 * 1024 * 1024;
const UNIVERSAL_LIMIT: u64 = 128 * 1024 * 1024;

pub struct InstallerProfile {
    pub bytes: Vec<u8>,
    pub legacy: bool,
}

fn read_entry(zip: &mut zip::ZipArchive<File>, name: &str) -> Result<Vec<u8>, String> {
    let file = zip
        .by_name(name)
        .map_err(|_| format!("Instalador sin {name}"))?;
    if file.size() > PROFILE_LIMIT {
        return Err("Perfil del instalador demasiado grande".into());
    }
    let mut bytes = Vec::new();
    file.take(PROFILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > PROFILE_LIMIT {
        return Err("Perfil del instalador demasiado grande".into());
    }
    Ok(bytes)
}

pub fn prepare_installer(
    installer: &Path,
    libraries: &Path,
    minecraft: &str,
    coordinate: &str,
) -> Result<InstallerProfile, String> {
    let file = File::open(installer).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| "Instalador ZIP inválido")?;
    if zip.index_for_name("version.json").is_some() {
        return Ok(InstallerProfile {
            bytes: read_entry(&mut zip, "version.json")?,
            legacy: false,
        });
    }
    let value: serde_json::Value =
        serde_json::from_slice(&read_entry(&mut zip, "install_profile.json")?)
            .map_err(|_| "Perfil del instalador inválido")?;
    let install = value
        .get("install")
        .ok_or("Perfil Forge antiguo sin install")?;
    if install.get("minecraft").and_then(|v| v.as_str()) != Some(minecraft)
        || install.get("path").and_then(|v| v.as_str()) != Some(coordinate)
    {
        return Err("El instalador Forge no corresponde a la instancia".into());
    }
    let mut profile = value
        .get("versionInfo")
        .cloned()
        .ok_or("Perfil Forge antiguo sin versionInfo")?;
    let _: VersionDetails =
        serde_json::from_value(profile.clone()).map_err(|_| "Perfil del instalador inválido")?;
    if profile.get("inheritsFrom").and_then(|v| v.as_str()) != Some(minecraft) {
        return Err("El perfil Forge no corresponde a Minecraft".into());
    }
    let library = profile
        .get_mut("libraries")
        .and_then(|v| v.as_array_mut())
        .and_then(|libs| {
            libs.iter_mut()
                .find(|lib| lib.get("name").and_then(|v| v.as_str()) == Some(coordinate))
        })
        .ok_or("El perfil Forge no declara su biblioteca universal")?;
    let entry = install
        .get("filePath")
        .and_then(|v| v.as_str())
        .ok_or("Falta el JAR universal de Forge")?;
    validate_portable_name(entry)?;
    let mut universal = zip
        .by_name(entry)
        .map_err(|_| "Instalador sin JAR universal")?;
    let size = universal.size();
    if size == 0 || size > UNIVERSAL_LIMIT {
        return Err("El JAR universal supera el límite de extracción".into());
    }
    let relative = maven_to_path(coordinate)?;
    let target = safe_relative(libraries, &relative)?;
    let parent = target.parent().ok_or("Ruta Forge inválida")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let mut hash = Sha1::new();
    let mut count = 0;
    let mut buffer = [0; 64 * 1024];
    loop {
        let read = universal.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        count += read as u64;
        if count > size {
            return Err("JAR universal de Forge inválido".into());
        }
        hash.update(&buffer[..read]);
        temporary
            .write_all(&buffer[..read])
            .map_err(|e| e.to_string())?;
    }
    if count != size {
        return Err("JAR universal de Forge truncado".into());
    }
    // This artifact was extracted from the checksum-verified official installer.
    // An empty URL marks it as generated locally, matching modern Forge profiles.
    library["downloads"] = serde_json::json!({"artifact": {
        "path": relative, "url": "", "size": size, "sha1": hex::encode(hash.finalize())
    }});
    let bytes = serde_json::to_vec(&profile).map_err(|e| e.to_string())?;
    temporary.persist(target).map_err(|e| e.to_string())?;
    Ok(InstallerProfile {
        bytes,
        legacy: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn installer(root: &Path, profile: serde_json::Value, entry: &str) -> std::path::PathBuf {
        let path = root.join("installer.jar");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file(
            "install_profile.json",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(profile.to_string().as_bytes()).unwrap();
        zip.start_file(entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"fixture-universal").unwrap();
        zip.finish().unwrap();
        path
    }
    fn profile() -> serde_json::Value {
        serde_json::json!({
            "install": {"minecraft":"1.10.2", "path":"net.minecraftforge:forge:1.10.2-12.18.3.2511", "filePath":"forge-universal.jar"},
            "versionInfo": {"inheritsFrom":"1.10.2", "mainClass":"net.minecraft.launchwrapper.Launch",
                "minecraftArguments":"--tweakClass net.minecraftforge.fml.common.launcher.FMLTweaker",
                "libraries":[{"name":"net.minecraftforge:forge:1.10.2-12.18.3.2511"}]}
        })
    }
    #[test]
    fn legacy_forge_extracts_exact_universal_and_preserves_launch_profile() {
        let root = tempfile::tempdir().unwrap();
        let installer = installer(root.path(), profile(), "forge-universal.jar");
        let libraries = root.path().join("libraries");
        let prepared = prepare_installer(
            &installer,
            &libraries,
            "1.10.2",
            "net.minecraftforge:forge:1.10.2-12.18.3.2511",
        )
        .unwrap();
        assert!(prepared.legacy);
        let details: VersionDetails = serde_json::from_slice(&prepared.bytes).unwrap();
        assert!(details._minecraft_arguments.unwrap().contains("FMLTweaker"));
        let artifact = details.libraries[0]
            .downloads
            .as_ref()
            .unwrap()
            .artifact
            .as_ref()
            .unwrap();
        assert!(artifact.url.is_empty());
        let bytes = std::fs::read(libraries.join(&artifact.path)).unwrap();
        assert_eq!(bytes, b"fixture-universal");
        assert_eq!(
            artifact.sha1.as_deref(),
            Some(hex::encode(Sha1::digest(bytes)).as_str())
        );
    }
    #[test]
    fn legacy_forge_rejects_wrong_version_and_unsafe_embedded_path() {
        let root = tempfile::tempdir().unwrap();
        let path = installer(root.path(), profile(), "forge-universal.jar");
        let coordinate = "net.minecraftforge:forge:1.10.2-12.18.3.2511";
        let libraries = root.path().join("libraries");
        assert!(prepare_installer(&path, &libraries, "1.12.2", coordinate).is_err());
        assert!(
            prepare_installer(
                &path,
                &libraries,
                "1.10.2",
                "net.minecraftforge:forge:other"
            )
            .is_err()
        );
        let mut bad = profile();
        bad["install"]["filePath"] = "../outside.jar".into();
        let path = installer(root.path(), bad, "../outside.jar");
        assert!(prepare_installer(&path, &libraries, "1.10.2", coordinate).is_err());
        assert!(!libraries.exists());
    }
    #[test]
    fn modern_installer_keeps_processor_profile_unchanged() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("modern.jar");
        let bytes = br#"{"mainClass":"Modern","libraries":[]}"#;
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("version.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
        zip.finish().unwrap();
        let prepared =
            prepare_installer(&path, &root.path().join("libraries"), "1.21.1", "unused").unwrap();
        assert!(!prepared.legacy);
        assert_eq!(prepared.bytes, bytes);
        assert!(!root.path().join("libraries").exists());
    }
}
