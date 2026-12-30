//! Ctrl+K quick search: one input that jumps to a page, a settings section, an
//! instance or a catalog search. It only redirects; it never lists catalog
//! results itself (the catalog tab does that with its own filters).
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{theme, ui::input::TextInput};
use gpui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, SharedString,
    Subscription, UniformListScrollHandle, Window, div, prelude::*, px, rgb, uniform_list,
};
use noxmera_core::mod_catalog::{BrowseType, Provider};

const ROW_HEIGHT: f32 = 44.;
const VISIBLE_ROWS: usize = 8;
/// Instances shown before the catalog suggestions.
const MAX_INSTANCES: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Instances,
    Skins,
    Global,
    Import,
    Sync,
    Settings(crate::settings::Page),
    Instance(String),
    Catalog {
        provider: Provider,
        kind: BrowseType,
        query: String,
    },
}
pub enum SpotlightEvent {
    Go(Target),
    Dismiss,
}

/// What the launcher passes in for each instance (its icon is shown in the row).
#[derive(Clone)]
pub struct InstanceChoice {
    pub name: String,
    pub icon: Option<String>,
    pub loader: Option<String>,
}

struct Entry {
    title: SharedString,
    detail: SharedString,
    target: Target,
    /// Instance art reference and loader, for instance rows.
    icon: Option<(Option<String>, Option<String>)>,
}

/// Pages and settings sections: English title, Spanish title, extra search words.
fn places() -> Vec<(&'static str, &'static str, &'static str, Target)> {
    use crate::settings::Page;
    vec![
        (
            "Instances",
            "Instancias",
            "library home biblioteca inicio",
            Target::Instances,
        ),
        ("Skins", "Skins", "skin cape capa appearance", Target::Skins),
        (
            "Global instances",
            "Instancias globales",
            "global share compartir friends amigos",
            Target::Global,
        ),
        (
            "Import",
            "Importar",
            "prism curseforge multimc zip",
            Target::Import,
        ),
        (
            "Sync",
            "Sync",
            "sodium xaero litematica jei rei emi options keybinds teclas",
            Target::Sync,
        ),
        (
            "General settings",
            "Ajustes generales",
            "settings ajustes language idioma updater actualizador shortcuts atajos teclado keyboard warnings avisos",
            Target::Settings(Page::General),
        ),
        (
            "Advanced settings",
            "Ajustes avanzados",
            "settings ajustes folders carpetas storage almacenamiento cache caché console consola logs diagnostic diagnóstico global connection conexión",
            Target::Settings(Page::Advanced),
        ),
        (
            "Appearance",
            "Apariencia",
            "settings ajustes theme tema icons iconos logo cat pack font fuente",
            Target::Settings(Page::Appearance),
        ),
        (
            "Minecraft settings",
            "Ajustes de Minecraft",
            "settings ajustes window ventana resolution resolución",
            Target::Settings(Page::Minecraft),
        ),
        (
            "Java",
            "Java",
            "settings ajustes memory memoria ram jvm installations instalaciones",
            Target::Settings(Page::Java),
        ),
        (
            "Import folders",
            "Carpetas de importación",
            "settings ajustes prism curseforge multimc folders carpetas",
            Target::Settings(Page::Imports),
        ),
        (
            "Accounts",
            "Cuentas",
            "settings ajustes microsoft login session sesión",
            Target::Settings(Page::Accounts),
        ),
    ]
}

fn kind_label(kind: BrowseType, english: bool) -> &'static str {
    match (kind, english) {
        (BrowseType::Mod, _) => "Mods",
        (BrowseType::Modpack, _) => "Modpacks",
        (BrowseType::ResourcePack, true) => "Resource packs",
        (BrowseType::ResourcePack, false) => "Packs de recursos",
        (BrowseType::DataPack, true) => "Data packs",
        (BrowseType::DataPack, false) => "Packs de datos",
    }
}

