//! Reads what a game session left behind (its captured output, the newest crash
//! report) and explains the likely cause in data the UI can phrase simply:
//! missing or wrong dependencies, incompatible or duplicate mods, a mod whose
//! mixins failed, a Java that is too old, memory, or the mods a report suspects.
//! It also notices Mojang's 429 rate limit, which costs the skin or server joins
//! without being a crash. Nothing here changes files.
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
    time::SystemTime,
};

/// Read at most this much of each file; causes sit near the end or in reports.
const TEXT_LIMIT: u64 = 4 * 1024 * 1024;
const MAX_SUSPECTS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    /// `requester` needs `dependency`, which is not installed.
    MissingDependency {
        requester: String,
        dependency: String,
        version: String,
    },
    /// `requester` needs another version of `dependency` than the installed one.
    WrongDependency {
        requester: String,
        dependency: String,
        version: String,
        present: String,
    },
    Incompatible {
        first: String,
        second: String,
    },
    Duplicate {
        id: String,
        files: Vec<String>,
    },
    /// A mod's code injection (mixin) failed while loading.
    Mixin {
        id: String,
    },
    /// A mod was built for a newer Java than the one used.
    JavaTooOld {
        required: Option<u32>,
    },
    OutOfMemory,
    /// The game was already closing and something (usually a mod's thread) kept
    /// it alive, so Minecraft's shutdown watchdog ended it. Saving happens before.
    ShutdownHang,
    /// The crash report names these mods.
    Suspected,
    /// A crash without a recognised cause; `description` is the report's own.
    Unknown {
        description: Option<String>,
    },
}

/// A mod to offer disabling; `file` is set when it maps to an enabled JAR.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suspect {
    pub id: String,
    pub name: String,
    pub file: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Analysis {
    pub cause: Option<Cause>,
    pub suspects: Vec<Suspect>,
    /// The crash report written by this session, if any.
    pub report: Option<PathBuf>,
    /// Mojang answered 429 (profile/skin or session join) during the session.
    pub mojang_rate_limited: bool,
    /// Essential is installed; it queries Mojang on its own at startup.
    pub essential: bool,
    /// Every dependency the loader reported missing (not only the first).
    pub missing: Vec<Missing>,
}

/// A dependency to download: its mod ID and the loader's version wording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub id: String,
    pub version: String,
    /// The enabled JAR that asked for it, when known (for a lookup by hash).
    pub requester: Option<String>,
}

/// A catalog release that satisfies a [`Missing`] dependency.
#[derive(Clone, Debug)]
pub struct Download {
    pub missing: Missing,
    pub choice: crate::mod_catalog::ChosenMod,
    /// Short version shown on the button ("0.9.2").
    pub label: String,
}

