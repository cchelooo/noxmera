//! Modrinth App (0.8+) keeps profile metadata in SQLite (`app.db`, WAL mode) and
//! each game folder in `profiles/<path>`, with no metadata file inside. The
//! database is opened read-only (safe while the app runs: WAL readers never block
//! its writer); the game folder is copied by the shared folder import.
use super::*;
use rusqlite::{Connection, OpenFlags};
use std::time::Duration;

const DATABASE: &str = "app.db";

struct Row {
    path: String,
    name: Option<String>,
    icon: Option<String>,
    stage: Option<String>,
    version: Option<String>,
    loader: Option<String>,
    loader_version: Option<String>,
}

struct Database {
    root: PathBuf,
    profiles: PathBuf,
    rows: Vec<Row>,
}

/// The app's own data folder (`%APPDATA%\ModrinthApp` on Windows).
pub(super) fn default_root() -> Option<PathBuf> {
    dirs::data_dir().map(|data| data.join("ModrinthApp"))
}

/// Accept the app data folder, its profiles folder (also a moved `custom_dir`)
/// or a single profile. `selected` is already canonical.
pub(super) fn scan(selected: &Path) -> Result<ScanReport, String> {
    let (database, only) = locate(selected)?;
    let mut report = ScanReport::default();
    for row in &database.rows {
        let label = row.name.as_deref().unwrap_or(&row.path);
        if let Some(only) = &only
            && Path::new(&row.path).file_name() != only.file_name()
        {
            continue;
        }
        match candidate(&database, row) {
            Ok(instance) => report.instances.push(instance),
            Err(error) => report.warn(format!("{label}: {error}")),
        }
    }
    report
        .instances
        .sort_by(|a, b| a.instance.name.cmp(&b.instance.name));
    Ok(report)
}

/// Re-read one profile (the import checks the source did not change meanwhile).
pub(super) fn read(directory: &Path) -> Result<DetectedInstance, String> {
    let directory = fs::canonicalize(directory).map_err(|e| e.to_string())?;
    let mut report = scan(&directory)?;
    match report
        .instances
        .iter()
        .position(|candidate| candidate.directory == directory)
    {
        Some(index) => Ok(report.instances.swap_remove(index)),
        None => Err(report
            .warnings
            .pop()
            .unwrap_or_else(|| "Modrinth App ya no tiene esta instancia".into())),
    }
}

fn locate(selected: &Path) -> Result<(Database, Option<PathBuf>), String> {
    let mut roots: Vec<PathBuf> = selected.ancestors().take(3).map(Path::to_owned).collect();
    roots.extend(default_root());
    let mut last_error = None;
    for root in roots {
        if !root.join(DATABASE).is_file() {
            continue;
        }
        let database = match open(&root) {
            Ok(database) => database,
            Err(error) => {
                last_error = Some(error);
                continue;
            }
        };
        if selected == database.root
            || selected == database.profiles
            || database.profiles.parent() == Some(selected)
        {
            return Ok((database, None));
        }
        if selected.parent() == Some(database.profiles.as_path()) {
            return Ok((database, Some(selected.to_owned())));
        }
    }
    Err(last_error.unwrap_or_else(|| {
        "No se encontró app.db de Modrinth App; elige su carpeta de datos (ModrinthApp)".into()
    }))
}