/// Words that pick the catalog type; longer phrases first so "texture pack" wins
/// over "texture" and "modpack" over "mod".
const KIND_WORDS: [(&str, BrowseType); 27] = [
    ("packs de recursos", BrowseType::ResourcePack),
    ("pack de recursos", BrowseType::ResourcePack),
    ("packs de texturas", BrowseType::ResourcePack),
    ("pack de texturas", BrowseType::ResourcePack),
    ("packs de datos", BrowseType::DataPack),
    ("pack de datos", BrowseType::DataPack),
    ("resource packs", BrowseType::ResourcePack),
    ("resource pack", BrowseType::ResourcePack),
    ("texture packs", BrowseType::ResourcePack),
    ("texture pack", BrowseType::ResourcePack),
    ("data packs", BrowseType::DataPack),
    ("data pack", BrowseType::DataPack),
    ("resourcepacks", BrowseType::ResourcePack),
    ("resourcepack", BrowseType::ResourcePack),
    ("texturepacks", BrowseType::ResourcePack),
    ("texturepack", BrowseType::ResourcePack),
    ("datapacks", BrowseType::DataPack),
    ("datapack", BrowseType::DataPack),
    ("textures", BrowseType::ResourcePack),
    ("texture", BrowseType::ResourcePack),
    ("texturas", BrowseType::ResourcePack),
    ("resources", BrowseType::ResourcePack),
    ("resource", BrowseType::ResourcePack),
    ("modpacks", BrowseType::Modpack),
    ("modpack", BrowseType::Modpack),
    ("mods", BrowseType::Mod),
    ("mod", BrowseType::Mod),
];

/// The catalog type named in the query, and the query without those words:
/// "sodium mod" and "mod sodium" are (Mod, "sodium"), "bare bones texture pack"
/// is (ResourcePack, "bare bones").
fn split_kind(query: &str) -> (Option<BrowseType>, String) {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    for (phrase, kind) in KIND_WORDS {
        let phrase: Vec<&str> = phrase.split(' ').collect();
        if let Some(at) = words
            .windows(phrase.len())
            .position(|window| window.iter().zip(&phrase).all(|(a, b)| a == b))
        {
            let rest: Vec<&str> = words[..at]
                .iter()
                .chain(&words[at + phrase.len()..])
                .map(String::as_str)
                .collect();
            return (Some(kind), rest.join(" "));
        }
    }
    (None, words.join(" "))
}

/// Every word of the query must appear in the title or keywords.
fn matches(query: &str, haystack: &str) -> bool {
    let haystack = haystack.to_lowercase();
    query.split_whitespace().all(|word| haystack.contains(word))
}

fn entries(query: &str, instances: &[InstanceChoice], english: bool) -> Vec<Entry> {
    let query = query.trim().to_lowercase();
    let page = if english { "Page" } else { "Página" };
    let mut result: Vec<Entry> = places()
        .into_iter()
        .filter(|(en, es, words, _)| {
            query.is_empty() || matches(&query, &format!("{en} {es} {words}"))
        })
        .map(|(en, es, _, target)| Entry {
            title: if english { en } else { es }.into(),
            detail: page.into(),
            target,
            icon: None,
        })
        .collect();
    let instance = if english { "Instance" } else { "Instancia" };
    result.extend(
        instances
            .iter()
            .filter(|choice| !query.is_empty() && matches(&query, &choice.name))
            .take(MAX_INSTANCES)
            .map(|choice| Entry {
                title: choice.name.clone().into(),
                detail: instance.into(),
                target: Target::Instance(choice.name.clone()),
                icon: Some((choice.icon.clone(), choice.loader.clone())),
            }),
    );
    if !query.is_empty() {
        // One type: the one named in the query, or mods by default.
        let (kind, text) = split_kind(&query);
        let kind = kind.unwrap_or(BrowseType::Mod);
        let label = kind_label(kind, english);
        for provider in [Provider::Modrinth, Provider::CurseForge] {
            let title = match (text.is_empty(), english) {
                (true, true) => format!("Open {label} in {}", provider.label()),
                (true, false) => format!("Abrir {} en {}", label.to_lowercase(), provider.label()),
                (false, true) => format!("Search “{text}” in {}", provider.label()),
                (false, false) => format!("Buscar «{text}» en {}", provider.label()),
            };
            result.push(Entry {
                title: title.into(),
                detail: label.into(),
                target: Target::Catalog {
                    provider,
                    kind,
                    query: text.clone(),
                },
                icon: None,
            });
        }
    }
    result
}

