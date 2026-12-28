//! Download and update: a mod that is already in the instance in another version is
//! replaced instead of refused. What the new files would stop from working is read from
//! the JARs themselves once downloaded, before anything in the instance is touched, and
//! the player decides: update those mods as well, or leave out what causes it.
use super::install::{Fetched, Request, check_game, fetch, publish};
use super::installed::InstalledRelease;
use super::*;
use crate::{
    InstanceStore,
    content::ContentKind,
    game::GameLauncher,
    mods::{
        JarReader, Leaving, ModStore, SameMod, is_enabled,
        review::{Problem, Trouble, TurnedOff, named_in_range},
    },
};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

/// How a new file compares with the one it takes the place of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Update,
    Downgrade,
    /// The versions cannot be compared, or they are the same one in another file.
    Replace,
}

/// A copy of a mod in the instance that a planned file takes the place of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replaced {
    pub file_name: String,
    /// Empty when it cannot be read.
    pub version: String,
    pub change: Change,
    /// Off in the Mods list: its new version stays off too.
    pub enabled: bool,
}

impl PlannedMod {
    fn key(&self) -> ModKey {
        (self.choice.provider, self.choice.project.clone())
    }
    /// It takes the place of a mod that is turned off, so it stays off.
    pub fn stays_disabled(&self) -> bool {
        !self.replaces.is_empty() && self.replaces.iter().all(|old| !old.enabled)
    }
    /// The change to show when it replaces something: going back wins over the rest.
    pub fn change(&self) -> Option<Change> {
        let has = |change| self.replaces.iter().any(|old| old.change == change);
        [Change::Downgrade, Change::Update, Change::Replace]
            .into_iter()
            .find(|change| has(*change))
    }
}

impl InstallPlan {
    /// What it takes out of the way.
    pub fn leaving(&self) -> Leaving {
        let mut leaving = self.optimization.clone().unwrap_or_else(|| Leaving {
            replaced: replaced_files(&self.files),
            disabled: vec![],
        });
        let off = self.enables.iter().map(|copy| copy.file.clone());
        leaving.replaced.extend(off);
        leaving
    }
    /// `file` is the name that a mod that it turns on will have.
    pub(super) fn turns_on(&self, file: &str) -> bool {
        self.enables.iter().any(|copy| copy.on() == file)
    }
    /// Leaves items out, and the dependencies that only they needed.
    fn without(&mut self, dropped: &HashSet<ModKey>) {
        self.files.retain(|item| !dropped.contains(&item.key()));
        loop {
            let needed: HashSet<_> = self
                .files
                .iter()
                .flat_map(|item| item.required.iter().cloned())
                .collect();
            let before = self.files.len();
            self.files
                .retain(|item| !item.dependency || needed.contains(&item.key()));
            if self.files.len() == before {
                break;
            }
        }
        self.omitted.extend(dropped.iter().cloned());
    }
}

/// Files that a plan replaces, each once.
pub(super) fn replaced_files(files: &[PlannedMod]) -> Vec<String> {
    let mut names: Vec<String> = vec![];
    for old in files.iter().flat_map(|item| &item.replaces) {
        if !names.contains(&old.file_name) {
            names.push(old.file_name.clone());
        }
    }
    names
}

/// Marks what a planned file replaces among the files its provider recognizes.
/// `needed`: another mod of the plan requires it, so it has to end up turned on.
pub(super) fn announce(
    item: &mut PlannedMod,
    published: &str,
    needed: bool,
    local: &[(Provider, InstalledRelease)],
) {
    let own = || {
        local
            .iter()
            .filter(|(provider, release)| {
                *provider == item.choice.provider && release.identity.project == item.choice.project
            })
            .map(|(_, release)| release)
    };
    let replaced = |release: &InstalledRelease| {
        let old = &release.identity.published;
        Replaced {
            file_name: release.file.file_name.clone(),
            version: release.identity.name.clone(),
            change: match published.cmp(old.as_str()) {
                _ if old.is_empty() || published.is_empty() => Change::Replace,
                Ordering::Greater => Change::Update,
                Ordering::Less => Change::Downgrade,
                Ordering::Equal => Change::Replace,
            },
            enabled: release.enabled(),
        }
    };
    let active: Vec<_> = own()
        .filter(|release| release.enabled())
        .map(replaced)
        .collect();
    if !active.is_empty() {
        item.replaces = active;
        return;
    }
    if needed {
        return;
    }
    // The newest disabled copy; older ones may be kept on purpose.
    let Some(disabled) = own().max_by(|a, b| a.identity.published.cmp(&b.identity.published))
    else {
        return;
    };
    if disabled.identity.version == item.choice.version {
        item.installed = Some(disabled.file.clone());
    } else {
        item.replaces = vec![replaced(disabled)];
    }
}

