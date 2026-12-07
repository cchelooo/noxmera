//! What stops a combination from loading and how to fix it: every conflict, the local
//! fixes that remove it (leave a new mod out, take the other version, turn an instance
//! mod off) and a Modrinth version that satisfies every mod around it.
pub use super::solver::{Conflict, Party};
use super::*;
use crate::mod_catalog::{BrowseCompatibility, BrowseType, CatalogApi, Provider};

/// A way to remove a conflict. Every fix offered was checked against the whole result:
/// it removes its conflict and leaves fewer conflicts than before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Leave a new mod of the pack out.
    Skip { item: usize },
    /// Keep the instance's version (`pack: false`) or take the pack's.
    Choose { item: usize, pack: bool },
    /// Turn an instance mod off: renamed to `.jar.disabled`, nothing is deleted.
    Disable { candidate: usize },
}

/// A version downloaded from Modrinth that replaces every JAR providing the same mod.
#[derive(Clone, Debug)]
pub struct Replacement {
    pub name: String,
    pub version: String,
    pub path: String,
    pub ids: Vec<String>,
    pub(super) candidate: usize,
}

enum Undo {
    Skip(usize, bool),
    Choose(usize, bool),
    Disable(usize),
}

impl Review {
    /// The mod's name as the user knows it; Minecraft, Java and the loader keep their id.
    pub fn party_name(&self, party: &Party) -> String {
        party
            .candidate
            .and_then(|candidate| self.names.get(&candidate).cloned())
            .unwrap_or_else(|| party.id.clone())
    }
    /// A JAR's name as the user knows it.
    pub fn candidate_name(&self, candidate: usize) -> String {
        self.names.get(&candidate).cloned().unwrap_or_else(|| {
            let path = &self.candidates[candidate].path;
            path.rsplit('/').next().unwrap_or(path).to_owned()
        })
    }
    /// Instance mods this combination turns off, with their names.
    pub fn disabled(&self) -> Vec<(usize, String)> {
        self.disabled
            .iter()
            .map(|candidate| {
                let name = self
                    .names
                    .get(candidate)
                    .cloned()
                    .unwrap_or_else(|| self.candidates[*candidate].path.clone());
                (*candidate, name)
            })
            .collect()
    }

    /// Whether a downloaded version stands in for this JAR's mod.
    pub(super) fn replaced(&self, candidate: usize) -> bool {
        let ids = self.candidates[candidate].ids();
        self.replacements
            .iter()
            .any(|r| r.candidate != candidate && r.ids.iter().any(|id| ids.contains(id)))
    }

    /// The JARs of the result and the file changes, from the choices.
    pub(super) fn assemble(&self) -> (Vec<usize>, BTreeMap<String, Option<String>>) {
        let mut changes = self.file_changes.clone();
        let mut removed = BTreeSet::new();
        let mut chosen = vec![];
        let replaced = |candidate: Option<usize>| candidate.is_some_and(|c| self.replaced(c));
        for item in &self.mods {
            match &item.status {
                ModStatus::New if item.skip || replaced(item.pack.candidate) => {}
                ModStatus::New => {
                    chosen.extend(item.pack.candidate);
                    changes.insert(item.pack.path.clone(), Some(item.pack.path.clone()));
                }
                ModStatus::Choice {
                    mine,
                    use_pack: true,
                } => {
                    for side in mine {
                        removed.extend(side.candidate);
                        changes.insert(side.path.clone(), None);
                    }
                    if !replaced(item.pack.candidate) {
                        chosen.extend(item.pack.candidate);
                        changes.insert(item.pack.path.clone(), Some(item.pack.path.clone()));
                    }
                }
                _ => {}
            }
        }
        // Instance mods turned off here or replaced by a downloaded version.
        for &local in &self.locals {
            if removed.contains(&local) {
                continue;
            }
            let path = &self.candidates[local].path;
            if self.disabled.contains(&local) {
                changes.insert(path.clone(), None);
                let off = format!("{path}.disabled");
                changes.insert(off.clone(), Some(off));
                removed.insert(local);
            } else if self.replaced(local) {
                changes.insert(path.clone(), None);
                removed.insert(local);
            }
        }
        for replacement in &self.replacements {
            chosen.push(replacement.candidate);
            changes.insert(replacement.path.clone(), Some(replacement.path.clone()));
        }
        let selected = self
            .locals
            .iter()
            .filter(|local| !removed.contains(*local))
            .copied()
            .chain(chosen)
            .collect();
        (selected, changes)
    }

