//! Before launching: when an instance has less memory than its modpack recommends, ask
//! once whether to raise it. The recommendation is the pack author's (CurseForge
//! `recommendedRam`) or, without one, what packs of that many mods usually ask for,
//! never more than this computer can give with room for the system. The answer is
//! saved on the instance, not in the general Java settings.
use crate::{i18n::tr, theme, ui::button::button};
use gpui::{App, Context, Render, Role, Window, div, prelude::*, px, rgb};
use noxmera_core::{InstanceStore, memory};

type Launch = Box<dyn FnOnce(&mut App)>;

#[derive(Clone, Debug, PartialEq)]
struct Advice {
    pub name: String,
    /// The maximum memory the instance uses now (its own or the general one).
    pub assigned: u32,
    pub recommended: u32,
    /// A value between both, a bit below the recommendation.
    pub middle: Option<u32>,
    /// The pack's author gave the recommendation; otherwise it comes from `mods`.
    pub declared: bool,
    pub mods: usize,
    /// The recommendation was lowered to fit this computer (its RAM in MiB).
    pub capped_to: Option<u64>,
}

/// Everything about memory that is asked before `name` starts: once, whether it should have
/// more; and every time, whether what is free is enough. `launch` starts the game and is
/// told whether the first one changed the instance.
pub fn before_launch(
    store: InstanceStore,
    game: noxmera_core::game::GameLauncher,
    name: String,
    launch: impl FnOnce(bool, &mut App) + 'static,
    cx: &mut App,
) {
    let read = (store.clone(), name.clone());
    let work = cx
        .background_executor()
        .spawn(async move { advice(&read.0, &read.1) });
    cx.spawn(async move |cx| {
        let advice = work.await;
        cx.update(|cx| {
            let Some(advice) = advice else {
                free_then_launch(store, game, name, move |cx| launch(false, cx), cx);
                return;
            };
            let next = store.clone();
            let launch = move |cx: &mut App| {
                free_then_launch(next, game, name, move |cx| launch(true, cx), cx);
            };
            open(store, advice, Box::new(launch), cx);
        });
    })
    .detach();
}
/// The part about free memory: it counts the maximum that was just chosen.
fn free_then_launch(
    store: InstanceStore,
    game: noxmera_core::game::GameLauncher,
    name: String,
    launch: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    let read = (store.clone(), game.clone(), name.clone());
    let work = cx
        .background_executor()
        .spawn(async move { crate::low_memory::check(&read.0, &read.1, &read.2) });
    cx.spawn(async move |cx| {
        let low = work.await;
        cx.update(|cx| match low {
            None => launch(cx),
            Some(low) => crate::low_memory::open(store, game, name, low, Box::new(launch), cx),
        });
    })
    .detach();
}

/// What to ask before launching `name`, if anything. Blocking (reads the instance).
fn advice(store: &InstanceStore, name: &str) -> Option<Advice> {
    advice_for(store, name, crate::ui::memory_slider::system_mib())
}

fn advice_for(store: &InstanceStore, name: &str, total: Option<u64>) -> Option<Advice> {
    let instance = store.load(name).ok()?.instance;
    let assigned = memory::assigned(store, name)?;
    let mods = memory::mod_count(store, name);
    let declared = instance
        .extra
        .get(memory::RECOMMENDED_KEY)
        .and_then(serde_json::Value::as_u64)
        .and_then(|ram| u32::try_from(ram).ok());
    let wanted = declared.or_else(|| memory::recommended_for_mods(mods))?;
    let wanted = wanted.div_ceil(memory::STEP) * memory::STEP;
    let cap = total.map(memory::recommendation_cap);
    let recommended = cap.map_or(wanted, |cap| wanted.min(cap));
    if assigned >= recommended {
        return None;
    }
    let answered = instance
        .extra
        .get(memory::ADVICE_KEY)
        .and_then(serde_json::Value::as_u64);
    if answered == Some(u64::from(recommended)) {
        return None;
    }
    let middle = (u64::from(assigned) + u64::from(recommended)) / 2;
    let middle = ((middle + 512) / 1024 * 1024) as u32;
    Some(Advice {
        name: name.to_owned(),
        assigned,
        recommended,
        middle: (middle > assigned && middle < recommended).then_some(middle),
        declared: declared.is_some(),
        mods,
        capped_to: (recommended < wanted).then_some(total).flatten(),
    })
}

/// "7", "5.5" or "5,5": memory in GiB for people.
fn gib(cx: &App, mib: u64) -> String {
    let text = if mib.is_multiple_of(1024) {
        (mib / 1024).to_string()
    } else {
        format!("{:.1}", mib as f64 / 1024.)
    };
    if crate::i18n::is_english(cx) {
        text
    } else {
        text.replace('.', ",")
    }
}

struct MemoryAdvice {
    focus: gpui::FocusHandle,
    store: InstanceStore,
    advice: Advice,
    launch: Option<Launch>,
    handle: Option<gpui::AnyWindowHandle>,
    busy: bool,
    message: Option<String>,
}

