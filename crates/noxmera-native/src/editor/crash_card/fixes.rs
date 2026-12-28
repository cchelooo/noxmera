//! What can be done about a crash: a row per mod with its buttons, and the best fix when
//! one is clearly better than the others.
use super::causes::{listed, with_version};
use crate::{
    editor::{
        SettingsPage,
        conflicts::short,
        last_good::{day, names, told},
    },
    i18n::{localized_format, tr},
};
use chrono::Local;
use gpui::App;
use noxmera_core::{
    crash_analysis::{Analysis, Asker, Cause, Download, Missing},
    last_good::{Comparison, Kind, ModDifference},
    mods::{ModEntry, ModStore},
};

#[derive(Clone)]
pub(super) enum Fix {
    /// As in the last session that closed well.
    Return(Vec<ModDifference>),
    /// What the catalog has for these missing mods, by mod ID.
    Download(Vec<String>),
    Disable(Vec<String>),
    /// These missing mods are in the folder, turned off.
    Enable(Vec<String>),
    /// Look for versions that work with the rest, in the conflicts window.
    Repair(Vec<String>),
    Settings(SettingsPage),
    /// The window of «Ayer funcionaba».
    Changes,
}
#[derive(Clone)]
pub(super) struct Action {
    pub label: String,
    pub fix: Fix,
}
impl Action {
    fn new(label: String, fix: Fix) -> Self {
        Self { label, fix }
    }
}
#[derive(Default)]
pub(super) struct Row {
    /// The key of its logo; a row without a mod has none.
    pub icon: Option<String>,
    pub name: String,
    pub version: String,
    pub notes: Vec<String>,
    /// The last one is the most useful.
    pub actions: Vec<Action>,
}
#[derive(Default)]
pub(super) struct Options {
    pub rows: Vec<Row>,
    /// The label says all that it does: it goes on its own in the notice.
    pub best: Option<Action>,
    /// The row whose last button is `best`; without it, `best` solves several.
    pub main: Option<usize>,
}

/// A mod of the folder that has to do with the crash.
pub(super) struct Part {
    pub file: String,
    pub name: String,
    pub version: String,
    /// Itself and those that need it.
    pub off: Vec<String>,
    /// The names of those that need it.
    pub along: Vec<String>,
    pub change: Option<ModDifference>,
}
#[derive(Default)]
pub(super) struct Details {
    pub parts: Vec<Part>,
    /// What changed in the mods that are missing or in another version, by mod ID.
    wanted: Vec<(String, ModDifference)>,
    /// Missing mods that are in the folder, turned off, and nobody knows since when.
    off: Vec<(String, ModEntry)>,
}
impl Details {
    pub fn change_of(&self, id: &str) -> Option<&ModDifference> {
        let mut wanted = self.wanted.iter();
        Some(&wanted.find(|(wanted, _)| wanted == id)?.1)
    }
    fn off(&self, id: &str) -> Option<&ModEntry> {
        Some(&self.off.iter().find(|(own, _)| own == id)?.1)
    }
    pub fn is_off(&self, id: &str) -> bool {
        self.change_of(id).map_or_else(
            || self.off(id).is_some(),
            |change| change.kind == Kind::Disabled,
        )
    }
    /// The files that turn on these missing mods.
    pub fn files_off(&self, ids: &[String]) -> Vec<String> {
        let files = ids.iter().filter_map(|id| self.off(id));
        files.map(|entry| entry.file_name.clone()).collect()
    }
    fn part(&self, file: Option<&str>) -> Option<&Part> {
        self.parts.iter().find(|part| Some(&*part.file) == file)
    }
    /// The name the mod gives itself, over the one the loader tells.
    pub fn name_of(details: Option<&Self>, missing: &Missing) -> String {
        let change = details.and_then(|details| details.change_of(&missing.id));
        let off = details.and_then(|details| details.off(&missing.id));
        match (change, off) {
            (Some(change), _) => change.name().to_owned(),
            (None, Some(entry)) => entry.name.clone(),
            (None, None) => missing.name.clone(),
        }
    }
    pub fn askers_of(details: Option<&Self>, missing: &Missing) -> Vec<String> {
        let name = |asker: &Asker| {
            let part = details.and_then(|details| details.part(asker.file.as_deref()));
            part.map_or_else(|| asker.name.clone(), |part| part.name.clone())
        };
        missing.askers.iter().map(name).collect()
    }
}
pub(super) type Logo = (String, image::RgbaImage);
pub(super) fn icon_of_id(id: &str) -> String {
    format!("id:{id}")
}
fn icon_of_file(file: &str) -> String {
    format!("file:{file}")
}

