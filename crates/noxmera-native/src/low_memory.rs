//! Before launching: when what is free is not enough for the instance, say it while it can
//! still be helped, by closing another game or program. The window looks again by itself,
//! so what is closed meanwhile counts.
use crate::{
    i18n::{localized_format, tr},
    theme,
    ui::{
        button::{accent_button, button, checkbox},
        scrollbars::ScrollbarExt as _,
        typography,
    },
};
use gpui::{App, Context, Render, Role, Window, div, prelude::*, px, rgb};
use noxmera_core::{
    InstanceStore,
    game::GameLauncher,
    launcher_settings::LauncherSettings,
    memory::{self, Shortage},
};
use std::time::Duration;

#[cfg(test)]
mod tests;

type Launch = Box<dyn FnOnce(&mut App)>;
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// Another instance that is open now.
#[derive(Clone, Debug, PartialEq)]
struct Game {
    name: String,
    icon: Option<String>,
    loader: Option<String>,
    used: u64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Low {
    shortage: Shortage,
    games: Vec<Game>,
}
/// What to say before launching `name`, if anything. Blocking.
pub fn check(store: &InstanceStore, game: &GameLauncher, name: &str) -> Option<Low> {
    let settings = LauncherSettings::load(store.paths().root()).ok()?;
    if !settings.warn_low_memory {
        return None;
    }
    let shortage = memory::shortage(store, name, memory::computer()?)?;
    let games = game.memory_in_use().into_iter().map(|(name, used)| {
        let instance = store.load(&name).ok().map(|document| document.instance);
        Game {
            icon: instance.as_ref().and_then(|instance| instance.icon.clone()),
            loader: instance.and_then(|instance| instance.loader),
            name,
            used,
        }
    });
    Some(Low {
        shortage,
        games: games.collect(),
    })
}

/// "3.4" or "3,4": GiB with one decimal, for people.
fn gib(cx: &App, mib: u64) -> String {
    let text = format!("{:.1}", mib as f64 / 1024.);
    if crate::i18n::is_english(cx) {
        text
    } else {
        text.replace('.', ",")
    }
}

pub struct LowMemory {
    focus: gpui::FocusHandle,
    store: InstanceStore,
    game: GameLauncher,
    name: String,
    low: Low,
    /// Enough was freed with the window open.
    enough: bool,
    hide: bool,
    launch: Option<Launch>,
    _looking: Option<gpui::Task<()>>,
}

/// Opens the warning; `launch` starts the game if the answer is to open it. Closing the
/// window starts nothing.
pub fn open(
    store: InstanceStore,
    game: GameLauncher,
    name: String,
    low: Low,
    launch: Launch,
    cx: &mut App,
) {
    // Launching again while it asks shows the same question.
    for handle in cx.windows() {
        let same = handle.downcast::<LowMemory>().is_some_and(|handle| {
            let shown = handle.update(cx, |this, window, _| {
                let same = this.name == name;
                if same {
                    window.activate_window();
                }
                same
            });
            shown.unwrap_or(false)
        });
        if same {
            return;
        }
    }
    let title = localized_format!(cx, "Little free RAM: {name}", "Poca RAM libre: {name}");
    let bounds = gpui::Bounds::centered(None, gpui::size(px(520.), px(340.)), cx);
    crate::window_state::open(
        "low-memory",
        cx,
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            window_min_size: Some(gpui::size(px(400.), px(280.))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: crate::platform::OWN_TITLEBAR,
                ..Default::default()
            }),
            app_id: Some("com.noxmera.native".into()),
            ..Default::default()
        },
        move |window, cx| {
            crate::platform::configure_window(window);
            let view = cx.new(|cx| LowMemory::new(store, game, name, low, launch, cx));
            view.read(cx).focus.clone().focus(window, cx);
            view
        },
        |result, _| {
            if let Err(error) = result {
                log::warn!("Could not open the low memory window: {error}");
            }
        },
    );
}

impl LowMemory {
    fn new(
        store: InstanceStore,
        game: GameLauncher,
        name: String,
        low: Low,
        launch: Launch,
        cx: &mut Context<Self>,
    ) -> Self {
        let looking = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_AGAIN).await;
                let Ok((store, game, name)) = this.read_with(cx, |this, _| {
                    (this.store.clone(), this.game.clone(), this.name.clone())
                }) else {
                    return;
                };
                let look = cx.background_executor();
                let found = look.spawn(async move { check(&store, &game, &name) }).await;
                if this.update(cx, |this, cx| this.show(found, cx)).is_err() {
                    return;
                }
            }
        });
        Self {
            focus: cx.focus_handle(),
            store,
            game,
            name,
            low,
            enough: false,
            hide: false,
            launch: Some(launch),
            _looking: Some(looking),
        }
    }
    fn show(&mut self, found: Option<Low>, cx: &mut Context<Self>) {
        let enough = found.is_none();
        let low = found.unwrap_or_else(|| self.low.clone());
        if (enough, &low) != (self.enough, &self.low) {
            self.enough = enough;
            self.low = low;
            cx.notify();
        }
    }
    fn answer(&mut self, start: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.hide {
            self.hide_warning(cx);
        }
        let launch = self.launch.take().filter(|_| start);
        window.remove_window();
        if let Some(launch) = launch {
            cx.defer(launch);
        }
    }
    /// "Don't show again", also when the answer is not to open it.
    fn hide_warning(&self, cx: &mut Context<Self>) {
        if let Some(prefs) = cx.try_global::<crate::settings::Preferences>() {
            let mut prefs = prefs.clone();
            prefs.0.warn_low_memory = false;
            cx.set_global(prefs);
        }
        let root = self.store.paths().root().to_owned();
        let save = cx.background_executor().spawn(async move {
            let saved = LauncherSettings::load(&root).and_then(|mut settings| {
                settings.warn_low_memory = false;
                settings.save(&root)
            });
            if let Err(error) = saved {
                log::warn!("Could not save the low memory preference: {error}");
            }
        });
        save.detach();
    }
}

