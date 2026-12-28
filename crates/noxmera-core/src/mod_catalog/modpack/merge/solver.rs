//! Chooses which of two packs' mods can load together, from what their JARs declare.
use super::metadata::Mod;
use crate::Instance;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub struct Candidate {
    pub path: String,
    pub pack: bool,
    pub mods: Vec<Mod>,
}
impl Candidate {
    /// IDs its top-level mods declare or provide.
    pub fn ids(&self) -> Vec<String> {
        self.mods
            .iter()
            .filter(|item| item.root)
            .flat_map(|item| std::iter::once(&item.id).chain(&item.provides))
            .cloned()
            .collect()
    }
    pub fn version(&self) -> Option<String> {
        self.mods
            .iter()
            .find(|item| item.root)
            .map(|item| item.version.clone())
    }
    pub fn label(&self) -> String {
        self.mods
            .first()
            .map(|m| format!("{} {} ({})", m.id, m.version, self.path))
            .unwrap_or_else(|| self.path.clone())
    }
}
pub struct Solution {
    pub selected: BTreeSet<usize>,
    pub loader_version: Option<String>,
}

/// Why a set of mods cannot load together. The interface words it in the user's language;
/// `Display` is the Spanish text used in logs and in the modpack update window.
#[derive(Clone, Debug, PartialEq)]
pub enum Issue {
    NoSolution,
    Missing {
        id: String,
    },
    Requires {
        by: String,
        version: String,
        id: String,
        range: Vec<String>,
        found: String,
        incompatible: bool,
    },
    Duplicate {
        id: String,
    },
    Text(String),
}
impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSolution => f.write_str("No hay una combinación de dependencias compatible"),
            Self::Missing { id } => write!(f, "Falta la dependencia {id} en ambos packs"),
            Self::Requires {
                by,
                version,
                id,
                range,
                found,
                incompatible,
            } => write!(
                f,
                "{by} {version} requiere {id} {range:?}; disponible {found}{}",
                if *incompatible { " (incompatible)" } else { "" }
            ),
            Self::Duplicate { id } => write!(f, "Dos archivos ofrecen el mismo mod {id}"),
            Self::Text(text) => f.write_str(text),
        }
    }
}

#[cfg(test)]
pub fn solve(
    candidates: &[Candidate],
    base: &Instance,
    pack: &Instance,
    java: u32,
) -> Result<Solution, Issue> {
    solve_with_overrides(candidates, base, pack, java, None)
}
/// Searches for mods of both packs that satisfy each other, trying the files already installed
/// first. A newer version is not preferred over one that meets every requirement.
pub fn solve_with_overrides(
    candidates: &[Candidate],
    base: &Instance,
    pack: &Instance,
    java: u32,
    overrides: Option<&serde_json::Value>,
) -> Result<Solution, Issue> {
    resolve(candidates, base, pack, java, overrides, false)
}

/// Every candidate's mods stay; only missing dependencies may pull nested modules.
/// Tries the base loader version first, then the pack's.
pub fn check_fixed(
    candidates: &[Candidate],
    base: &Instance,
    pack: &Instance,
    java: u32,
    overrides: Option<&serde_json::Value>,
) -> Result<Solution, Issue> {
    resolve(candidates, base, pack, java, overrides, true)
}

pub(super) fn validate_fixed(
    candidates: &[Candidate],
    instance: &Instance,
    java: u32,
    overrides: Option<&serde_json::Value>,
) -> Result<(), String> {
    resolve(candidates, instance, instance, java, overrides, true)
        .map(|_| ())
        .map_err(|issue| format!("Conflicto al actualizar el modpack: {issue}"))
}