/// Reads the mods the crash talks about, with their logos. Off the UI thread.
pub(super) fn read(
    mods: &ModStore,
    analysis: &Analysis,
    found: Option<&Comparison>,
) -> (Details, Vec<Logo>) {
    let mut logos = vec![];
    let mut logo = |key: String, bytes: Option<Vec<u8>>| {
        if let Some(icon) = bytes.and_then(|bytes| crate::images::decode_icon(bytes, 32).ok()) {
            logos.push((key, icon));
        }
    };
    // What cannot return is told in the window of the changes.
    let changes: Vec<_> = found
        .filter(|found| found.moved.is_none())
        .into_iter()
        .flat_map(|found| &found.mods)
        .filter(|change| change.can_return())
        .collect();
    let mut details = Details::default();

    let mut files: Vec<String> = match &analysis.cause {
        Some(Cause::Duplicate { files, .. }) => files.clone(),
        Some(Cause::MissingDependency { .. }) if !analysis.missing.is_empty() => {
            let askers = analysis.missing.iter().flat_map(|item| &item.askers);
            askers.filter_map(|asker| asker.file.clone()).collect()
        }
        _ => {
            let suspects = analysis.suspects.iter();
            suspects.filter_map(|item| item.file.clone()).collect()
        }
    };
    let mut seen = std::collections::HashSet::new();
    files.retain(|file| seen.insert(file.clone()));
    let name_of = |file: &String| {
        let page = mods.list_named_page(std::slice::from_ref(file), 0).ok()?;
        page.entries.into_iter().next()
    };
    for file in files {
        let Some(entry) = name_of(&file) else {
            continue;
        };
        logo(icon_of_file(&file), mods.icon(&entry).ok().flatten());
        let off = mods
            .to_disable(std::slice::from_ref(&file), false)
            .unwrap_or_else(|_| vec![file.clone()]);
        let along = off.iter().filter(|other| **other != file);
        let along = along
            .map(|other| name_of(other).map_or_else(|| other.clone(), |entry| entry.name))
            .collect();
        let change = changes
            .iter()
            .find(|change| change.file() == Some(&file))
            .map(|change| (*change).clone());
        details.parts.push(Part {
            file,
            name: entry.name,
            version: entry.version,
            off,
            along,
            change,
        });
    }

    let mut ids: Vec<&String> = analysis.missing.iter().map(|item| &item.id).collect();
    if let Some(Cause::WrongDependency { id, .. }) = &analysis.cause {
        ids.push(id);
    }
    if !ids.is_empty() {
        for change in changes {
            let own = change.ids();
            for id in ids.iter().filter(|id| own.contains(id)) {
                if details.change_of(id).is_none() {
                    let side = change.before.as_ref().or(change.after.as_ref());
                    logo(icon_of_id(id), side.and_then(|side| side.icon()));
                    details.wanted.push(((*id).clone(), change.clone()));
                }
            }
        }
    }
    let mut lacking = analysis.missing.iter().map(|item| &item.id);
    if lacking.any(|id| details.change_of(id).is_none()) {
        let files = mods.installed_mod_ids().unwrap_or_default();
        for item in &analysis.missing {
            let id = &item.id;
            let mut own = files
                .iter()
                .filter(|(file, ids)| file.ends_with(".disabled") && ids.contains(id));
            // With several copies the player chooses.
            let (Some((file, _)), None) = (own.next(), own.next()) else {
                continue;
            };
            if details.change_of(id).is_none()
                && let Some(entry) = name_of(file)
            {
                logo(icon_of_id(id), mods.icon(&entry).ok().flatten());
                details.off.push((id.clone(), entry));
            }
        }
    }
    (details, logos)
}