/// The version core a requirement asks for: "0.9.2+mc26.3" → "0.9.2"; ranges
/// and "or later" minimums give `None` (any recent release will do).
pub fn wanted_version(version: &str) -> Option<String> {
    let range = version_range(version)?;
    if range.starts_with(['[', '(', '>', '<', '~', '^']) || range.contains(" or ") {
        return None;
    }
    let core = range.split('+').next().unwrap_or(&range).trim();
    (!core.is_empty() && core.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .then(|| core.to_owned())
}

/// Letters and digits only, lowercase: "Cloth Config", "cloth_config" and
/// "cloth-config" compare equal.
fn key(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Mod IDs sometimes carry a major version ("yet_another_config_lib_v3").
fn id_keys(id: &str) -> Vec<String> {
    let full = key(id);
    let mut keys = vec![full.clone()];
    let trimmed = id.trim_end_matches(|c: char| c.is_ascii_digit());
    if let Some(base) = trimmed
        .strip_suffix(['v', 'V'])
        .filter(|_| trimmed.len() < id.len())
    {
        keys.push(key(base));
    }
    keys
}

fn matches_project(id: &str, slug: &str, title: &str) -> bool {
    // "YetAnotherConfigLib (YACL)": compare the title without its aside too.
    let short = title.split('(').next().unwrap_or(title);
    let names = [key(slug), key(title), key(short)];
    id_keys(id).iter().any(|wanted| {
        names
            .iter()
            .any(|name| name == wanted || *name == format!("{wanted}api"))
    })
}

/// Find `missing` on Modrinth for this instance and pick the release it asks
/// for (its version before the "+"), else the newest compatible one. `None`
/// when no project clearly matches the mod ID; nothing is installed here.
pub async fn find_download(
    api: &crate::mod_catalog::CatalogApi,
    compatibility: &crate::mod_catalog::Compatibility,
    missing: &Missing,
    // The instance's mods folder, to identify the requesting JAR by hash.
    mods: Option<&Path>,
) -> Result<Option<Download>, String> {
    use crate::mod_catalog::{ChosenMod, Provider, SortOrder};
    // The ID as words, then without a version suffix ("..._v3").
    let spaced = missing.id.replace(['_', '-'], " ");
    let mut queries = vec![spaced.clone()];
    let base = spaced.trim_end_matches(|c: char| c.is_ascii_digit());
    if let Some(base) = base
        .strip_suffix(['v', 'V'])
        .filter(|_| base.len() < spaced.len())
    {
        queries.push(base.trim().to_owned());
    }
    // (id, title, icon) of the matching project.
    let mut project: Option<(String, String, Option<String>)> = None;
    for query in queries {
        let page = api
            .search(
                Provider::Modrinth,
                compatibility,
                &query,
                0,
                SortOrder::Relevance,
            )
            .await?;
        project = page
            .projects
            .into_iter()
            .find(|project| {
                let slug = project.url.rsplit('/').next().unwrap_or_default();
                matches_project(&missing.id, slug, &project.title)
            })
            .map(|p| (p.id, p.title, p.icon));
        if project.is_some() {
            break;
        }
    }
    // IDs written as one word ("sophisticatedcore") do not search well: ask
    // Modrinth what the requesting JAR's release declares as required instead.
    if project.is_none()
        && let (Some(mods), Some(file)) = (mods, &missing.requester)
        && let Ok(sha1) = file_sha1(&mods.join(file))
    {
        project = api
            .modrinth_required_by_hash(&sha1)
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|p| matches_project(&missing.id, &p.slug, &p.title))
            .map(|p| (p.id, p.title, p.icon));
    }
    let Some((project_id, title, icon)) = project else {
        return Ok(None);
    };
    let details = api
        .details(Provider::Modrinth, &project_id, compatibility)
        .await?;
    let releases: Vec<_> = details
        .versions
        .iter()
        .filter(|r| r.file.is_some())
        .collect();
    let core = wanted_version(&missing.version);
    let contains = |name: &str, core: &str| {
        name.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
            .any(|part| part == core || part.strip_prefix('v') == Some(core))
    };
    let exact = core
        .as_deref()
        .and_then(|core| releases.iter().find(|r| contains(&r.name, core)));
    let Some(release) = exact.or_else(|| releases.first()) else {
        return Ok(None);
    };
    let label = match (&core, exact.is_some()) {
        (Some(core), true) => core.clone(),
        _ => release.name.clone(),
    };
    Ok(Some(Download {
        missing: missing.clone(),
        choice: ChosenMod {
            provider: Provider::Modrinth,
            project: project_id,
            version: release.id.clone(),
            title,
            icon,
        },
        label,
    }))
}

fn file_sha1(path: &Path) -> Result<String, String> {
    use sha1::{Digest, Sha1};
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha1::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hex::encode(hash.finalize()))
}

impl Cause {
    /// The variant's name for logs, without mod names or paths.
    pub fn kind(&self) -> &'static str {
        match self {
            Cause::MissingDependency { .. } => "missing-dependency",
            Cause::WrongDependency { .. } => "wrong-dependency",
            Cause::Incompatible { .. } => "incompatible",
            Cause::Duplicate { .. } => "duplicate",
            Cause::Mixin { .. } => "mixin",
            Cause::JavaTooOld { .. } => "java-too-old",
            Cause::OutOfMemory => "out-of-memory",
            Cause::ShutdownHang => "shutdown-hang",
            Cause::Suspected => "suspected",
            Cause::Unknown { .. } => "unknown",
        }
    }
    /// The loader refused the mod set: the game never reached the menu, whatever
    /// the exit code (its error window may close with 0).
    pub fn stops_loading(&self) -> bool {
        matches!(
            self,
            Self::MissingDependency { .. }
                | Self::WrongDependency { .. }
                | Self::Incompatible { .. }
                | Self::Duplicate { .. }
        )
    }
}

