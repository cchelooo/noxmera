//! The project page's tabs (description, versions or a modpack's mods, gallery,
//! changelog), the mods the chosen version needs, and the compact facts shown on
//! result rows.
use super::*;
use crate::ui::scrollbars::ScrollbarExt as _;
use gpui::{AnyElement, Div, div, img, px, rgb, uniform_list};

/// Versions listed in the Versions tab; the selector below still has them all.
pub(super) const LISTED_VERSIONS: usize = 100;
/// Required projects named under the title.
const MAX_DEPENDENCIES: usize = 12;
/// Rows of the Mods tab: a catalog icon and two lines.
const MOD_ROW_HEIGHT: f32 = 56.;
/// Icon downloads at once in the Mods tab (small thumbnails; a screenful is ~16).
const MOD_ICON_DOWNLOADS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Description,
    Versions,
    /// A modpack's mods in the chosen version (instead of Versions: a pack's
    /// version is chosen with Selected version only).
    Mods,
    Gallery,
    Changelog,
}
impl Tab {
    /// Mods, resource packs, shaders and data packs.
    pub(super) const CONTENT: [Self; 4] = [
        Self::Description,
        Self::Versions,
        Self::Gallery,
        Self::Changelog,
    ];
    pub(super) const MODPACK: [Self; 4] = [
        Self::Description,
        Self::Mods,
        Self::Gallery,
        Self::Changelog,
    ];
    fn label(self, english: bool) -> &'static str {
        match (self, english) {
            (Self::Description, true) => "Description",
            (Self::Description, false) => "Descripción",
            (Self::Versions, true) => "Versions",
            (Self::Versions, false) => "Versiones",
            (Self::Mods, _) => "Mods",
            (Self::Gallery, true) => "Gallery",
            (Self::Gallery, false) => "Galería",
            (Self::Changelog, _) => "Changelog",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Description => "detail-tab-description",
            Self::Versions => "detail-tab-versions",
            Self::Mods => "detail-tab-mods",
            Self::Gallery => "detail-tab-gallery",
            Self::Changelog => "detail-tab-changelog",
        }
    }
}

/// What the page shows besides the description; reset with every project.
#[derive(Default)]
pub(super) struct Details {
    pub(super) tab: Tab,
    /// (release ID, its changelog as text blocks or the error).
    changelog: Option<(String, Result<Vec<Block>, String>)>,
    changelog_task: Option<Task<()>>,
    /// The release whose dependencies are listed, and their (ID, title).
    dependency_release: Option<String>,
    dependencies: Vec<(String, Option<String>)>,
    dependency_task: Option<Task<()>>,
    /// The selected project's screenshots as picture blocks.
    pub(super) gallery: Vec<Block>,
    /// The modpack release whose mods are listed (or loading), and the list.
    mods_release: Option<String>,
    pub(super) mods: Option<Result<mod_catalog::PackMods, String>>,
    mods_task: Option<Task<()>>,
    /// Icons of the listed rows near the viewport only, by row.
    mod_icons: HashMap<usize, Arc<RenderImage>>,
    mod_icon_range: std::ops::Range<usize>,
    mod_icon_task: Option<Task<()>>,
    /// Rejects icons that arrive after the list or the tab changed.
    mod_icon_generation: u64,
    mods_visible: std::ops::Range<usize>,
    mods_scroll: UniformListScrollHandle,
}

/// "2026-11-20T14:50:44Z" → days since 1970-01-01 (UTC), for relative dates.
fn days_from_rfc3339(text: &str) -> Option<i64> {
    let date = text.get(..10)?;
    let mut parts = date.split('-');
    let (y, m, d): (i64, i64, i64) = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// "today", "3 d ago", "2 mo ago", "1 y ago" (or Spanish), from an RFC 3339 date.
pub(super) fn relative_date(updated: &str, today: i64, english: bool) -> Option<String> {
    let days = (today - days_from_rfc3339(updated)?).max(0);
    Some(match (days, english) {
        (0, true) => "today".into(),
        (0, false) => "hoy".into(),
        (1..=29, true) => format!("{days} d ago"),
        (1..=29, false) => format!("hace {days} d"),
        (30..=364, true) => format!("{} mo ago", days / 30),
        (30..=364, false) => format!("hace {} meses", days / 30),
        (_, true) => format!("{} y ago", days / 365),
        (_, false) => format!("hace {} años", days / 365),
    })
}

pub(super) fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| (since.as_secs() / 86_400) as i64)
}

/// 291136411 → "291M", 12345 → "12k", 999 → "999".
pub(super) fn compact_count(count: u64) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{}k", count / 1_000),
        _ => format!("{}M", count / 1_000_000),
    }
}