fn version_of(side: Option<&noxmera_core::last_good::Side>) -> String {
    side.map(|side| short(&side.entry.version).to_owned())
        .unwrap_or_default()
}
/// It came later: going back is turning it off.
fn came_later(change: &ModDifference) -> bool {
    matches!(change.kind, Kind::Added | Kind::Repeated | Kind::Enabled)
}
fn go_back(change: &ModDifference, cx: &App) -> Action {
    let version = version_of(change.before.as_ref());
    let label = match change.kind {
        Kind::Removed => tr(cx, "Recover", "Recuperar"),
        Kind::Disabled => tr(cx, "Enable", "Activar"),
        _ if came_later(change) => tr(cx, "Disable", "Desactivar"),
        _ => localized_format!(cx, "Go back to {version}", "Volver a {version}"),
    };
    Action::new(label, Fix::Return(vec![change.clone()]))
}
fn disable(part: &Part, cx: &App) -> Action {
    let label = tr(cx, "Disable", "Desactivar");
    Action::new(label, Fix::Disable(part.off.clone()))
}
fn disable_and_open(part: &Part, cx: &App) -> Action {
    let name = &part.name;
    let label = localized_format!(cx, "Disable {name} and launch", "Desactivar {name} y abrir");
    Action::new(label, Fix::Disable(part.off.clone()))
}
fn go_back_and_open(change: &ModDifference, cx: &App) -> Action {
    let (name, version) = (change.name(), version_of(change.before.as_ref()));
    let label = if came_later(change) {
        localized_format!(cx, "Disable {name} and launch", "Desactivar {name} y abrir")
    } else {
        localized_format!(
            cx,
            "Go back to {name} {version} and launch",
            "Volver a {name} {version} y abrir"
        )
    };
    Action::new(label, Fix::Return(vec![change.clone()]))
}

