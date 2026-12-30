//! Local library actions; these never apply changes to the Minecraft account.
use super::*;
use crate::ui::scrollbars::ScrollbarExt as _;
use gpui::{Deferred, Pixels, Point};

pub(super) struct SkinMenu {
    pub(super) id: String,
    pub(super) position: crate::ui::list_menu::ListMenu,
}
#[derive(Clone)]
pub(super) enum SkinDialog {
    Rename {
        id: String,
        input: Entity<TextInput>,
    },
    Delete {
        id: String,
        name: String,
    },
}
impl Skins {
    pub(super) fn open_skin_menu(
        &mut self,
        id: String,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dialog.is_some() || self.library_dialog.is_some() {
            return;
        }
        let position = crate::ui::list_menu::ListMenu::on_list(position, &self.scroll);
        self.menu = Some(SkinMenu { id, position });
        self.menu_focus.focus(window, cx);
        cx.notify();
    }
    fn open_skin_image(&mut self, id: String, cx: &mut Context<Self>) {
        self.menu = None;
        let store = self.store.clone();
        let task = cx
            .background_executor()
            .spawn(async move { store.image_path(&id) });
        cx.spawn(async move |this, cx| {
            let result = match task.await {
                Ok(path) => match this.update(cx, |_, cx| crate::platform::open_file(&path, cx)) {
                    Ok(opening) => opening.await,
                    Err(_) => return,
                },
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = result {
                    this.message = Some(e);
                }
                this.restore_focus = true;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn skin_dialog(
        &mut self,
        id: String,
        rename: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.refreshing {
            return;
        }
        let Some(row) = self.rows.iter().find(|r| r.entry.id == id) else {
            return;
        };
        let name = row.entry.name.clone();
        self.menu = None;
        self.message = None;
        if !rename {
            // The system confirmation, like every other deletion; the dialog only
            // stays open afterwards to show an error.
            let prompt = crate::ui::delete_prompt::confirm(window, Some(&name), 1, cx);
            cx.spawn_in(window, async move |this, cx| {
                if prompt.await == Ok(crate::ui::delete_prompt::DELETE) {
                    let _ = this.update(cx, |this, cx| {
                        if !this.busy && !this.refreshing {
                            this.library_dialog = Some(SkinDialog::Delete { id, name });
                            this.save_skin_dialog(cx);
                        }
                    });
                }
            })
            .detach();
            cx.notify();
            return;
        }
        self.library_dialog = Some(if rename {
            let input = cx.new(|cx| TextInput::new(crate::i18n::text(cx, "Nuevo nombre"), 320, cx));
            input.update(cx, |input, cx| input.set_value(&name, cx));
            input.read(cx).focus_handle(cx).focus(window, cx);
            SkinDialog::Rename { id, input }
        } else {
            self.dialog_focus.focus(window, cx);
            SkinDialog::Delete { id, name }
        });
        cx.notify();
    }
    fn close_skin_dialog(&mut self, cx: &mut Context<Self>) {
        self.library_dialog = None;
        self.message = None;
        self.restore_focus = true;
        cx.notify();
    }
    fn save_skin_dialog(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.refreshing {
            return;
        }
        let Some(dialog) = &self.library_dialog else {
            return;
        };
        let store = self.store.clone();
        match dialog {
            SkinDialog::Rename { id, input } => {
                let id = id.clone();
                let name = input.read(cx).value();
                let request = self.runtime.spawn(async move {
                    tokio::task::spawn_blocking(move || store.rename(&id, &name))
                        .await
                        .map_err(|_| "Could not rename skin".to_owned())?
                });
                self.request(
                    request,
                    |this, entry, cx| {
                        if let Some(row) = this.rows.iter_mut().find(|r| r.entry.id == entry.id) {
                            row.entry = entry;
                        }
                        this.close_skin_dialog(cx);
                    },
                    cx,
                );
            }
            SkinDialog::Delete { id, .. } => {
                let id = id.clone();
                let deleted = id.clone();
                let request = self.runtime.spawn(async move {
                    tokio::task::spawn_blocking(move || store.delete(&id))
                        .await
                        .map_err(|_| "Could not delete skin".to_owned())?
                });
                self.request(
                    request,
                    move |this, (), cx| {
                        this.thumbnail_task = None;
                        if let Some(index) = this.rows.iter().position(|r| r.entry.id == deleted) {
                            let row = this.rows.remove(index);
                            if let Some(image) = row.thumbnail {
                                crate::images::release(image, cx);
                            }
                        }
                        this.thumbnail_range = 0..0;
                        this.skin_anchor = None;
                        if this.selected.as_ref() == Some(&deleted) {
                            this.selection_task = None;
                            this.selected = None;
                            let next = this
                                .rows
                                .iter()
                                .find(|r| Some(&r.entry.id) == this.active.as_ref())
                                .or_else(|| this.rows.first())
                                .map(|r| r.entry.id.clone());
                            if let Some(id) = next {
                                this.select_skin(id, cx);
                            } else {
                                this.model = this.active_model;
                                this.skin = Arc::new(skin_render::fallback());
                                this.queue_render(cx);
                            }
                        }
                        this.close_skin_dialog(cx);
                    },
                    cx,
                );
            }
        }
    }
    /// The shared list menu (`ui::list_menu`) for a library skin.
    fn skin_available(&self) -> crate::ui::list_menu::Available {
        let idle = !self.busy && !self.refreshing;
        crate::ui::list_menu::Available {
            open: idle,
            open_folder: idle,
            rename: idle,
            copy: idle,
            paste: idle,
            delete: idle,
        }
    }
    fn run_skin_action(
        &mut self,
        id: String,
        action: crate::ui::list_menu::ListAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::list_menu::ListAction;
        self.menu = None;
        self.restore_focus = true;
        if !self.skin_available().allows(action) {
            cx.notify();
            return;
        }
        match action {
            ListAction::Open => self.open_skin_image(id, cx),
            ListAction::OpenFolder => self.open_folder(cx),
            ListAction::Rename => self.skin_dialog(id, true, window, cx),
            ListAction::Delete => self.skin_dialog(id, false, window, cx),
            ListAction::Copy => match self.store.image_path(&id) {
                Ok(path) => {
                    if let Err(error) = crate::file_clipboard::write_paths(vec![path], cx) {
                        self.message = Some(error);
                    }
                }
                Err(error) => self.message = Some(error),
            },
            // A PNG copied in Explorer (or here) joins the library like "Add".
            ListAction::Paste => {
                if let Some(path) = crate::file_clipboard::read_paths(cx)
                    .into_iter()
                    .find(|path| {
                        path.extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                    })
                {
                    self.import_skin_file(path, cx);
                }
            }
            ListAction::Extra(_) => {}
        }
        cx.notify();
    }
    pub(super) fn render_skin_menu(&self, cx: &mut Context<Self>) -> Option<Deferred> {
        let menu = self.menu.as_ref()?;
        let id = menu.id.clone();
        crate::ui::list_menu::render(
            menu.position.clone(),
            &self.menu_focus,
            {
                use crate::ui::list_menu::{Entry, ListAction};
                let available = self.skin_available();
                vec![
                    Entry::item("list-menu-open", ListAction::Open, "Open", available.open),
                    Entry::rename(available.rename),
                    Entry::copy(available.copy),
                    Entry::paste(available.paste),
                    Entry::delete(available.delete),
                    Entry::Separator,
                    Entry::open_folder(available.open_folder),
                ]
            },
            crate::i18n::text(cx, "Skin actions"),
            move |this: &mut Self, action, window, cx| {
                this.run_skin_action(id.clone(), action, window, cx)
            },
            |this: &mut Self, _, cx| {
                this.menu = None;
                this.restore_focus = true;
                cx.notify();
            },
            cx,
        )
    }
    pub(super) fn render_skin_dialog(&self, cx: &mut Context<Self>) -> Option<Deferred> {
        let dialog = self.library_dialog.as_ref()?;
        let p = theme::palette(cx);
        let rename = matches!(dialog, SkinDialog::Rename { .. });
        let title = crate::i18n::text(cx, if rename { "Rename skin" } else { "Delete skin" });
        let mut panel = div()
            .id("skin-library-dialog")
            .role(Role::Dialog)
            .aria_label(title.clone())
            .track_focus(&self.dialog_focus)
            .w(px(420.))
            .max_w_full()
            .max_h(gpui::relative(0.9))
            .overflow_y_scroll()
            .with_scrollbars()
            .p_5()
            .border_1()
            .border_color(rgb(p.border))
            .bg(rgb(p.panel))
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_size(crate::ui::typography::lg()).child(title));
        match dialog {
            SkinDialog::Rename { input, .. } => panel = panel.child(input.clone()),
            SkinDialog::Delete { name, .. } => panel = panel.child(crate::i18n::localized_format!(cx,
                "Delete “{name}” from the local library? This does not change your Minecraft appearance.",
                "¿Eliminar «{name}» de la biblioteca local? Tu apariencia de Minecraft se conserva.", name = name)),
        }
        panel = panel
            .children(self.message.as_ref().map(|m| {
                crate::ui::motion::notice(
                    m,
                    div()
                        .text_size(crate::ui::typography::sm())
                        .text_color(rgb(p.warning))
                        .child(crate::i18n::text(cx, m)),
                    cx,
                )
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(button(
                        "skin-library-cancel",
                        crate::i18n::text(cx, "Cancelar"),
                        self.busy,
                        |this, _, cx| this.close_skin_dialog(cx),
                        cx,
                    ))
                    .child(button(
                        "skin-library-submit",
                        crate::i18n::text(
                            cx,
                            if self.busy {
                                "Loading…"
                            } else if rename {
                                "Renombrar"
                            } else {
                                "Eliminar"
                            },
                        ),
                        self.busy,
                        |this, _, cx| this.save_skin_dialog(cx),
                        cx,
                    )),
            );
        Some(
            crate::ui::closing::deferred(
                div()
                    .id("skin-library-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .child(crate::ui::panels::modal_dim(cx))
                    .p_4()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape" && !this.busy {
                            this.close_skin_dialog(cx);
                            cx.stop_propagation();
                        } else if event.keystroke.key == "enter" && !this.busy {
                            this.save_skin_dialog(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(crate::ui::motion::dialog(panel, cx)),
            )
            .priority(3),
        )
    }
}
