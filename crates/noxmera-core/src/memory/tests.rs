use super::*;
use crate::{Instance, LauncherPaths};
#[test]
fn uses_saved_memory_and_rejects_invalid_ranges() {
    assert_eq!(
        arguments(Some(768), Some(4096)).unwrap(),
        ["-Xms768M", "-Xmx4096M"]
    );
    assert_eq!(arguments(None, None).unwrap(), ["-Xms512M", "-Xmx2048M"]);
    assert!(arguments(Some(4096), Some(512)).is_err());
    assert!(arguments(Some(0), Some(2048)).is_err());
}
#[test]
fn defaults_and_recommendations_follow_the_computer() {
    // A "16 GB" laptop reports about 15.7 GiB; an "8 GB" one about 7.8 GiB.
    assert_eq!(default_maximum(16_070), 7168);
    assert_eq!(default_maximum(7_990), 4096);
    assert_eq!(default_maximum(3_900), 2048);
    assert_eq!(default_maximum(65_000), 7168);
    assert_eq!(recommended_for_mods(30), None);
    assert_eq!(recommended_for_mods(150), Some(6144));
    assert_eq!(recommended_for_mods(450), Some(10240));
    assert_eq!(recommendation_cap(7_990), 5632);
    assert_eq!(recommendation_cap(16_070), 13_824);
}

fn pack(root: &std::path::Path, maximum: u32, mods: usize) -> InstanceStore {
    let store = InstanceStore::new(LauncherPaths::new(root));
    let mut instance = Instance::new("Pack".into(), "1.21.1".into());
    instance.max_memory = Some(maximum);
    store.create(&instance).unwrap();
    let folder = store.directory("Pack").unwrap().join("mods");
    std::fs::create_dir_all(&folder).unwrap();
    for index in 0..mods {
        std::fs::write(folder.join(format!("{index}.jar")), b"").unwrap();
    }
    std::fs::write(folder.join("off.jar.disabled"), b"").unwrap();
    store
}
fn used(peak: u64) -> Used {
    Used {
        now: 0,
        peak,
        promised: peak,
    }
}
fn needs(store: &InstanceStore) -> (u64, bool) {
    let nothing = Computer {
        total: 16_000,
        free: 0,
        promised: 0,
    };
    let found = shortage(store, "Pack", nothing).unwrap();
    (found.needs, found.seen)
}

#[test]
fn what_an_instance_took_replaces_the_estimate() {
    let root = tempfile::tempdir().unwrap();
    // 44 mods do not fill 7 GiB; 165 fill what they are given.
    assert_eq!(needs(&pack(root.path(), 7168, 44)), (3072, false));
    let root = tempfile::tempdir().unwrap();
    let store = pack(root.path(), 4096, 165);
    assert_eq!(needs(&store), (5888, false));
    remember(&store, "Pack", used(5937)).unwrap();
    assert_eq!(
        needs(&store),
        (5888, true),
        "never more than its maximum allows"
    );
    // A session cut short says nothing new; fewer mods do.
    remember(&store, "Pack", used(900)).unwrap();
    assert_eq!(needs(&store).0, 5888);
    std::fs::remove_file(store.directory("Pack").unwrap().join("mods/0.jar")).unwrap();
    remember(&store, "Pack", used(3000)).unwrap();
    assert_eq!(needs(&store), (3000, true));
    // The maximum was lowered since.
    store.answer_memory_advice("Pack", Some(1024), 0).unwrap();
    assert_eq!(needs(&store).0, 1024 + BESIDES);
}
/// It was written down with a few mods, and then a modpack came in (or went out).
#[test]
fn what_it_took_stops_counting_when_the_instance_is_another_one() {
    let root = tempfile::tempdir().unwrap();
    let store = pack(root.path(), 6144, 5);
    remember(&store, "Pack", used(1900)).unwrap();
    let mods = store.directory("Pack").unwrap().join("mods");
    let add = |range: std::ops::Range<usize>| {
        for index in range {
            std::fs::write(mods.join(format!("{index}.jar")), b"").unwrap();
        }
    };
    add(5..10);
    assert_eq!(needs(&store), (1900, true), "a few more change little");
    add(10..205);
    assert_eq!(needs(&store), (6144 + BESIDES, false));
    remember(&store, "Pack", used(7600)).unwrap();
    assert_eq!(needs(&store), (7600, true));
    // Its maximum was raised: it fills that too.
    store.answer_memory_advice("Pack", Some(8192), 0).unwrap();
    assert_eq!(needs(&store), (8192 + BESIDES, false));
    for index in 20..205 {
        std::fs::remove_file(mods.join(format!("{index}.jar"))).unwrap();
    }
    assert_eq!(needs(&store), (1280 + BESIDES, false));
}
#[test]
fn only_a_real_shortage_is_told() {
    let root = tempfile::tempdir().unwrap();
    let store = pack(root.path(), 4096, 165);
    let with = |free, promised| {
        let computer = Computer {
            total: 16_000,
            free,
            promised,
        };
        shortage(&store, "Pack", computer).map(|found| found.free)
    };
    assert_eq!(with(9000, 17_000), None);
    // Less than 1 GiB missing is not noticed.
    assert_eq!(with(4900, 12_000), None);
    assert_eq!(with(4800, 12_000), Some(4800));
    // Without a page file.
    assert_eq!(with(9000, 6000), None);
    assert_eq!(with(9000, 5800), Some(5800));
}
#[cfg(windows)]
#[test]
fn reads_this_computer_and_a_process_that_has_ended() {
    let computer = computer().unwrap();
    assert!(computer.total > 1024 && computer.free <= computer.total);
    let mut child = std::process::Command::new("cmd")
        .args(["/C", "exit"])
        .spawn()
        .unwrap();
    child.wait().unwrap();
    assert!(super::used(&child).unwrap().peak > 0);
}
