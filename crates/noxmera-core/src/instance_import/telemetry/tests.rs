use super::*;
use crate::{LauncherPaths, instance_import};
use std::{cell::RefCell, fs, sync::Once};

thread_local! {
    static MESSAGES: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}
struct Logger;
impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata
            .target()
            .starts_with("noxmera_core::instance_import")
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            MESSAGES.with(|messages| {
                if let Some(messages) = messages.borrow_mut().as_mut() {
                    messages.push(record.args().to_string());
                }
            });
        }
    }
    fn flush(&self) {}
}
fn capture(run: impl FnOnce()) -> Vec<String> {
    static INIT: Once = Once::new();
    static LOGGER: Logger = Logger;
    INIT.call_once(|| {
        log::set_logger(&LOGGER).unwrap();
        log::set_max_level(log::LevelFilter::Info);
    });
    MESSAGES.with(|messages| *messages.borrow_mut() = Some(Vec::new()));
    run();
    MESSAGES.with(|messages| messages.borrow_mut().take().unwrap())
}

#[test]
fn constructor_is_silent_and_both_summaries_distinguish_open_stages() {
    let messages = capture(|| {
        let mut io = IoTimings::new(42);
        MESSAGES.with(|messages| assert!(messages.borrow().as_ref().unwrap().is_empty()));
        io.source_open = Duration::from_micros(1250);
        io.destination_create = Duration::from_micros(2750);
        io.report(&ImportProgress::default(), Duration::from_millis(10));
    });
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(
        messages[0].starts_with("Instance import #42: folder IO (times summed across workers);")
    );
    assert!(messages[1].starts_with("Instance import #42: IO final"));
    for message in messages {
        assert!(message.contains("open_ms=4; source_open_ms=1; destination_create_ms=2;"));
    }
}

#[test]
fn real_folder_import_logs_one_io_final_on_success_cancel_and_failure() {
    for outcome in ["completed", "cancelled", "failed"] {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("Prism");
        let game = source.join(".minecraft");
        fs::create_dir_all(&game).unwrap();
        fs::write(source.join("instance.cfg"), "[General]\nname=Telemetry\n").unwrap();
        fs::write(
            source.join("mmc-pack.json"),
            r#"{"formatVersion":1,"components":[{"uid":"net.minecraft","version":"1.21.1"}]}"#,
        )
        .unwrap();
        let original = game.join("options.txt");
        fs::write(&original, "fov:0.5\n").unwrap();
        let candidate = instance_import::scan(instance_import::Source::Prism, &source)
            .unwrap()
            .instances
            .remove(0);
        let store = InstanceStore::new(LauncherPaths::new(tmp.path().join("Noxmera")));
        let cancel = AtomicBool::new(false);
        let messages = capture(|| {
            let result = instance_import::import_instance(&store, &candidate, &cancel, |state| {
                if state.phase == instance_import::ImportPhase::Copying && state.copied_files == 0 {
                    if outcome == "cancelled" {
                        cancel.store(true, Ordering::Relaxed);
                    } else if outcome == "failed" {
                        fs::remove_file(&original).unwrap();
                    }
                }
            });
            if outcome == "completed" {
                let imported = result.unwrap();
                assert_eq!(
                    fs::read(store.directory(&imported.name).unwrap().join("options.txt")).unwrap(),
                    b"fov:0.5\n"
                );
            } else {
                assert!(result.is_err());
                assert!(store.list_summaries().unwrap().instances.is_empty());
            }
        });
        let id = messages[0].split(':').next().unwrap();
        assert!(
            !messages
                .iter()
                .any(|message| message.starts_with("Instance import #0:"))
        );
        let finals: Vec<_> = messages
            .iter()
            .filter(|message| message.contains(": IO final"))
            .collect();
        assert_eq!(finals.len(), 1, "{messages:?}");
        assert!(finals[0].starts_with(id));
        assert!(finals[0].contains("; source_open_ms="));
        assert!(finals[0].contains("; destination_create_ms="));
        assert!(
            messages
                .iter()
                .any(|message| message.starts_with(&format!("{id}: {outcome};")))
        );
    }
}