fn resolve(
    candidates: &[Candidate],
    base: &Instance,
    pack: &Instance,
    java: u32,
    overrides: Option<&serde_json::Value>,
    keep_roots: bool,
) -> Result<Solution, Issue> {
    if candidates.len() > 4096 {
        return Err(Issue::Text("Demasiados mods para combinar".into()));
    }
    let mut providers: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut units = vec![];
    let mut roots: Vec<Vec<usize>> = vec![vec![]; candidates.len()];
    let mut required = BTreeSet::new();
    for (index, candidate) in candidates.iter().enumerate() {
        required.extend(
            candidate
                .mods
                .iter()
                .filter(|item| item.root)
                .map(|item| item.id.clone()),
        );
        for item in &candidate.mods {
            let unit = units.len();
            if item.root {
                roots[index].push(unit);
            }
            units.push((index, item));
            for id in std::iter::once(&item.id).chain(&item.provides) {
                let choices = providers.entry(id.clone()).or_default();
                if !choices.contains(&unit) {
                    choices.push(unit);
                }
            }
        }
    }
    if units.len() > 8192 {
        return Err(Issue::Text(
            "Demasiados módulos de mods para resolver".into(),
        ));
    }
    let mut versions = vec![base.loader_version.clone()];
    if pack.loader_version != base.loader_version {
        versions.push(pack.loader_version.clone());
    }
    let mut last = Issue::NoSolution;
    // The base loader version is tried first and is the one kept when nothing works, so its
    // problem is the one to report (the pack's loader may fail for an unrelated reason).
    let mut first: Option<Issue> = None;
    let mut budget = 100_000usize;
    for loader_version in versions {
        let mut builtins = BTreeMap::from([
            ("minecraft".to_owned(), base.version.clone()),
            ("java".into(), java.to_string()),
        ]);
        let loader_id = match base.loader.as_deref() {
            Some("fabric") => "fabricloader",
            Some("quilt") => "quilt_loader",
            Some("forge") => "forge",
            Some("neoforge") => "neoforge",
            _ => "",
        };
        if !loader_id.is_empty() {
            builtins.insert(loader_id.into(), loader_version.clone().unwrap_or_default());
        }
        let mut builtin_rules: Vec<Mod> = builtins
            .iter()
            .map(|(id, version)| Mod {
                root: false,
                id: id.clone(),
                version: version.clone(),
                dependencies: vec![],
                provides: vec![],
            })
            .collect();
        if let Some(overrides) = overrides {
            super::metadata::apply_overrides(&mut builtin_rules, overrides).map_err(Issue::Text)?;
        }
        let search = Search {
            units: &units,
            roots: &roots,
            providers: &providers,
            builtins: &builtins,
            required: &required,
            builtin_rules: &builtin_rules,
        };
        if let Some(selected) = search
            .find(&mut budget, &mut last, keep_roots)
            .map_err(Issue::Text)?
        {
            return Ok(Solution {
                selected: selected.iter().map(|unit| units[*unit].0).collect(),
                loader_version,
            });
        }
        first.get_or_insert_with(|| std::mem::replace(&mut last, Issue::NoSolution));
    }
    Err(first.unwrap_or(last))
}
struct Search<'a> {
    units: &'a [(usize, &'a Mod)],
    roots: &'a [Vec<usize>],
    providers: &'a BTreeMap<String, Vec<usize>>,
    builtins: &'a BTreeMap<String, String>,
    required: &'a BTreeSet<String>,
    builtin_rules: &'a [Mod],
}
struct Branch {
    id: String,
    next: usize,
    checkpoint: usize,
}
impl Search<'_> {
    /// One assignment set and an undo trail. Branches store indices, not cloned graphs;
    /// hundreds of duplicates consume neither a recursive stack nor exponential RAM.
    fn find(
        &self,
        budget: &mut usize,
        last: &mut Issue,
        keep_roots: bool,
    ) -> Result<Option<BTreeSet<usize>>, String> {
        let mut selected = if keep_roots {
            self.roots.iter().flatten().copied().collect()
        } else {
            BTreeSet::new()
        };
        let mut trail = vec![];
        let mut branches: Vec<Branch> = vec![];
        loop {
            if *budget == 0 {
                return Err("La resolución excedió el límite de trabajo. Reduce los packs antes de combinarlos".into());
            }
            *budget -= 1;
            match self.missing(&selected) {
                Ok(None) => return Ok(Some(selected)),
                Ok(Some(id)) => match self.providers.get(&id) {
                    Some(choices) if choices.len() == 1 => {
                        self.select(choices[0], &mut selected, &mut trail);
                        continue;
                    }
                    Some(_) => branches.push(Branch {
                        id,
                        next: 0,
                        checkpoint: trail.len(),
                    }),
                    None => *last = Issue::Missing { id },
                },
                Err(reason) => *last = reason,
            }
            loop {
                let Some(branch) = branches.last_mut() else {
                    return Ok(None);
                };
                while trail.len() > branch.checkpoint {
                    selected.remove(&trail.pop().unwrap());
                }
                let choices = &self.providers[&branch.id];
                if let Some(&unit) = choices.get(branch.next) {
                    branch.next += 1;
                    self.select(unit, &mut selected, &mut trail);
                    break;
                }
                branches.pop();
            }
        }
    }
    fn select(&self, unit: usize, selected: &mut BTreeSet<usize>, trail: &mut Vec<usize>) {
        for candidate in std::iter::once(&unit).chain(&self.roots[self.units[unit].0]) {
            if selected.insert(*candidate) {
                trail.push(*candidate);
            }
        }
    }
    fn missing(&self, selected: &BTreeSet<usize>) -> Result<Option<String>, Issue> {
        let mut provided: BTreeMap<&str, &str> = self
            .builtins
            .iter()
            .map(|(id, v)| (id.as_str(), v.as_str()))
            .collect();
        let mut required: BTreeSet<&str> = self.required.iter().map(String::as_str).collect();
        for &unit in selected {
            let item = self.units[unit].1;
            for id in std::iter::once(&item.id).chain(&item.provides) {
                if provided.insert(id, &item.version).is_some() {
                    return Err(Issue::Duplicate { id: id.clone() });
                }
            }
        }
        for item in selected
            .iter()
            .map(|unit| self.units[*unit].1)
            .chain(self.builtin_rules)
        {
            for dep in &item.dependencies {
                if let Some(version) = provided.get(dep.id.as_str()) {
                    let valid = dep
                        .range
                        .matches(version)
                        .map_err(|e| Issue::Text(format!("{} → {}: {e}", item.id, dep.id)))?;
                    if valid == dep.incompatible {
                        return Err(Issue::Requires {
                            by: item.id.clone(),
                            version: item.version.clone(),
                            id: dep.id.clone(),
                            range: dep.range.alternatives.clone(),
                            found: (*version).to_owned(),
                            incompatible: dep.incompatible,
                        });
                    }
                } else if !dep.optional && !dep.incompatible {
                    required.insert(&dep.id);
                }
            }
        }
        for id in required.iter().filter(|id| !provided.contains_key(*id)) {
            if let Some(choices) = self.providers.get(*id) {
                let mut reason = Issue::NoSolution;
                let viable = choices.iter().any(|unit| {
                    std::iter::once(unit)
                        .chain(&self.roots[self.units[*unit].0])
                        .all(|candidate| {
                            self.units[*candidate].1.dependencies.iter().all(|dep| {
                                let Some(version) = provided.get(dep.id.as_str()) else {
                                    return true;
                                };
                                match dep.range.matches(version) {
                                    Ok(valid) if valid != dep.incompatible => true,
                                    _ => {
                                        let item = self.units[*candidate].1;
                                        reason = Issue::Requires {
                                            by: item.id.clone(),
                                            version: item.version.clone(),
                                            id: dep.id.clone(),
                                            range: dep.range.alternatives.clone(),
                                            found: (*version).to_owned(),
                                            incompatible: dep.incompatible,
                                        };
                                        false
                                    }
                                }
                            })
                        })
                });
                if !viable {
                    return Err(reason);
                }
            }
        }
        Ok(required
            .into_iter()
            .filter(|id| !provided.contains_key(id))
            .min_by_key(|id| self.providers.get(*id).map_or(0, Vec::len))
            .map(str::to_owned))
    }
}