fn open(root: &Path) -> Result<Database, String> {
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let path = root.join(DATABASE);
    let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() || is_link(&meta) {
        return Err(format!("Archivo no regular: {}", path.display()));
    }
    let connection = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("No se pudo abrir app.db: {e}"))?;
    let _ = connection.busy_timeout(Duration::from_secs(3));
    let error = |e: rusqlite::Error| format!("No se pudo leer app.db: {e}");
    // Moved data: Settings → "App directory" in Modrinth App.
    let custom = connection
        .query_row("SELECT custom_dir FROM settings LIMIT 1", [], |row| {
            row.get::<_, Option<String>>(0)
        })
        .ok()
        .flatten()
        .filter(|dir| !dir.trim().is_empty())
        .map(PathBuf::from)
        .filter(|dir| dir.join("profiles").is_dir());
    let profiles = custom.unwrap_or_else(|| root.clone()).join("profiles");
    let profiles = fs::canonicalize(&profiles).unwrap_or(profiles);
    let tables: Vec<String> = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()
        })
        .map_err(error)?;
    // 0.23+ splits profiles into instances + content sets; 0.8–0.22 used `profiles`.
    let query = if tables.iter().any(|t| t == "instances") {
        "SELECT i.path, i.name, i.icon_path, i.install_stage, c.game_version, c.loader, \
         c.loader_version FROM instances i \
         LEFT JOIN instance_content_sets c ON c.id = i.applied_content_set_id LIMIT ?1"
    } else if tables.iter().any(|t| t == "profiles") {
        "SELECT path, name, icon_path, install_stage, game_version, mod_loader, \
         mod_loader_version FROM profiles LIMIT ?1"
    } else {
        return Err("Versión de Modrinth App no compatible (app.db sin instancias)".into());
    };
    let rows = connection
        .prepare(query)
        .and_then(|mut statement| {
            statement
                .query_map([MAX_CANDIDATES as i64], |row| {
                    Ok(Row {
                        path: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        name: row.get(1)?,
                        icon: row.get(2)?,
                        stage: row.get(3)?,
                        version: row.get(4)?,
                        loader: row.get(5)?,
                        loader_version: row.get(6)?,
                    })
                })?
                .collect::<Result<_, _>>()
        })
        .map_err(error)?;
    Ok(Database {
        root,
        profiles,
        rows,
    })
}

fn candidate(database: &Database, row: &Row) -> Result<DetectedInstance, String> {
    // `path` is a folder name inside profiles/, never a path outside it.
    let mut parts = Path::new(&row.path).components();
    if !matches!(
        (parts.next(), parts.next()),
        (Some(std::path::Component::Normal(_)), None)
    ) || validate_portable_name(&row.path).is_err()
    {
        return Err(format!("Carpeta de perfil no válida: {}", row.path));
    }
    if row
        .stage
        .as_deref()
        .is_some_and(|stage| stage != "installed")
    {
        return Err("Modrinth App aún no termina de instalar esta instancia".into());
    }
    let version = row
        .version
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .ok_or("Falta la versión de Minecraft")?;
    validate_version(version)?;
    let mut instance = Instance::new(
        portable_name(row.name.as_deref().unwrap_or(&row.path)),
        version.into(),
    );
    match row
        .loader
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("" | "vanilla") => {}
        Some(kind @ ("fabric" | "forge" | "neoforge" | "quilt")) => {
            let loader_version = row
                .loader_version
                .as_deref()
                .filter(|v| !v.trim().is_empty())
                .ok_or("Falta la versión del loader")?;
            set_loader(&mut instance, kind, loader_version)?;
        }
        Some(other) => return Err(format!("Loader no compatible: {other}")),
    }
    let directory = database.profiles.join(&row.path);
    regular_dir(&directory)?;
    let directory = fs::canonicalize(&directory).map_err(|e| e.to_string())?;
    let icon = row.icon.as_deref().and_then(|path| icon(database, path));
    Ok(DetectedInstance {
        source: Source::ModrinthApp,
        game_dir: directory.clone(),
        directory,
        instance,
        archive: None,
        icon,
    })
}