/// Open the question for `advice`; `launch` starts the game after an answer. Closing
/// the window starts nothing and asks again next time.
fn open(store: InstanceStore, advice: Advice, launch: Launch, cx: &mut App) {
    let title: gpui::SharedString = format!(
        "{}: {}",
        tr(cx, "Recommended memory", "Memoria recomendada"),
        advice.name
    )
    .into();
    let bounds = gpui::Bounds::centered(None, gpui::size(px(520.), px(320.)), cx);
    crate::window_state::open(
        "memory-advice",
        cx,
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            window_min_size: Some(gpui::size(px(400.), px(280.))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(title),
                appears_transparent: crate::platform::OWN_TITLEBAR,
                ..Default::default()
            }),
            app_id: Some("com.noxmera.native".into()),
            ..Default::default()
        },
        move |window, cx| {
            crate::platform::configure_window(window);
            let handle = Some(window.window_handle());
            let view = cx.new(|cx| MemoryAdvice {
                focus: cx.focus_handle(),
                store,
                advice,
                launch: Some(launch),
                handle,
                busy: false,
                message: None,
            });
            let focus = view.read(cx).focus.clone();
            focus.focus(window, cx);
            view
        },
        |result, _| {
            if let Err(error) = result {
                log::warn!("Could not open the memory window: {error}");
            }
        },
    );
}

