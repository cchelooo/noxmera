//! Local bounded diagnostic reports. Never records account objects or launch arguments.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};
const LIMIT: u64 = 2 * 1024 * 1024;
const FILES: usize = 8;
struct State {
    file: Option<File>,
    path: PathBuf,
    size: u64,
}
struct Logger {
    state: Mutex<State>,
    sanitizer: Sanitizer,
}
struct Sanitizer {
    homes: Vec<String>,
    patterns: Vec<regex::Regex>,
}
impl Sanitizer {
    fn new() -> Self {
        let homes = ["USERPROFILE", "HOME"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .filter(|s| !s.is_empty())
            .flat_map(|path| {
                [
                    path.clone(),
                    path.replace('\\', "/"),
                    path.replace('\\', "\\\\"),
                ]
            })
            .collect();
        let patterns = [
            r"(?i)(?:bearer\s+|(?:access[_-]?token|refresh[_-]?token|github[_-]?token|authorization|client_secret|password|--accessToken)[\s\x22:=]+)[^\s\x22,}]+",
            r"(?i)(?:github_pat_|gh[pousr]_)[A-Za-z0-9_]+",
            r"\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)?",
            r"[A-Za-z0-9_+/=-]{48,}",
            r"https?://[^\s\x22<>]+",
        ].into_iter().map(|pattern|regex::Regex::new(pattern).expect("diagnostic redaction pattern")).collect();
        Self { homes, patterns }
    }
    fn clean(&self, text: &str) -> String {
        // Bound formatting work even for unusually large upstream errors.
        let mut output = text.chars().take(8192).collect::<String>();
        for home in &self.homes {
            output = output.replace(home, "<home>");
        }
        for pattern in &self.patterns {
            output = pattern.replace_all(&output, "<redacted>").into_owned();
        }
        output
            .chars()
            .map(|c| {
                if c.is_control() && c != '\n' && c != '\t' {
                    ' '
                } else {
                    c
                }
            })
            .collect()
    }
}
impl Logger {
    fn write(&self, level: log::Level, target: &str, message: &str) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let line = format!(
            "{} {level} {}: {}\n",
            log_timestamp(),
            target,
            self.sanitizer.clean(message)
        );
        if state.size + line.len() as u64 > LIMIT {
            state.file = None;
            let _ = fs::rename(&state.path, state.path.with_extension("previous.log"));
            state.file = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&state.path)
                .ok();
            state.size = 0;
        }
        if let Some(file) = &mut state.file {
            let _ = file.write_all(line.as_bytes());
        }
        state.size += line.len() as u64;
    }
}
impl log::Log for Logger {
    fn enabled(&self, meta: &log::Metadata<'_>) -> bool {
        meta.level() <= log::Level::Info
            && (meta.target().starts_with("noxmera_")
                // Which adapter draws (`Selected GPU`); reports strip it unless allowed.
                || meta.target() == "gpui_renderer_d3d11::directx_devices"
                || (meta.level() == log::Level::Error
                    && (meta.target().starts_with("gpui") || meta.target().is_empty())))
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            let named = record
                .target()
                .is_empty()
                .then(|| record.file().and_then(gpui_target))
                .flatten();
            let target = named.as_deref().unwrap_or(record.target());
            self.write(record.level(), target, &record.args().to_string());
        }
    }
    fn flush(&self) {
        if let Ok(mut state) = self.state.lock()
            && let Some(file) = &mut state.file
        {
            let _ = file.flush();
        }
    }
}
/// GPUI's `log_err` names its records after a `crates/` path segment, which a
/// crates.io or vendored copy lacks, so they arrive with an empty target. Name
/// them from the source file: `…/gpui-0.3.0/src/window.rs` → `gpui::window`.
fn gpui_target(file: &str) -> Option<String> {
    let file = file.replace('\\', "/");
    let parts: Vec<&str> = file.split('/').collect();
    let at = parts
        .windows(2)
        .rposition(|pair| pair[0].starts_with("gpui") && pair[1] == "src")?;
    let krate = parts[at].split('-').next()?;
    let module = parts[at + 2..].join("::");
    let module = module.trim_end_matches(".rs");
    Some(if module.is_empty() || module == krate {
        krate.to_owned()
    } else if module.starts_with(krate) {
        module.to_owned()
    } else {
        format!("{krate}::{module}")
    })
}

fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn log_timestamp() -> String {
    let value = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}.{:03}", value.as_secs(), value.subsec_millis())
}
fn files(root: &Path) -> Vec<PathBuf> {
    let mut paths = fs::read_dir(root.join("logs"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("launcher-") && name.ends_with(".log"))
                && entry
                    .file_type()
                    .is_ok_and(|kind| kind.is_file() && !kind.is_symlink())
        })
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    paths.sort();
    paths
}
pub fn init(root: &Path) {
    let folder = root.join("logs");
    if fs::symlink_metadata(&folder).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return;
    }
    if fs::create_dir_all(&folder).is_err() {
        return;
    }
    let path = folder.join(format!(
        "launcher-{}-{}.log",
        timestamp(),
        std::process::id()
    ));
    let Ok(file) = OpenOptions::new().create_new(true).write(true).open(&path) else {
        return;
    };
    let old = files(root);
    for path in old.iter().take(old.len().saturating_sub(FILES)) {
        let _ = fs::remove_file(path);
    }
    static LOGGER: OnceLock<Logger> = OnceLock::new();
    let logger = LOGGER.get_or_init(|| Logger {
        state: Mutex::new(State {
            file: Some(file),
            path,
            size: 0,
        }),
        sanitizer: Sanitizer::new(),
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
        log::info!(
            "Noxmera {} started; OS={} arch={}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            log::error!("Launcher panic: {info}");
            log::logger().flush();
            previous(info);
        }));
    }
}
pub fn export(root: &Path, destination: &Path, include_hardware: bool) -> Result<(), String> {
    write_report(
        root,
        destination,
        include_hardware
            .then(|| crate::hardware::Hardware::read_once(root))
            .as_deref(),
    )
}