/// Gives a downloaded file the name of a mod that is turned off.
pub(super) fn disable(path: &mut PathBuf) -> Result<(), String> {
    let name = path.file_name().and_then(|name| name.to_str());
    let name = name.ok_or("Nombre de archivo inválido")?;
    let target = path.with_file_name(format!("{name}.disabled"));
    std::fs::rename(&*path, &target).map_err(|e| e.to_string())?;
    *path = target;
    Ok(())
}

/// What the player has to decide before anything is installed.
pub struct Decision {
    /// Mods that would stop working.
    pub problems: Vec<Problem>,
    /// Mods that do not work today either, whatever is decided.
    pub already: Vec<Problem>,
    /// Copies found in the instance that the plan did not announce, with the new mod's title.
    pub copies: Vec<(String, Replaced)>,
    /// What `without` leaves out: selected mods, and updates of their dependencies.
    pub left_out: Vec<PlannedMod>,
    /// What `together` changes besides the reviewed plan.
    pub also: Vec<PlannedMod>,
    /// The plan with which everything works; `None` when no such versions were found.
    pub together: Option<InstallPlan>,
    /// The plan without what causes it; `None` when nothing would be left.
    pub without: Option<InstallPlan>,
}
pub enum Outcome {
    /// How many files, and the mods that did not work before either.
    Installed(usize, Vec<Problem>),
    Decide(Box<Decision>),
}

/// Rounds of updating the mods that an update breaks.
const ROUNDS: usize = 6;
/// A mod this big is downloaded once, not to compare its versions.
const LARGE: u64 = 32 * 1024 * 1024;
/// Versions tried per mod: releases first, then a few betas.
const RELEASES_TRIED: usize = 6;
const PRERELEASES_TRIED: usize = 3;