/// Loader wording of a version requirement ("any version", "version 1.2 or
/// later") as a short range; `None` means any version.
pub fn version_range(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.starts_with("any version") || text == "*" {
        return None;
    }
    Some(text.strip_prefix("version ").unwrap_or(text).to_owned())
}

impl Analysis {
    /// A loader error counts as a failure even after a clean exit code; a hang
    /// while closing does not (the session itself ended normally).
    pub fn failed(&self, exit_failed: bool) -> bool {
        (exit_failed && self.cause != Some(Cause::ShutdownHang))
            || self.cause.as_ref().is_some_and(Cause::stops_loading)
    }
    pub fn is_empty(&self) -> bool {
        self.cause.is_none() && !self.mojang_rate_limited
    }
}

fn regex(pattern: &str) -> regex::Regex {
    regex::Regex::new(pattern).expect("crash pattern")
}

static FABRIC_MISSING: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex(
        r"Mod '([^']+)' \(([^)]+)\) \S+ requires (.+?) of (?:mod )?(?:'([^']+)' \()?([\w.\-]+)\)?, which is missing",
    )
});
static FABRIC_WRONG: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex(
        r"Mod '([^']+)' \(([^)]+)\) \S+ requires (.+?) of (?:mod )?(?:'([^']+)' \()?([\w.\-]+)\)?, but only the wrong version is present: ([^!\r\n]+)",
    )
});
static FABRIC_INCOMPATIBLE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex(
        r"Mod '([^']+)' \(([^)]+)\) \S+ is incompatible with .+? of (?:mod )?(?:'([^']+)' \()?([\w.\-]+)\)?, but a matching version is present",
    )
});
static FORGE_MISSING: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex(
        r"Mod ID: '([^']+)', Requested by: '([^']+)', Expected range: '([^']*)', Actual version: '([^']*)'",
    )
});
static DUPLICATE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex(r"Mod ID: '([^']+)' from mod files: ([^\r\n]+)"));
static MIXIN: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex(
        r"Mixin (?:apply|prepare|transformation)[^\r\n]*? for mod ([\w.\-]+) failed|Mixin \[[^\]]+\] from mod ([\w.\-]+) failed",
    )
});
static CLASS_VERSION: LazyLock<regex::Regex> =
    LazyLock::new(|| regex(r"class file version (\d+)\.\d+"));
static SUSPECTED: LazyLock<regex::Regex> =
    LazyLock::new(|| regex(r"(?m)^\s*Suspected Mods?: ([^\r\n]+)"));
static NAMED_ID: LazyLock<regex::Regex> = LazyLock::new(|| regex(r"([^,(]+?)\s*\(([\w.\-]+)\)"));
static DESCRIPTION: LazyLock<regex::Regex> =
    LazyLock::new(|| regex(r"(?m)^Description: ([^\r\n]+)"));

