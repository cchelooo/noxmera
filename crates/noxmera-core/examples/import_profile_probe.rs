//! Opt-in local folder/ZIP import and Sync timings. Never opens Minecraft or reads accounts.
use noxmera_core::{InstanceStore, LauncherPaths, instance_import, sync_transfer};
use serde_json::json;
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Instant,
};

fn emit(value: serde_json::Value) {
    use std::io::Write;
    println!("{value}");
    std::io::stdout().flush().unwrap();
}
fn import(
    store: &InstanceStore,
    candidate: &instance_import::DetectedInstance,
    kind: &str,
) -> Result<noxmera_core::Instance, String> {
    let started = Instant::now();
    let last = Cell::new(0u128);
    let saved = instance_import::import_instance(
        store,
        candidate,
        &AtomicBool::new(false),
        |state| {
            let ms = started.elapsed().as_millis();
            if ms >= last.get() + 1000
                || (state.total_files > 0 && state.copied_files == state.total_files)
            {
                last.set(ms);
                emit(
                    json!({"event":"progress","kind":kind,"elapsed_ms":ms,"files":state.copied_files,"total_files":state.total_files,"bytes":state.copied_bytes,"total_bytes":state.total_bytes}),
                );
            }
        },
    )?;
    emit(json!({"event":"imported","kind":kind,"elapsed_ms":started.elapsed().as_millis()}));
    Ok(saved)
}
fn preview(store: &InstanceStore, name: &str, kind: &str) -> Result<(), String> {
    for pass in 0..2 {
        emit(json!({"event":"sync_started","kind":kind,"pass":pass}));
        let started = Instant::now();
        let previews = sync_transfer::from_instance(store, name)?;
        emit(
            json!({"event":"sync","kind":kind,"pass":pass,"elapsed_ms":started.elapsed().as_millis(),"components":previews.iter().map(|p| json!({"name":p.component.name(),"found":p.found,"error":p.result.as_ref().err()})).collect::<Vec<_>>()}),
        );
    }
    Ok(())
}
fn inventory(directory: &Path) -> Result<(u64, u64), String> {
    let mut files = 0;
    let mut bytes = 0;
    if directory.exists() {
        for entry in fs::read_dir(directory).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
            if metadata.is_dir() {
                let nested = inventory(&entry.path())?;
                files += nested.0;
                bytes += nested.1;
            } else if metadata.is_file() {
                files += 1;
                bytes += metadata.len();
            } else {
                return Err("Non-regular fixture data".into());
            }
        }
    }
    Ok((files, bytes))
}
fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let zip = PathBuf::from(args.next().ok_or("Explicit profile ZIP required")?);
    let root = PathBuf::from(
        args.next()
            .ok_or("Explicit new isolated directory required")?,
    );
    if root.exists() {
        return Err("Fixture directory must not already exist".into());
    }
    let before = fs::metadata(&zip).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let candidate = instance_import::inspect_zip(&zip)?;
    emit(
        json!({"event":"inspected","zip_bytes":before.len(),"elapsed_ms":started.elapsed().as_millis(),"minecraft":candidate.instance.version,"loader":candidate.instance.loader}),
    );
    let zip_store = InstanceStore::new(LauncherPaths::new(root.join("zip-launcher")));
    let saved = import(&zip_store, &candidate, "zip")?;
    preview(&zip_store, &saved.name, "zip")?;
    let game = zip_store
        .directory(&saved.name)
        .map_err(|e| e.to_string())?;
    let worlds = inventory(&game.join("saves"))?;
    let wrapper = root.join("prism-fixture");
    fs::create_dir_all(&wrapper).map_err(|e| e.to_string())?;
    fs::rename(&game, wrapper.join("minecraft")).map_err(|e| e.to_string())?;
    fs::write(
        wrapper.join("instance.cfg"),
        "InstanceType=OneSix\nname=Import fixture\n",
    )
    .map_err(|e| e.to_string())?;
    let mut components = vec![json!({"uid":"net.minecraft","version":saved.version})];
    if let (Some(loader), Some(version)) = (&saved.loader, &saved.loader_version) {
        let uid = match loader.as_str() {
            "fabric" => "net.fabricmc.fabric-loader",
            "forge" => "net.minecraftforge",
            "neoforge" => "net.neoforged",
            "quilt" => "org.quiltmc.quilt-loader",
            _ => return Err("Unsupported fixture loader".into()),
        };
        components.push(json!({"uid":uid,"version":version}));
    }
    fs::write(
        wrapper.join("mmc-pack.json"),
        json!({"formatVersion":1,"components":components}).to_string(),
    )
    .map_err(|e| e.to_string())?;
    let folder_candidate = instance_import::scan(instance_import::Source::Prism, &wrapper)?
        .instances
        .into_iter()
        .next()
        .ok_or("No folder candidate")?;
    let folder_store = InstanceStore::new(LauncherPaths::new(root.join("folder-launcher")));
    let copied = import(&folder_store, &folder_candidate, "folder")?;
    let copied_game = folder_store
        .directory(&copied.name)
        .map_err(|e| e.to_string())?;
    if inventory(&copied_game.join("saves"))? != worlds {
        return Err("World file/byte inventory changed during folder import".into());
    }
    preview(&folder_store, &copied.name, "folder")?;
    let after = fs::metadata(&zip).map_err(|e| e.to_string())?;
    if before.len() != after.len() || before.modified().ok() != after.modified().ok() {
        return Err("Source ZIP changed during inspection".into());
    }
    emit(
        json!({"event":"complete","world_files":worlds.0,"world_bytes":worlds.1,"source_unchanged":true}),
    );
    Ok(())
}
