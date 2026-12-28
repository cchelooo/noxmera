//! Solves conflicts that an instance already has: finds the versions with which its mods
//! work again, with the same search and the same check as an update. Nothing changes until
//! the player accepts a plan.
use super::update::{Checked, Review, other_file, replaced_files, same_trouble, something_new};
use super::*;
use crate::{
    InstanceStore,
    crash_analysis::{Missing, find_download},
    game::GameLauncher,
    mods::{
        Leaving,
        review::{Problem, Trouble, TurnedOff},
    },
};
use std::collections::HashSet;

/// What can be done about some conflicts.
#[derive(Default)]
pub struct Repair {
    /// Changes that touch no mod that works today; `None` when they would solve nothing.
    pub plan: Option<InstallPlan>,
    /// Those that `plan` does not solve.
    pub unsolved: Vec<Problem>,
    /// Another way, that solves more: the mods in `blockers` are turned off.
    pub full: Option<InstallPlan>,
    /// Those that not even `full` solves.
    pub hopeless: Vec<Problem>,
    /// Mods that work today and have no version that fits what solves the conflicts.
    pub blockers: Vec<Problem>,
}

/// Looks for versions that solve the conflicts of `files` (mods of the instance).
/// A conflict may be solved by changing the other mod.
pub async fn plan_repair(
    api: CatalogApi,
    name: String,
    files: Vec<String>,
    store: InstanceStore,
    game: GameLauncher,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<Repair, String> {
    let document = store.load(&name).map_err(|e| e.to_string())?;
    let compatibility = Compatibility::from_instance(&document.instance);
    let revision = document.revision().to_vec();
    let review = Review::new(api, &name, store, game, control, progress).await?;
    let mut review = review.repairing().await?;
    review.matching();
    let mut asked = review.look(vec![], vec![], true).await?.already;
    let missing = |problem: &Problem| match &problem.trouble {
        Trouble::Missing { id } => Some(id.clone()),
        _ => None,
    };
    // A mod that is missing has to suit everyone who needs it.
    let own = asked.iter().filter(|problem| files.contains(&problem.file));
    let ids: Vec<_> = own.filter_map(missing).collect();
    asked.retain(|problem| {
        files.contains(&problem.file) || missing(problem).is_some_and(|id| ids.contains(&id))
    });
    // First what the player already has, if turning it on is enough.
    let mut base = InstallPlan::nothing(name, compatibility, revision);
    turn_on(&mut review, &mut base, &asked).await?;
    if !base.enables.is_empty() {
        let left = review.check(base.clone()).await?.already;
        asked.retain(|problem| left.iter().any(|left| same_trouble(left, problem)));
    }
    if asked.is_empty() {
        return Ok(Repair {
            plan: something_new(base),
            ..Default::default()
        });
    }
    let mut search = Search {
        downloads: missing_mods(&review, &asked, &base.compatibility).await?,
        review,
        base,
        refused: None,
    };

    // Everything at once, turning off what stands in the way.
    search.review.may_disable = true;
    let solved = search.solve(&asked).await?;
    let disabled = std::mem::take(&mut search.review.turned_off);
    let mut result = Repair {
        blockers: std::mem::take(&mut search.review.blockers),
        ..Default::default()
    };
    if let Some((mut plan, hopeless)) = solved {
        if disabled.is_empty() {
            (result.plan, result.unsolved) = (Some(plan), hopeless);
            return Ok(result);
        }
        plan.optimization = Some(Leaving {
            replaced: replaced_files(&plan.files),
            disabled,
        });
        (result.full, result.hopeless) = (Some(plan), hopeless);
    }

    // And without touching a mod that works: one conflict at a time, keeping what does.
    search.review.may_disable = false;
    let mut names: Vec<&String> = vec![];
    for problem in &asked {
        if !names.contains(&&problem.file) {
            names.push(&problem.file);
        }
    }
    result.plan = something_new(search.base.clone());
    // One alone was already searched for.
    if names.len() < 2 {
        names.clear();
    }
    let mut kept: Vec<Problem> = vec![];
    for file in names {
        let mut attempt = kept.clone();
        attempt.extend(asked.iter().filter(|p| p.file == *file).cloned());
        if let Some((plan, unsolved)) = search.solve(&attempt).await? {
            (kept, result.plan, result.unsolved) = (attempt, Some(plan), unsolved);
        }
    }
    asked.retain(|problem| !kept.iter().any(|solved| same_trouble(solved, problem)));
    result.unsolved.extend(asked);
    match search.refused {
        // Nothing to offer, and the reason is known: it may be only the connection.
        Some(error) if result.plan.is_none() && result.full.is_none() => Err(error),
        _ => Ok(result),
    }
}

/// Installs the mods that were missing. `None`, with nothing changed, when they would break
/// another mod or do not suit one that needs them: it takes a repair.
pub async fn install_missing(
    api: CatalogApi,
    plan: InstallPlan,
    store: InstanceStore,
    game: GameLauncher,
    control: DownloadControl,
    progress: DownloadProgressCallback,
) -> Result<Option<usize>, String> {
    let review = Review::new(api, &plan.name, store, game, control, progress).await?;
    let mut review = review.repairing().await?;
    let checked = review.check(plan).await?;
    // Whoever lacked the mod had a problem before: it does not count as a new one.
    let unhappy = |problem: &Problem| {
        let other = other_file(problem);
        checked.incoming(other).is_some() || checked.plan.turns_on(other)
    };
    if !checked.problems.is_empty()
        || !checked.copies.is_empty()
        || checked.already.iter().any(unhappy)
    {
        return Ok(None);
    }
    let Checked { plan, fetched, .. } = checked;
    super::install::publish(plan, fetched, review.store, review.game, &review.control)
        .await
        .map(Some)
}

/// Adds to `plan` the mods that are turned off and solve conflicts of `asked` as they are:
/// whoever needed them takes that version, and nothing else stops working.
async fn turn_on(
    review: &mut Review,
    plan: &mut InstallPlan,
    asked: &[Problem],
) -> Result<(), String> {
    for problem in asked {
        let Trouble::Missing { id } = &problem.trouble else {
            continue;
        };
        if plan.enables.iter().any(|copy| copy.ids.contains(id)) {
            continue;
        }
        let mut refused = vec![];
        while let Some(copy) = newest_off(&review.off, id, &refused).cloned() {
            let mut attempt = plan.clone();
            attempt.enables.push(copy.clone());
            if suits(review, &mut attempt).await? {
                *plan = attempt;
                break;
            }
            refused.push(copy);
        }
    }
    Ok(())
}
fn newest_off<'a>(off: &'a [TurnedOff], id: &str, except: &[TurnedOff]) -> Option<&'a TurnedOff> {
    let own = off
        .iter()
        .filter(|copy| copy.ids.iter().any(|own| own == id));
    own.filter(|copy| !except.contains(copy))
        .reduce(|best, copy| if copy.newer(best) { copy } else { best })
}
/// Whether everything works with what `plan` turns on, which may take other mods that are
/// off too.
async fn suits(review: &mut Review, plan: &mut InstallPlan) -> Result<bool, String> {
    loop {
        let checked = review.check(plan.clone()).await?;
        // Whoever lacked the mod had a problem before: it does not count as a new one.
        let already = checked.already.iter();
        let unhappy = already.filter(|problem| plan.turns_on(other_file(problem)));
        let mut more: Vec<TurnedOff> = vec![];
        for problem in checked.problems.iter().chain(unhappy) {
            let next = match &problem.trouble {
                Trouble::Missing { id } if plan.turns_on(&problem.file) => {
                    newest_off(&review.off, id, &plan.enables)
                }
                _ => None,
            };
            match next {
                Some(next) if more.contains(next) => {}
                Some(next) => more.push(next.clone()),
                None => return Ok(false),
            }
        }
        if more.is_empty() {
            return Ok(true);
        }
        plan.enables.extend(more);
    }
}