    /// Whether the result loads: the solver's verdict, the loader version to use and,
    /// when it does not, every conflict (with indices into `candidates`).
    pub(super) fn check(
        &self,
        selected: &[usize],
    ) -> (Option<Issue>, Option<String>, Vec<Conflict>) {
        let fixed: Vec<solver::Candidate> = selected
            .iter()
            .map(|index| self.candidates[*index].clone())
            .collect();
        let base = self.effective_base();
        match solver::check_fixed(
            &fixed,
            &base,
            &self.incoming,
            self.java,
            self.overrides.as_ref(),
        ) {
            Ok(solution) => (None, solution.loader_version, vec![]),
            Err(issue) => {
                let mut conflicts = solver::conflicts(
                    &fixed,
                    &base,
                    base.loader_version.as_deref(),
                    self.java,
                    self.overrides.as_ref(),
                )
                .unwrap_or_default();
                for conflict in &mut conflicts {
                    conflict.remap(selected);
                }
                (Some(issue), base.loader_version.clone(), conflicts)
            }
        }
    }
    /// The instance with the loader version the user picked in the dialog, if any.
    fn effective_base(&self) -> Instance {
        let mut base = self.base.clone();
        if let Some(version) = &self.loader_override {
            base.loader_version = Some(version.clone());
        }
        base
    }

    fn toggle(&mut self, fix: &Fix) -> Option<Undo> {
        match *fix {
            Fix::Skip { item } => {
                let item_ref = self.mods.get_mut(item)?;
                let before = item_ref.skip;
                item_ref.skip = true;
                Some(Undo::Skip(item, before))
            }
            Fix::Choose { item, pack } => match &mut self.mods.get_mut(item)?.status {
                ModStatus::Choice { use_pack, .. } => {
                    let before = *use_pack;
                    *use_pack = pack;
                    Some(Undo::Choose(item, before))
                }
                _ => None,
            },
            Fix::Disable { candidate } => (self.locals.contains(&candidate)
                && self.disabled.insert(candidate))
            .then_some(Undo::Disable(candidate)),
        }
    }
    fn undo(&mut self, undo: Undo) {
        match undo {
            Undo::Skip(item, before) => self.mods[item].skip = before,
            Undo::Choose(item, before) => {
                if let ModStatus::Choice { use_pack, .. } = &mut self.mods[item].status {
                    *use_pack = before;
                }
            }
            Undo::Disable(candidate) => {
                self.disabled.remove(&candidate);
            }
        }
    }

    /// The local fixes that might remove `conflict`, before checking them.
    fn possible_fixes(&self, conflict: &Conflict) -> Vec<Fix> {
        let mut fixes = vec![];
        for candidate in conflict.candidates() {
            for (index, item) in self.mods.iter().enumerate() {
                let fix = match &item.status {
                    ModStatus::New if item.pack.candidate == Some(candidate) && !item.skip => {
                        Fix::Skip { item: index }
                    }
                    ModStatus::Choice { use_pack: true, .. }
                        if item.pack.candidate == Some(candidate) =>
                    {
                        Fix::Choose {
                            item: index,
                            pack: false,
                        }
                    }
                    ModStatus::Choice {
                        mine,
                        use_pack: false,
                    } if mine.iter().any(|side| side.candidate == Some(candidate)) => Fix::Choose {
                        item: index,
                        pack: true,
                    },
                    _ => continue,
                };
                if !fixes.contains(&fix) {
                    fixes.push(fix);
                }
            }
            if self.locals.contains(&candidate) && !self.disabled.contains(&candidate) {
                let fix = Fix::Disable { candidate };
                if !fixes.contains(&fix) {
                    fixes.push(fix);
                }
            }
        }
        fixes
    }

    /// Each conflict's fixes, keeping only those that remove it and leave fewer conflicts.
    pub(super) fn checked_fixes(&mut self) -> Vec<Vec<Fix>> {
        let before = self.conflicts.clone();
        before
            .iter()
            .map(|conflict| {
                self.possible_fixes(conflict)
                    .into_iter()
                    .filter(|fix| {
                        let Some(undo) = self.toggle(fix) else {
                            return false;
                        };
                        let (selected, _) = self.assemble();
                        let (_, _, after) = self.check(&selected);
                        self.undo(undo);
                        !after.contains(conflict) && after.len() < before.len()
                    })
                    .collect()
            })
            .collect()
    }