impl Render for LowMemory {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let Shortage { free, needs, seen } = self.low.shortage;
        let (free, needs) = (gib(cx, free), gib(cx, needs));
        let heading = if self.enough {
            tr(
                cx,
                "There is enough free RAM now",
                "Ya hay suficiente RAM libre",
            )
        } else {
            tr(cx, "Little free RAM", "Queda poca RAM libre")
        };
        let reason = if self.enough {
            tr(
                cx,
                "You can open the instance.",
                "Ya puedes abrir la instancia.",
            )
            .to_string()
        } else if seen {
            localized_format!(
                cx,
                "This instance has used up to {needs} GB of RAM, and there are {free} GB free.",
                "Esta instancia ha llegado a usar {needs} GB de RAM y quedan {free} GB libres."
            )
        } else {
            localized_format!(
                cx,
                "An instance like this one usually needs about {needs} GB of RAM, and there are {free} GB free.",
                "Una instancia como esta suele necesitar unos {needs} GB de RAM y quedan {free} GB libres."
            )
        };
        let small = || div().text_size(typography::sm());
        let mut told = div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .child(div().text_size(typography::lg()).child(heading))
            .child(small().child(reason));
        if !self.enough {
            told = told.child(small().text_color(rgb(p.muted)).child(tr(
                cx,
                "Minecraft may take long to open, freeze or close by itself. Close what you are not using: this is updated by itself.",
                "Minecraft puede tardar mucho en abrir, trabarse o cerrarse solo. Cierra lo que no uses: esto se actualiza solo.",
            )));
            for game in &self.low.games {
                let used = gib(cx, game.used);
                let used = localized_format!(cx, "Open: uses {used} GB", "Abierta: usa {used} GB");
                let icon = crate::instance_icons::render(
                    game.icon.as_deref(),
                    game.loader.as_deref(),
                    28.,
                    cx,
                );
                let name = div().flex_1().min_w_0().truncate();
                let used = small().flex_shrink_0().text_color(rgb(p.muted)).child(used);
                told = told.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icon)
                        .child(name.child(game.name.clone()))
                        .child(used),
                );
            }
        }
        let hide = checkbox(
            "low-memory-hide",
            tr(cx, "Don't show again", "No volver a mostrar"),
            self.hide,
            false,
            |this: &mut Self, _, cx| {
                this.hide = !this.hide;
                cx.notify();
            },
            cx,
        )
        .debug_selector(|| "low-memory-hide".into());
        let cancel = button(
            "low-memory-cancel",
            crate::i18n::text(cx, "Cancelar"),
            false,
            |this: &mut Self, window, cx| this.answer(false, window, cx),
            cx,
        )
        .debug_selector(|| "low-memory-cancel".into());
        let start = accent_button(
            "low-memory-open",
            if self.enough {
                tr(cx, "Open", "Abrir")
            } else {
                tr(cx, "Open anyway", "Abrir igual")
            },
            false,
            |this: &mut Self, window, cx| this.answer(true, window, cx),
            cx,
        )
        .debug_selector(|| "low-memory-open".into());
        let footer = div()
            .mt_auto()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap_2()
            .child(div().flex_1().flex().child(hide))
            .child(cancel)
            .child(start);
        // Only the text gives way in a small window: the buttons stay in sight.
        let body = div()
            .id("low-memory")
            .debug_selector(|| "low-memory".into())
            .role(Role::Dialog)
            .track_focus(&self.focus)
            .on_action(|_: &crate::CloseWindow, window, _| window.remove_window())
            .on_key_down(crate::shortcuts::close_on_escape)
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .bg(rgb(p.background))
            .text_color(rgb(p.text))
            .font_family(typography::body(cx))
            .text_size(typography::text(typography::BODY_SIZE))
            .child(
                div().min_h_0().flex().flex_col().child(
                    div()
                        .id("low-memory-told")
                        .min_h_0()
                        .overflow_y_scroll()
                        .with_scrollbars()
                        .child(told),
                ),
            )
            .child(footer);
        crate::platform::window_frame(
            localized_format!(cx, "Little free RAM: {}", "Poca RAM libre: {}", self.name).into(),
            None,
            body,
            window,
            cx,
        )
    }
}