pub struct Spotlight {
    input: Entity<TextInput>,
    instances: Vec<InstanceChoice>,
    entries: Vec<Entry>,
    active: usize,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    _observer: Subscription,
}
impl EventEmitter<SpotlightEvent> for Spotlight {}
impl Focusable for Spotlight {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Spotlight {
    pub fn new(
        instances: Vec<InstanceChoice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = crate::i18n::text(cx, "Search pages, settings, instances or mods…");
        let input = cx.new(|cx| TextInput::new(placeholder, 256, cx));
        input.read(cx).focus_handle(cx).focus(window, cx);
        let observer = cx.observe(&input, |this, _, cx| this.refresh(cx));
        let mut this = Self {
            input,
            instances,
            entries: Vec::new(),
            active: 0,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            _observer: observer,
        };
        this.refresh(cx);
        this
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value();
        let entries = entries(&query, &self.instances, crate::i18n::is_english(cx));
        // Inputs also notify on cursor moves: keep the highlighted row then.
        let same = entries.len() == self.entries.len()
            && entries
                .iter()
                .zip(&self.entries)
                .all(|(a, b)| a.target == b.target);
        if !same {
            self.entries = entries;
            self.active = 0;
            self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
        }
        cx.notify();
    }
    #[cfg(test)]
    pub fn input_value(&self, cx: &gpui::App) -> String {
        self.input.read(cx).value()
    }
    #[cfg(test)]
    pub fn first_target(&self) -> Option<Target> {
        self.entries.first().map(|entry| entry.target.clone())
    }
    fn go(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries.get(index) {
            cx.emit(SpotlightEvent::Go(entry.target.clone()));
        }
    }
    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        if self.entries.is_empty() {
            return;
        }
        self.active = if down {
            (self.active + 1).min(self.entries.len() - 1)
        } else {
            self.active.saturating_sub(1)
        };
        self.scroll
            .scroll_to_item(self.active, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }
}
impl Render for Spotlight {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let rows = self.entries.len().min(VISIBLE_ROWS);
        let query = self.input.read(cx).value();
        let type_hint = !query.trim().is_empty() && split_kind(&query).0.is_none();
        let list = if self.entries.is_empty() {
            div()
                .p_3()
                .text_color(rgb(p.muted))
                .child(crate::i18n::text(cx, "Sin resultados"))
        } else {
            div().h(px(rows as f32 * ROW_HEIGHT)).child(
                uniform_list(
                    "spotlight-results",
                    self.entries.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        let p = theme::palette(cx);
                        range
                            .map(|index| {
                                let entry = &this.entries[index];
                                div().h(px(ROW_HEIGHT)).w_full().child(
                                    crate::ui::button::control(
                                        ("spotlight-entry", index),
                                        format!("{} | {}", entry.title, entry.detail),
                                        false,
                                        move |this: &mut Self, _, cx| this.go(index, cx),
                                        cx,
                                    )
                                    .w_full()
                                    .h_full()
                                    .px_3()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .border_0()
                                    .map(|row| {
                                        let key = format!("{} {}", entry.title, entry.detail);
                                        crate::ui::motion::row(
                                            row,
                                            &key,
                                            index == this.active,
                                            p.panel,
                                            cx,
                                        )
                                    })
                                    .children(entry.icon.as_ref().map(|(icon, loader)| {
                                        crate::instance_icons::render(
                                            icon.as_deref(),
                                            loader.as_deref(),
                                            24.,
                                            cx,
                                        )
                                        .flex_shrink_0()
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(entry.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(crate::ui::typography::xs())
                                            .text_color(rgb(p.muted))
                                            .child(entry.detail.clone()),
                                    ),
                                )
                            })
                            .collect()
                    }),
                )
                .h_full()
                .with_tracked_scrollbars(&self.scroll),
            )
        };
        div()
            .id("spotlight")
            .debug_selector(|| "spotlight".into())
            .track_focus(&self.focus)
            .w(px(560.))
            .max_w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.border))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => cx.emit(SpotlightEvent::Dismiss),
                    "down" => this.step(true, cx),
                    "up" => this.step(false, cx),
                    "enter" => this.go(this.active, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(self.input.clone())
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::text(
                        cx,
                        "↑ ↓ to choose | Enter to open | Esc to close",
                    ))
                    .when(type_hint, |footer| {
                        footer.child(crate::i18n::text(
                            cx,
                            "Add mod, modpack, resource pack or data pack to pick the type.",
                        ))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(entries: &[Entry]) -> Vec<(Provider, BrowseType, String)> {
        entries
            .iter()
            .filter_map(|e| match &e.target {
                Target::Catalog {
                    provider,
                    kind,
                    query,
                } => Some((*provider, *kind, query.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn entries_match_both_languages_instances_and_offer_catalog_searches() {
        let instances: Vec<_> = ["Cobbleverse", "Survival 1.21"]
            .map(|name| InstanceChoice {
                name: name.into(),
                icon: Some("builtin:grass".into()),
                loader: Some("fabric".into()),
            })
            .into();
        let empty = entries("", &instances, true);
        assert!(
            empty
                .iter()
                .all(|e| !matches!(e.target, Target::Instance(_) | Target::Catalog { .. }))
        );
        assert_eq!(empty[0].target, Target::Instances);
        // Spanish words find the page in English too, and the reverse.
        for query in ["memoria", "ram", "Java"] {
            assert!(
                entries(query, &instances, true)
                    .iter()
                    .any(|e| e.target == Target::Settings(crate::settings::Page::Java)),
                "{query}"
            );
        }
        let found = entries("cobble", &instances, false);
        assert_eq!(found[0].target, Target::Instance("Cobbleverse".into()));
        assert_eq!(found[0].detail.as_ref(), "Instancia");
        assert_eq!(
            found[0].icon,
            Some((Some("builtin:grass".into()), Some("fabric".into())))
        );
        // Without a type word only mods are offered, once per provider.
        assert_eq!(
            catalog(&found),
            [
                (Provider::Modrinth, BrowseType::Mod, "cobble".into()),
                (Provider::CurseForge, BrowseType::Mod, "cobble".into())
            ]
        );
        assert_eq!(
            found.last().unwrap().title.as_ref(),
            "Buscar «cobble» en CurseForge"
        );
        // Every word must match.
        assert!(
            entries("survival 1.21", &instances, true)
                .iter()
                .any(|e| e.target == Target::Instance("Survival 1.21".into()))
        );
        assert!(
            !entries("survival cobble", &instances, true)
                .iter()
                .any(|e| matches!(e.target, Target::Instance(_)))
        );
    }

    #[test]
    fn a_type_word_anywhere_picks_the_catalog_type_and_is_left_out_of_the_search() {
        for (query, kind, text) in [
            ("sodium mod", BrowseType::Mod, "sodium"),
            ("mod sodium", BrowseType::Mod, "sodium"),
            ("Sodium Mods", BrowseType::Mod, "sodium"),
            ("modpack sodium", BrowseType::Modpack, "sodium"),
            (
                "bare bones texture pack",
                BrowseType::ResourcePack,
                "bare bones",
            ),
            (
                "resource pack bare bones",
                BrowseType::ResourcePack,
                "bare bones",
            ),
            ("bare bones texture", BrowseType::ResourcePack, "bare bones"),
            (
                "faithful resourcepack",
                BrowseType::ResourcePack,
                "faithful",
            ),
            (
                "pack de texturas faithful",
                BrowseType::ResourcePack,
                "faithful",
            ),
            ("terralith data pack", BrowseType::DataPack, "terralith"),
            ("mods", BrowseType::Mod, ""),
        ] {
            assert_eq!(split_kind(query), (Some(kind), text.into()), "{query}");
            let found = catalog(&entries(query, &[], true));
            assert_eq!(found.len(), 2, "{query}");
            assert!(found.iter().all(|(_, k, q)| *k == kind && q == text));
        }
        // Words that only contain a type word do not count ("modern", "mode").
        assert_eq!(split_kind("modern ui").0, None);
        let open = entries("modpacks", &[], true);
        assert_eq!(
            open.iter().rev().nth(1).unwrap().title.as_ref(),
            "Open Modpacks in Modrinth"
        );
        let abrir = entries("packs de recursos", &[], false);
        assert_eq!(
            abrir.last().unwrap().title.as_ref(),
            "Abrir packs de recursos en CurseForge"
        );
    }
}