struct Search {
    review: Review,
    /// What every plan starts from: the mods that are only turned on.
    base: InstallPlan,
    /// What to download for each mod ID that is not there.
    downloads: Vec<(String, ChosenMod)>,
    /// Why some of `downloads` cannot be installed.
    refused: Option<String>,
}
impl Search {
    /// `base` plus the downloads of `choices`. One that cannot be installed, as when
    /// what it needs has no version for this Minecraft, does not stop the others.
    async fn with_downloads(&mut self, choices: Vec<ChosenMod>) -> Result<InstallPlan, String> {
        let (review, base) = (&self.review, &self.base);
        let plan = async |choices| {
            let (store, compatibility) = (review.store.clone(), base.compatibility.clone());
            let name = base.name.clone();
            let mut plan = review.api.plan(store, name, compatibility, choices).await?;
            plan.enables.clone_from(&base.enables);
            Ok::<_, String>(plan)
        };
        if choices.is_empty() {
            return Ok(base.clone());
        }
        let error = match plan(choices.clone()).await {
            Ok(plan) => return Ok(plan),
            Err(error) => error,
        };
        let (mut kept, mut best) = (vec![], base.clone());
        for choice in choices {
            review.control.check()?;
            let title = choice.title.clone();
            kept.push(choice);
            match plan(kept.clone()).await {
                Ok(plan) => best = plan,
                Err(error) => {
                    log::info!("{title} cannot be installed: {error}");
                    kept.pop();
                }
            }
        }
        self.refused.get_or_insert(error);
        Ok(best)
    }
    /// A plan that solves `asked`, and those of them that it cannot. `None` when there is
    /// nothing to do, or the change would break other mods.
    async fn solve(
        &mut self,
        asked: &[Problem],
    ) -> Result<Option<(InstallPlan, Vec<Problem>)>, String> {
        let mut choices: Vec<ChosenMod> = vec![];
        for problem in asked {
            if let Trouble::Missing { id } = &problem.trouble
                && let Some((_, choice)) = self.downloads.iter().find(|(missing, _)| missing == id)
                && !choices.iter().any(|other| other.project == choice.project)
            {
                choices.push(choice.clone());
            }
        }
        let plan = self.with_downloads(choices).await?;
        let review = &mut self.review;
        review.asked = asked.to_vec();
        review.unsolved.clear();
        let start = if plan.files.is_empty() && plan.enables.is_empty() {
            Checked {
                plan,
                fetched: super::install::Fetched::nothing()?,
                problems: asked.to_vec(),
                already: vec![],
                copies: vec![],
            }
        } else {
            review.check(plan).await?
        };
        let plan = if start.problems.is_empty() {
            Some(start.plan)
        } else {
            review.together(&start).await?
        };
        let unsolved = std::mem::take(&mut review.unsolved);
        Ok(plan.and_then(something_new).map(|plan| (plan, unsolved)))
    }
}

/// The downloads for the mods that are not there, each with the ID it covers.
async fn missing_mods(
    review: &Review,
    asked: &[Problem],
    compatibility: &Compatibility,
) -> Result<Vec<(String, ChosenMod)>, String> {
    let folder = review.mods.folder(false).ok();
    let mut found = vec![];
    let mut seen = HashSet::new();
    for problem in asked {
        let Trouble::Missing { id } = &problem.trouble else {
            continue;
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        let missing = Missing {
            id: id.clone(),
            name: id.clone(),
            version: String::new(),
            askers: vec![crate::crash_analysis::Asker {
                name: String::new(),
                version: String::new(),
                file: Some(problem.file.clone()),
            }],
        };
        let download = find_download(&review.api, compatibility, &missing, folder.as_deref());
        if let Some(download) = download.await? {
            found.push((id.clone(), download.choice));
        }
    }
    Ok(found)
}