fn write_report(
    root: &Path,
    destination: &Path,
    hardware: Option<&crate::hardware::Hardware>,
) -> Result<(), String> {
    if fs::symlink_metadata(root.join("logs")).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err("Logs folder cannot be a symbolic link".into());
    }
    log::logger().flush();
    let sanitizer = Sanitizer::new();
    let parent = destination.parent().ok_or("Invalid report destination")?;
    let mut output = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    writeln!(output,"Noxmera {} | {} {} | UTC epoch {}\nLauncher diagnostics. Account files and game logs are excluded.\n",env!("CARGO_PKG_VERSION"),std::env::consts::OS,std::env::consts::ARCH,timestamp()).map_err(|e|e.to_string())?;
    if let Some(hardware) = hardware {
        writeln!(output, "Hardware (current device)")
            .and_then(|_| {
                writeln!(
                    output,
                    "CPU: {}",
                    sanitizer.clean(&hardware.cpus.join(", "))
                )
            })
            .and_then(|_| writeln!(output, "GPU: {}", sanitizer.clean(&hardware.gpu_names())))
            .and_then(|_| {
                writeln!(
                    output,
                    "RAM: {}\n",
                    hardware
                        .memory_gib()
                        .map_or_else(|| "unknown".into(), |ram| format!("{ram:.1} GiB"))
                )
            })
            .map_err(|e| e.to_string())?;
    }
    let selected = files(root);
    for path in selected.iter().skip(selected.len().saturating_sub(FILES)) {
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|e| e.to_string())?
            .take(LIMIT)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        writeln!(
            output,
            "--- {} ---",
            path.file_name().unwrap().to_string_lossy()
        )
        .map_err(|e| e.to_string())?;
        for line in String::from_utf8_lossy(&bytes).lines() {
            // Old launcher logs collected these at startup. Export only the
            // current device's opt-in snapshot, even for an authorized report.
            let lower = line.to_ascii_lowercase();
            if lower.contains("hardware:") || lower.contains("selected gpu:") {
                continue;
            }
            writeln!(output, "{}", sanitizer.clean(line)).map_err(|e| e.to_string())?;
        }
    }
    output.persist(destination).map_err(|e| e.to_string())?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn export_is_bounded_and_excludes_accounts_and_secrets() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("logs")).unwrap();
        fs::write(root.path().join("accounts.json"), "account-secret").unwrap();
        fs::write(root.path().join("logs/launcher-1.log"),"Network failed: Bearer test-secret\naccess_token=other-secret\ngithub_pat_example123\nhttps://example.test/?token=secret\neyJhbGciOiJIUzI1NiJ9.eyJ1c2VyIjoiY2MiLCJleHAiOjE3MzAwMDAwMDB9.signature").unwrap();
        let output = root.path().join("report.txt");
        export(root.path(), &output, false).unwrap();
        let text = fs::read_to_string(&output).unwrap();
        for secret in [
            "account-secret",
            "test-secret",
            "other-secret",
            "github_pat_",
            "token=secret",
            "eyJhb",
        ] {
            assert!(!text.contains(secret), "{secret}");
        }
        assert!(text.contains("Network failed"));
        assert!(text.contains("redacted"));

        // The saved device snapshot never goes into a report exported without hardware.
        crate::hardware::Hardware {
            cpus: vec!["Saved Fixture CPU".into()],
            gpus: vec!["Saved Fixture GPU".into()],
            memory_bytes: Some(16 << 30),
            ..Default::default()
        }
        .save(root.path())
        .unwrap();
        export(root.path(), &output, false).unwrap();
        let text = fs::read_to_string(&output).unwrap();
        for saved in ["Saved Fixture", "Hardware (current device)", "RAM:"] {
            assert!(!text.contains(saved), "{saved}");
        }
    }
    #[test]
    fn logger_rotates_and_masks_home_paths_and_launch_tokens() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("launcher-test.log");
        fs::write(&path, "previous session detail").unwrap();
        let logger = Logger {
            state: Mutex::new(State {
                file: Some(OpenOptions::new().append(true).open(&path).unwrap()),
                path: path.clone(),
                size: LIMIT,
            }),
            sanitizer: Sanitizer {
                homes: vec!["C:\\Users\\Friend".into()],
                ..Sanitizer::new()
            },
        };
        logger.write(
            log::Level::Error,
            "noxmera_native",
            "C:\\Users\\Friend\\game failed --accessToken secret-value",
        );
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("<home>"));
        assert!(!text.contains("secret-value"));
        assert_eq!(
            fs::read_to_string(path.with_extension("previous.log")).unwrap(),
            "previous session detail"
        );
    }
    #[test]
    fn gpui_errors_without_a_target_are_named_after_their_source_file() {
        let registry = r"C:\Users\Friend\.cargo\registry\src\index.crates.io-1949\";
        assert_eq!(
            gpui_target(&format!(r"{registry}gpui-0.3.0\src\window.rs")).as_deref(),
            Some("gpui::window")
        );
        assert_eq!(
            gpui_target("/repo/vendor/gpui_platform_windows/src/events.rs").as_deref(),
            Some("gpui_platform_windows::events")
        );
        assert_eq!(
            gpui_target(&format!(r"{registry}gpui-0.3.0\src\app\async_context.rs")).as_deref(),
            Some("gpui::app::async_context")
        );
        assert_eq!(
            gpui_target(&format!(r"{registry}gpui-0.3.0\src\gpui.rs")).as_deref(),
            Some("gpui")
        );
        assert_eq!(
            gpui_target(r"C:\repo\crates\noxmera-native\src\app.rs"),
            None
        );
    }
    #[test]
    fn reports_strip_historical_hardware_and_only_include_the_opt_in_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let logs = root.path().join("logs");
        fs::create_dir(&logs).unwrap();
        for name in ["launcher-100-1.log", "launcher-101-1.previous.log"] {
            fs::write(logs.join(name), concat!(
                "100.005 INFO noxmera_native::diagnostics: Hardware: logical_threads=8; cpu=OldProcessor\n",
                "100.010 INFO gpui_renderer_d3d11::directx_devices: Selected GPU: OldAdapter; vendor_id=0x1234; device_id=0x4321\n",
                "100.011 INFO gpui_renderer_d3d11::directx_devices: Selected GPU: WARP (CPU); automatic, integrated vendor_id=0x8086 with 128 MiB of its own\n",
                "100.020 INFO noxmera_native::instance_import: Import completed\n",
            )).unwrap();
        }
        let path = root.path().join("report.txt");
        export(root.path(), &path, false).unwrap();
        let general = fs::read_to_string(&path).unwrap();
        assert!(general.contains("Import completed"));
        for field in [
            "OldProcessor",
            "OldAdapter",
            "integrated",
            "vendor_id",
            "logical_threads",
            "Hardware (current device)",
        ] {
            assert!(!general.contains(field), "{field}");
        }

        let hardware = crate::hardware::Hardware {
            cpus: vec!["Fixture CPU".into()],
            gpus: vec!["Fixture GPU".into()],
            memory_bytes: Some(16 << 30),
            ..Default::default()
        };
        write_report(root.path(), &path, Some(&hardware)).unwrap();
        let permitted = fs::read_to_string(path).unwrap();
        assert!(permitted.contains("CPU: Fixture CPU"));
        assert!(permitted.contains("GPU: Fixture GPU"));
        assert!(permitted.contains("RAM: 16.0 GiB"));
        assert!(!permitted.contains("OldProcessor"));
        assert!(!permitted.contains("OldAdapter"));
    }
}