/// One side of a conflict: the JAR (`candidate`, `None` for Minecraft, Java or the loader)
/// and the mod inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Party {
    pub candidate: Option<usize>,
    pub id: String,
    pub version: String,
}
/// Every reason a fixed set of mods cannot load together, as data the interface words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Conflict {
    /// `by` declares it does not work with `with`.
    Breaks { by: Party, with: Party },
    /// `by` needs `id` in `range`, and `found` has another version.
    Version {
        by: Party,
        id: String,
        range: Vec<String>,
        found: Party,
    },
    /// `by` needs `id` and nothing provides it.
    Missing {
        by: Party,
        id: String,
        range: Vec<String>,
    },
    /// Two JARs provide the same mod.
    Duplicate { id: String, parties: Vec<Party> },
}
impl Conflict {
    /// The JARs involved, to tell which mods a fix may touch.
    pub fn candidates(&self) -> Vec<usize> {
        match self {
            Self::Breaks { by, with } => [by, with].iter().filter_map(|p| p.candidate).collect(),
            Self::Version { by, found, .. } => {
                [by, found].iter().filter_map(|p| p.candidate).collect()
            }
            Self::Missing { by, .. } => by.candidate.into_iter().collect(),
            Self::Duplicate { parties, .. } => parties.iter().filter_map(|p| p.candidate).collect(),
        }
    }
}

