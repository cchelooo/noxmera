//! Shared fallback for Sync adapters. A version is a hint, never a schema migration.
use super::{InstalledMod, LIMIT, atomic, read};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{BufReader, Read},
    path::Path,
    sync::OnceLock,
};

#[derive(Default, Debug)]
pub(crate) struct Selection {
    pub applied: BTreeSet<String>,
    pub deferred: BTreeSet<String>,
}
impl Selection {
    pub fn waiting<'a>(keys: impl IntoIterator<Item = &'a String>) -> Self {
        Self {
            applied: BTreeSet::new(),
            deferred: keys.into_iter().cloned().collect(),
        }
    }
    pub fn accept(&mut self, key: &str) {
        self.deferred.remove(key);
        self.applied.insert(key.into());
    }
}

/// Consume successful fields once; a future retry must never overwrite later in-game edits.
pub(crate) fn pending<T: Serialize>(
    path: &Path,
    expected: Option<&[u8]>,
    remainder: Option<&T>,
) -> Result<(), String> {
    if let Some(remainder) = remainder {
        let bytes = serde_json::to_vec_pretty(remainder).map_err(|e| e.to_string())?;
        if expected != Some(bytes.as_slice()) {
            atomic(path, &bytes, expected)?;
        }
    } else if expected.is_some() {
        if read(path)?.as_deref() != expected {
            return Err("Mod inheritance changed during synchronization".into());
        }
        std::fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Candidate encodings come from explicit, tested codecs, not guessed renames or units.
#[derive(Default)]
pub(crate) struct Candidates(BTreeMap<String, BTreeMap<String, Option<Value>>>);
impl Candidates {
    pub fn offer(&mut self, key: &str, path: String, encoded: Value) {
        let candidate = self
            .0
            .entry(key.into())
            .or_default()
            .entry(path)
            .or_insert(Some(encoded.clone()));
        if candidate.as_ref() != Some(&encoded) {
            *candidate = None;
        }
    }
    pub fn offer_document(&mut self, key: &str, document: &Value) {
        fn walk(out: &mut Candidates, key: &str, path: String, v: &Value) {
            if let Some(map) = v.as_object() {
                for (name, value) in map {
                    walk(
                        out,
                        key,
                        format!("{path}/{}", name.replace('~', "~0").replace('/', "~1")),
                        value,
                    );
                }
            } else {
                out.offer(key, path, v.clone());
            }
        }
        walk(self, key, String::new(), document);
    }
}

pub(crate) fn json_patch(
    document: &mut Value,
    candidates: Candidates,
    selection: &mut Selection,
    valid: impl Fn(&str, &str, &Value) -> bool,
) {
    for (key, paths) in candidates.0 {
        // Two aliases simultaneously present are ambiguous; don't choose one arbitrarily.
        let present: Vec<_> = paths
            .into_iter()
            .filter(|(path, _)| document.pointer(path).is_some())
            .collect();
        if present.len() != 1 {
            continue;
        }
        let (path, Some(encoded)) = &present[0] else {
            continue;
        };
        let old = document.pointer(path).expect("present");
        let same_type = matches!(
            (old, encoded),
            (Value::Bool(_), Value::Bool(_))
                | (Value::Number(_), Value::Number(_))
                | (Value::String(_), Value::String(_))
        );
        if same_type && valid(&key, path, old) {
            *document.pointer_mut(path).expect("present") = encoded.clone();
            selection.accept(&key);
        }
    }
}

#[derive(Deserialize)]
struct Fingerprint {
    #[serde(rename = "mod")]
    id: String,
    schema: String,
    reference: String,
    classes: BTreeMap<String, String>,
    /// Space-separated short hashes of each class's shape lines (`structure::line_hashes`), taken
    /// from the audited JAR itself. Optional: references without their JAR match exactly only.
    #[serde(default)]
    structure: BTreeMap<String, String>,
}
fn fingerprints() -> &'static [Fingerprint] {
    static LIST: OnceLock<Vec<Fingerprint>> = OnceLock::new();
    LIST.get_or_init(|| {
        serde_json::from_str(include_str!("fingerprints.json"))
            .expect("embedded audited fingerprints")
    })
}

/// Exact bytes of audited option classes, never execute Java or learn trust from user configs.
pub(crate) fn fingerprint(installed: &InstalledMod, id: &str) -> Result<Option<String>, String> {
    fingerprint_with(installed, id, fingerprints())
}
fn fingerprint_with(
    installed: &InstalledMod,
    id: &str,
    known: &[Fingerprint],
) -> Result<Option<String>, String> {
    let meta = std::fs::symlink_metadata(&installed.path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 512 * 1024 * 1024 {
        return Err("Mod JAR changed during settings inspection".into());
    }
    let mut archive = zip::ZipArchive::new(BufReader::new(
        File::open(&installed.path).map_err(|e| e.to_string())?,
    ))
    .map_err(|e| e.to_string())?;
    let (schema, present) = match_archive(&mut archive, installed, id, known)?;
    if schema.is_some() || present {
        return Ok(schema);
    }
    // NeoForge builds of some mods (Sodium) ship their classes in a nested JAR next to bundled
    // libraries. Only when the outer JAR has none of the audited classes, look inside the
    // nested JARs, bounded in number and size.
    let nested: Vec<_> = archive
        .file_names()
        .flatten()
        .filter(|n| {
            (n.starts_with("META-INF/jarjar/") || n.starts_with("META-INF/jars/"))
                && n.ends_with(".jar")
        })
        .map(|n| n.into_owned())
        .collect();
    if nested.len() > 32 {
        return Ok(None);
    }
    let mut budget = 64 * 1024 * 1024_u64;
    for name in nested {
        let mut entry = archive.by_name(&name).map_err(|e| e.to_string())?;
        if entry.size() > budget {
            return Ok(None);
        }
        let mut data = Vec::new();
        entry
            .by_ref()
            .take(budget + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() as u64 > budget {
            return Ok(None);
        }
        budget -= data.len() as u64;
        let Ok(mut inner) = zip::ZipArchive::new(std::io::Cursor::new(data)) else {
            continue;
        };
        let (schema, present) = match_archive(&mut inner, installed, id, known)?;
        if schema.is_some() || present {
            return Ok(schema);
        }
    }
    Ok(None)
}
/// The schema of one archive, and whether it holds any audited class of `id` at all.
fn match_archive<R: Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    installed: &InstalledMod,
    id: &str,
    known: &[Fingerprint],
) -> Result<(Option<String>, bool), String> {
    // A repeated name would leave one of its copies unchecked: the reader keeps only one.
    if archive.len() > 65536 || archive.has_duplicate_names() {
        return Ok((None, true));
    }
    // Names come from the central directory, without reading each entry's local header.
    let mut entries = BTreeMap::new();
    for i in 0..archive.len() {
        let name = archive
            .name_for_index(i)
            .ok_or("Entrada JAR inexistente")?
            .map_err(|e| e.to_string())?
            .into_owned();
        entries.insert(name, i);
    }
    let present = known
        .iter()
        .filter(|f| f.id == id)
        .any(|f| f.classes.keys().any(|k| entries.contains_key(k)));
    // Per class: exact SHA-256 and its shape line hashes (None if not a well-formed class).
    type Hashes = BTreeMap<String, (String, Option<BTreeSet<String>>)>;
    let mut hashes: Hashes = BTreeMap::new();
    let mut budget = 16 * 1024 * 1024_u64;
    let mut load = |name: &str, hashes: &mut Hashes| -> Result<Option<bool>, String> {
        if hashes.contains_key(name) {
            return Ok(Some(true));
        }
        let Some(&i) = entries.get(name) else {
            return Ok(Some(false));
        };
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.size() > 4 * LIMIT || entry.size() > budget {
            return Ok(None);
        }
        let mut data = Vec::new();
        entry
            .by_ref()
            .take(4 * LIMIT + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() as u64 > 4 * LIMIT || data.len() as u64 > budget {
            return Ok(None);
        }
        budget -= data.len() as u64;
        let shape = super::structure::line_hashes(&data);
        hashes.insert(
            name.to_owned(),
            (format!("{:x}", Sha256::digest(&data)), shape),
        );
        Ok(Some(true))
    };
    for known in known.iter().filter(|f| f.id == id) {
        let mut matched = true;
        for (name, expected) in &known.classes {
            match load(name, &mut hashes)? {
                None => return Ok((None, true)),
                Some(false) => {
                    matched = false;
                    break;
                }
                Some(true) => {}
            }
            if hashes.get(name).map(|h| &h.0) != Some(expected) {
                matched = false;
                break;
            }
        }
        // Added nested option classes invalidate equality too.
        if matched
            && entries.keys().any(|name| {
                name.ends_with(".class")
                    && !known.classes.contains_key(name)
                    && known.classes.keys().any(|k| {
                        let outer = k.split('$').next().unwrap_or(k).trim_end_matches(".class");
                        name.strip_prefix(outer)
                            .is_some_and(|tail| tail.starts_with('$'))
                    })
            })
        {
            matched = false;
        }
        if matched {
            return Ok((Some(known.schema.clone()), true));
        }
    }
    // Same option shape as an audited reference (a rebuild, a patch release or another
    // Minecraft mapping of unchanged options): its codec may also create missing fields.
    // A build that only added options can contain several references; the one with the
    // most kept lines is the most specific (newest) codec.
    let mut best: Option<(usize, &Fingerprint)> = None;
    for known in known
        .iter()
        .filter(|f| f.id == id && !f.structure.is_empty())
    {
        let mut matched = true;
        for (name, expected) in &known.structure {
            match load(name, &mut hashes)? {
                None => return Ok((None, true)),
                Some(false) => {
                    matched = false;
                    break;
                }
                Some(true) => {}
            }
            let kept = hashes.get(name).and_then(|h| h.1.as_ref());
            if !kept
                .is_some_and(|lines| expected.split_ascii_whitespace().all(|l| lines.contains(l)))
            {
                matched = false;
                break;
            }
        }
        let lines = known
            .structure
            .values()
            .map(|v| v.split_ascii_whitespace().count())
            .sum::<usize>();
        if matched && best.is_none_or(|(most, _)| lines >= most) {
            best = Some((lines, known));
        }
    }
    if let Some((_, known)) = best {
        log::info!(
            "Sync {id}: {} has the option shape of audited {}",
            installed.version,
            known.reference
        );
        return Ok((Some(known.schema.clone()), true));
    }
    Ok((None, present))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn field_fallback_preserves_changed_types_ambiguous_aliases_and_new_fields() {
        let mut doc = json!({"ok":true,"changed":"false","new":[1,2],"old":2,"renamed":3});
        let mut candidates = Candidates::default();
        for (key, path, value) in [
            ("a", "/ok", json!(false)),
            ("b", "/changed", json!(false)),
            ("c", "/old", json!(4)),
            ("c", "/renamed", json!(4)),
            ("d", "/missing", json!(true)),
        ] {
            candidates.offer(key, path.into(), value);
        }
        let keys = ["a".into(), "b".into(), "c".into(), "d".into()];
        let mut selection = Selection::waiting(&keys);
        json_patch(&mut doc, candidates, &mut selection, |_, _, _| true);
        assert_eq!(
            doc,
            json!({"ok":false,"changed":"false","new":[1,2],"old":2,"renamed":3})
        );
        assert_eq!(selection.applied.len(), 1);
        assert_eq!(selection.deferred.len(), 3);
    }
    #[test]
    fn embedded_signatures_are_bounded_and_unambiguous() {
        assert_eq!(fingerprints().len(), 41);
        for f in fingerprints() {
            assert!(!fingerprints().iter().any(|other| other.id == f.id
                && other.classes == f.classes
                && other.schema != f.schema));
            assert!(!f.classes.is_empty() && f.classes.len() < 64);
            for (path, hash) in &f.classes {
                assert!(path.ends_with(".class") && !path.contains(".."));
                assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
            }
            // Structure comes from the same audited classes, when their JAR was available.
            assert!(f.structure.is_empty() || f.structure.keys().eq(f.classes.keys()));
            for lines in f.structure.values() {
                assert!(
                    lines
                        .split_ascii_whitespace()
                        .all(|l| l.len() == 16 && l.bytes().all(|b| b.is_ascii_hexdigit()))
                );
            }
        }
        // Every audited reference except EMI 26.2 (snapshot without a public JAR).
        assert_eq!(
            fingerprints()
                .iter()
                .filter(|f| f.structure.is_empty())
                .map(|f| f.id.as_str())
                .collect::<Vec<_>>(),
            ["emi"]
        );
    }
    #[test]
    fn same_option_shape_matches_rebuilds_and_added_options_but_not_renames() {
        use super::super::structure::{line_hashes, tests::class};
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        let installed = InstalledMod {
            version: "next".into(),
            path: root.path().join("mod.jar"),
        };
        let name = "example/Options.class";
        let fields = |extra: &[(u16, &'static str, &'static str)]| {
            let mut all = vec![
                (0x0001, "enabled", "Z"),
                (
                    0x0001,
                    "key",
                    "Lcom/mojang/blaze3d/platform/InputConstants$Key;",
                ),
            ];
            all.extend_from_slice(extra);
            all
        };
        let audited = class(&fields(&[]), &["general"], None);
        let newer = class(&fields(&[(0x0001, "distance", "I")]), &["general"], None);
        let shape = |bytes: &[u8]| {
            line_hashes(bytes)
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>()
                .join(" ")
        };
        let reference = |schema: &str, bytes: &[u8]| Fingerprint {
            id: "example".into(),
            schema: schema.into(),
            reference: schema.into(),
            classes: BTreeMap::from([(name.into(), format!("{:x}", Sha256::digest(bytes)))]),
            structure: BTreeMap::from([(name.into(), shape(bytes))]),
        };
        let known = [reference("old", &audited), reference("new", &newer)];
        let write = |bytes: &[u8]| {
            let mut zip = zip::ZipWriter::new(File::create(&installed.path).unwrap());
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
            zip.finish().unwrap();
        };
        let check = |bytes: &[u8]| {
            write(bytes);
            fingerprint_with(&installed, "example", &known).unwrap()
        };
        // Same options under Yarn mappings: shape of "old" only.
        let yarn = class(
            &[
                (0x0001, "enabled", "Z"),
                (0x0001, "key", "Lnet/minecraft/class_3675$class_306;"),
            ],
            &["general"],
            None,
        );
        assert_eq!(check(&yarn).as_deref(), Some("old"));
        // A later build with one more option keeps both shapes: the most specific wins.
        let later = class(
            &fields(&[(0x0001, "distance", "I"), (0x0001, "brandNew", "Z")]),
            &["general"],
            None,
        );
        assert_eq!(check(&later).as_deref(), Some("new"));
        // A renamed or retyped option keeps neither.
        for changed in [
            class(&[(0x0001, "isEnabled", "Z")], &["general"], None),
            class(
                &[(0x0001, "enabled", "I"), (0x0001, "key", "L?;")],
                &["general"],
                None,
            ),
        ] {
            assert_eq!(check(&changed), None);
        }
    }
    /// Audit helper: which schema each listed real JAR gets (exact or by shape).
    #[test]
    #[ignore = "opt-in, reads only the JARs listed in NOXMERA_STRUCTURE_JARS"]
    fn report_schema_of_listed_jars() {
        let jars = std::env::var_os("NOXMERA_STRUCTURE_JARS").expect("NOXMERA_STRUCTURE_JARS");
        let ids: BTreeSet<_> = fingerprints().iter().map(|f| f.id.as_str()).collect();
        for jar in std::env::split_paths(&jars) {
            let installed = InstalledMod {
                version: jar.file_name().unwrap().to_string_lossy().into_owned(),
                path: jar.clone(),
            };
            for id in &ids {
                let exact = fingerprint_with(
                    &installed,
                    id,
                    &fingerprints()
                        .iter()
                        .filter(|f| f.id == *id)
                        .map(|f| Fingerprint {
                            id: f.id.clone(),
                            schema: f.schema.clone(),
                            reference: f.reference.clone(),
                            classes: f.classes.clone(),
                            structure: BTreeMap::new(),
                        })
                        .collect::<Vec<_>>(),
                )
                .unwrap();
                let any = fingerprint(&installed, id).unwrap();
                if any.is_some() || exact.is_some() {
                    println!(
                        "{}\t{id}\t{}\t{}",
                        installed.version,
                        any.unwrap_or_default(),
                        if exact.is_some() { "exact" } else { "shape" }
                    );
                }
            }
        }
    }
    #[test]
    fn fingerprint_accepts_identical_option_classes_but_not_modified_missing_or_added_classes() {
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        let installed = InstalledMod {
            version: "future-release".into(),
            path: root.path().join("renamed.jar"),
        };
        let known = [Fingerprint {
            id: "example".into(),
            schema: "verified-codec".into(),
            reference: "synthetic fixture".into(),
            classes: BTreeMap::from([(
                "example/Options.class".into(),
                format!("{:x}", Sha256::digest(b"options")),
            )]),
            structure: BTreeMap::new(),
        }];
        let write = |files: &[(&str, &[u8])]| {
            let mut zip = zip::ZipWriter::new(File::create(&installed.path).unwrap());
            for (name, bytes) in files {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        };
        write(&[
            ("example/Options.class", b"options"),
            ("fabric.mod.json", br#"{"version":"new-version"}"#),
            ("unrelated.class", b"changed"),
        ]);
        assert_eq!(
            fingerprint_with(&installed, "example", &known)
                .unwrap()
                .as_deref(),
            Some("verified-codec")
        );
        assert!(
            fingerprint_with(&installed, "another-mod", &known)
                .unwrap()
                .is_none()
        );
        for files in [
            vec![("example/Options.class", b"changed".as_slice())],
            vec![("example/Other.class", b"options".as_slice())],
            vec![
                ("example/Options.class", b"options".as_slice()),
                ("example/Options$Added.class", b"new".as_slice()),
            ],
        ] {
            write(&files);
            assert!(
                fingerprint_with(&installed, "example", &known)
                    .unwrap()
                    .is_none()
            );
        }
        // Writers refuse repeated names, so rename the second entry in place (same length;
        // the CRC covers only the data) to get a JAR holding the class twice.
        write(&[
            ("example/Options.class", b"options"),
            ("example/Options.clasX", b"options"),
        ]);
        let mut bytes = std::fs::read(&installed.path).unwrap();
        let (from, to) = (b"Options.clasX".as_slice(), b"Options.class".as_slice());
        let mut index = 0;
        while let Some(found) = bytes[index..].windows(from.len()).position(|w| w == from) {
            bytes[index + found..index + found + to.len()].copy_from_slice(to);
            index += found + to.len();
        }
        std::fs::write(&installed.path, bytes).unwrap();
        assert!(
            fingerprint_with(&installed, "example", &known)
                .unwrap()
                .is_none()
        );
        write(&[("example/Options.class", &vec![0; 4 * LIMIT as usize + 1])]);
        assert!(
            fingerprint_with(&installed, "example", &known)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn nested_jar_is_inspected_only_when_the_outer_jar_has_no_audited_class() {
        use std::io::Write;
        let root = tempfile::tempdir().unwrap();
        let installed = InstalledMod {
            version: "neoforge".into(),
            path: root.path().join("outer.jar"),
        };
        let known = [Fingerprint {
            id: "example".into(),
            schema: "verified-codec".into(),
            reference: "synthetic fixture".into(),
            classes: BTreeMap::from([(
                "example/Options.class".into(),
                format!("{:x}", Sha256::digest(b"options")),
            )]),
            structure: BTreeMap::new(),
        }];
        let zip = |files: &[(&str, &[u8])]| {
            let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for (name, bytes) in files {
                out.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                out.write_all(bytes).unwrap();
            }
            out.finish().unwrap().into_inner()
        };
        let inner = zip(&[("example/Options.class", b"options")]);
        let check = |files: &[(&str, &[u8])]| {
            std::fs::write(&installed.path, zip(files)).unwrap();
            fingerprint_with(&installed, "example", &known).unwrap()
        };
        for folder in ["META-INF/jarjar/mod.jar", "META-INF/jars/mod.jar"] {
            assert_eq!(
                check(&[
                    ("META-INF/jarjar/library.jar", b"not a zip"),
                    (folder, &inner)
                ])
                .as_deref(),
                Some("verified-codec")
            );
        }
        // An outer JAR with a modified audited class is decided by itself.
        assert_eq!(
            check(&[
                ("example/Options.class", b"changed"),
                ("META-INF/jars/mod.jar", &inner)
            ]),
            None
        );
        // Nested JARs elsewhere are not part of the mod.
        assert_eq!(check(&[("libs/mod.jar", &inner)]), None);
    }
    #[test]
    #[ignore = "requires NOXMERA_MOD_SCHEMA_INSTANCES; references read-only, writes only disposable fixtures"]
    fn audited_local_classes_accept_future_metadata_on_first_launch_without_changing_references() {
        use crate::xaero_settings::Component;
        use std::io::Write;
        let root = std::path::PathBuf::from(
            std::env::var_os("NOXMERA_MOD_SCHEMA_INSTANCES").expect("explicit reference root"),
        );
        let mut covered = BTreeSet::new();
        for directory in std::fs::read_dir(root).unwrap() {
            let directory = directory.unwrap().path();
            if !directory.is_dir() {
                continue;
            }
            for id in ["sodium", "sodium-extra", "xaerominimap", "xaeroworldmap"] {
                if covered.contains(id) {
                    continue;
                }
                let Some(installed) = super::super::installed_mod(&directory, id).unwrap() else {
                    continue;
                };
                let Some(schema) = fingerprint(&installed, id).unwrap() else {
                    continue;
                };
                let before = std::fs::read(&installed.path).unwrap();
                let fixture = tempfile::tempdir().unwrap();
                std::fs::create_dir(fixture.path().join("mods")).unwrap();
                let mut input = zip::ZipArchive::new(File::open(&installed.path).unwrap()).unwrap();
                let mut output = zip::ZipWriter::new(
                    File::create(fixture.path().join("mods/future.jar")).unwrap(),
                );
                for i in 0..input.len() {
                    let mut entry = input.by_index(i).unwrap();
                    if !entry.name().unwrap().ends_with(".class") {
                        continue;
                    }
                    assert!(entry.size() <= 4 * LIMIT);
                    output
                        .start_file(
                            entry.name().unwrap(),
                            zip::write::SimpleFileOptions::default(),
                        )
                        .unwrap();
                    std::io::copy(&mut entry, &mut output).unwrap();
                }
                output
                    .start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
                    .unwrap();
                output
                    .write_all(
                        json!({"id":id,"version":"99.0.0-future-fixture"})
                            .to_string()
                            .as_bytes(),
                    )
                    .unwrap();
                output.finish().unwrap();
                let dir = fixture.path();
                match id {
                    "sodium" => {
                        let p = crate::sodium_settings::Profile {
                            values: BTreeMap::from([(
                                "performance.use_entity_culling".into(),
                                "false".into(),
                            )]),
                            ..Default::default()
                        };
                        std::fs::write(
                            dir.join(crate::sodium_settings::PENDING),
                            serde_json::to_vec(&p).unwrap(),
                        )
                        .unwrap();
                        assert!(crate::sodium_settings::apply_pending(dir, "26.3").unwrap());
                        let actual = crate::sodium_settings::Profile::from_config(
                            &std::fs::read(dir.join("config/sodium-options.json")).unwrap(),
                        )
                        .unwrap();
                        assert_eq!(actual.values["performance.use_entity_culling"], "false");
                        assert!(!dir.join(crate::sodium_settings::PENDING).exists());
                    }
                    "sodium-extra" => {
                        let p = crate::sodium_extra_settings::Profile {
                            values: BTreeMap::from([(
                                "extra_settings.show_fps".into(),
                                "true".into(),
                            )]),
                            ..Default::default()
                        };
                        std::fs::write(
                            dir.join(crate::sodium_extra_settings::PENDING),
                            serde_json::to_vec(&p).unwrap(),
                        )
                        .unwrap();
                        assert!(crate::sodium_extra_settings::apply_pending(dir).unwrap());
                        let actual = crate::sodium_extra_settings::Profile::from_config(
                            &std::fs::read(dir.join("config/sodium-extra-options.json")).unwrap(),
                        )
                        .unwrap();
                        assert_eq!(actual.values["extra_settings.show_fps"], "true");
                        assert!(!dir.join(crate::sodium_extra_settings::PENDING).exists());
                    }
                    _ => {
                        let (c, key, folder) = if id == "xaerominimap" {
                            (Component::Minimap, "minimap.display_minimap", "minimap")
                        } else {
                            (Component::WorldMap, "worldmap.lighting", "world-map")
                        };
                        let p = crate::xaero_settings::Profile {
                            values: BTreeMap::from([(key.into(), "false".into())]),
                            ..Default::default()
                        };
                        std::fs::write(dir.join(c.pending()), serde_json::to_vec(&p).unwrap())
                            .unwrap();
                        let applied =
                            crate::xaero_settings::apply_pending_component(dir, c).unwrap();
                        assert_eq!(applied.applied.len(), 1);
                        assert!(applied.deferred.is_empty());
                        let actual = std::fs::read_to_string(
                            dir.join(format!("config/xaero/{folder}/profiles/default.cfg")),
                        )
                        .unwrap();
                        assert!(actual.contains(" = false\n"));
                        assert!(!dir.join(c.pending()).exists());
                    }
                }
                assert_eq!(std::fs::read(&installed.path).unwrap(), before);
                eprintln!(
                    "{id} {} -> future metadata, schema {schema}: first-launch config applied in disposable fixture",
                    installed.version
                );
                covered.insert(id.to_owned());
            }
        }
        assert_eq!(covered.len(), 4);
    }

    /// Audit helper for builds whose option classes moved package: writes the shape of every
    /// class under the `NOXMERA_STRUCTURE_PREFIXES` (`;`-separated) of each listed JAR, with
    /// the class path relative to its prefix, so two builds can be compared with `diff`.
    #[test]
    #[ignore = "opt-in audit helper: reads NOXMERA_STRUCTURE_JARS, writes NOXMERA_STRUCTURE_OUT"]
    fn dump_class_shapes_by_prefix() {
        let jars = std::env::var_os("NOXMERA_STRUCTURE_JARS").expect("NOXMERA_STRUCTURE_JARS");
        let prefixes = std::env::var("NOXMERA_STRUCTURE_PREFIXES").expect("prefixes");
        let out = std::path::PathBuf::from(
            std::env::var_os("NOXMERA_STRUCTURE_OUT").expect("NOXMERA_STRUCTURE_OUT"),
        );
        std::fs::create_dir_all(&out).unwrap();
        for jar in std::env::split_paths(&jars) {
            let mut archive = zip::ZipArchive::new(File::open(&jar).unwrap()).unwrap();
            let mut names: Vec<_> = archive
                .file_names()
                .flatten()
                .map(|n| n.into_owned())
                .collect();
            names.sort();
            let mut text = String::new();
            for name in names.iter().filter(|n| n.ends_with(".class")) {
                let Some(prefix) = prefixes.split(';').find(|p| name.starts_with(*p)) else {
                    continue;
                };
                let mut data = Vec::new();
                archive
                    .by_name(name)
                    .unwrap()
                    .read_to_end(&mut data)
                    .unwrap();
                let shape = super::super::structure::signature(&data).unwrap_or_default();
                text += &format!("## {}\n{shape}\n", &name[prefix.len()..]);
            }
            let stem = jar.file_name().unwrap().to_string_lossy().into_owned();
            std::fs::write(out.join(format!("{stem}.txt")), text).unwrap();
        }
    }

    /// Audit helper. For every listed JAR and audited reference, writes each option class's
    /// normalized shape (to diff builds) and, for byte-exact references, the structure to
    /// record in fingerprints.json. Reads only the listed JARs.
    #[test]
    #[ignore = "opt-in audit helper: reads NOXMERA_STRUCTURE_JARS, writes NOXMERA_STRUCTURE_OUT"]
    fn dump_option_class_shapes() {
        let jars = std::env::var_os("NOXMERA_STRUCTURE_JARS").expect("NOXMERA_STRUCTURE_JARS");
        let out = std::path::PathBuf::from(
            std::env::var_os("NOXMERA_STRUCTURE_OUT").expect("NOXMERA_STRUCTURE_OUT"),
        );
        let mut summary = String::new();
        let mut records = String::new();
        for jar in std::env::split_paths(&jars) {
            let mut archive = zip::ZipArchive::new(File::open(&jar).unwrap()).unwrap();
            let stem = jar.file_name().unwrap().to_string_lossy().into_owned();
            std::fs::create_dir_all(out.join(&stem)).unwrap();
            for f in fingerprints() {
                let (mut present, mut exact) = (0, true);
                let (mut text, mut shapes) = (String::new(), BTreeMap::new());
                for (name, hash) in &f.classes {
                    let Ok(mut entry) = archive.by_name(name) else {
                        exact = false;
                        text += &format!("## {name} MISSING\n");
                        continue;
                    };
                    let mut data = Vec::new();
                    entry.read_to_end(&mut data).unwrap();
                    present += 1;
                    exact &= format!("{:x}", Sha256::digest(&data)) == *hash;
                    let shape = super::super::structure::signature(&data).unwrap_or_default();
                    text += &format!("## {name}\n{shape}\n");
                    let lines = super::super::structure::line_hashes(&data).unwrap_or_default();
                    shapes.insert(
                        name.clone(),
                        lines.into_iter().collect::<Vec<_>>().join(" "),
                    );
                }
                if present == 0 {
                    continue;
                }
                let file = format!(
                    "{}@{}.txt",
                    f.id,
                    f.reference.replace(['/', ' ', '(', ')'], "_")
                );
                std::fs::write(out.join(&stem).join(file), text).unwrap();
                summary += &format!(
                    "{stem}\t{}\t{}\t{present}/{}\t{}\n",
                    f.id,
                    f.reference,
                    f.classes.len(),
                    if exact { "EXACT" } else { "-" }
                );
                if exact {
                    records += &format!(
                        "{}\n",
                        json!({"mod": f.id, "reference": f.reference, "structure": shapes})
                    );
                }
            }
        }
        std::fs::write(out.join("summary.tsv"), &summary).unwrap();
        std::fs::write(out.join("structures.jsonl"), records).unwrap();
        print!("{summary}");
    }
}