    /// Names for the JARs of the conflicts, read once from their metadata.
    pub(super) fn name_parties(&mut self) {
        let wanted: Vec<usize> = self
            .conflicts
            .iter()
            .flat_map(Conflict::candidates)
            .filter(|candidate| !self.names.contains_key(candidate))
            .collect();
        for candidate in wanted {
            let item = &self.candidates[candidate];
            let directory = if item.pack { &self.source } else { &self.root };
            let name = mods::jar_display(&directory.join(&item.path)).name;
            self.names.insert(candidate, name);
        }
    }
}

impl Plan {
    /// Apply a fix offered by `Review::fixes`.
    pub fn fix(&mut self, fix: &Fix) {
        if let Some(review) = &mut self.review
            && review.toggle(fix).is_some()
        {
            self.refresh();
        }
    }
    /// Turn an instance mod back on.
    pub fn enable(&mut self, candidate: usize) {
        if let Some(review) = &mut self.review
            && review.disabled.remove(&candidate)
        {
            self.refresh();
        }
    }
    /// Drop a downloaded version: the JARs it replaced come back.
    pub fn remove_replacement(&mut self, index: usize) {
        if let Some(review) = &mut self.review
            && index < review.replacements.len()
        {
            review.replacements.remove(index);
            self.refresh();
        }
    }

    /// What a Modrinth search needs to look for a version that removes `conflict` (an
    /// index into `Review::conflicts`), or `None` when no mod of it can be looked up.
    pub fn version_search(&self, conflict: usize) -> Option<VersionSearch> {
        let review = self.review.as_ref()?;
        let conflict = review.conflicts.get(conflict)?.clone();
        let jar = |party: &Party| {
            party.candidate.map(|candidate| {
                let item = &review.candidates[candidate];
                let directory = if item.pack {
                    &review.source
                } else {
                    &review.root
                };
                directory.join(&item.path)
            })
        };
        let target = |party: &Party| Target {
            id: party.id.clone(),
            jar: jar(party),
        };
        // The mod others depend on first: replacing it keeps every mod the user chose.
        let targets: Vec<Target> = match &conflict {
            Conflict::Version { by, id, found, .. } => vec![
                Target {
                    id: id.clone(),
                    jar: jar(found),
                },
                target(by),
            ],
            Conflict::Breaks { by, with } => vec![target(with), target(by)],
            Conflict::Missing { by, id, .. } => vec![
                Target {
                    id: id.clone(),
                    jar: None,
                },
                target(by),
            ],
            Conflict::Duplicate { .. } => vec![],
        }
        .into_iter()
        // Minecraft and Java are not downloadable; the loader is looked up in its own list.
        .filter(|target| {
            target.jar.is_some() || !matches!(target.id.as_str(), "minecraft" | "java")
        })
        .collect();
        if targets.is_empty() {
            return None;
        }
        let (selected, _) = review.assemble();
        Some(VersionSearch {
            targets,
            minecraft: review.base.version.clone(),
            loader: review.base.loader.clone().unwrap_or_default(),
            selected: selected
                .iter()
                .map(|index| review.candidates[*index].clone())
                .collect(),
            before: review.conflicts.len(),
            base: review.effective_base(),
            incoming: review.incoming.clone(),
            java: review.java,
            overrides: review.overrides.clone(),
            downloads: self.workspace.directory.path().join("found"),
        })
    }

    /// Go back to the instance's own loader version.
    pub fn remove_loader_override(&mut self) {
        if let Some(review) = &mut self.review
            && review.loader_override.take().is_some()
        {
            self.refresh();
        }
    }

    /// Add what a search found: a loader version, or a JAR that replaces every JAR of the
    /// same mod.
    pub fn use_found(&mut self, found: Found) -> Result<(), String> {
        let Some(review) = &mut self.review else {
            return Err("No hay revisión".into());
        };
        let Some(jar) = found.jar else {
            review.loader_override = Some(found.version);
            self.refresh();
            return Ok(());
        };
        let mut name = jar.file_name.clone();
        crate::storage::validate_portable_name(&name)?;
        while self.imported.contains_key(&format!("mods/{name}"))
            || self.source.join("mods").join(&name).exists()
        {
            name = format!("noxmera-{name}");
        }
        let path = format!("mods/{name}");
        let destination = safe_relative(&self.source, &path)?;
        fs::create_dir_all(destination.parent().ok_or("Destino inválido")?).map_err(err)?;
        fs::rename(&jar.file, &destination)
            .or_else(|_| fs::copy(&jar.file, &destination).map(|_| ()))
            .map_err(err)?;
        let fingerprint = hash(&destination, &DownloadControl::default())?;
        self.imported.insert(path.clone(), fingerprint);
        review.candidates.push(solver::Candidate {
            path: path.clone(),
            pack: true,
            mods: jar.mods,
        });
        let candidate = review.candidates.len() - 1;
        review.names.insert(candidate, found.name.clone());
        review.replacements.push(Replacement {
            name: found.name,
            version: found.version,
            path,
            ids: jar.ids,
            candidate,
        });
        self.refresh();
        Ok(())
    }
}