impl MemoryAdvice {
    /// Save the answer (`None` keeps the memory), close and start the game.
    fn answer(&mut self, maximum: Option<u32>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let store = self.store.clone();
        let name = self.advice.name.clone();
        let recommended = self.advice.recommended;
        let work = cx.background_executor().spawn(async move {
            store
                .answer_memory_advice(&name, maximum, recommended)
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => this.finish(cx),
                    Err(error) => {
                        this.message = Some(crate::i18n::message(cx, &error));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }
    fn finish(&mut self, cx: &mut Context<Self>) {
        let launch = self.launch.take();
        let handle = self.handle;
        cx.defer(move |cx| {
            if let Some(handle) = handle {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            if let Some(launch) = launch {
                launch(cx);
            }
        });
    }
}

impl Render for MemoryAdvice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let advice = self.advice.clone();
        let recommended = gib(cx, advice.recommended.into());
        let assigned = gib(cx, advice.assigned.into());
        let reason = if advice.declared {
            crate::i18n::localized_format!(
                cx,
                "The modpack recommends {recommended} GB of memory, and this instance has {assigned} GB.",
                "El modpack recomienda {recommended} GB de memoria y esta instancia tiene {assigned} GB."
            )
        } else {
            crate::i18n::localized_format!(
                cx,
                "This instance has {mods} mods. Modpacks that size usually need {recommended} GB of memory, and it has {assigned} GB.",
                "Esta instancia tiene {mods} mods. Los modpacks de ese tamaño suelen necesitar {recommended} GB de memoria y tiene {assigned} GB.",
                mods = advice.mods
            )
        };
        let mut body = div()
            .id("memory-advice")
            .debug_selector(|| "memory-advice".into())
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
            .font_family(crate::ui::typography::body(cx))
            .text_size(crate::ui::typography::text(
                crate::ui::typography::BODY_SIZE,
            ))
            .child(div().text_size(crate::ui::typography::lg()).child(tr(
                cx,
                "More memory recommended",
                "Se recomienda más memoria",
            )))
            .child(div().text_size(crate::ui::typography::sm()).child(reason));
        if let Some(total) = advice.capped_to {
            body = body.child(div().text_size(crate::ui::typography::sm()).text_color(rgb(p.muted)).child(
                crate::i18n::localized_format!(
                    cx,
                    "Your computer has {total} GB, so Noxmera recommends at most {recommended} GB to leave room for the system.",
                    "Tu equipo tiene {total} GB, así que Noxmera recomienda como máximo {recommended} GB para dejar espacio al sistema.",
                    total = gib(cx, total)
                ),
            ));
        }
        body = body.child(div().text_size(crate::ui::typography::sm()).text_color(rgb(p.muted)).child(tr(
            cx,
            "Your choice is saved for this instance only; you can change it in Edit → Settings → Java.",
            "Lo que elijas se guarda solo en esta instancia; puedes cambiarlo en Editar → Ajustes → Java.",
        )));
        if let Some(message) = &self.message {
            body = body.child(
                div()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.danger))
                    .child(message.clone()),
            );
        }
        let full = advice.recommended;
        let mut actions = div()
            .mt_auto()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(
                button(
                    "memory-keep",
                    tr(cx, "Don't change", "No cambiar"),
                    self.busy,
                    |this, _, cx| this.answer(None, cx),
                    cx,
                )
                .debug_selector(|| "memory-keep".into()),
            );
        if let Some(middle) = advice.middle {
            actions = actions.child(
                button(
                    "memory-middle",
                    crate::i18n::localized_format!(
                        cx,
                        "Use {value} GB",
                        "Usar {value} GB",
                        value = gib(cx, middle.into())
                    ),
                    self.busy,
                    move |this, _, cx| this.answer(Some(middle), cx),
                    cx,
                )
                .debug_selector(|| "memory-middle".into()),
            );
        }
        actions = actions.child(
            crate::ui::button::accent_button(
                "memory-recommended",
                crate::i18n::localized_format!(
                    cx,
                    "Use {recommended} GB (recommended)",
                    "Usar {recommended} GB (recomendado)"
                ),
                self.busy,
                move |this, _, cx| this.answer(Some(full), cx),
                cx,
            )
            .debug_selector(|| "memory-recommended".into()),
        );
        crate::platform::window_frame(
            tr(cx, "Recommended memory", "Memoria recomendada").into(),
            None,
            body.child(actions),
            window,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noxmera_core::{Instance, LauncherPaths};

    fn instance(root: &std::path::Path, mods: usize, declared: Option<u32>) -> InstanceStore {
        let store = InstanceStore::new(LauncherPaths::new(root));
        let mut instance = Instance::new("Pack".into(), "1.21.1".into());
        instance.loader = Some("fabric".into());
        if let Some(ram) = declared {
            instance
                .extra
                .insert(memory::RECOMMENDED_KEY.into(), ram.into());
        }
        store.create(&instance).unwrap();
        let folder = store.directory("Pack").unwrap().join("mods");
        std::fs::create_dir_all(&folder).unwrap();
        for index in 0..mods {
            std::fs::write(folder.join(format!("mod-{index}.jar")), b"").unwrap();
        }
        std::fs::write(folder.join("off.jar.disabled"), b"").unwrap();
        store
    }
    fn general(root: &std::path::Path, maximum: u32) {
        let mut settings = noxmera_core::launcher_settings::LauncherSettings::default();
        settings.java.maximum_memory = maximum;
        settings.save(root).unwrap();
    }

    #[test]
    fn asks_only_when_memory_is_below_the_recommendation() {
        let root = tempfile::tempdir().unwrap();
        // 8 GB computer: default 4 GiB, a pack asking 6 GiB.
        let store = instance(root.path(), 10, Some(6144));
        general(root.path(), 4096);
        let advice = advice_for(&store, "Pack", Some(7_990)).unwrap();
        assert_eq!(
            advice.recommended, 5632,
            "capped to leave 2 GiB for Windows"
        );
        assert_eq!(advice.capped_to, Some(7_990));
        assert_eq!(advice.middle, Some(5120));
        assert!(advice.declared);
        // 16 GB computer, 7 GiB assigned, a 7 GiB pack: nothing to ask.
        let root = tempfile::tempdir().unwrap();
        let store = instance(root.path(), 10, Some(7168));
        general(root.path(), 7168);
        assert_eq!(advice_for(&store, "Pack", Some(16_070)), None);
        // 4 GiB moved by hand, 250 mods: 8 GiB recommended, 6 in between.
        let root = tempfile::tempdir().unwrap();
        let store = instance(root.path(), 250, None);
        general(root.path(), 4096);
        let advice = advice_for(&store, "Pack", Some(16_070)).unwrap();
        assert_eq!(advice.recommended, 8192);
        assert_eq!(advice.middle, Some(6144));
        assert_eq!(advice.mods, 250, "disabled JARs do not count");
        assert!(!advice.declared);
        // Answered once: not asked again for the same recommendation.
        store
            .answer_memory_advice("Pack", Some(6144), 8192)
            .unwrap();
        assert_eq!(advice_for(&store, "Pack", Some(16_070)), None);
        let saved = store.load("Pack").unwrap().instance;
        assert_eq!(saved.max_memory, Some(6144), "saved on the instance");
        // Small instances are left alone.
        let root = tempfile::tempdir().unwrap();
        let store = instance(root.path(), 12, None);
        general(root.path(), 2048);
        assert_eq!(advice_for(&store, "Pack", Some(16_070)), None);
    }
    #[gpui::test]
    fn the_recommended_button_saves_on_the_instance_and_launches(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let store = instance(root.path(), 250, None);
        general(root.path(), 4096);
        let advice = advice_for(&store, "Pack", Some(16_070)).unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let launched = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = launched.clone();
        let window = cx.open_window(gpui::size(px(520.), px(320.)), move |_, cx| MemoryAdvice {
            focus: cx.focus_handle(),
            store: store.clone(),
            advice,
            launch: Some(Box::new(move |_| flag.set(true))),
            handle: None,
            busy: false,
            message: None,
        });
        let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        for key in ["memory-keep", "memory-middle", "memory-recommended"] {
            let bounds = visual.debug_bounds(key).unwrap();
            assert!(bounds.right() <= px(520.), "{key}: {bounds:?}");
        }
        let full = visual.debug_bounds("memory-recommended").unwrap();
        visual.simulate_click(full.center(), Default::default());
        cx.run_until_parked();
        assert!(launched.get());
        let store = InstanceStore::new(LauncherPaths::new(root.path()));
        assert_eq!(store.load("Pack").unwrap().instance.max_memory, Some(8192));
        let general = noxmera_core::launcher_settings::LauncherSettings::load(root.path()).unwrap();
        assert_eq!(
            general.java.maximum_memory, 4096,
            "the general setting stays"
        );
    }
}