struct Reader<'a> {
    analysis: &'a Analysis,
    details: &'a Details,
    downloads: &'a [Download],
    searching: bool,
    /// `Ayer a las 23:05`.
    when: String,
    cx: &'a App,
    /// Differences that a row already tells.
    told: Vec<String>,
}
impl Reader<'_> {
    /// The mod, what changed in it and what turning it off takes along.
    fn part(&mut self, part: &Part, needs: Option<String>) -> Row {
        let cx = self.cx;
        let mut notes: Vec<_> = needs.into_iter().collect();
        let mut actions = vec![disable(part, cx)];
        if let Some(change) = &part.change {
            self.told.push(change.name().to_owned());
            let (what, when) = (told(change, cx), &self.when);
            notes.push(what);
            notes.push(localized_format!(
                cx,
                "{when} it closed well without this change",
                "{when} cerró bien sin este cambio"
            ));
            if !came_later(change) {
                actions.push(go_back(change, cx));
            }
        }
        if !part.along.is_empty() {
            let names = listed(&part.along, cx);
            notes.push(localized_format!(
                cx,
                "Disabling it also disables {names}, which need it",
                "Al desactivarlo también se desactiva lo que lo necesita: {names}"
            ));
        }
        Row {
            icon: Some(icon_of_file(&part.file)),
            name: part.name.clone(),
            version: short(&part.version).to_owned(),
            notes,
            actions,
        }
    }
    fn repair(&self, files: Vec<String>) -> Option<Row> {
        let cx = self.cx;
        (!files.is_empty()).then(|| Row {
            name: tr(cx, "Other versions", "Otras versiones"),
            notes: vec![tr(
                cx,
                "Looks for versions that work together, and shows them before changing anything",
                "Busca versiones que funcionen juntas y te las muestra antes de cambiar nada",
            )],
            actions: vec![Action::new(tr(cx, "Search", "Buscar"), Fix::Repair(files))],
            ..Default::default()
        })
    }

    /// The change that explains a missing mod. If one that asks for it changed too, what
    /// there was may not be enough for it now.
    fn lost(&self, missing: &Missing) -> Option<&ModDifference> {
        let change = self.details.change_of(&missing.id)?;
        let same = missing.askers.iter().all(|asker| {
            let part = self.details.part(asker.file.as_deref());
            part.is_none_or(|part| part.change.is_none())
        });
        (matches!(change.kind, Kind::Removed | Kind::Disabled) && same).then_some(change)
    }
    fn missing(&mut self) -> Options {
        let (cx, details) = (self.cx, self.details);
        let all = &self.analysis.missing;
        let alone = all.len() == 1;
        let mut rows = vec![];
        let (mut lost, mut found, mut off) = (vec![], vec![], vec![]);
        for missing in all {
            let name = Details::name_of(Some(details), missing);
            let askers = listed(&Details::askers_of(Some(details), missing), cx);
            let absent = localized_format!(
                cx,
                "It is not installed. Needed by {askers}",
                "No está instalado. Lo pide {askers}"
            );
            let change = self.lost(missing).cloned();
            let version = |change: &ModDifference| {
                version_of(change.before.as_ref().or(change.after.as_ref()))
            };
            if let Some(change) = &change {
                self.told.push(change.name().to_owned());
                let when = &self.when;
                let note = if change.kind == Kind::Disabled {
                    localized_format!(
                        cx,
                        "It is disabled. {when} it was still enabled",
                        "Está desactivado. {when} estaba activado"
                    )
                } else {
                    localized_format!(
                        cx,
                        "It is gone. {when} it was still there",
                        "No está. {when} sí estaba"
                    )
                };
                rows.push(Row {
                    icon: Some(icon_of_id(&missing.id)),
                    name: change.name().to_owned(),
                    version: version(change),
                    notes: vec![note],
                    actions: vec![go_back(change, cx)],
                });
                lost.push(change.clone());
            }
            if let Some(entry) = details.off(&missing.id) {
                off.push(missing.id.clone());
                rows.push(Row {
                    icon: Some(icon_of_id(&missing.id)),
                    name,
                    version: short(&entry.version).to_owned(),
                    notes: vec![tr(
                        cx,
                        "It is in your mods, but disabled",
                        "Está en tus mods, pero desactivado",
                    )],
                    actions: vec![Action::new(
                        tr(cx, "Enable", "Activar"),
                        Fix::Enable(vec![missing.id.clone()]),
                    )],
                });
                continue;
            }
            let download = self.downloads.iter().find(|d| d.missing.id == missing.id);
            if let Some(download) = download {
                found.push(missing.id.clone());
                // The same version is recovered, and with several the rows would be too many.
                let same = |change| version(change) == download.label;
                if change.as_ref().is_some_and(|change| !alone || same(change)) {
                    continue;
                }
                let mut notes = vec![];
                if change.is_none() {
                    notes.push(absent);
                }
                notes.push(if download.exact {
                    tr(cx, "The one your mods need", "La que necesitan tus mods")
                } else {
                    tr(
                        cx,
                        "The newest one for your Minecraft",
                        "La más nueva para tu Minecraft",
                    )
                });
                rows.push(Row {
                    icon: Some(icon_of_id(&missing.id)),
                    name: download.choice.title.clone(),
                    version: download.label.clone(),
                    notes,
                    actions: vec![Action::new(
                        tr(cx, "Download", "Descargar"),
                        Fix::Download(vec![missing.id.clone()]),
                    )],
                });
            } else if change.is_none() {
                let mut notes = vec![absent];
                let file = missing.askers.iter().find_map(|asker| asker.file.clone());
                let file = file.filter(|_| !self.searching);
                if self.searching {
                    notes.push(tr(cx, "Looking for it…", "Buscándolo…"));
                }
                rows.push(Row {
                    icon: Some(icon_of_id(&missing.id)),
                    name,
                    notes,
                    actions: file
                        .map(|file| {
                            Action::new(tr(cx, "Search", "Buscar"), Fix::Repair(vec![file]))
                        })
                        .into_iter()
                        .collect(),
                    ..Default::default()
                });
            }
        }
        for part in &details.parts {
            let own = |asker: &&Asker| asker.file.as_ref() == Some(&part.file);
            let needs = all.iter().filter_map(|item| {
                let asker = item.askers.iter().find(own)?;
                let name = Details::name_of(Some(details), item);
                Some(with_version(&name, &asker.version, cx))
            });
            let needs: Vec<_> = needs.collect();
            let needs = listed(&needs, cx);
            let needs = localized_format!(cx, "Needs {needs}", "Necesita {needs}");
            let row = self.part(part, Some(needs));
            rows.push(row);
        }
        let count = all.len();
        let best = if lost.len() == count {
            let label = match lost.as_slice() {
                [one] if one.kind == Kind::Disabled => {
                    tr(cx, "Enable and launch", "Activar y abrir")
                }
                [_] => tr(cx, "Recover and launch", "Recuperar y abrir"),
                _ => localized_format!(
                    cx,
                    "Recover the {count} mods and launch",
                    "Recuperar los {count} mods y abrir"
                ),
            };
            Some(Action::new(label, Fix::Return(lost)))
        } else if off.len() == count {
            let label = if alone {
                tr(cx, "Enable and launch", "Activar y abrir")
            } else {
                localized_format!(
                    cx,
                    "Enable the {count} mods and launch",
                    "Activar los {count} mods y abrir"
                )
            };
            Some(Action::new(label, Fix::Enable(off)))
        } else if found.len() == count {
            let label = if alone {
                tr(cx, "Download and launch", "Descargar y abrir")
            } else {
                localized_format!(
                    cx,
                    "Download the {count} mods and launch",
                    "Descargar los {count} mods y abrir"
                )
            };
            Some(Action::new(label, Fix::Download(found)))
        } else {
            None
        };
        let main = (alone && best.is_some()).then_some(0);
        Options { rows, best, main }
    }

    /// A mod that does not accept the version there is of another one.
    fn wrong(&mut self, id: &str) -> Options {
        let (cx, details) = (self.cx, self.details);
        let asker = details.parts.first();
        let went = details.change_of(id);
        let updated = asker
            .and_then(|asker| asker.change.as_ref())
            .filter(|change| !came_later(change));
        let mut result = Options::default();
        match (went, asker.is_some_and(|asker| asker.change.is_some())) {
            (Some(change), false) => {
                self.told.push(change.name().to_owned());
                let when = &self.when;
                let version = version_of(change.after.as_ref());
                let notes = vec![
                    told(change, cx),
                    localized_format!(
                        cx,
                        "{when} it closed well without this change",
                        "{when} cerró bien sin este cambio"
                    ),
                ];
                result.rows.push(Row {
                    icon: Some(icon_of_id(id)),
                    name: change.name().to_owned(),
                    version,
                    notes,
                    actions: vec![go_back(change, cx)],
                });
                result.best = Some(go_back_and_open(change, cx));
                result.main = Some(0);
            }
            (None, true) => {
                if let Some(change) = updated {
                    result.best = Some(go_back_and_open(change, cx));
                    result.main = Some(0);
                }
            }
            _ => {}
        }
        if result.best.is_none() {
            let settings = |english, spanish, page| {
                Some(Action::new(tr(cx, english, spanish), Fix::Settings(page)))
            };
            result.best = match id {
                "java" => settings("Change Java", "Cambiar Java", SettingsPage::Java),
                "fabricloader" | "quilt_loader" | "forge" | "neoforge" => settings(
                    "Change the loader version",
                    "Cambiar la versión del loader",
                    SettingsPage::General,
                ),
                _ => None,
            };
        }
        let repair = asker.map(|asker| vec![asker.file.clone()]);
        let repair = self.repair(repair.unwrap_or_default());
        // The one that updated and brought the problem goes first.
        let first = result.rows.is_empty() && result.main.is_some();
        let rows = details.parts.iter().map(|part| self.part(part, None));
        let mut rows: Vec<_> = rows.collect();
        if !first {
            result.rows.extend(repair);
            result.rows.append(&mut rows);
        } else {
            result.rows.append(&mut rows);
            result.rows.extend(repair);
        }
        result
    }

    /// Mods that the loader or the report name. One that changed since it worked is the
    /// likely one.
    fn suspects(&mut self) -> Options {
        let (cx, details) = (self.cx, self.details);
        let copies = matches!(self.analysis.cause, Some(Cause::Duplicate { .. }));
        let mut parts: Vec<_> = details.parts.iter().collect();
        parts.sort_by_key(|part| part.change.is_none());
        let rows = parts.iter().map(|part| {
            let file = copies.then(|| part.file.clone());
            self.part(part, file)
        });
        let mut rows: Vec<_> = rows.collect();
        let changed: Vec<_> = parts.iter().filter(|part| part.change.is_some()).collect();
        let best = match changed.as_slice() {
            [part] => part.change.as_ref().and_then(|change| {
                if !came_later(change) {
                    Some(go_back_and_open(change, cx))
                } else {
                    // Taking others along is for the window to tell.
                    part.along.is_empty().then(|| disable_and_open(part, cx))
                }
            }),
            _ => None,
        };
        if matches!(self.analysis.cause, Some(Cause::Incompatible { .. })) {
            let files = parts.iter().map(|part| part.file.clone()).collect();
            rows.extend(self.repair(files));
        }
        let main = best.is_some().then_some(0);
        Options { rows, best, main }
    }

    /// The rest of what changed: a change that has its row is not told twice.
    fn others(&self, found: &Comparison) -> Option<Row> {
        let cx = self.cx;
        let left: Vec<_> = names(found, cx)
            .into_iter()
            .filter(|name| !self.told.contains(name))
            .collect();
        let button = Action::new(tr(cx, "See changes", "Ver cambios"), Fix::Changes);
        let row = |name, note| Row {
            name,
            notes: vec![note],
            actions: vec![button],
            ..Default::default()
        };
        if left.is_empty() {
            return None;
        }
        let list = crate::editor::last_good::some(&left, left.len(), cx);
        Some(if self.told.is_empty() {
            let when = &self.when;
            let note = localized_format!(
                cx,
                "{when} it closed well. Changed since then: {list}",
                "{when} cerró bien. Desde entonces cambió: {list}"
            );
            row(tr(cx, "What changed", "Qué cambió"), note)
        } else {
            row(tr(cx, "Other changes", "Otros cambios"), list)
        })
    }
}