struct Target {
    id: String,
    /// The JAR that has it now, to find its Modrinth project by hash.
    jar: Option<PathBuf>,
}

/// A Modrinth search for a version that removes a conflict. It owns copies of what it
/// needs, so it runs off the interface thread while the plan stays where it is.
pub struct VersionSearch {
    targets: Vec<Target>,
    minecraft: String,
    loader: String,
    selected: Vec<solver::Candidate>,
    before: usize,
    base: Instance,
    incoming: Instance,
    java: u32,
    overrides: Option<serde_json::Value>,
    downloads: PathBuf,
}

/// What a search found; `Plan::use_found` adds it.
pub struct Found {
    pub name: String,
    pub version: String,
    /// The downloaded JAR; `None` for a loader version.
    jar: Option<FoundJar>,
}
struct FoundJar {
    file_name: String,
    file: PathBuf,
    mods: Vec<metadata::Mod>,
    ids: Vec<String>,
}
impl Found {
    /// A loader version rather than a mod.
    pub fn is_loader(&self) -> bool {
        self.jar.is_none()
    }
}

/// Versions tried per mod: the newest releases first, then a few betas.
const RELEASES_TRIED: usize = 6;
const PRERELEASES_TRIED: usize = 3;
const MAX_JAR_BYTES: u64 = 64 * 1024 * 1024;

impl VersionSearch {
    /// Looks for a version of each mod in turn (the depended-on one first) that removes
    /// the conflict and leaves fewer conflicts. Each candidate JAR is downloaded and its
    /// own metadata checked, since Modrinth's version names need not match the mod's.
    pub async fn run(
        self,
        api: &CatalogApi,
        control: &DownloadControl,
    ) -> Result<Option<Found>, String> {
        fs::create_dir_all(&self.downloads).map_err(err)?;
        let filter = BrowseCompatibility {
            minecraft: Some(self.minecraft.clone()),
            loader: Some(self.loader.clone()),
        };
        for target in &self.targets {
            control.check()?;
            if target.jar.is_none()
                && let Some(loader) = loader_kind(&target.id)
            {
                if let Some(found) = self.loader_version(loader).await {
                    return Ok(Some(found));
                }
                continue;
            }
            let Some(project) = self.project(api, target).await else {
                continue;
            };
            let Ok(details) = api
                .browse_filtered_details(
                    Provider::Modrinth,
                    BrowseType::Mod,
                    &project,
                    Some(&filter),
                )
                .await
            else {
                continue;
            };
            let current = target
                .jar
                .as_ref()
                .and_then(|jar| jar.file_name())
                .map(|name| name.to_string_lossy().into_owned());
            let releases = details.versions.iter().filter(|r| r.channel == "release");
            let others = details.versions.iter().filter(|r| r.channel != "release");
            let tries = releases
                .take(RELEASES_TRIED)
                .chain(others.take(PRERELEASES_TRIED));
            for release in tries {
                control.check()?;
                let Some(file) = &release.file else {
                    continue;
                };
                if Some(&file.name) == current.as_ref() || file.size > MAX_JAR_BYTES {
                    continue;
                }
                let folder = tempfile::tempdir_in(&self.downloads).map_err(err)?;
                let path = folder.path().join("download.jar");
                if crate::mod_catalog::save_download_controlled(
                    Provider::Modrinth,
                    file.clone(),
                    path.clone(),
                    control.clone(),
                    std::sync::Arc::new(|_| {}),
                )
                .await
                .is_err()
                {
                    continue;
                }
                let loader = self.loader.clone();
                let read_path = path.clone();
                let read_control = control.clone();
                let Ok(Ok(mods)) = tokio::task::spawn_blocking(move || {
                    metadata::read_bounded(
                        &read_path,
                        &loader,
                        &mut metadata::Budget::default(),
                        &read_control,
                    )
                })
                .await
                else {
                    continue;
                };
                let Some(found) = self.fits(&target.id, mods) else {
                    continue;
                };
                let (mods, version, ids) = found;
                let name = mods::jar_display(&path).name;
                let kept = folder.keep();
                return Ok(Some(Found {
                    name,
                    version,
                    jar: Some(FoundJar {
                        file_name: file.name.clone(),
                        file: kept.join("download.jar"),
                        mods,
                        ids,
                    }),
                }));
            }
        }
        Ok(None)
    }