fn read_bounded(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    if length > TEXT_LIMIT {
        file.seek(SeekFrom::Start(length - TEXT_LIMIT)).ok()?;
    }
    let mut bytes = Vec::new();
    file.take(TEXT_LIMIT).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The newest crash report written at or after `since`.
fn newest_report(directory: &Path, since: SystemTime) -> Option<PathBuf> {
    std::fs::read_dir(directory.join("crash-reports"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            let name = entry.file_name().into_string().ok()?;
            (modified >= since && name.ends_with(".txt")).then(|| (modified, entry.path()))
        })
        .max()
        .map(|(_, path)| path)
}

/// Analyse the session whose output is `game_dir/noxmera-launch.log` (rewritten at
/// every launch, so its creation marks the session start).
pub fn analyze(game_dir: &Path, failed: bool) -> Analysis {
    let output = game_dir.join("noxmera-launch.log");
    let since = std::fs::metadata(&output)
        .and_then(|m| m.created().or_else(|_| m.modified()))
        .map(|time| time - std::time::Duration::from_secs(2))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let report = newest_report(game_dir, since);
    let mut text = read_bounded(&output).unwrap_or_default();
    if let Some(path) = &report
        && let Some(report_text) = read_bounded(path)
    {
        text.push('\n');
        text.push_str(&report_text);
    }
    let mods = game_dir.join("mods");
    let installed = crate::mods::enabled_mod_ids(&mods);
    analyze_text(&text, failed, report, &installed)
}

/// The pure part of [`analyze`], for tests and other sources of text.
pub fn analyze_text(
    text: &str,
    failed: bool,
    report: Option<PathBuf>,
    installed: &[(String, Vec<String>)],
) -> Analysis {
    let mut analysis = Analysis {
        report,
        mojang_rate_limited: text.contains("Status: 429")
            || text.contains("Got rate-limit by Mojang"),
        essential: installed.iter().any(|(file, ids)| {
            ids.iter().any(|id| id == "essential")
                || file.to_ascii_lowercase().starts_with("essential")
        }),
        ..Default::default()
    };
    let file_of = |id: &str| {
        installed
            .iter()
            .find(|(_, ids)| ids.iter().any(|known| known.eq_ignore_ascii_case(id)))
            .map(|(file, _)| file.clone())
    };
    let suspect = |analysis: &mut Analysis, id: &str, name: &str| {
        let id = id.trim();
        if id.is_empty()
            || matches!(
                id,
                "minecraft" | "java" | "fabricloader" | "forge" | "neoforge"
            )
            || analysis.suspects.iter().any(|s| s.id == id)
            || analysis.suspects.len() >= MAX_SUSPECTS
        {
            return;
        }
        analysis.suspects.push(Suspect {
            id: id.to_owned(),
            name: name.trim().to_owned(),
            file: file_of(id),
        });
    };
    // Minecraft's shutdown watchdog: the player closed the game and it did not
    // exit within its grace period. Its thread dump is not a list of suspects.
    if failed
        && (text.contains("Client shutdown from post-main")
            || text.contains("ClientShutdownWatchdog"))
    {
        analysis.cause = Some(Cause::ShutdownHang);
        return analysis;
    }
    // Every missing dependency the loader listed, for download offers.
    let mut missing = |id: &str, version: &str, requester: &str| {
        let id = id.trim();
        if !id.is_empty()
            && !matches!(
                id,
                "minecraft" | "java" | "fabricloader" | "forge" | "neoforge"
            )
            && !analysis.missing.iter().any(|m| m.id == id)
            && analysis.missing.len() < MAX_SUSPECTS
        {
            analysis.missing.push(Missing {
                id: id.to_owned(),
                version: version.trim().to_owned(),
                requester: file_of(requester),
            });
        }
    };
    for found in FABRIC_MISSING.captures_iter(text) {
        missing(&found[5], &found[3], &found[2]);
    }
    for found in FORGE_MISSING.captures_iter(text) {
        if found[4].contains("MISSING") {
            missing(&found[1], &found[3], &found[2]);
        }
    }
    // Most specific first: the loader's own resolution messages.
    if let Some(found) = FABRIC_MISSING.captures(text) {
        let dependency = found
            .get(4)
            .or(found.get(5))
            .map_or("", |m| m.as_str())
            .to_owned();
        analysis.cause = Some(Cause::MissingDependency {
            requester: found[1].to_owned(),
            dependency,
            version: found[3].to_owned(),
        });
        suspect(&mut analysis, &found[2], &found[1]);
    } else if let Some(found) = FORGE_MISSING
        .captures_iter(text)
        .find(|c| c[4].contains("MISSING"))
    {
        analysis.cause = Some(Cause::MissingDependency {
            requester: found[2].to_owned(),
            dependency: found[1].to_owned(),
            version: found[3].to_owned(),
        });
        suspect(&mut analysis, &found[2], &found[2]);
    } else if let Some(found) = FABRIC_WRONG.captures(text) {
        analysis.cause = Some(Cause::WrongDependency {
            requester: found[1].to_owned(),
            dependency: found
                .get(4)
                .or(found.get(5))
                .map_or("", |m| m.as_str())
                .to_owned(),
            version: found[3].to_owned(),
            present: found[6].trim().to_owned(),
        });
        suspect(&mut analysis, &found[2], &found[1]);
    } else if let Some(found) = FORGE_MISSING.captures(text) {
        analysis.cause = Some(Cause::WrongDependency {
            requester: found[2].to_owned(),
            dependency: found[1].to_owned(),
            version: found[3].to_owned(),
            present: found[4].to_owned(),
        });
        suspect(&mut analysis, &found[2], &found[2]);
    } else if let Some(found) = FABRIC_INCOMPATIBLE.captures(text) {
        let second_id = found[4].to_owned();
        let second = found
            .get(3)
            .map_or(second_id.as_str(), |m| m.as_str())
            .to_owned();
        analysis.cause = Some(Cause::Incompatible {
            first: found[1].to_owned(),
            second: second.clone(),
        });
        suspect(&mut analysis, &found[2], &found[1]);
        suspect(&mut analysis, &second_id, &second);
    } else if let Some(found) = DUPLICATE.captures(text) {
        let files = found[2]
            .split(',')
            .map(|file| file.trim().to_owned())
            .filter(|file| !file.is_empty())
            .collect();
        analysis.cause = Some(Cause::Duplicate {
            id: found[1].to_owned(),
            files,
        });
    } else if text.contains("UnsupportedClassVersionError")
        || text.contains("compiled by a more recent version of the Java Runtime")
    {
        let required = CLASS_VERSION
            .captures_iter(text)
            .filter_map(|c| c[1].parse::<u32>().ok())
            .max()
            .map(|version| version.saturating_sub(44));
        analysis.cause = Some(Cause::JavaTooOld { required });
    } else if text.contains("java.lang.OutOfMemoryError") {
        analysis.cause = Some(Cause::OutOfMemory);
    } else if let Some(found) = MIXIN.captures(text) {
        let id = found
            .get(1)
            .or(found.get(2))
            .map_or("", |m| m.as_str())
            .to_owned();
        analysis.cause = Some(Cause::Mixin { id: id.clone() });
        suspect(&mut analysis, &id, &id);
    }
    // A report's own suspects add to (or are) the explanation.
    for found in SUSPECTED.captures_iter(text) {
        let list = &found[1];
        if list.trim().eq_ignore_ascii_case("none") || list.contains("Unknown") {
            continue;
        }
        for item in NAMED_ID.captures_iter(list) {
            suspect(&mut analysis, &item[2], &item[1]);
        }
    }
    if !failed {
        // Fabric and Forge show their own error window and may exit cleanly
        // after it closes; only their resolution errors count then.
        if !analysis.cause.as_ref().is_some_and(Cause::stops_loading) {
            analysis.cause = None;
            analysis.suspects.clear();
        }
        return analysis;
    }
    if analysis.cause.is_none() {
        analysis.cause = Some(if analysis.suspects.is_empty() {
            Cause::Unknown {
                description: DESCRIPTION
                    .captures(text)
                    .map(|found| found[1].trim().to_owned()),
            }
        } else {
            Cause::Suspected
        });
    }
    analysis
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed() -> Vec<(String, Vec<String>)> {
        vec![
            ("sodium-extra-0.5.jar".into(), vec!["sodium-extra".into()]),
            ("iris-1.7.jar".into(), vec!["iris".into()]),
            ("rei-12.jar".into(), vec!["roughlyenoughitems".into()]),
            (
                "Essential (fabric_26.1.2).jar".into(),
                vec!["essential".into()],
            ),
        ]
    }

    #[test]
    fn fabric_missing_dependency_names_the_mod_and_what_to_install() {
        let text = "net.fabricmc.loader.impl.FormattedException: Mod resolution encountered an incompatible mod set!\n\
            More details:\n\t - Mod 'Sodium Extra' (sodium-extra) 0.5.1 requires any version of fabric-api, which is missing!";
        let analysis = analyze_text(text, true, None, &installed());
        assert_eq!(
            analysis.cause,
            Some(Cause::MissingDependency {
                requester: "Sodium Extra".into(),
                dependency: "fabric-api".into(),
                version: "any version".into(),
            })
        );
        assert_eq!(
            analysis.suspects[0].file.as_deref(),
            Some("sodium-extra-0.5.jar")
        );
        let named = "\t - Mod 'Iris' (iris) 1.7.0 requires version 0.5 or later of mod 'Sodium' (sodium), which is missing!";
        assert!(matches!(
            analyze_text(named, true, None, &installed()).cause,
            Some(Cause::MissingDependency { dependency, .. }) if dependency == "Sodium"
        ));
    }

    #[test]
    fn forge_missing_and_wrong_versions_are_told_apart() {
        let missing = "Missing or unsupported mandatory dependencies:\n\tMod ID: 'architectury', Requested by: 'roughlyenoughitems', Expected range: '[9.1.12,)', Actual version: '[MISSING]'";
        let analysis = analyze_text(missing, true, None, &installed());
        assert!(matches!(
            &analysis.cause,
            Some(Cause::MissingDependency { dependency, requester, .. })
                if dependency == "architectury" && requester == "roughlyenoughitems"
        ));
        assert_eq!(analysis.suspects[0].file.as_deref(), Some("rei-12.jar"));
        let wrong = "\tMod ID: 'cloth_config', Requested by: 'roughlyenoughitems', Expected range: '[11,)', Actual version: '10.1.0'";
        assert!(matches!(
            analyze_text(wrong, true, None, &installed()).cause,
            Some(Cause::WrongDependency { present, .. }) if present == "10.1.0"
        ));
    }

    #[test]
    fn incompatible_duplicate_java_memory_and_mixin_causes() {
        let incompatible = " - Mod 'Iris' (iris) 1.7.0 is incompatible with any version of mod 'OptiFabric' (optifabric), but a matching version is present: 1.14!";
        let analysis = analyze_text(incompatible, true, None, &installed());
        assert_eq!(
            analysis.cause,
            Some(Cause::Incompatible {
                first: "Iris".into(),
                second: "OptiFabric".into()
            })
        );
        assert_eq!(analysis.suspects.len(), 2);
        let duplicate =
            "Found duplicate mods:\n\tMod ID: 'jei' from mod files: jei-1.jar, jei-2.jar";
        assert_eq!(
            analyze_text(duplicate, true, None, &[]).cause,
            Some(Cause::Duplicate {
                id: "jei".into(),
                files: vec!["jei-1.jar".into(), "jei-2.jar".into()]
            })
        );
        let java = "java.lang.UnsupportedClassVersionError: x has been compiled by a more recent version of the Java Runtime (class file version 65.0), this version only recognizes up to 61.0";
        assert_eq!(
            analyze_text(java, true, None, &[]).cause,
            Some(Cause::JavaTooOld { required: Some(21) })
        );
        assert_eq!(
            analyze_text(
                "java.lang.OutOfMemoryError: Java heap space",
                true,
                None,
                &[]
            )
            .cause,
            Some(Cause::OutOfMemory)
        );
        let mixin = "org.spongepowered.asm.mixin.transformer.throwables.MixinTransformerError: An unexpected critical error was encountered\nCaused by: Mixin [iris.mixins.json:MixinGameRenderer] from mod iris failed injection check";
        let analysis = analyze_text(mixin, true, None, &installed());
        assert_eq!(analysis.cause, Some(Cause::Mixin { id: "iris".into() }));
        assert_eq!(analysis.suspects[0].file.as_deref(), Some("iris-1.7.jar"));
    }

    #[test]
    fn report_suspects_and_unknown_crashes() {
        let report = "---- Minecraft Crash Report ----\nDescription: Rendering overlay\n\nSuspected Mods: Iris (iris), Sodium Extra (sodium-extra)";
        let analysis = analyze_text(report, true, None, &installed());
        assert_eq!(analysis.cause, Some(Cause::Suspected));
        assert_eq!(
            analysis
                .suspects
                .iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>(),
            ["iris", "sodium-extra"]
        );
        let none = "Description: Unexpected error\nSuspected Mods: None";
        assert_eq!(
            analyze_text(none, true, None, &[]).cause,
            Some(Cause::Unknown {
                description: Some("Unexpected error".into())
            })
        );
    }

    #[test]
    fn shutdown_watchdog_is_a_hang_while_closing_not_a_crash() {
        // Real 26.3 report (Vanilla Perfected, 22/11): exit code -8 after "Stopping!".
        let report = "[16:22:45] [Render thread/INFO]: Stopping!\n---- Minecraft Crash Report ----\nDescription: Client shutdown from post-main\n\njava.lang.Error: Watchdog (Client shutdown from post-main)\n\tat knot//com.mojang.blaze3d.platform.ClientShutdownWatchdog.lambda$startShutdownWatchdog$0(ClientShutdownWatchdog.java:44)\nSuspected Mods: Iris (iris)";
        let analysis = analyze_text(report, true, None, &installed());
        assert_eq!(analysis.cause, Some(Cause::ShutdownHang));
        assert!(analysis.suspects.is_empty(), "no mod to disable");
        assert!(!analysis.failed(true), "shown as a notice, not an error");
        assert!(!analysis.is_empty());
        // A clean exit with the same text says nothing.
        assert_eq!(analyze_text(report, false, None, &[]).cause, None);
    }

    #[test]
    fn loader_errors_count_after_a_clean_exit_but_runtime_noise_does_not() {
        // Real Fabric 0.17 wording (20/11, Sodium Extra without Sodium).
        let real = "- Mod 'Sodium Extra' (sodium-extra) 0.9.5+mc1.21.1 requires version 0.8.13+mc1.21.1 of sodium, which is missing!";
        let analysis = analyze_text(real, false, None, &installed());
        assert!(matches!(
            &analysis.cause,
            Some(Cause::MissingDependency { dependency, version, .. })
                if dependency == "sodium" && version_range(version).as_deref() == Some("0.8.13+mc1.21.1")
        ));
        assert!(analysis.failed(false));
        assert_eq!(
            analysis.suspects[0].file.as_deref(),
            Some("sodium-extra-0.5.jar")
        );
        let mixin = "Mixin [iris.mixins.json:X] from mod iris failed injection check";
        let clean = analyze_text(mixin, false, None, &installed());
        assert_eq!(clean.cause, None);
        assert!(clean.suspects.is_empty() && !clean.failed(false));
        assert_eq!(version_range("any version"), None);
        assert_eq!(version_range("[9.1.12,)").as_deref(), Some("[9.1.12,)"));
    }

    #[test]
    fn every_missing_dependency_is_collected_with_the_version_it_wants() {
        let fabric = "- Mod 'Sodium Extra' (sodium-extra) 0.9.5 requires version 0.9.2+mc26.3 of sodium, which is missing!\n\
            - Mod 'Sodium Extra' (sodium-extra) 0.9.5 requires any version of fabric-api, which is missing!\n\
            - Mod 'Iris' (iris) 1.9 requires version 0.9.2+mc26.3 of mod 'Sodium' (sodium), which is missing!";
        let analysis = analyze_text(fabric, true, None, &installed());
        assert_eq!(
            analysis.missing,
            [
                Missing {
                    id: "sodium".into(),
                    version: "version 0.9.2+mc26.3".into(),
                    requester: Some("sodium-extra-0.5.jar".into())
                },
                Missing {
                    id: "fabric-api".into(),
                    version: "any version".into(),
                    requester: Some("sodium-extra-0.5.jar".into())
                },
            ]
        );
        let forge = "\tMod ID: 'architectury', Requested by: 'roughlyenoughitems', Expected range: '[8,)', Actual version: '[MISSING]'\n\
            \tMod ID: 'cloth_config', Requested by: 'roughlyenoughitems', Expected range: '[11,)', Actual version: '[MISSING]'";
        assert_eq!(analyze_text(forge, true, None, &[]).missing.len(), 2);
        assert_eq!(
            wanted_version("version 0.9.2+mc26.3").as_deref(),
            Some("0.9.2")
        );
        assert_eq!(
            wanted_version("version 0.8.13+mc1.21.1").as_deref(),
            Some("0.8.13")
        );
        assert_eq!(wanted_version("version 1.2 or later"), None);
        assert_eq!(wanted_version("[8,)"), None);
        assert_eq!(wanted_version("any version"), None);
        assert!(matches_project(
            "cloth_config",
            "cloth-config",
            "Cloth Config API"
        ));
        assert!(matches_project(
            "architectury",
            "architectury-api",
            "Architectury API"
        ));
        assert!(matches_project(
            "yet_another_config_lib_v3",
            "yacl",
            "YetAnotherConfigLib (YACL)"
        ));
        assert!(!matches_project("sodium", "sodium-extra", "Sodium Extra"));
    }

    /// Live Modrinth lookups for real missing dependencies (no install).
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "Queries Modrinth"]
    async fn live_missing_dependencies_resolve_on_modrinth() {
        use crate::{
            content::ContentKind,
            mod_catalog::{CatalogApi, Compatibility},
        };
        let root = tempfile::tempdir().unwrap();
        let api = CatalogApi::new(&crate::LauncherPaths::new(root.path()));
        let cases = [
            ("1.21.1", "fabric", "sodium", "version 0.6.13+mc1.21.1"),
            ("1.21.1", "fabric", "fabric-api", "any version"),
            (
                "1.21.1",
                "fabric",
                "cloth-config",
                "version 15.0.140 or later",
            ),
            ("1.20.1", "forge", "architectury", "[9.2.14,)"),
            ("1.20.1", "forge", "cloth_config", "[11,)"),
            ("1.21.1", "neoforge", "geckolib", "[4.7,)"),
            ("1.21.1", "neoforge", "curios", "[9,)"),
            (
                "1.20.1",
                "fabric",
                "yet_another_config_lib_v3",
                "any version",
            ),
        ];
        for (minecraft, loader, id, version) in cases {
            let compatibility = Compatibility {
                kind: ContentKind::Mod,
                minecraft: minecraft.into(),
                loader: loader.into(),
            };
            let missing = Missing {
                id: id.into(),
                version: version.into(),
                requester: None,
            };
            let found = find_download(&api, &compatibility, &missing, None)
                .await
                .unwrap();
            println!(
                "{loader} {minecraft} {id} {version} -> {:?}",
                found.as_ref().map(|d| (&d.choice.title, &d.label))
            );
            assert!(found.is_some(), "{id} not found");
        }
    }

    #[test]
    fn mojang_rate_limit_is_noticed_even_after_a_normal_exit() {
        let text = "com.mojang.authlib.exceptions.MinecraftClientHttpException: Status: 429";
        let analysis = analyze_text(text, false, None, &installed());
        assert!(analysis.mojang_rate_limited && analysis.essential);
        assert_eq!(analysis.cause, None);
        assert!(!analysis.is_empty());
        assert!(analyze_text("Sound engine started", false, None, &[]).is_empty());
    }

    /// Read-only look at a real instance folder: `NOXMERA_CRASH_PROBE=<dir>`.
    #[test]
    #[ignore = "Reads a real instance folder named by NOXMERA_CRASH_PROBE"]
    fn real_instance_probe() {
        let directory = std::env::var_os("NOXMERA_CRASH_PROBE").expect("NOXMERA_CRASH_PROBE");
        let failed = std::env::var_os("NOXMERA_CRASH_PROBE_FAILED").is_some();
        println!("{:#?}", analyze(Path::new(&directory), failed));
    }

    #[test]
    fn analyze_reads_this_sessions_output_and_report() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("crash-reports")).unwrap();
        std::fs::write(
            root.path().join("noxmera-launch.log"),
            "Game crashed! Crash report saved to: crash-reports/crash.txt",
        )
        .unwrap();
        let report = root.path().join("crash-reports/crash-2026.txt");
        std::fs::write(&report, "Description: Ticking entity\nSuspected Mods: None").unwrap();
        let analysis = analyze(root.path(), true);
        assert_eq!(analysis.report.as_deref(), Some(report.as_path()));
        assert_eq!(
            analysis.cause,
            Some(Cause::Unknown {
                description: Some("Ticking entity".into())
            })
        );
    }
}