pub(super) fn options(
    analysis: &Analysis,
    details: &Details,
    downloads: &[Download],
    searching: bool,
    found: Option<&Comparison>,
    cx: &App,
) -> Options {
    let when = found.map(|found| day(found.when, Local::now(), cx));
    let when = when.unwrap_or_default();
    // It starts a sentence.
    let mut letters = when.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    let when = first.chain(letters.clone()).collect();
    let mut reader = Reader {
        analysis,
        details,
        downloads,
        searching,
        when,
        cx,
        told: vec![],
    };
    let settings = |label, page| Options {
        best: Some(Action::new(label, Fix::Settings(page))),
        ..Default::default()
    };
    let mut result = match &analysis.cause {
        Some(Cause::MissingDependency { .. }) if !analysis.missing.is_empty() => reader.missing(),
        Some(Cause::WrongDependency { id, .. }) => reader.wrong(id),
        Some(Cause::JavaTooOld { .. }) => {
            settings(tr(cx, "Change Java", "Cambiar Java"), SettingsPage::Java)
        }
        Some(Cause::OutOfMemory) => settings(
            tr(cx, "Change the RAM", "Cambiar la RAM"),
            SettingsPage::Java,
        ),
        Some(Cause::ShutdownHang | Cause::Unknown { .. }) | None => Options::default(),
        Some(_) => reader.suspects(),
    };
    // Alone, the notice has a button that goes there.
    if !result.rows.is_empty()
        && let Some(found) = found.filter(|found| found.count() > 0)
    {
        result.rows.extend(reader.others(found));
    }
    result
}
