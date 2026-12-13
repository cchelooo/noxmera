//! Independent instance icon gallery. One click selects, double click applies.
use crate::ui::scrollbars::ScrollbarExt as _;
use crate::{
    instance_icons::{self, IconLibrary},
    theme,
    ui::button::button,
};
use gpui::{
    Context, FocusHandle, Focusable, Render, Task, UniformListScrollHandle, Window, div,
    prelude::*, px, rgb,
};
use noxmera_core::{
    InstanceStore,
    icons::{BUILTINS, IconEntry, IconStore, custom_id},
};
use std::path::PathBuf;

pub struct IconPicker {
    instances: InstanceStore,
    name: String,
    loader: Option<String>,
    selected: Option<String>,
    reveal: Option<String>,
    focus: FocusHandle,
    window: gpui::AnyWindowHandle,
    scroll: UniformListScrollHandle,
    busy: bool,
    message: Option<String>,
    task: Option<Task<()>>,
}
impl Focusable for IconPicker {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}
use crate::i18n::tr_shared as tr;
impl IconPicker {
    pub fn is_instance(&self, name: &str) -> bool {
        self.name == name
    }
    pub fn new(
        instances: InstanceStore,
        name: String,
        loader: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if cx.try_global::<IconLibrary>().is_none() {
            instance_icons::init(instances.clone(), vec![], cx);
        }
        let mut this = Self {
            instances,
            name,
            loader,
            selected: None,
            reveal: None,
            focus: cx.focus_handle(),
            window: window.window_handle(),
            scroll: UniformListScrollHandle::new(),
            busy: false,
            message: None,
            task: None,
        };
        this.refresh(window, cx);
        this
    }
    pub fn retarget(
        &mut self,
        name: String,
        loader: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            self.message = Some(
                tr(
                    cx,
                    "An icon operation is still running.",
                    "Hay una operación de iconos en curso.",
                )
                .to_string(),
            );
            window.activate_window();
            cx.notify();
            return;
        }
        self.name = name;
        self.loader = loader;
        self.selected = None;
        self.message = None;
        window.set_window_title(&self.title(cx));
        window.activate_window();
        self.refresh(window, cx);
    }
    fn title(&self, cx: &gpui::App) -> gpui::SharedString {
        format!("{}: {}", tr(cx, "Change icon", "Cambiar icono"), self.name).into()
    }
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = IconStore::new(self.instances.clone());
        self.library_job(move || Ok((store.list()?, None)), window, cx);
    }
    fn library_job(
        &mut self,
        work: impl FnOnce() -> Result<(Vec<IconEntry>, Option<String>), String> + Send + 'static,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.message = None;
        let task = cx.background_executor().spawn(async move { work() });
        // Let a started disk operation publish its result even if the window closes.
        let keep_alive = cx.entity();
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((entries, reveal)) => {
                        instance_icons::replace(entries, cx);
                        this.selected = None;
                        this.reveal = reveal;
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
            drop(keep_alive);
        }));
        cx.notify();
    }
    fn item(&self, index: usize, cx: &gpui::App) -> Option<(String, String)> {
        if index == 0 {
            return Some((
                String::new(),
                tr(cx, "Loader default", "Predeterminado del loader").to_string(),
            ));
        }
        if let Some((id, label)) = BUILTINS.get(index - 1) {
            return Some((format!("builtin:{id}"), (*label).into()));
        }
        cx.global::<IconLibrary>()
            .entries
            .get(index - BUILTINS.len() - 1)
            .map(|entry| (entry.id.clone(), entry.name.clone()))
    }
    fn pick(&mut self, id: String, apply: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.selected = Some(id);
        self.message = None;
        if apply {
            self.apply(cx);
        }
        cx.notify();
    }
    fn can_delete(&self) -> bool {
        !self.busy && self.selected.as_deref().and_then(custom_id).is_some()
    }
    /// The system confirmation, like every Delete; the image goes to the Recycle Bin.
    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_delete() {
            return;
        }
        let prompt = crate::ui::delete_prompt::confirm(window, None, 1, cx);
        cx.spawn_in(window, async move |this, cx| {
            if prompt.await == Ok(crate::ui::delete_prompt::DELETE) {
                let _ = this.update_in(cx, |this, window, cx| this.delete_now(window, cx));
            }
        })
        .detach();
    }
    fn delete_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_delete() {
            return;
        }
        let id = self.selected.clone().unwrap();
        let store = IconStore::new(self.instances.clone());
        self.library_job(
            move || {
                store.delete(&id)?;
                Ok((store.list()?, None))
            },
            window,
            cx,
        );
    }
    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(id) = self.selected.clone() else {
            return;
        };
        self.busy = true;
        let instances = self.instances.clone();
        let name = self.name.clone();
        let picker_window = self.window;
        let task = cx.background_executor().spawn(async move {
            instances
                .set_icon(&name, if id.is_empty() { None } else { Some(&id) })
                .map_err(|e| e.to_string())
        });
        let keep_alive = cx.entity();
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let close = result.is_ok();
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => {
                        this.message = Some(tr(cx, "Icon applied.", "Icono aplicado.").to_string());
                        if let Some(root) =
                            cx.try_global::<crate::launch_ui::LauncherRoot>().cloned()
                        {
                            let _ = root.0.update(cx, |launcher, cx| launcher.icons_changed(cx));
                        }
                    }
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
            if close {
                let _ = picker_window.update(cx, |_, window, _| window.remove_window());
            }
            drop(keep_alive);
        }));
        cx.notify();
    }
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let chooser = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                format!(
                    "{} ({})",
                    tr(cx, "+ Add icon", "+ Añadir icono"),
                    instance_icons::FORMATS
                )
                .into(),
            ),
        });
        self.busy = true;
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = chooser.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            this.import(path, window, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(error)) => this.message = Some(crate::i18n::message(cx, &error)),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn import(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let renderer = cx.svg_renderer().clone();
        let store = IconStore::new(self.instances.clone());
        self.library_job(
            move || {
                let png = instance_icons::normalize(&path, &renderer)?;
                let name = path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Icon");
                let entry = store.import_png(name, &png)?;
                Ok((store.list()?, Some(entry.id)))
            },
            window,
            cx,
        );
    }
}
impl Render for IconPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let columns =
            (((window.viewport_size().width - px(32.)) / px(104.)).floor() as usize).max(1);
        let count = BUILTINS.len() + 1 + cx.global::<IconLibrary>().entries.len();
        if let Some(id) = self.reveal.take()
            && let Some(index) = cx
                .global::<IconLibrary>()
                .entries
                .iter()
                .position(|entry| entry.id == id)
        {
            self.scroll.scroll_to_item(
                (index + BUILTINS.len() + 1) / columns,
                gpui::ScrollStrategy::Nearest,
            );
        }
        let body = div()
            .size_full()
            .bg(rgb(p.background))
            .text_color(rgb(p.text))
            .font_family(crate::ui::typography::body(cx))
            .text_size(crate::ui::typography::text(crate::ui::typography::BODY_SIZE))
            .flex()
            .flex_col()
            .min_h_0()
            // An image dropped from Explorer is added like "Add".
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                if !this.busy
                    && let Some(path) = paths.paths().first().cloned()
                {
                    this.import(path, window, cx);
                }
            }))
            .track_focus(&self.focus)
            .on_action(|_: &crate::CloseWindow, window, _| window.remove_window())
            .on_action(|_: &crate::FocusNext, window, cx| crate::ui::zone::focus_next(window, cx))
            .on_action(|_: &crate::FocusPrevious, window, cx| crate::ui::zone::focus_previous(window, cx))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" if !this.busy => window.remove_window(),
                    "enter" => this.apply(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .px_4()
                    .py_3()
                    .flex_shrink_0()
                    .text_size(crate::ui::typography::sm())
                    .text_color(rgb(p.muted))
                    .child(tr(
                        cx,
                        "Select an icon and press Change icon, or double-click to apply it.",
                        "Selecciona un icono y pulsa Cambiar icono, o haz doble clic para aplicarlo.",
                    )),
            )
            .child(
                gpui::uniform_list(
                    "instance-icons",
                    count.div_ceil(columns),
                    cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|row| {
                                let mut strip = div().w_full().h(px(112.)).flex().gap_2().px_4();
                                for column in 0..columns {
                                    let index = row * columns + column;
                                    let Some((id, label)) = this.item(index, cx) else {
                                        break;
                                    };
                                    let selected = this.selected.as_deref() == Some(id.as_str());
                                    let click_id = id.clone();
                                    let key_id = id.clone();
                                    let tile = div()
                                        .id(("instance-icon", index))
                                        .debug_selector(move || format!("instance-icon-{index}"))
                                        .role(gpui::Role::Button)
                                        .aria_label(label.clone())
                                        .aria_selected(selected)
                                        .tab_index(0)
                                        .w(px(96.))
                                        .h(px(104.))
                                        .p_2()
                                        .flex_shrink_0()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .gap_1()
                                        .border_1()
                                        .border_color(rgb(if selected {
                                            p.focus
                                        } else {
                                            p.border
                                        }))
                                        .bg(rgb(if selected { p.selection } else { p.panel }))
                                        .cursor_pointer()
                                        .hover(|style| style.bg(rgb(p.hover)))
                                        .on_click(cx.listener(
                                            move |this, event: &gpui::ClickEvent, _, cx| {
                                                this.pick(
                                                    click_id.clone(),
                                                    event.click_count() >= 2,
                                                    cx,
                                                )
                                            },
                                        ))
                                        .on_key_down(cx.listener(
                                            move |this, event: &gpui::KeyDownEvent, _, cx| {
                                                if matches!(
                                                    event.keystroke.key.as_str(),
                                                    "enter" | "space"
                                                ) {
                                                    this.pick(
                                                        key_id.clone(),
                                                        event.keystroke.key == "enter",
                                                        cx,
                                                    );
                                                    cx.stop_propagation();
                                                }
                                            },
                                        ))
                                        .child(instance_icons::render(
                                            if id.is_empty() { None } else { Some(&id) },
                                            this.loader.as_deref(),
                                            64.,
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .w_full()
                                                .text_center()
                                                .text_size(crate::ui::typography::xs())
                                                .truncate()
                                                .child(label),
                                        );
                                    strip = strip.child(tile);
                                }
                                strip
                            })
                            .collect()
                    }),
                )
                .with_tracked_scrollbars(&self.scroll)
                .flex_1()
                .min_h_0(),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .p_3()
                    .border_t_1()
                    .border_color(rgb(p.border))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::ui::typography::sm())
                            .truncate()
                            .text_color(rgb(p.muted))
                            .child(self.message.clone().unwrap_or_default()),
                    )
                    .child(button(
                        "delete-icon",
                        tr(cx, "Delete", "Eliminar"),
                        !self.can_delete(),
                        |this, window, cx| this.delete(window, cx),
                        cx,
                    ))
                    .child(button(
                        "add-icon",
                        tr(cx, "+ Add icon", "+ Añadir icono"),
                        self.busy,
                        |this, window, cx| this.add(window, cx),
                        cx,
                    ))
                    .child(crate::ui::button::accent_button(
                        "apply-icon",
                        tr(cx, "Change icon", "Cambiar icono"),
                        self.busy || self.selected.is_none(),
                        |this, _, cx| this.apply(cx),
                        cx,
                    ).debug_selector(|| "apply-icon".into())),
            );
        crate::platform::window_frame(self.title(cx), None, body, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use noxmera_core::{Instance, LauncherPaths};

    #[gpui::test]
    fn closing_picker_during_import_or_apply_still_publishes_the_result(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(root.path()));
        instances
            .create(&Instance::new("Fixture".into(), "1.21.4".into()))
            .unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let original = root.path().join("picture.png");
        image::RgbaImage::from_pixel(20, 30, image::Rgba([200, 20, 20, 255]))
            .save(&original)
            .unwrap();
        let handle = cx.open_window(gpui::size(px(660.), px(480.)), |window, cx| {
            IconPicker::new(instances.clone(), "Fixture".into(), None, window, cx)
        });
        cx.run_until_parked();
        handle
            .update(cx, |picker, window, cx| {
                picker.import(original, window, cx);
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        let id = cx.read(|cx| cx.global::<IconLibrary>().entries[0].id.clone());
        assert!(
            IconStore::new(instances.clone())
                .image_path(&id)
                .unwrap()
                .is_file()
        );
        let handle = cx.open_window(gpui::size(px(660.), px(480.)), |window, cx| {
            IconPicker::new(instances.clone(), "Fixture".into(), None, window, cx)
        });
        cx.run_until_parked();
        handle
            .update(cx, |picker, window, cx| {
                picker.pick(id.clone(), true, cx);
                window.remove_window();
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            instances.load("Fixture").unwrap().instance.icon.as_deref(),
            Some(id.as_str())
        );
    }

    #[gpui::test]
    fn physical_double_click_applies_and_retarget_does_not_change_other_instances(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(root.path()));
        for name in ["First", "Second"] {
            instances
                .create(&Instance::new(name.into(), "1.21.4".into()))
                .unwrap();
        }
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let handle = cx.open_window(gpui::size(px(660.), px(480.)), |window, cx| {
            IconPicker::new(instances.clone(), "First".into(), None, window, cx)
        });
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let bounds = handle
            .read_with(cx, |picker, _| {
                picker.scroll.0.borrow().base_handle.bounds()
            })
            .unwrap();
        let position = gpui::point(bounds.left() + px(168.), bounds.top() + px(52.));
        for count in [1, 2] {
            cx.update_window(handle.into(), |_, window, cx| {
                window.dispatch_event(
                    gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                        position,
                        click_count: count,
                        button: gpui::MouseButton::Left,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                        position,
                        click_count: count,
                        button: gpui::MouseButton::Left,
                        ..Default::default()
                    }),
                    cx,
                );
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
            if count == 1 {
                handle
                    .read_with(cx, |picker, _| {
                        assert_eq!(picker.selected.as_deref(), Some("builtin:minecraft"))
                    })
                    .unwrap();
                assert_ne!(
                    instances.load("First").unwrap().instance.icon.as_deref(),
                    Some("builtin:minecraft")
                );
            } else {
                assert!(handle.read_with(cx, |_, _| ()).is_err());
            }
        }
        assert_eq!(
            instances.load("First").unwrap().instance.icon.as_deref(),
            Some("builtin:minecraft")
        );
        let handle = cx.open_window(gpui::size(px(660.), px(480.)), |window, cx| {
            IconPicker::new(instances.clone(), "First".into(), None, window, cx)
        });
        cx.run_until_parked();
        handle
            .update(cx, |picker, window, cx| {
                picker.retarget("Second".into(), None, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .update(cx, |picker, _, cx| {
                assert!(picker.selected.is_none());
                picker.pick("builtin:forge".into(), true, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            instances.load("Second").unwrap().instance.icon.as_deref(),
            Some("builtin:forge")
        );
        assert_eq!(
            instances.load("First").unwrap().instance.icon.as_deref(),
            Some("builtin:minecraft")
        );
    }

    #[gpui::test]
    fn gallery_import_select_double_click_apply_delete_and_reset(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(root.path()));
        instances
            .create(&Instance::new("Fixture".into(), "1.21.4".into()))
            .unwrap();
        let before = instances.load("Fixture").unwrap().instance.icon;
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            crate::ui::input::init(cx);
        });
        let handle = cx.open_window(gpui::size(px(660.), px(480.)), |window, cx| {
            IconPicker::new(
                instances.clone(),
                "Fixture".into(),
                Some("fabric".into()),
                window,
                cx,
            )
        });
        cx.run_until_parked();
        handle
            .read_with(cx, |picker, cx| {
                assert!(!picker.can_delete());
                assert!(picker.selected.is_none());
                assert_eq!(picker.item(1, cx).unwrap().0, "builtin:minecraft");
            })
            .unwrap();
        let original = root.path().join("my picture.png");
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            20,
            30,
            image::Rgba([220, 20, 20, 255]),
        ))
        .save(&original)
        .unwrap();
        let original_bytes = std::fs::read(&original).unwrap();
        handle
            .update(cx, |picker, window, cx| {
                picker.import(original.clone(), window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let id = cx.read(|cx| cx.global::<IconLibrary>().entries[0].id.clone());
        assert_eq!(instances.load("Fixture").unwrap().instance.icon, before);
        handle
            .update(cx, |picker, _, cx| {
                assert!(!picker.can_delete()); // Import adds to the library, without selecting/applying.
                picker.pick(id.clone(), false, cx);
                assert!(picker.can_delete());
            })
            .unwrap();
        assert_eq!(instances.load("Fixture").unwrap().instance.icon, before);
        handle
            .update(cx, |picker, _, cx| picker.pick(id.clone(), true, cx))
            .unwrap();
        cx.run_until_parked();
        assert_eq!(
            instances.load("Fixture").unwrap().instance.icon.as_deref(),
            Some(id.as_str())
        );
        assert!(handle.read_with(cx, |_, _| ()).is_err());
        let handle = cx.open_window(gpui::size(px(660.), px(480.)), |window, cx| {
            IconPicker::new(
                instances.clone(),
                "Fixture".into(),
                Some("fabric".into()),
                window,
                cx,
            )
        });
        cx.run_until_parked();
        handle
            .update(cx, |picker, _, cx| picker.pick(id.clone(), false, cx))
            .unwrap();
        handle
            .update(cx, |picker, window, cx| picker.delete(window, cx))
            .unwrap();
        cx.run_until_parked();
        let delete = cx.update(|cx| crate::i18n::text(cx, "Eliminar").to_string());
        cx.simulate_prompt_answer(&delete);
        cx.run_until_parked();
        cx.read(|cx| assert!(cx.global::<IconLibrary>().entries.is_empty()));
        assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
        handle
            .update(cx, |picker, window, cx| {
                picker.pick("builtin:quilt".into(), false, cx);
                assert!(!picker.can_delete());
                picker.delete(window, cx); // Protected built-ins are never removed.
                picker.pick(String::new(), true, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert!(instances.load("Fixture").unwrap().instance.icon.is_none());
        assert!(handle.read_with(cx, |_, _| ()).is_err());
        let handle = cx.open_window(gpui::size(px(660.), px(480.)), |window, cx| {
            IconPicker::new(
                instances.clone(),
                "Fixture".into(),
                Some("fabric".into()),
                window,
                cx,
            )
        });
        cx.run_until_parked();
        for dimensions in [
            gpui::size(px(420.), px(320.)),
            gpui::size(px(660.), px(480.)),
        ] {
            cx.update_window(handle.into(), |_, window, cx| {
                window.resize(dimensions);
                window.draw(cx).clear(cx);
            })
            .unwrap();
            handle
                .read_with(cx, |picker, _| {
                    assert!(picker.scroll.0.borrow().base_handle.bounds().size.height > px(100.))
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn change_icon_button_closes_after_save_and_keeps_errors_visible(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let instances = InstanceStore::new(LauncherPaths::new(root.path()));
        instances
            .create(&Instance::new("Fixture".into(), "1.21.4".into()))
            .unwrap();
        cx.update(|cx| cx.set_global(theme::Theme::default_at(root.path())));
        let handle = cx.open_window(gpui::size(px(660.), px(480.)), |window, cx| {
            IconPicker::new(instances.clone(), "Fixture".into(), None, window, cx)
        });
        cx.run_until_parked();
        handle
            .update(cx, |picker, _, cx| {
                picker.pick("builtin:minecraft".into(), false, cx)
            })
            .unwrap();
        cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
        let apply = visual.debug_bounds("apply-icon").unwrap();
        visual.simulate_click(apply.center(), Default::default());
        cx.run_until_parked();
        assert_eq!(
            instances.load("Fixture").unwrap().instance.icon.as_deref(),
            Some("builtin:minecraft")
        );
        assert!(handle.read_with(cx, |_, _| ()).is_err());

        let handle = cx.open_window(gpui::size(px(420.), px(320.)), |window, cx| {
            IconPicker::new(instances.clone(), "Fixture".into(), None, window, cx)
        });
        cx.run_until_parked();
        handle
            .update(cx, |picker, _, cx| {
                picker.pick("builtin:missing".into(), true, cx)
            })
            .unwrap();
        cx.run_until_parked();
        handle
            .read_with(cx, |picker, _| {
                assert!(!picker.busy);
                assert!(picker.message.is_some());
            })
            .unwrap();
        assert_eq!(
            instances.load("Fixture").unwrap().instance.icon.as_deref(),
            Some("builtin:minecraft")
        );
    }
}