    /// The JAR's mods, version and ids when it is `id` and the result with it in place of
    /// every JAR of the same mod has fewer conflicts, none of them its own.
    fn fits(
        &self,
        id: &str,
        mods: Vec<metadata::Mod>,
    ) -> Option<(Vec<metadata::Mod>, String, Vec<String>)> {
        let candidate = solver::Candidate {
            path: "mods/found.jar".into(),
            pack: true,
            mods,
        };
        let ids = candidate.ids();
        if !ids.iter().any(|provided| provided == id) {
            return None;
        }
        let mut set: Vec<solver::Candidate> = self
            .selected
            .iter()
            .filter(|other| !other.ids().iter().any(|other| ids.contains(other)))
            .cloned()
            .collect();
        set.push(candidate);
        let index = set.len() - 1;
        let after = match solver::check_fixed(
            &set,
            &self.base,
            &self.incoming,
            self.java,
            self.overrides.as_ref(),
        ) {
            Ok(_) => vec![],
            Err(_) => solver::conflicts(
                &set,
                &self.base,
                self.base.loader_version.as_deref(),
                self.java,
                self.overrides.as_ref(),
            )
            .ok()?,
        };
        if after.len() >= self.before || after.iter().any(|c| c.candidates().contains(&index)) {
            return None;
        }
        let candidate = set.pop()?;
        let version = candidate.version().unwrap_or_default();
        Some((candidate.mods, version, ids))
    }

    /// The newest published loader version with which the result has fewer conflicts and
    /// none about the loader.
    async fn loader_version(&self, loader: crate::loaders::Loader) -> Option<Found> {
        let versions = crate::loaders::versions(loader, &self.minecraft)
            .await
            .ok()?;
        let id = loader_id(loader);
        for version in versions.into_iter().take(64) {
            let after = solver::conflicts(
                &self.selected,
                &self.base,
                Some(&version),
                self.java,
                self.overrides.as_ref(),
            )
            .ok()?;
            let about_loader = after.iter().any(
                |conflict| matches!(conflict, Conflict::Version { id: needed, .. } if needed == id),
            );
            if !about_loader && after.len() < self.before {
                return Some(Found {
                    name: loader.label().to_owned(),
                    version,
                    jar: None,
                });
            }
        }
        None
    }

    /// The Modrinth project: by the JAR's hash, or by the mod id used as a slug.
    async fn project(&self, api: &CatalogApi, target: &Target) -> Option<String> {
        if let Some(jar) = &target.jar {
            let jar = jar.clone();
            let sha1 = tokio::task::spawn_blocking(move || {
                use sha1::{Digest, Sha1};
                let mut hasher = Sha1::new();
                let mut file = fs::File::open(jar).ok()?;
                std::io::copy(&mut file, &mut hasher).ok()?;
                Some(format!("{:x}", hasher.finalize()))
            })
            .await
            .ok()??;
            return api.modrinth_project_by_sha1(&sha1).await.ok().flatten();
        }
        for slug in [target.id.clone(), target.id.replace('_', "-")] {
            if let Ok(project) = api.project_info(Provider::Modrinth, &slug).await {
                return Some(project.id);
            }
        }
        None
    }
}

fn loader_kind(id: &str) -> Option<crate::loaders::Loader> {
    use crate::loaders::Loader;
    Some(match id {
        "fabricloader" => Loader::Fabric,
        "quilt_loader" => Loader::Quilt,
        "forge" => Loader::Forge,
        "neoforge" => Loader::NeoForge,
        _ => return None,
    })
}
fn loader_id(loader: crate::loaders::Loader) -> &'static str {
    use crate::loaders::Loader;
    match loader {
        Loader::Fabric => "fabricloader",
        Loader::Quilt => "quilt_loader",
        Loader::Forge => "forge",
        Loader::NeoForge => "neoforge",
        Loader::Vanilla => "",
    }
}