/// Downloads a plan and installs it when it does what the player was told. Otherwise
/// nothing in the instance changes, and the answer says what to decide.
pub async fn install_reviewed(
    api: CatalogApi,
    plan: InstallPlan,
    store: InstanceStore,
    game: GameLauncher,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<Outcome, String> {
    if plan.compatibility.kind != ContentKind::Mod || plan.optimization.is_some() {
        return super::install_controlled(plan, store, game, control, progress)
            .await
            .map(|count| Outcome::Installed(count, vec![]));
    }
    let mut review = Review::new(api, &plan.name, store, game, control, progress).await?;
    review.unmet = plan
        .files
        .iter()
        .filter(|item| item.required.iter().any(|key| plan.omitted.contains(key)))
        .map(|item| item.file.name.clone())
        .collect();
    let mut checked = review.check(plan).await?;
    if checked.problems.is_empty() && checked.copies.is_empty() {
        let Checked {
            plan,
            fetched,
            already,
            ..
        } = checked;
        return publish(plan, fetched, review.store, review.game, &review.control)
            .await
            .map(|count| Outcome::Installed(count, already));
    }
    let known: HashSet<_> = checked
        .plan
        .files
        .iter()
        .map(|item| (item.key(), item.choice.version.clone()))
        .collect();
    let without = review.without(&mut checked).await?;
    let together = if checked.problems.is_empty() {
        Some(checked.plan.clone())
    } else {
        review.together(&checked).await?
    };
    // The files wait in the cache for the answer.
    review.control.check()?;
    let left_out = {
        let kept = |item: &PlannedMod| {
            let mut kept = without.iter().flat_map(|plan| &plan.files);
            kept.any(|left| left.key() == item.key())
        };
        let files = checked.plan.files.iter();
        files
            .filter(|item| item.installed.is_none() && !kept(item))
            .filter(|item| !item.dependency || !item.replaces.is_empty())
            .cloned()
            .collect()
    };
    let also = together.iter().flat_map(|plan| &plan.files);
    Ok(Outcome::Decide(Box::new(Decision {
        also: also
            .filter(|item| !known.contains(&(item.key(), item.choice.version.clone())))
            .filter(|item| item.installed.is_none())
            .cloned()
            .collect(),
        problems: checked.problems,
        already: checked.already,
        copies: checked.copies,
        left_out,
        together,
        without,
    })))
}

pub(super) struct Review {
    pub api: CatalogApi,
    pub store: InstanceStore,
    pub game: GameLauncher,
    pub control: DownloadControl,
    progress: DownloadProgressCallback,
    pub mods: ModStore,
    /// Moves to the disk worker and back; `None` without a mod loader.
    reader: Option<JarReader>,
    /// Files whose dependencies the player took out of the list: not told again.
    unmet: HashSet<String>,
    /// It started from conflicts of the instance, not from mods that the player picked.
    repairing: bool,
    /// The mods that are turned off, for a repair.
    pub off: Vec<TurnedOff>,
    /// Problems that the instance already has and that are to be solved too.
    pub asked: Vec<Problem>,
    /// Those of them without a version that solves them.
    pub unsolved: Vec<Problem>,
    /// What solving them would break, without a version that avoids it.
    pub blockers: Vec<Problem>,
    /// Mods that have to keep a version that another one accepts (its range).
    pub limits: Vec<(ModKey, String)>,
    /// Whether the mods in the way may be turned off, and the files that would be.
    pub may_disable: bool,
    pub turned_off: Vec<String>,
}

/// What [`Review::look`] finds.
pub(super) struct Seen {
    same: Vec<(usize, SameMod)>,
    pub problems: Vec<Problem>,
    pub already: Vec<Problem>,
}

/// A downloaded plan and what it would do.
pub(super) struct Checked {
    pub plan: InstallPlan,
    pub fetched: Fetched,
    pub problems: Vec<Problem>,
    pub already: Vec<Problem>,
    pub copies: Vec<(String, Replaced)>,
}
impl Checked {
    /// The planned file that would be saved as `name`.
    pub fn incoming(&self, name: &str) -> Option<&PlannedMod> {
        self.new_files()
            .find(|(_, path)| path.file_name().is_some_and(|file| file == name))
            .map(|(item, _)| item)
    }
    fn new_files(&self) -> impl Iterator<Item = (&PlannedMod, &PathBuf)> {
        let new = self
            .plan
            .files
            .iter()
            .filter(|item| item.installed.is_none());
        new.zip(&self.fetched.paths)
    }
    fn selected(&self, item: &PlannedMod) -> bool {
        !item.dependency
    }
}

/// Which mod gets another version to solve a problem.
enum Target {
    /// A file of the instance; older versions count when `older`.
    Installed { file: String, older: bool },
    /// A planned mod that the player did not pick.
    Planned(ModKey),
}

impl Target {
    /// It is the mod in this file of the instance.
    fn is(&self, name: &str) -> bool {
        matches!(self, Self::Installed { file, .. } if file == name)
    }
}

/// The same trouble between the same mods, whatever their versions.
pub(super) fn same_trouble(first: &Problem, second: &Problem) -> bool {
    first.name == second.name
        && match (&first.trouble, &second.trouble) {
            (
                Trouble::Version { id: a, .. }
                | Trouble::Without { id: a, .. }
                | Trouble::Missing { id: a },
                Trouble::Version { id: b, .. }
                | Trouble::Without { id: b, .. }
                | Trouble::Missing { id: b },
            ) => a == b,
            (Trouble::Conflict { name: a, .. }, Trouble::Conflict { name: b, .. }) => a == b,
            _ => false,
        }
}
/// A version, and the trouble it was tried for: one that does not solve a problem may
/// solve another.
type Tried = (ModKey, String, (String, String));
fn about(problem: &Problem) -> (String, String) {
    let other = match &problem.trouble {
        Trouble::Version { id, .. } | Trouble::Without { id, .. } | Trouble::Missing { id } => id,
        Trouble::Conflict { name, .. } => name,
    };
    (problem.name.clone(), other.clone())
}
/// The other file of a problem; empty when there is none, or it is the game or the loader.
pub(super) fn other_file(problem: &Problem) -> &str {
    match &problem.trouble {
        Trouble::Without { file, .. }
        | Trouble::Version { file, .. }
        | Trouble::Conflict { file, .. } => file,
        Trouble::Missing { .. } => "",
    }
}

impl Review {
    pub async fn new(
        api: CatalogApi,
        name: &str,
        store: InstanceStore,
        game: GameLauncher,
        control: DownloadControl,
        progress: DownloadProgressCallback,
    ) -> Result<Self, String> {
        let mods = ModStore::new(store.clone(), name.to_owned());
        let list = mods.clone();
        let reader = tokio::task::spawn_blocking(move || list.jar_reader())
            .await
            .map_err(|_| "No se pudieron comprobar los mods instalados")??;
        Ok(Self {
            api,
            store,
            game,
            control,
            progress,
            mods,
            reader,
            unmet: HashSet::new(),
            repairing: false,
            off: vec![],
            asked: vec![],
            unsolved: vec![],
            blockers: vec![],
            limits: vec![],
            may_disable: false,
            turned_off: vec![],
        })
    }
    /// The same, to solve conflicts of the instance.
    pub async fn repairing(mut self) -> Result<Self, String> {
        self.repairing = true;
        let mods = self.mods.clone();
        self.off = tokio::task::spawn_blocking(move || mods.turned_off())
            .await
            .map_err(|_| "No se pudieron comprobar los mods instalados")??;
        Ok(self)
    }
    pub fn matching(&self) {
        (self.progress)(DownloadProgress {
            phase: DownloadPhase::Matching,
            file: String::new(),
            file_index: 0,
            file_count: 0,
            downloaded_bytes: 0,
            reused_bytes: 0,
            total_bytes: 0,
        });
    }

    /// What `sources` in place of `leaving` would do, off the async threads.
    pub async fn look(
        &mut self,
        sources: Vec<PathBuf>,
        mut leaving: Vec<String>,
        needs: bool,
    ) -> Result<Seen, String> {
        leaving.extend(self.turned_off.iter().cloned());
        self.control.check()?;
        let mods = self.mods.clone();
        let mut reader = self.reader.take();
        let (reader, result) = tokio::task::spawn_blocking(move || {
            let result = mods.review_change(&sources, &leaving, needs, reader.as_mut());
            (reader, result)
        })
        .await
        .map_err(|_| "No se pudieron comprobar los mods instalados")?;
        self.reader = reader;
        let mut result = result?;
        result.problems.retain(|problem| {
            !matches!(problem.trouble, Trouble::Missing { .. })
                || !self.unmet.contains(&problem.file)
        });
        let (asked, already) = result
            .already
            .into_iter()
            .partition(|problem| self.asked.iter().any(|a| same_trouble(a, problem)));
        result.problems.extend::<Vec<_>>(asked);
        Ok(Seen {
            same: result.same,
            problems: result.problems,
            already,
        })
    }

    pub async fn check(&mut self, mut plan: InstallPlan) -> Result<Checked, String> {
        if self.repairing {
            self.use_copies(&mut plan).await?;
        }
        let mut fetched = fetch(
            &plan,
            &self.store,
            &self.game,
            &self.control,
            self.progress.clone(),
        )
        .await?;
        self.matching();
        self.drop_copies(&mut plan, &mut fetched).await?;
        // The next plans, and the answer, take these files from the cache.
        let cache = self.cache(&fetched.files);
        for (file, path) in fetched.files.iter().zip(&fetched.paths) {
            cache.remember(file, path, &self.control).await?;
        }
        let mut copies = vec![];
        let look = (fetched.paths.clone(), plan.leaving().files());
        let mut seen = self.look(look.0, look.1, plan.dependencies).await?;
        let needed: HashSet<_> = plan
            .files
            .iter()
            .flat_map(|item| item.required.iter().cloned())
            .collect();
        let mut turned_off = false;
        for (index, copy) in std::mem::take(&mut seen.same) {
            let new = plan
                .files
                .iter_mut()
                .filter(|item| item.installed.is_none());
            let Some(item) = new.into_iter().nth(index) else {
                continue;
            };
            if !copy.enabled && (self.repairing || needed.contains(&item.key())) {
                continue;
            }
            let replaced = Replaced {
                file_name: copy.file_name,
                version: copy.version,
                change: match copy.order {
                    Some(Ordering::Greater) => Change::Update,
                    Some(Ordering::Less) => Change::Downgrade,
                    _ => Change::Replace,
                },
                enabled: copy.enabled,
            };
            copies.push((item.choice.title.clone(), replaced.clone()));
            if replaced.enabled && item.stays_disabled() {
                // The copy that loads is another one: the disabled one stays.
                item.replaces.clear();
                let path = &mut fetched.paths[index];
                let on = path.with_extension("");
                std::fs::rename(&*path, &on).map_err(|e| e.to_string())?;
                *path = on;
                turned_off = true;
            }
            item.replaces.push(replaced);
            if item.stays_disabled() && fetched.paths[index].extension().is_some_and(|e| e == "jar")
            {
                disable(&mut fetched.paths[index])?;
                turned_off = true;
            }
        }
        if turned_off {
            let look = (fetched.paths.clone(), plan.leaving().files());
            seen = self.look(look.0, look.1, plan.dependencies).await?;
        }
        check_game(&plan, &self.game)?;
        Ok(Checked {
            plan,
            fetched,
            problems: seen.problems,
            already: seen.already,
            copies,
        })
    }

    /// What is missing has to load: a copy that is off stays there, and so does not leave
    /// the new one off too. If it is the very file to download, it is turned on instead.
    async fn use_copies(&self, plan: &mut InstallPlan) -> Result<(), String> {
        for item in &mut plan.files {
            if item.stays_disabled() {
                item.replaces.clear();
            }
            if self.off.is_empty() || !item.replaces.is_empty() {
                continue;
            }
            if item.installed.is_none() {
                let wanted = [(item.file.sha1.clone(), item.file.size)];
                let mods = self.mods.clone();
                item.installed =
                    tokio::task::spawn_blocking(move || mods.find_file(&wanted, false))
                        .await
                        .map_err(|_| "No se pudieron comprobar los mods instalados")??;
            }
            let own = item.installed.as_ref().map(|own| &own.file_name);
            if let Some(copy) = self.off.iter().find(|copy| Some(&copy.file) == own)
                && !plan.enables.contains(copy)
            {
                plan.enables.push(copy.clone());
            }
        }
        Ok(())
    }
    /// A mod that is downloaded in another version is not turned on too.
    async fn drop_copies(
        &self,
        plan: &mut InstallPlan,
        fetched: &mut Fetched,
    ) -> Result<(), String> {
        let new = fetched.files.len();
        if plan.enables.is_empty() || new == 0 {
            return Ok(());
        }
        let paths = fetched.paths[..new].to_vec();
        let ids = tokio::task::spawn_blocking(move || {
            let ids = paths.iter().map(|path| crate::mods::jar_ids(path));
            ids.collect::<Result<Vec<_>, _>>()
        });
        let ids = ids
            .await
            .map_err(|_| "No se pudieron comprobar los mods instalados")??;
        let brought = |copy: &TurnedOff| ids.iter().flatten().any(|id| copy.ids.contains(id));
        // The copies come after the downloads, in the same order.
        let copies = fetched.paths.split_off(new);
        for (copy, path) in std::mem::take(&mut plan.enables).into_iter().zip(copies) {
            if !brought(&copy) {
                plan.enables.push(copy);
                fetched.paths.push(path);
            }
        }
        Ok(())
    }

    fn cache(&self, files: &[DownloadFile]) -> super::reuse::LocalFiles {
        super::reuse::LocalFiles::new(self.store.clone(), ContentKind::Mod, files)
    }

    /// The plan without the mods that cause the problems (or that would replace a copy
    /// nobody mentioned).
    async fn without(&mut self, checked: &mut Checked) -> Result<Option<InstallPlan>, String> {
        let mut plan = checked.plan.clone();
        let paths: HashMap<ModKey, PathBuf> = checked
            .new_files()
            .map(|(item, path)| (item.key(), path.clone()))
            .collect();
        let mut problems = checked.problems.clone();
        if problems.is_empty() {
            let copied: HashSet<_> = checked
                .copies
                .iter()
                .map(|(_, old)| &old.file_name)
                .collect();
            let dropped = plan
                .files
                .iter()
                .filter(|item| item.replaces.iter().any(|o| copied.contains(&o.file_name)))
                .map(PlannedMod::key)
                .collect();
            plan.without(&dropped);
            return Ok(something_new(plan));
        }
        while !problems.is_empty() {
            let mut dropped = HashSet::new();
            for problem in &problems {
                let by_file = |name: &str| {
                    let item = checked.incoming(name)?;
                    plan.files.iter().find(|left| left.key() == item.key())
                };
                let replacing = |name: &str| {
                    plan.files
                        .iter()
                        .find(|item| item.replaces.iter().any(|old| old.file_name == name))
                };
                let other = other_file(problem);
                let cause = match problem.trouble {
                    Trouble::Without { .. } => replacing(other).or_else(|| by_file(&problem.file)),
                    _ => by_file(&problem.file).or_else(|| by_file(other)),
                };
                dropped.extend(cause.map(PlannedMod::key));
            }
            if dropped.is_empty() {
                return Ok(None);
            }
            plan.without(&dropped);
            if something_new(plan.clone()).is_none() {
                return Ok(None);
            }
            let sources = plan
                .files
                .iter()
                .filter_map(|item| paths.get(&item.key()).cloned())
                .collect();
            let look = self.look(sources, plan.leaving().files(), plan.dependencies);
            problems = look.await?.problems;
        }
        Ok(something_new(plan))
    }

    /// The plan plus the updates with which every mod works, if they exist.
    /// One that was there before and has no solution is left as it is.
    pub async fn together(&mut self, start: &Checked) -> Result<Option<InstallPlan>, String> {
        let mut settled: HashMap<ModKey, ChosenMod> = HashMap::new();
        let mut tried: HashSet<Tried> = HashSet::new();
        let mut last: Option<Checked> = None;
        for _ in 0..ROUNDS {
            let current = last.as_ref().unwrap_or(start);
            let mut changed: HashSet<ModKey> = HashSet::new();
            let mut blocked = false;
            for problem in &current.problems {
                self.control.check()?;
                let mut solved = false;
                for target in targets(current, problem) {
                    let found = self
                        .another_version(current, problem, &target, &mut tried, &changed)
                        .await?;
                    match found {
                        Search::Found(choice) => {
                            let key = (choice.provider, choice.project.clone());
                            changed.insert(key.clone());
                            settled.insert(key, *choice);
                        }
                        Search::Changing => {}
                        Search::Nothing => continue,
                    }
                    solved = true;
                    break;
                }
                if !solved {
                    log::info!("No version solves this: {problem}");
                    let asked = self.asked.iter().position(|a| same_trouble(a, problem));
                    match asked {
                        Some(asked) => self.unsolved.push(self.asked.remove(asked)),
                        // A repair names every mod that stands in the way.
                        None if self.repairing => {
                            self.blockers.push(problem.clone());
                            if let Trouble::Version { accepted, file, .. } = &problem.trouble
                                && let Some(item) = current.incoming(file)
                            {
                                self.limits.push((item.key(), accepted.clone()));
                            }
                            if self.may_disable
                                && current.incoming(&problem.file).is_none()
                                && !current.plan.turns_on(&problem.file)
                            {
                                self.turned_off.push(problem.file.clone());
                            } else {
                                blocked = true;
                            }
                        }
                        None => return Ok(None),
                    }
                }
            }
            if blocked {
                return Ok(None);
            }
            if settled.is_empty() && start.plan.files.is_empty() {
                return Ok(None);
            }
            let selected = start.plan.files.iter().filter(|item| start.selected(item));
            let request = Request {
                choices: selected.map(|item| item.choice.clone()).collect(),
                settled: settled.clone(),
                dependencies: start.plan.dependencies,
                optimization: None,
            };
            let plan = &start.plan;
            let next = self
                .api
                .plan_request(
                    self.store.clone(),
                    plan.name.clone(),
                    plan.compatibility.clone(),
                    request,
                )
                .await;
            let next = match next {
                Ok(next) => next,
                Err(error) => {
                    log::info!("The mods could not be updated together: {error}");
                    return Ok(None);
                }
            };
            let mut omitted = plan.omitted.clone();
            omitted.retain(|key| !settled.contains_key(key));
            let mut next = next.with_selection(true, &omitted);
            next.enables.clone_from(&plan.enables);
            let checked = self.check(next).await?;
            if checked.problems.is_empty() {
                return Ok(Some(checked.plan));
            }
            last = Some(checked);
        }
        Ok(None)
    }

    /// A version of `target` with which `problem` goes away, preferring one that brings
    /// no new problems: those are for the next round.
    async fn another_version(
        &mut self,
        current: &Checked,
        problem: &Problem,
        target: &Target,
        tried: &mut HashSet<Tried>,
        changed: &HashSet<ModKey>,
    ) -> Result<Search, String> {
        let compatibility = current.plan.compatibility.clone();
        let mut leaving = current.plan.leaving().files();
        let mut sources = current.fetched.paths.clone();
        let (key, now, published, older) = match target {
            Target::Installed { file, older } => {
                let Some((provider, release)) = self.identify(current, file).await else {
                    return Ok(Search::Nothing);
                };
                leaving.push(file.clone());
                let identity = release.identity;
                let key = (provider, identity.project);
                (key, identity.version, identity.published, *older)
            }
            Target::Planned(key) => {
                let Some((item, path)) = current.new_files().find(|(item, _)| item.key() == *key)
                else {
                    return Ok(Search::Nothing);
                };
                sources.retain(|source| source != path);
                (
                    key.clone(),
                    item.choice.version.clone(),
                    String::new(),
                    true,
                )
            }
        };
        if changed.contains(&key) {
            return Ok(Search::Changing);
        }
        let Ok(versions) = self.api.versions(key.0, &key.1, &compatibility).await else {
            return Ok(Search::Nothing);
        };
        let usable = |release: &&Release| {
            release.id != now
                && (older || release.published > published)
                && release
                    .file
                    .as_ref()
                    .is_some_and(|file| check_files(file, key.0).is_ok())
        };
        let near = self.counterpart_day(current, problem, &key).await;
        let (stable, others): (Vec<_>, Vec<_>) = versions
            .items
            .iter()
            .filter(usable)
            .partition(|release| release.channel == "release");
        let mut candidates = worth_trying(&stable, near, older, RELEASES_TRIED);
        candidates.extend(worth_trying(&others, near, older, PRERELEASES_TRIED));
        // The published name is a hint of which one will do: a big mod is not downloaded
        // several times to find out.
        let fabric_like = matches!(compatibility.loader.as_str(), "fabric" | "quilt");
        let hint = |release: &Release| match &problem.trouble {
            Trouble::Version { accepted, file, .. } if target.is(file) => {
                named_in_range(fabric_like, accepted, &release.name)
            }
            _ => None,
        };
        // Already found out: that version leaves out a mod that has to stay.
        let limited = |release: &Release| {
            !self.may_disable
                && self.limits.iter().any(|(limited, accepted)| {
                    *limited == key
                        && named_in_range(fabric_like, accepted, &release.name) == Some(false)
                })
        };
        candidates.retain(|release| !limited(release));
        candidates.sort_by_key(|release| hint(release) != Some(true));
        let mut fallback = None;
        for release in candidates {
            let large = release.file.as_ref().is_some_and(|file| file.size > LARGE);
            if large && (fallback.is_some() || hint(&release) == Some(false)) {
                continue;
            }
            if !tried.insert((key.clone(), release.id.clone(), about(problem))) {
                continue;
            }
            let Some((_folder, path)) = self.download(&release).await? else {
                continue;
            };
            let mut sources = sources.clone();
            sources.push(path);
            let look = self.look(sources, leaving.clone(), current.plan.dependencies);
            let Ok(Seen {
                problems: after, ..
            }) = look.await
            else {
                self.control.check()?;
                continue;
            };
            if after.iter().any(|left| same_trouble(left, problem)) {
                continue;
            }
            let better = after.len() < current.problems.len();
            if better || fallback.is_none() {
                self.api.remember_release(key.0, release.clone());
                fallback = Some(release);
            }
            if better {
                break;
            }
        }
        let Some(release) = fallback else {
            return Ok(Search::Nothing);
        };
        let project = self.api.project_info(key.0, &key.1).await.ok();
        Ok(Search::Found(Box::new(ChosenMod {
            provider: key.0,
            project: key.1,
            version: release.id,
            title: project
                .as_ref()
                .map_or_else(|| release.name.clone(), |project| project.title.clone()),
            icon: project.and_then(|project| project.icon),
        })))
    }

    /// When the other mod of a problem was published: versions that work together
    /// usually came out together.
    async fn counterpart_day(
        &self,
        current: &Checked,
        problem: &Problem,
        key: &ModKey,
    ) -> Option<i64> {
        for file in [problem.file.as_str(), other_file(problem)] {
            let published = match current.incoming(file) {
                Some(item) if item.key() == *key => continue,
                Some(item) => {
                    let release = self.api.version(&item.choice, &current.plan.compatibility);
                    release.await.ok()?.published
                }
                None => match self.identify(current, file).await {
                    Some((_, release)) if release.identity.project != key.1 => {
                        release.identity.published
                    }
                    _ => continue,
                },
            };
            return day(&published);
        }
        None
    }

    /// Who publishes a file of the instance: the plan's provider first.
    async fn identify(
        &self,
        current: &Checked,
        file: &str,
    ) -> Option<(Provider, InstalledRelease)> {
        let first = current.plan.files.first();
        let first = first.map_or(Provider::Modrinth, |item| item.choice.provider);
        let second = match first {
            Provider::Modrinth => Provider::CurseForge,
            Provider::CurseForge => Provider::Modrinth,
        };
        for provider in [first, second] {
            let found = self
                .api
                .installed_identities(provider, self.mods.clone(), true, vec![])
                .await;
            let releases = found.map(|found| found.releases).unwrap_or_default();
            if let Some(release) = releases.into_iter().find(|release| {
                release.file.file_name == file && !release.identity.version.is_empty()
            }) {
                return Some((provider, release));
            }
        }
        None
    }

    /// One file, from the cache when it is there. `None` when it cannot be downloaded.
    async fn download(
        &self,
        release: &Release,
    ) -> Result<Option<(tempfile::TempDir, PathBuf)>, String> {
        let Some(file) = &release.file else {
            return Ok(None);
        };
        let folder = tempfile::tempdir().map_err(|e| e.to_string())?;
        let path = folder.path().join(&file.name);
        let mut cache = self.cache(std::slice::from_ref(file));
        if !cache.copy(file, &path, &self.control).await? {
            if let Err(error) = self.transfer(file, &path).await {
                self.control.check()?;
                log::info!("{} could not be tried: {error}", file.name);
                return Ok(None);
            }
            cache.remember(file, &path, &self.control).await?;
        }
        Ok(Some((folder, path)))
    }
    async fn transfer(&self, file: &DownloadFile, path: &Path) -> Result<(), String> {
        let quiet: DownloadProgressCallback = Arc::new(|_| {});
        let mut reporter = super::install::Reporter::new(std::slice::from_ref(file), quiet);
        super::install::download_with_client(
            file,
            path,
            &self.control,
            &mut reporter,
            network::client(),
        )
        .await
    }
}

enum Search {
    Found(Box<ChosenMod>),
    /// That mod already changes in this round.
    Changing,
    Nothing,
}

/// The mods that could change to solve a problem, best first: one of the instance that
/// falls behind, then a planned one that the player did not pick.
fn targets(current: &Checked, problem: &Problem) -> Vec<Target> {
    let other = other_file(problem);
    let mut found = vec![];
    let own = current.incoming(&problem.file);
    let their = current.incoming(other);
    let downgrade =
        |item: Option<&PlannedMod>| item.and_then(PlannedMod::change) == Some(Change::Downgrade);
    if own.is_none() {
        found.push(Target::Installed {
            file: problem.file.clone(),
            older: downgrade(their) || current.plan.files.iter().any(|i| downgrade(Some(i))),
        });
    }
    let lost = matches!(problem.trouble, Trouble::Without { .. });
    if their.is_none() && !other.is_empty() && !lost && is_enabled(other) {
        found.push(Target::Installed {
            file: other.to_owned(),
            older: downgrade(own),
        });
    }
    for item in [their, own].into_iter().flatten() {
        if !current.selected(item) {
            found.push(Target::Planned(item.key()));
        }
    }
    found
}

/// Days of an ISO date, close enough to compare distances.
fn day(published: &str) -> Option<i64> {
    let mut parts = published.get(..10)?.split('-').map(str::parse::<i64>);
    let mut next = || parts.next()?.ok();
    Some(next()? * 372 + next()? * 31 + next()?)
}
/// Up to `limit` releases (given newest first), each worth a download: the newest ones,
/// and those published about when the other mod was. Going back starts with the latter.
fn worth_trying(newest: &[&Release], near: Option<i64>, older: bool, limit: usize) -> Vec<Release> {
    let mut nearest = newest.to_vec();
    if let Some(near) = near {
        nearest.sort_by_key(|release| {
            day(&release.published).map_or(i64::MAX, |day| (day - near).abs())
        });
    }
    let (first, second) = if older {
        (nearest.as_slice(), newest)
    } else {
        (newest, nearest.as_slice())
    };
    let half = limit.div_ceil(2);
    let mut picked: Vec<Release> = vec![];
    for release in first.iter().take(half).chain(second).chain(first) {
        if picked.len() < limit && !picked.iter().any(|other| other.id == release.id) {
            picked.push((*release).clone());
        }
    }
    picked
}

/// The plan, unless it has nothing to install or to turn on.
pub(super) fn something_new(plan: InstallPlan) -> Option<InstallPlan> {
    (plan.download_count() > 0 || !plan.enables.is_empty()).then_some(plan)
}