impl ModBrowser {
    /// The page's tabs: a modpack lists its mods where other content lists versions.
    pub(super) fn tabs(&self) -> &'static [Tab] {
        if self
            .explorer
            .as_ref()
            .is_some_and(|explorer| explorer.kind == BrowseType::Modpack)
        {
            &Tab::MODPACK
        } else {
            &Tab::CONTENT
        }
    }

    /// The open tab, or Description when it does not exist on this page.
    pub(super) fn shown_tab(&self) -> Tab {
        if self.tabs().contains(&self.details.tab) {
            self.details.tab
        } else {
            Tab::Description
        }
    }

    /// A new project (or none): forget the previous page's extras. Its icons were
    /// released with the README's pictures ([`Self::release_readme_images`]).
    pub(super) fn reset_details(&mut self) {
        self.details.tab = self.shown_tab();
        self.zones.readme = gpui::ScrollHandle::new();
        let details = &mut self.details;
        details.changelog = None;
        details.changelog_task = None;
        details.dependency_release = None;
        details.dependencies.clear();
        details.dependency_task = None;
        details.mods_release = None;
        details.mods = None;
        details.mods_task = None;
        details.mods_visible = 0..0;
        details.mods_scroll = UniformListScrollHandle::new();
        details.gallery = self
            .selected
            .as_ref()
            .map(|project| {
                project
                    .gallery
                    .iter()
                    .enumerate()
                    .map(|(index, url)| Block {
                        text: String::new(),
                        heading: false,
                        code: false,
                        image: Some(description::Picture {
                            url: url.clone(),
                            link: None,
                            width: None,
                            height: None,
                            row: index as u32,
                            alignment: description::Alignment::Start,
                        }),
                    })
                    .collect()
            })
            .unwrap_or_default();
    }

    /// The chosen version changed: name what it needs and refresh its changelog.
    pub(super) fn version_changed(&mut self, cx: &mut Context<Self>) {
        self.load_dependencies(cx);
        match self.shown_tab() {
            Tab::Changelog => self.load_changelog(cx),
            Tab::Mods => self.load_pack_mods(cx),
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.shown_tab() == tab || !self.tabs().contains(&tab) {
            return;
        }
        // Pictures of the other tab are released; this one's load again.
        self.release_readme_images(cx);
        self.details.tab = tab;
        self.zones.readme = gpui::ScrollHandle::new();
        match tab {
            Tab::Changelog => self.load_changelog(cx),
            Tab::Description | Tab::Gallery => self.load_readme_images(cx),
            Tab::Mods => {
                self.load_pack_mods(cx);
                self.load_mod_icons(cx);
            }
            Tab::Versions => {}
        }
        cx.notify();
    }

    /// The chosen modpack version's mods, once per version, in the background.
    fn load_pack_mods(&mut self, cx: &mut Context<Self>) {
        let release = self.selected_release().cloned();
        let id = release.as_ref().map(|release| release.id.clone());
        if self.details.mods_release == id {
            return;
        }
        self.release_mod_icons(cx);
        self.details.mods_release = id.clone();
        self.details.mods = None;
        self.details.mods_task = None;
        self.details.mods_visible = 0..0;
        self.details.mods_scroll = UniformListScrollHandle::new();
        let Some(release) = release else {
            return;
        };
        if release.file.is_none() {
            self.details.mods = Some(Err(crate::i18n::localized_format!(
                cx,
                "The author does not allow downloading this version from the launcher, so its mods cannot be read. Use View on the site.",
                "El autor no permite descargar esta versión desde el launcher, así que no se pueden leer sus mods. Usa Ver en el sitio."
            )));
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        let provider = self.provider;
        self.details.mods_task = Some(self.run(
            async move { api.pack_mods(provider, &release).await },
            move |this, result, cx| {
                if this.details.mods_release != id || this.provider != provider {
                    return;
                }
                this.details.mods_task = None;
                this.details.mods =
                    Some(result.map_err(|error| crate::i18n::catalog_error(cx, &error)));
                this.load_mod_icons(cx);
            },
            cx,
        ));
    }

    /// Drop the Mods tab's icons (another tab, list or version, or hidden).
    pub(super) fn release_mod_icons(&mut self, cx: &mut gpui::App) {
        let details = &mut self.details;
        details.mod_icon_generation = details.mod_icon_generation.wrapping_add(1);
        details.mod_icon_task = None;
        details.mod_icon_range = 0..0;
        for (_, image) in details.mod_icons.drain() {
            images::release(image, cx);
        }
    }

    /// Icons of the rows near the viewport, [`MOD_ICON_DOWNLOADS`] at a time; rows that
    /// scroll away release theirs.
    pub(super) fn load_mod_icons(&mut self, cx: &mut Context<Self>) {
        if !self.images_enabled() || self.shown_tab() != Tab::Mods {
            return;
        }
        let Some(Ok(listed)) = &self.details.mods else {
            return;
        };
        let range = images::retained_range(self.details.mods_visible.clone(), listed.mods.len());
        if self.details.mod_icon_range == range {
            return;
        }
        let urls: Vec<(usize, String)> = range
            .clone()
            .filter(|index| !self.details.mod_icons.contains_key(index))
            .filter_map(|index| Some((index, listed.mods.get(index)?.icon.clone()?)))
            .collect();
        let details = &mut self.details;
        details.mod_icon_task = None;
        details.mod_icon_range = range.clone();
        details.mod_icon_generation = details.mod_icon_generation.wrapping_add(1);
        let generation = details.mod_icon_generation;
        let gone: Vec<usize> = details
            .mod_icons
            .keys()
            .copied()
            .filter(|index| !range.contains(index))
            .collect();
        for index in gone {
            if let Some(image) = details.mod_icons.remove(&index) {
                images::release(image, cx);
            }
        }
        if urls.is_empty() {
            return;
        }
        let animate = crate::settings::animated_icons(cx);
        let (sender, mut events) = tokio::sync::mpsc::channel(2);
        let mut request = self.runtime.spawn(async move {
            let mut pending = stream::iter(urls)
                .map(|(index, url)| async move {
                    (index, images::catalog_icon_frames(&url, animate).await.ok())
                })
                .buffer_unordered(MOD_ICON_DOWNLOADS);
            while let Some(result) = pending.next().await {
                if sender.send(result).await.is_err() {
                    break;
                }
            }
        });
        self.details.mod_icon_task = Some(cx.spawn(async move |this, cx| {
            while let Some((index, image)) = events.recv().await {
                let applied = this.update(cx, |this, cx| {
                    let details = &mut this.details;
                    if !this.visible
                        || this.images_suspended
                        || details.mod_icon_generation != generation
                        || !details.mod_icon_range.contains(&index)
                    {
                        return;
                    }
                    if let Some(image) = image {
                        let image = Arc::new(RenderImage::new(image));
                        if let Some(old) = details.mod_icons.insert(index, image) {
                            images::release(old, cx);
                        }
                        cx.notify();
                    }
                });
                if applied.is_err() {
                    return;
                }
            }
            let _ = (&mut request.handle).await;
        }));
    }

    pub(super) fn choose_version(&mut self, id: String, cx: &mut Context<Self>) {
        if self.working || self.version.as_ref() == Some(&id) {
            return;
        }
        self.version = Some(id.clone());
        self.version_select
            .update(cx, |select, cx| select.set_selected(Some(id), cx));
        self.version_changed(cx);
    }

    fn load_changelog(&mut self, cx: &mut Context<Self>) {
        let (Some(api), Some(project), Some(version)) = (
            self.api.clone(),
            self.selected.as_ref().map(|p| p.id.clone()),
            self.version.clone(),
        ) else {
            return;
        };
        if self
            .details
            .changelog
            .as_ref()
            .is_some_and(|(id, _)| *id == version)
        {
            return;
        }
        let provider = self.provider;
        let html = provider == Provider::CurseForge;
        self.details.changelog = None;
        let wanted = version.clone();
        self.details.changelog_task = Some(self.run(
            async move {
                let text = api.changelog(provider, &project, &version).await?;
                tokio::task::spawn_blocking(move || description::parse(&text, html))
                    .await
                    .map_err(|_| "No se pudo leer el changelog".to_owned())
            },
            move |this, result, cx| {
                if this.version.as_ref() != Some(&wanted) || this.provider != provider {
                    return;
                }
                this.details.changelog_task = None;
                let result = result.map_err(|error| crate::i18n::catalog_error(cx, &error));
                this.details.changelog = Some((wanted, result));
            },
            cx,
        ));
    }

    fn load_dependencies(&mut self, cx: &mut Context<Self>) {
        let release = self.selected_release().cloned();
        let id = release.as_ref().map(|r| r.id.clone());
        if self.details.dependency_release == id {
            return;
        }
        self.details.dependency_release = id;
        self.details.dependency_task = None;
        let ids: Vec<String> = release
            .into_iter()
            .flat_map(|release| release.required)
            .filter_map(|dependency| dependency.project)
            .take(MAX_DEPENDENCIES)
            .collect();
        self.details.dependencies = ids.iter().map(|id| (id.clone(), None)).collect();
        let Some(api) = self.api.clone().filter(|_| !ids.is_empty()) else {
            return;
        };
        let provider = self.provider;
        let wanted = self.details.dependency_release.clone();
        self.details.dependency_task = Some(self.run(
            async move {
                let titles = stream::iter(ids)
                    .map(|id| {
                        let api = api.clone();
                        async move {
                            let title = api.project_info(provider, &id).await.ok().map(|p| p.title);
                            (id, title)
                        }
                    })
                    .buffered(4)
                    .collect::<Vec<_>>()
                    .await;
                Ok::<_, String>(titles)
            },
            move |this, result, _| {
                if this.details.dependency_release != wanted || this.provider != provider {
                    return;
                }
                this.details.dependency_task = None;
                if let Ok(titles) = result {
                    this.details.dependencies = titles;
                }
            },
            cx,
        ));
    }

    /// "Needs: Fabric API, Cloth Config" for the chosen version, or nothing.
    pub(super) fn dependency_line(&self, cx: &gpui::App) -> Option<gpui::Stateful<Div>> {
        if self.details.dependencies.is_empty() {
            return None;
        }
        let names = self
            .details
            .dependencies
            .iter()
            .map(|(id, title)| title.clone().unwrap_or_else(|| id.clone()))
            .collect::<Vec<_>>()
            .join(", ");
        let text = crate::i18n::localized_format!(
            cx,
            "Needs: {names} (added when you review the download)",
            "Necesita: {names} (se añade al revisar la descarga)",
            names = names
        );
        Some(
            div()
                .id("detail-dependencies")
                .debug_selector(|| "detail-dependencies".into())
                .role(gpui::Role::Label)
                .aria_label(text.clone())
                .flex_shrink_0()
                .text_size(crate::ui::typography::xs())
                .text_color(rgb(theme::palette(cx).muted))
                .child(text),
        )
    }

    pub(super) fn detail_tabs(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        let english = crate::i18n::is_english(cx);
        let focused = crate::ui::keyboard_focused(&self.zones.tabs, window);
        let mut row = div()
            .debug_selector(|| "detail-tabs".into())
            .track_focus(&self.zones.tabs)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.tabs_key(event, window, cx)
            }))
            .flex()
            .flex_wrap()
            .gap_1()
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(p.border));
        let shown = self.shown_tab();
        for &tab in self.tabs() {
            let active = shown == tab;
            let mut label = tab.label(english).to_owned();
            if tab == Tab::Gallery && !self.details.gallery.is_empty() {
                label = format!("{label} ({})", self.details.gallery.len());
            }
            let control = crate::ui::button::control_with_colors(
                tab.id(),
                label.clone(),
                false,
                move |this: &mut Self, _, cx| this.set_tab(tab, cx),
                (p.background, p.hover),
                cx,
            );
            let edges = gpui::Edges {
                bottom: px(2.),
                ..gpui::Edges::all(px(1.))
            };
            row = row.child(
                crate::ui::motion::outlined(control, active, rgb(p.focus), edges, cx)
                    .debug_selector(move || tab.id().into())
                    .tab_stop(false)
                    .when(active && focused, |tab| {
                        tab.border_1().border_color(rgb(p.focus))
                    })
                    .role(gpui::Role::Tab)
                    .px_2()
                    .py_1()
                    .text_size(crate::ui::typography::xs())
                    .border_b_2()
                    .border_color(if active {
                        rgb(p.focus).into()
                    } else {
                        gpui::transparent_black()
                    })
                    .text_color(rgb(if active { p.text } else { p.muted }))
                    .child(label),
            );
        }
        row
    }

    /// The open tab's content coming out of the page each time another tab or project is opened,
    /// and again when what it had to wait for (the page itself, the changelog, a modpack's mods)
    /// arrives.
    pub(super) fn tab_page(&self, content: impl IntoElement, cx: &gpui::App) -> AnyElement {
        let tab = self.shown_tab();
        let waiting = match tab {
            Tab::Changelog => self.details.changelog.is_none(),
            Tab::Mods => self.details.mods.is_none(),
            _ => false,
        } || self.loading_details;
        let project = self.selected.as_ref().map_or("", |project| &project.id);
        crate::ui::motion::page(
            format!("{} {waiting} {project}", tab.id()),
            rgb(theme::palette(cx).background),
            content,
            cx,
        )
    }

    /// The Mods tab: its own virtual list (a pack may bring hundreds of mods),
    /// or why there is none yet.
    pub(super) fn mods_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let note = |text: String, color: u32| {
            div()
                .flex_1()
                .min_h_0()
                .text_size(crate::ui::typography::sm())
                .text_color(rgb(color))
                .child(text)
                .into_any_element()
        };
        let listed = match &self.details.mods {
            None if self.details.mods_task.is_some() => {
                return div()
                    .flex_1()
                    .min_h_0()
                    .child(crate::ui::progress::loading(
                        "detail-mods-loading",
                        crate::i18n::localized_format!(
                            cx,
                            "Reading the modpack's mods…",
                            "Leyendo los mods del modpack…"
                        ),
                        cx,
                    ))
                    .into_any_element();
            }
            None => return div().flex_1().min_h_0().into_any_element(),
            Some(Err(error)) => return note(crate::i18n::shown(cx, error).to_string(), p.warning),
            Some(Ok(listed)) if listed.mods.is_empty() => {
                return note(
                    crate::i18n::localized_format!(
                        cx,
                        "This version does not bring mods.",
                        "Esta versión no trae mods."
                    ),
                    p.muted,
                );
            }
            Some(Ok(listed)) => listed,
        };
        let mut summary = crate::i18n::localized_format!(
            cx,
            "{count} mods in {version}",
            "{count} mods en {version}",
            count = listed.mods.len() + listed.omitted,
            version = self
                .selected_release()
                .map(|release| release.name.clone())
                .unwrap_or_default()
        );
        if listed.omitted > 0 {
            summary.push_str(&crate::i18n::localized_format!(
                cx,
                " | the first {shown} are listed",
                " | se muestran los primeros {shown}",
                shown = listed.mods.len()
            ));
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .debug_selector(|| "detail-mods-summary".into())
                    .flex_shrink_0()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(summary),
            )
            .child(
                uniform_list(
                    "detail-mods",
                    listed.mods.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, window, cx| {
                        this.details.mods_visible = range.clone();
                        cx.defer_in(window, |this, _, cx| this.load_mod_icons(cx));
                        range.filter_map(|index| this.mod_row(index, cx)).collect()
                    }),
                )
                .track_scroll(&self.details.mods_scroll)
                .flex_1()
                .min_h_0()
                .with_tracked_scrollbars(&self.details.mods_scroll),
            )
            .into_any_element()
    }

    /// One mod: icon, name and what is known (author, side, optional, bundled).
    fn mod_row(&self, index: usize, cx: &gpui::App) -> Option<AnyElement> {
        let p = theme::palette(cx);
        let english = crate::i18n::is_english(cx);
        let Some(Ok(listed)) = &self.details.mods else {
            return None;
        };
        let row = listed.mods.get(index)?;
        let mut facts = Vec::new();
        if !row.author.is_empty() {
            facts.push(row.author.clone());
        }
        let side = match (row.side, english) {
            (mod_catalog::ModSide::Unknown, _) => None,
            (mod_catalog::ModSide::Both, true) => Some("Client and server"),
            (mod_catalog::ModSide::Both, false) => Some("Cliente y servidor"),
            (mod_catalog::ModSide::Client, true) => Some("Client"),
            (mod_catalog::ModSide::Client, false) => Some("Cliente"),
            (mod_catalog::ModSide::Server, true) => Some("Server"),
            (mod_catalog::ModSide::Server, false) => Some("Servidor"),
        };
        facts.extend(side.map(str::to_owned));
        if row.optional {
            facts.push(if english { "Optional" } else { "Opcional" }.into());
        }
        if row.bundled {
            facts.push(
                if english {
                    "Included in the pack"
                } else {
                    "Incluido en el pack"
                }
                .into(),
            );
        }
        let facts = facts.join(" | ");
        let icon = div()
            .size(px(40.))
            .flex_shrink_0()
            .rounded_none()
            .overflow_hidden()
            .bg(rgb(p.selection))
            .flex()
            .items_center()
            .justify_center();
        let icon = match self.details.mod_icons.get(&index) {
            Some(image) => icon.child(img(image.clone()).size(px(40.))),
            None => icon.child(row.title.chars().next().unwrap_or('?').to_string()),
        };
        let label = if facts.is_empty() {
            row.title.clone()
        } else {
            format!("{} | {facts}", row.title)
        };
        Some(
            div()
                .id(("detail-mod", index))
                .debug_selector(move || format!("detail-mod-{index}"))
                .role(gpui::Role::Label)
                .aria_label(label)
                .w_full()
                .h(px(MOD_ROW_HEIGHT))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .bg(rgb(p.elevated))
                .border_b_1()
                .border_color(rgb(p.border))
                .child(icon)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_ellipsis()
                                .child(row.title.clone()),
                        )
                        .when(!facts.is_empty(), |text| {
                            text.child(
                                div()
                                    .text_size(crate::ui::typography::xs())
                                    .text_color(rgb(p.muted))
                                    .text_ellipsis()
                                    .child(facts),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    /// The Versions, Gallery or Changelog tab inside the page's scroll area.
    pub(super) fn detail_body(
        &self,
        mut body: gpui::Stateful<Div>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = theme::palette(cx);
        let english = crate::i18n::is_english(cx);
        match self.shown_tab() {
            // Description is drawn by the page; Mods has its own list.
            Tab::Description | Tab::Mods => body,
            Tab::Versions => {
                let Some(description) = &self.description else {
                    return body;
                };
                let focused = crate::ui::keyboard_focused(&self.zones.versions, window);
                body = body
                    .track_focus(&self.zones.versions)
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                        this.versions_key(event, window, cx)
                    }));
                for (index, release) in description
                    .versions
                    .iter()
                    .take(LISTED_VERSIONS)
                    .enumerate()
                {
                    let chosen = self.version.as_ref() == Some(&release.id);
                    let id = release.id.clone();
                    let channel = release.channel.as_str();
                    let facts = format!(
                        "{} | {}{}",
                        release.published.chars().take(10).collect::<String>(),
                        release.loaders.join(", "),
                        if release.file.is_none() {
                            if english {
                                " | download on the site"
                            } else {
                                " | descarga en el sitio"
                            }
                        } else {
                            ""
                        }
                    );
                    body = body.child(
                        crate::ui::button::control_with_colors(
                            ("detail-version", index),
                            release.name.clone(),
                            self.working,
                            move |this: &mut Self, _, cx| this.choose_version(id.clone(), cx),
                            (p.panel, p.hover),
                            cx,
                        )
                        .map(|row| crate::ui::motion::row(row, &release.id, chosen, p.panel, cx))
                        .debug_selector(move || format!("detail-version-{index}"))
                        .tab_stop(false)
                        .when(chosen && focused, |row| {
                            row.border_1().border_color(rgb(p.focus))
                        })
                        .w_full()
                        .flex_shrink_0()
                        .px_2()
                        .py_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded_none()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().text_ellipsis().child(release.name.clone()))
                                .child(
                                    div()
                                        .text_size(crate::ui::typography::xs())
                                        .text_color(rgb(p.muted))
                                        .text_ellipsis()
                                        .child(facts),
                                ),
                        )
                        .when(channel != "release", |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::ui::typography::xs())
                                    .text_color(rgb(p.warning))
                                    .child(channel.to_owned()),
                            )
                        }),
                    );
                }
                if description.versions.len() > LISTED_VERSIONS {
                    body = body.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).child(
                        crate::i18n::localized_format!(
                            cx,
                            "Showing the {count} newest. Older ones are in Selected version.",
                            "Se muestran las {count} más nuevas. Las anteriores están en Versión seleccionada.",
                            count = LISTED_VERSIONS
                        ),
                    ));
                }
                body
            }
            Tab::Gallery => {
                if self.details.gallery.is_empty() {
                    return body.child(div().text_color(rgb(p.muted)).child(
                        crate::i18n::localized_format!(
                            cx,
                            "This project has no images.",
                            "Este proyecto no tiene imágenes."
                        ),
                    ));
                }
                let mut grid = div()
                    .debug_selector(|| "detail-gallery".into())
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_2();
                for (index, block) in self.details.gallery.iter().enumerate() {
                    if let Some(picture) = self.readme_picture(10_000 + index, block, cx) {
                        grid = grid.child(picture);
                    }
                }
                body.child(grid)
            }
            Tab::Changelog => match &self.details.changelog {
                None if self.version.is_none() => body,
                None => body.child(crate::ui::progress::loading(
                    "detail-changelog-loading",
                    crate::i18n::localized_format!(cx, "Loading changelog…", "Cargando changelog…"),
                    cx,
                )),
                Some((_, Err(error))) => body.child(
                    div()
                        .text_color(rgb(p.warning))
                        .child(crate::i18n::shown(cx, &error))
                        .child(
                            div()
                                .text_size(crate::ui::typography::xs())
                                .text_color(rgb(p.muted))
                                .child(crate::i18n::localized_format!(
                                    cx,
                                    "You can read it with View on the site.",
                                    "Puedes leerlo con Ver en el sitio."
                                )),
                        ),
                ),
                Some((_, Ok(blocks))) => {
                    let text: Vec<_> = blocks.iter().filter(|b| b.image.is_none()).collect();
                    if text.is_empty() {
                        return body.child(div().text_color(rgb(p.muted)).child(
                            crate::i18n::localized_format!(
                                cx,
                                "The author did not write a changelog for this version.",
                                "El autor no escribió un changelog para esta versión."
                            ),
                        ));
                    }
                    for (index, block) in text.into_iter().enumerate() {
                        let mut line = div()
                            .id(("changelog-block", index))
                            .w_full()
                            .min_w_0()
                            .flex_shrink_0()
                            .overflow_hidden()
                            .child(block.text.clone());
                        if block.heading {
                            line = line.font_weight(gpui::FontWeight::BOLD);
                        }
                        if block.code {
                            line = line
                                .font_family(crate::ui::typography::code(cx))
                                .text_size(crate::ui::typography::xs())
                                .p_2()
                                .bg(rgb(p.elevated));
                        }
                        body = body.child(line);
                    }
                    body
                }
            },
        }
    }

    /// Loader icons, last update and downloads, right of a result's title.
    pub(super) fn result_facts(&self, project: &Project, today: i64, cx: &gpui::App) -> Div {
        let p = theme::palette(cx);
        let english = crate::i18n::is_english(cx);
        let mut facts = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .text_size(crate::ui::typography::xs())
            .text_color(rgb(p.muted));
        for loader in &project.loaders {
            facts = facts.child(crate::assets::instance(Some(loader), 14.));
        }
        let mut text = Vec::new();
        if let Some(date) = relative_date(&project.updated, today, english) {
            text.push(date);
        }
        if project.downloads > 0 {
            text.push(format!("↓{}", compact_count(project.downloads)));
        }
        if !text.is_empty() {
            facts = facts.child(div().ml_1().child(text.join(" | ")));
        }
        facts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext, px, size};

    fn setup(cx: &mut TestAppContext, root: &std::path::Path) {
        cx.update(|cx| {
            let mut theme = theme::Theme::default_at(root);
            theme.language = theme::Language::English;
            cx.set_global(theme);
            cx.set_global(crate::settings::Preferences(Default::default()));
            crate::ui::input::init(cx);
        });
    }
    fn browser(
        root: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<ModBrowser>,
    ) -> ModBrowser {
        let mut browser = ModBrowser::new(
            InstanceStore::new(noxmera_core::LauncherPaths::new(root)),
            "Fixture".into(),
            GameLauncher::default(),
            NetworkRuntime::new().unwrap(),
            ContentKind::Mod,
            window,
            cx,
        );
        browser.operation = None;
        browser.api = None;
        browser.loading = false;
        browser.compatibility = Some(Compatibility {
            kind: ContentKind::Mod,
            minecraft: "1.21.1".into(),
            loader: "fabric".into(),
        });
        browser
    }
    fn project(id: &str) -> Project {
        Project {
            id: id.into(),
            title: format!("Title {id}"),
            loaders: vec!["fabric".into()],
            updated: "2026-11-20T00:00:00Z".into(),
            downloads: 12_345,
            gallery: vec![
                "https://127.0.0.1/a_350.webp".into(),
                "https://127.0.0.1/b_350.webp".into(),
            ],
            ..Default::default()
        }
    }
    fn release(id: &str, required: &[&str]) -> Release {
        Release {
            id: id.into(),
            project: "project".into(),
            name: format!("{id} name"),
            channel: if id == "v1" { "release" } else { "beta" }.into(),
            published: "2026-11-20T00:00:00Z".into(),
            game_versions: vec!["1.21.1".into()],
            loaders: vec!["fabric".into()],
            file: None,
            required: required
                .iter()
                .map(|id| mod_catalog::Dependency {
                    project: Some((*id).into()),
                    version: None,
                })
                .collect(),
            incompatible: vec![],
        }
    }
    fn draw(view: gpui::WindowHandle<ModBrowser>, cx: &mut TestAppContext) -> VisualTestContext {
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        VisualTestContext::from_window(view.into(), cx)
    }

    #[gpui::test]
    fn tabs_list_versions_name_dependencies_and_show_the_gallery(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let view = cx.open_window(size(px(1000.), px(720.)), |window, cx| {
            let mut browser = browser(root.path(), window, cx);
            browser.rows.insert(
                0,
                1,
                [Row {
                    project: project("fixture"),
                    image: None,
                }],
            );
            browser.selected = Some(project("fixture"));
            browser.reset_details();
            browser.description = Some(Description {
                blocks: vec![],
                versions: Arc::from([release("v1", &[]), release("v2", &["P7dR8mSH"])]),
                truncated: false,
            });
            browser.version = Some("v1".into());
            // Nothing may reach the network thread while GPUI's test scheduler is
            // active, or the test turns flaky: no catalog client to name the dependency
            // and no gallery picture downloads.
            browser.api = None;
            browser.images_suspended = true;
            browser
        });
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("detail-tabs").is_some());
        assert!(visual.debug_bounds("detail-dependencies").is_none());
        view.update(cx, |this, _, cx| {
            assert_eq!(this.details.gallery.len(), 2);
            this.set_tab(Tab::Versions, cx);
        })
        .unwrap();
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("detail-version-0").is_some());
        let second = visual.debug_bounds("detail-version-1").unwrap();
        visual.simulate_click(second.center(), Default::default());
        view.read_with(cx, |this, _| {
            assert_eq!(this.version.as_deref(), Some("v2"));
            // Offline: the ID stands in until the catalog names it.
            assert_eq!(this.details.dependencies, [("P7dR8mSH".to_owned(), None)]);
        })
        .unwrap();
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("detail-dependencies").is_some());
        view.update(cx, |this, _, cx| this.set_tab(Tab::Gallery, cx))
            .unwrap();
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("detail-gallery").is_some());
        // Another project forgets the old page's extras.
        view.update(cx, |this, _, _| {
            this.selected = Some(Project {
                gallery: vec![],
                ..project("other")
            });
            this.reset_details();
            assert!(this.details.gallery.is_empty());
            assert!(this.details.dependencies.is_empty());
            assert_eq!(this.details.tab, Tab::Gallery, "the open tab stays");
        })
        .unwrap();
    }

    #[gpui::test]
    fn each_tab_comes_out_of_the_page_and_starts_at_its_top(cx: &mut TestAppContext) {
        use std::time::Duration;
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        cx.update(crate::ui::motion::enable);
        let blocks = |count| -> Vec<Block> {
            (0..count)
                .map(|index| Block {
                    text: format!("Line {index}"),
                    heading: false,
                    code: false,
                    image: None,
                })
                .collect()
        };
        let view = cx.open_window(size(px(1000.), px(720.)), |window, cx| {
            let mut browser = browser(root.path(), window, cx);
            browser.images_suspended = true;
            browser.selected = Some(project("fixture"));
            browser.reset_details();
            let versions: Vec<_> = (0..40).map(|n| release(&format!("v{n}"), &[])).collect();
            browser.description = Some(Description {
                blocks: blocks(200),
                versions: Arc::from(versions),
                truncated: false,
            });
            browser.version = Some("v1".into());
            browser
        });
        let mut visual = draw(view, cx);
        // How much of the page's color covers the open tab.
        let cover = |visual: &mut VisualTestContext| {
            visual.update(|window, cx| {
                window.draw(cx).clear(cx);
                let back: gpui::Hsla = rgb(theme::palette(cx).background).into();
                window
                    .painted_quads()
                    .iter()
                    .filter(|quad| quad.bounds.size.height.as_f32() > 100. * window.scale_factor())
                    .filter_map(|quad| quad.background.as_solid())
                    .filter(|color| color.l == back.l && color.a < 1.)
                    .map(|color| color.a)
                    .fold(0., f32::max)
            })
        };
        let settle = |visual: &mut VisualTestContext| {
            for _ in 0..30 {
                visual.update(|window, cx| window.simulate_next_frame(cx));
                visual.executor().advance_clock(Duration::from_millis(16));
                cover(visual);
            }
            assert_eq!(cover(visual), 0.);
        };
        let step = |visual: &mut VisualTestContext| {
            cover(visual);
            visual.update(|window, cx| window.simulate_next_frame(cx));
            visual.executor().advance_clock(Duration::from_millis(16));
            cover(visual)
        };
        settle(&mut visual);
        let scrolled = |view: &ModBrowser| view.zones.readme.offset().y;
        // Every switch, also back to a tab already seen, and from its top.
        for tab in [Tab::Versions, Tab::Description, Tab::Versions] {
            view.update(&mut visual, |this, _, _| {
                this.zones.readme.set_offset(gpui::point(px(0.), px(-300.)));
            })
            .unwrap();
            settle(&mut visual);
            view.update(&mut visual, |this, _, cx| {
                assert_eq!(scrolled(this), px(-300.));
                this.set_tab(tab, cx);
            })
            .unwrap();
            let left = step(&mut visual);
            assert!(left > 0. && left < 1., "{left}");
            settle(&mut visual);
            view.read_with(&visual, |this, _| assert_eq!(scrolled(this), px(0.)))
                .unwrap();
        }
        // What a tab was waiting for appears the same way, once.
        view.update(&mut visual, |this, _, cx| this.set_tab(Tab::Changelog, cx))
            .unwrap();
        settle(&mut visual);
        view.update(&mut visual, |this, _, cx| {
            this.details.changelog = Some(("v1".into(), Ok(blocks(3))));
            cx.notify();
        })
        .unwrap();
        assert!(step(&mut visual) > 0.);
        settle(&mut visual);
        // Another project starts at its top too.
        view.update(&mut visual, |this, _, _| {
            this.zones.readme.set_offset(gpui::point(px(0.), px(-300.)));
            this.selected = Some(project("other"));
            this.reset_details();
            assert_eq!(scrolled(this), px(0.));
        })
        .unwrap();
    }

    #[gpui::test]
    fn modpack_pages_list_the_chosen_versions_mods_instead_of_versions(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let view = cx.open_window(size(px(1100.), px(740.)), |window, cx| {
            let mut browser = ModBrowser::new_catalog(
                InstanceStore::new(noxmera_core::LauncherPaths::new(root.path())),
                GameLauncher::default(),
                NetworkRuntime::new().unwrap(),
                Provider::Modrinth,
                window,
                cx,
            );
            browser.operation = None;
            browser.api = None;
            browser.loading = false;
            browser.change_type(BrowseType::Modpack, cx);
            browser.rows.insert(
                0,
                1,
                [Row {
                    project: project("pack"),
                    image: None,
                }],
            );
            browser.selected = Some(project("pack"));
            browser.reset_details();
            let mut downloadable = release("v1", &[]);
            downloadable.file = Some(mod_catalog::DownloadFile {
                name: "pack.mrpack".into(),
                url: "https://cdn.modrinth.com/data/pack/versions/v1/pack.mrpack".into(),
                sha1: "a".repeat(40),
                size: 1,
            });
            browser.description = Some(Description {
                blocks: vec![],
                versions: Arc::from([downloadable, release("v2", &[])]),
                truncated: false,
            });
            browser.version = Some("v1".into());
            browser
        });
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("detail-tab-mods").is_some());
        assert!(
            visual.debug_bounds("detail-tab-versions").is_none(),
            "a pack's version is chosen with Selected version"
        );
        view.update(cx, |this, _, cx| {
            this.set_tab(Tab::Versions, cx);
            assert_eq!(this.details.tab, Tab::Description, "not on this page");
            // The list of v1 arrived (offline here: no catalog to ask).
            this.details.mods_release = Some("v1".into());
            this.details.mods = Some(Ok(mod_catalog::PackMods {
                mods: ["Fabric API", "Iris", "Sodium"]
                    .map(|title| mod_catalog::PackMod {
                        title: title.into(),
                        side: mod_catalog::ModSide::Client,
                        ..Default::default()
                    })
                    .into(),
                omitted: 0,
            }));
            this.set_tab(Tab::Mods, cx);
            assert!(
                this.details.mods.as_ref().is_some_and(Result::is_ok),
                "kept"
            );
        })
        .unwrap();
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("detail-mods-summary").is_some());
        for row in ["detail-mod-0", "detail-mod-1", "detail-mod-2"] {
            assert!(visual.debug_bounds(row).is_some());
        }
        // Another version from the selector replaces the list; this one cannot be read.
        view.update(cx, |this, _, cx| {
            this.choose_version("v2".into(), cx);
            assert_eq!(this.details.mods_release.as_deref(), Some("v2"));
            assert!(this.details.mods.as_ref().is_some_and(Result::is_err));
            // Icons belong to the open tab only.
            this.details.mod_icons.insert(
                0,
                Arc::new(RenderImage::new([image::Frame::new(
                    image::RgbaImage::new(1, 1),
                )])),
            );
            this.set_tab(Tab::Gallery, cx);
            assert!(this.details.mod_icons.is_empty());
        })
        .unwrap();
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("detail-mod-0").is_none());
        // Back to mods: the page has Versions again and the open tab falls back.
        view.update(cx, |this, _, cx| {
            this.set_tab(Tab::Mods, cx);
            this.change_type(BrowseType::Mod, cx);
            assert_eq!(this.details.tab, Tab::Description);
            assert!(this.details.mods.is_none());
        })
        .unwrap();
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("detail-tab-mods").is_none());
    }

    #[gpui::test]
    fn catalog_zones_move_with_arrows_and_skip_rows_in_the_tab_order(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let view = cx.open_window(size(px(1000.), px(720.)), |window, cx| {
            let mut browser = browser(root.path(), window, cx);
            browser.rows.insert(
                0,
                3,
                ["a", "b", "c"].map(|id| Row {
                    project: project(id),
                    image: None,
                }),
            );
            browser.installed_projects = ["b".to_owned()].into_iter().collect();
            browser.selected = Some(project("a"));
            browser.reset_details();
            browser.description = Some(Description {
                blocks: vec![],
                versions: Arc::from([release("v1", &[]), release("v2", &[])]),
                truncated: false,
            });
            browser.version = Some("v1".into());
            browser
        });
        draw(view, cx);
        // Results: one stop; arrows move the cursor, hidden rows are skipped.
        view.update(cx, |this, window, cx| {
            window.focus(&this.zones.results, cx);
            this.filters.hide_installed = true;
        })
        .unwrap();
        draw(view, cx);
        cx.simulate_keystrokes(view.into(), "down");
        view.read_with(cx, |this, _| {
            assert_eq!(this.zones.cursor, Some(2), "b is hidden")
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "k home end");
        view.read_with(cx, |this, _| assert_eq!(this.zones.cursor, Some(2)))
            .unwrap();
        // Tab leaves the results in one step (rows are not tab stops) and
        // passes over the project page.
        cx.update_window(view.into(), |_, window, cx| {
            crate::ui::zone::focus_next(window, cx)
        })
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |this, window, cx| {
            assert!(!this.zones.results.is_focused(window));
            assert!(!this.zones.page.contains_focused(window, cx));
        })
        .unwrap();
        // Page tabs: one stop, left/right switch.
        view.update(cx, |this, window, cx| window.focus(&this.zones.tabs, cx))
            .unwrap();
        draw(view, cx);
        cx.simulate_keystrokes(view.into(), "right right");
        view.read_with(cx, |this, _| assert_eq!(this.details.tab, Tab::Gallery))
            .unwrap();
        cx.simulate_keystrokes(view.into(), "h");
        view.read_with(cx, |this, _| assert_eq!(this.details.tab, Tab::Versions))
            .unwrap();
        // Versions: one stop, down chooses the next version.
        draw(view, cx);
        view.update(cx, |this, window, cx| {
            window.focus(&this.zones.versions, cx)
        })
        .unwrap();
        draw(view, cx);
        cx.simulate_keystrokes(view.into(), "down");
        view.read_with(cx, |this, _| {
            assert_eq!(this.version.as_deref(), Some("v2"))
        })
        .unwrap();
        cx.simulate_keystrokes(view.into(), "up");
        view.read_with(cx, |this, _| {
            assert_eq!(this.version.as_deref(), Some("v1"))
        })
        .unwrap();
    }

    #[gpui::test]
    fn hide_installed_filters_rows_without_searching_again(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let view = cx.open_window(size(px(1000.), px(720.)), |window, cx| {
            let mut browser = browser(root.path(), window, cx);
            browser.rows.insert(
                0,
                3,
                ["a", "b", "c"].map(|id| Row {
                    project: project(id),
                    image: None,
                }),
            );
            browser.installed_projects = ["b".to_owned()].into_iter().collect();
            browser
        });
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("catalog-hide-installed").is_some());
        assert!(visual.debug_bounds("download-check-1").is_some());
        let generation = view
            .read_with(cx, |this, _| this.search_generation)
            .unwrap();
        let check = visual.debug_bounds("catalog-hide-installed").unwrap();
        visual.simulate_click(check.center(), Default::default());
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("download-check-0").is_some());
        assert!(
            visual.debug_bounds("download-check-1").is_none(),
            "installed row hidden"
        );
        assert!(visual.debug_bounds("download-check-2").is_some());
        view.update(cx, |this, _, _| {
            assert_eq!(this.search_generation, generation);
            this.installed_projects = ["a", "b", "c"].map(str::to_owned).into_iter().collect();
        })
        .unwrap();
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("download-all-installed").is_some());
    }

    #[gpui::test]
    fn catalog_sections_remember_their_own_filters(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        setup(cx, root.path());
        let view = cx.open_window(size(px(1100.), px(740.)), |window, cx| {
            let mut browser = ModBrowser::new_catalog(
                InstanceStore::new(noxmera_core::LauncherPaths::new(root.path())),
                GameLauncher::default(),
                NetworkRuntime::new().unwrap(),
                Provider::Modrinth,
                window,
                cx,
            );
            browser.operation = None;
            browser.api = None;
            browser.loading = false;
            browser
        });
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("catalog-environment").is_some());
        view.update(cx, |this, _, cx| {
            this.change_environment("client", cx);
            this.sort = SortOrder::Downloads;
            this.filters.categories = vec![mod_catalog::CategoryTerm {
                id: "optimization".into(),
                exclude: false,
            }];
            this.change_type(BrowseType::Modpack, cx);
            // A section never visited keeps the shared defaults.
            assert!(this.filters.categories.is_empty());
            assert_eq!(this.environment_filter(), None, "mods only");
            this.filters.hide_installed = true;
            this.sort = SortOrder::Newest;
            this.change_type(BrowseType::Mod, cx);
            assert_eq!(
                this.filters.environment,
                Some(mod_catalog::Environment::Client)
            );
            assert!(this.sort == SortOrder::Downloads);
            assert_eq!(this.filters.categories.len(), 1);
            assert!(!this.filters.hide_installed);
            this.change_type(BrowseType::Modpack, cx);
            assert!(this.sort == SortOrder::Newest);
            assert!(this.filters.hide_installed);
        })
        .unwrap();
        // CurseForge does not publish environments: the filter is not offered.
        view.update(cx, |this, _, _| this.provider = Provider::CurseForge)
            .unwrap();
        let mut visual = draw(view, cx);
        assert!(visual.debug_bounds("catalog-environment").is_none());
    }

    #[test]
    fn dates_and_counts_read_compactly() {
        let today = days_from_rfc3339("2026-11-22T10:00:00Z").unwrap();
        assert_eq!(days_from_rfc3339("1970-01-01").unwrap(), 0);
        assert_eq!(days_from_rfc3339("2000-03-01").unwrap(), 11_017);
        assert_eq!(
            relative_date("2026-11-22T00:00:00+00:00", today, false).as_deref(),
            Some("hoy")
        );
        assert_eq!(
            relative_date("2026-11-19T14:50:44.4+00:00", today, true).as_deref(),
            Some("3 d ago")
        );
        assert_eq!(
            relative_date("2026-08-01T00:00:00Z", today, false).as_deref(),
            Some("hace 3 meses")
        );
        assert_eq!(
            relative_date("2024-01-05T00:00:00Z", today, true).as_deref(),
            Some("2 y ago")
        );
        assert_eq!(relative_date("", today, true), None);
        assert_eq!(relative_date("2026-13-01", today, true), None);
        assert_eq!(compact_count(999), "999");
        assert_eq!(compact_count(12_345), "12k");
        assert_eq!(compact_count(291_136_411), "291M");
    }
}