/// All the conflicts of a set where every JAR stays, with `loader_version`. Nested modules
/// (JarJar) only provide what no top-level mod does, as when the game loads them.
pub fn conflicts(
    candidates: &[Candidate],
    base: &Instance,
    loader_version: Option<&str>,
    java: u32,
    overrides: Option<&serde_json::Value>,
) -> Result<Vec<Conflict>, String> {
    let mut builtins = vec![
        ("minecraft".to_owned(), base.version.clone()),
        ("java".to_owned(), java.to_string()),
    ];
    let loader_id = match base.loader.as_deref() {
        Some("fabric") => "fabricloader",
        Some("quilt") => "quilt_loader",
        Some("forge") => "forge",
        Some("neoforge") => "neoforge",
        _ => "",
    };
    if !loader_id.is_empty() {
        builtins.push((
            loader_id.into(),
            loader_version.unwrap_or_default().to_owned(),
        ));
    }
    let mut builtin_rules: Vec<Mod> = builtins
        .iter()
        .map(|(id, version)| Mod {
            root: false,
            id: id.clone(),
            version: version.clone(),
            dependencies: vec![],
            provides: vec![],
        })
        .collect();
    if let Some(overrides) = overrides {
        super::metadata::apply_overrides(&mut builtin_rules, overrides)?;
    }
    let mut provided: BTreeMap<String, Party> = builtins
        .iter()
        .map(|(id, version)| {
            (
                id.clone(),
                Party {
                    candidate: None,
                    id: id.clone(),
                    version: version.clone(),
                },
            )
        })
        .collect();
    let mut found = vec![];
    let mut duplicates: BTreeMap<String, Vec<Party>> = BTreeMap::new();
    let mut active: Vec<(usize, &Mod)> = vec![];
    for root in [true, false] {
        for (index, candidate) in candidates.iter().enumerate() {
            for item in candidate.mods.iter().filter(|item| item.root == root) {
                let party = Party {
                    candidate: Some(index),
                    id: item.id.clone(),
                    version: item.version.clone(),
                };
                let ids: Vec<&String> = std::iter::once(&item.id).chain(&item.provides).collect();
                if !root && ids.iter().all(|id| provided.contains_key(*id)) {
                    continue;
                }
                for id in ids {
                    match provided.get(id) {
                        Some(first) if root && first.candidate != Some(index) => {
                            let parties = duplicates
                                .entry(id.clone())
                                .or_insert_with(|| vec![first.clone()]);
                            if !parties.iter().any(|p| p.candidate == Some(index)) {
                                parties.push(party.clone());
                            }
                        }
                        Some(_) => {}
                        None => {
                            provided.insert(id.clone(), party.clone());
                        }
                    }
                }
                active.push((index, item));
            }
        }
    }
    for (id, parties) in duplicates {
        found.push(Conflict::Duplicate { id, parties });
    }
    let rules = active
        .iter()
        .map(|(index, item)| (Some(*index), *item))
        .chain(builtin_rules.iter().map(|item| (None, item)));
    for (candidate, item) in rules {
        let by = Party {
            candidate,
            id: item.id.clone(),
            version: item.version.clone(),
        };
        for dep in &item.dependencies {
            let conflict = match provided.get(&dep.id) {
                Some(present) if present.candidate.is_some() && present.candidate == candidate => {
                    continue;
                }
                Some(present) => {
                    // A range this reader cannot evaluate says nothing either way.
                    let Ok(valid) = dep.range.matches(&present.version) else {
                        continue;
                    };
                    match (valid, dep.incompatible) {
                        (true, true) => Conflict::Breaks {
                            by: by.clone(),
                            with: present.clone(),
                        },
                        (false, false) => Conflict::Version {
                            by: by.clone(),
                            id: dep.id.clone(),
                            range: dep.range.alternatives.clone(),
                            found: present.clone(),
                        },
                        _ => continue,
                    }
                }
                None if dep.optional || dep.incompatible => continue,
                None => Conflict::Missing {
                    by: by.clone(),
                    id: dep.id.clone(),
                    range: dep.range.alternatives.clone(),
                },
            };
            if !found.contains(&conflict) {
                found.push(conflict);
            }
        }
    }
    Ok(found)
}
impl Party {
    fn remap(&mut self, map: &[usize]) {
        self.candidate = self.candidate.map(|index| map[index]);
    }
}
impl Conflict {
    /// Indices into the set it was found in become indices through `map`.
    pub(super) fn remap(&mut self, map: &[usize]) {
        match self {
            Self::Breaks { by, with } => {
                by.remap(map);
                with.remap(map);
            }
            Self::Version { by, found, .. } => {
                by.remap(map);
                found.remap(map);
            }
            Self::Missing { by, .. } => by.remap(map),
            Self::Duplicate { parties, .. } => parties.iter_mut().for_each(|p| p.remap(map)),
        }
    }
}