/// Only the app's own icon cache (absolute paths in the database), never elsewhere.
fn icon(database: &Database, path: &str) -> Option<SourceIcon> {
    let path = fs::canonicalize(path).ok()?;
    let mut roots = vec![database.root.clone()];
    roots.extend(database.profiles.parent().map(Path::to_owned));
    roots.into_iter().find_map(|root| {
        let cache = fs::canonicalize(root.join("caches").join("icons")).ok()?;
        icons::local(&cache, path.strip_prefix(&cache).ok()?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database(root: &Path, legacy: bool) -> Connection {
        let connection = Connection::open(root.join(DATABASE)).unwrap();
        if legacy {
            connection
                .execute_batch(
                    "CREATE TABLE profiles (path TEXT PRIMARY KEY, install_stage TEXT, name TEXT,
                     icon_path TEXT, game_version TEXT, mod_loader TEXT, mod_loader_version TEXT);",
                )
                .unwrap();
        } else {
            connection
                .execute_batch(
                    "CREATE TABLE settings (id INTEGER, custom_dir TEXT);
                     CREATE TABLE instances (id TEXT, path TEXT, applied_content_set_id TEXT,
                       install_stage TEXT, name TEXT, icon_path TEXT);
                     CREATE TABLE instance_content_sets (id TEXT, instance_id TEXT,
                       game_version TEXT, loader TEXT, loader_version TEXT);",
                )
                .unwrap();
        }
        connection
    }

    fn add(connection: &Connection, path: &str, name: &str, stage: &str, loader: (&str, &str)) {
        connection
            .execute(
                "INSERT INTO instances VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
                (
                    format!("local:{path}"),
                    path,
                    format!("set:{path}"),
                    stage,
                    name,
                ),
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO instance_content_sets VALUES (?1, ?2, '1.21.1', ?3, ?4)",
                (
                    format!("set:{path}"),
                    format!("local:{path}"),
                    loader.0,
                    loader.1,
                ),
            )
            .unwrap();
    }

    #[test]
    fn reads_instances_profiles_and_icons() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let db = database(root, false);
        for path in ["Fabric Pack", "Plain", "Pending", "Missing"] {
            if path != "Missing" {
                fs::create_dir_all(root.join("profiles").join(path).join("mods")).unwrap();
            }
        }
        add(
            &db,
            "Fabric Pack",
            "Fabric: Pack",
            "installed",
            ("fabric", "0.16.9"),
        );
        add(&db, "Plain", "Plain", "installed", ("vanilla", ""));
        add(
            &db,
            "Pending",
            "Pending",
            "installing",
            ("fabric", "0.16.9"),
        );
        add(&db, "Missing", "Missing", "installed", ("vanilla", ""));
        add(&db, "../escape", "Escape", "installed", ("vanilla", ""));
        fs::create_dir_all(root.join("caches/icons")).unwrap();
        fs::write(root.join("caches/icons/a.png"), b"png").unwrap();
        fs::write(root.join("outside.png"), b"png").unwrap();
        db.execute(
            "UPDATE instances SET icon_path = ?1 WHERE path = 'Fabric Pack'",
            [root.join("caches/icons/a.png").to_str().unwrap()],
        )
        .unwrap();
        db.execute(
            "UPDATE instances SET icon_path = ?1 WHERE path = 'Plain'",
            [root.join("outside.png").to_str().unwrap()],
        )
        .unwrap();

        let report = super::super::scan(Source::ModrinthApp, root).unwrap();
        let names: Vec<_> = report
            .instances
            .iter()
            .map(|c| c.instance.name.as_str())
            .collect();
        assert_eq!(names, ["Fabric_ Pack", "Plain"]);
        let fabric = &report.instances[0];
        assert_eq!(fabric.instance.loader.as_deref(), Some("fabric"));
        assert_eq!(fabric.instance.loader_version.as_deref(), Some("0.16.9"));
        assert_eq!(fabric.game_dir, fabric.directory);
        assert!(matches!(&fabric.icon, Some(SourceIcon::File(path)) if path.ends_with("a.png")));
        assert_eq!(report.instances[1].instance.loader, None);
        assert_eq!(
            report.instances[1].icon, None,
            "icons outside the cache are ignored"
        );
        assert_eq!(report.warnings.len(), 3, "{:?}", report.warnings);

        // The profiles folder and a single profile also work, and re-reading matches.
        let profiles = super::super::scan(Source::ModrinthApp, &root.join("profiles")).unwrap();
        assert_eq!(profiles.instances.len(), 2);
        let single = super::super::scan(Source::ModrinthApp, &root.join("profiles/Plain")).unwrap();
        assert_eq!(single.instances.len(), 1);
        assert!(single.warnings.is_empty());
        let again = read_instance(Source::ModrinthApp, &fabric.directory).unwrap();
        assert_eq!(again.instance, fabric.instance);
        assert_eq!(again.game_dir, fabric.game_dir);
    }

    #[test]
    fn follows_custom_dir_and_legacy_profiles() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("config");
        let moved = tmp.path().join("moved");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(moved.join("profiles/Moved")).unwrap();
        let db = database(&root, false);
        db.execute(
            "INSERT INTO settings VALUES (0, ?1)",
            [moved.to_str().unwrap()],
        )
        .unwrap();
        add(&db, "Moved", "Moved", "installed", ("neoforge", "21.1.77"));
        let report = super::super::scan(Source::ModrinthApp, &root).unwrap();
        assert_eq!(report.instances.len(), 1, "{:?}", report.warnings);
        assert!(
            report.instances[0]
                .directory
                .starts_with(fs::canonicalize(&moved).unwrap())
        );
        assert_eq!(
            report.instances[0].instance.loader.as_deref(),
            Some("neoforge")
        );

        let legacy = tmp.path().join("legacy");
        fs::create_dir_all(legacy.join("profiles/Old")).unwrap();
        database(&legacy, true)
            .execute(
                "INSERT INTO profiles VALUES ('Old', 'installed', 'Old', NULL, '1.20.1', 'forge', '47.3.0')",
                [],
            )
            .unwrap();
        let report = super::super::scan(Source::ModrinthApp, &legacy).unwrap();
        assert_eq!(report.instances.len(), 1, "{:?}", report.warnings);
        assert_eq!(
            report.instances[0].instance.loader.as_deref(),
            Some("forge")
        );
        assert_eq!(
            report.instances[0].instance.loader_version.as_deref(),
            Some("47.3.0")
        );
    }

    /// Real Modrinth App data, read-only: detects every profile and copies the first
    /// into a temporary store. `NOXMERA_MODRINTH_APP` overrides the default folder.
    #[test]
    #[ignore = "reads the local Modrinth App installation"]
    fn live_modrinth_app() {
        let root = std::env::var_os("NOXMERA_MODRINTH_APP")
            .map(PathBuf::from)
            .or_else(default_root)
            .unwrap();
        let report = super::super::scan(Source::ModrinthApp, &root).unwrap();
        for candidate in &report.instances {
            let i = &candidate.instance;
            println!(
                "{} | {} {:?} {:?} | {} | icon={:?}",
                i.name,
                i.version,
                i.loader,
                i.loader_version,
                candidate.directory.display(),
                candidate.icon
            );
        }
        println!("warnings: {:?}", report.warnings);
        assert!(!report.instances.is_empty(), "no Modrinth App instances");
        let tmp = tempfile::tempdir().unwrap();
        let store = crate::InstanceStore::new(crate::LauncherPaths::new(tmp.path().join("N")));
        let count = |dir: &Path| fs::read_dir(dir).map(|d| d.count()).unwrap_or(0);
        // Every profile, while the app may be open.
        for candidate in &report.instances {
            let imported = import_instance(
                &store,
                candidate,
                &std::sync::atomic::AtomicBool::new(false),
                |_| {},
            )
            .unwrap();
            let copied = store.directory(&imported.name).unwrap();
            println!(
                "imported {} ({} {:?}) -> mods {} / {}",
                imported.name,
                imported.version,
                imported.loader,
                count(&copied.join("mods")),
                count(&candidate.game_dir.join("mods")),
            );
            assert_eq!(
                count(&copied.join("mods")),
                count(&candidate.game_dir.join("mods"))
            );
            assert_eq!(imported.loader, candidate.instance.loader);
        }
    }

    #[test]
    fn reads_while_another_connection_holds_a_wal_write() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("profiles/Live")).unwrap();
        let db = database(root, false);
        db.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
        add(&db, "Live", "Live", "installed", ("vanilla", ""));
        db.execute_batch("BEGIN IMMEDIATE; UPDATE instances SET name = 'Live';")
            .unwrap();
        let report = super::super::scan(Source::ModrinthApp, root).unwrap();
        assert_eq!(report.instances.len(), 1, "{:?}", report.warnings);
        db.execute_batch("COMMIT;").unwrap();
    }
}
