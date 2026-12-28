//! Local visibility and authenticated administrator actions for catalog cards.
use super::*;
use gpui::{Anchor, Deferred, Pixels, Point, anchored, deferred};
pub(super) struct Menu {
    target: Summary,
    position: Point<Pixels>,
}
impl GlobalPanel {
    pub(super) fn filter_catalog(&mut self, cx: &mut Context<Self>) {
        let selected = self
            .selected
            .and_then(|i| self.data.rows.get(i))
            .map(|r| r.instance_id.clone());
        self.clear_icons(cx);
        self.menu = None;
        self.data.rows = self
            .data
            .all_rows
            .iter()
            .filter(|r| self.show_hidden || !self.data.hidden.contains(&r.instance_id))
            .cloned()
            .collect();
        self.selected =
            selected.and_then(|id| self.data.rows.iter().position(|r| r.instance_id == id));
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
    }
    fn is_administrator(&self, cx: &gpui::App) -> bool {
        self.data
            .identity
            .as_ref()
            .zip(self.data.status.as_ref())
            .is_some_and(|(actor, status)| {
                actor.uuid == status.publisher_uuid
                    && self
                        .accounts
                        .read(cx)
                        .uuid()
                        .and_then(|id| global::uuid(id).ok())
                        .as_deref()
                        == Some(actor.uuid.as_str())
            })
    }
    pub(super) fn open_catalog_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.confirm.is_some() || self.name.is_some() {
            return;
        }
        let Some(target) = self.data.rows.get(index).cloned() else {
            return;
        };
        self.selected = Some(index);
        self.restore_focus = false;
        self.menu = Some(Menu { target, position });
        self.menu_focus.focus(window, cx);
        cx.notify();
    }
    fn close_catalog_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.restore_focus = true;
        cx.notify();
    }
    fn set_hidden(&mut self, id: String, hidden: bool, cx: &mut Context<Self>) {
        if self.busy || self.confirm.is_some() {
            return;
        }
        let Some(viewer) = self.data.identity.as_ref().map(|actor| actor.uuid.clone()) else {
            return;
        };
        let store = self.store.clone();
        let endpoint = self.data.endpoint.clone();
        let saved_viewer = viewer.clone();
        self.close_catalog_menu(cx);
        self.busy = true;
        self.task = Some(self.run(
            async move {
                tokio::task::spawn_blocking(move || {
                    global::set_instance_hidden(&store, &endpoint, &viewer, &id, hidden)?;
                    global::hidden_instances(&store, &endpoint, &viewer)
                })
                .await
                .map_err(|_| "Could not save local Global visibility")?
            },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(hidden)
                        if this
                            .accounts
                            .read(cx)
                            .uuid()
                            .and_then(|id| global::uuid(id).ok())
                            .as_deref()
                            == Some(&saved_viewer) =>
                    {
                        this.data.hidden = hidden;
                        this.filter_catalog(cx);
                        this.message = None;
                    }
                    Ok(_) => {}
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                if this.account_dirty {
                    this.refresh(cx);
                }
            },
            cx,
        ));
        cx.notify();
    }
    pub(super) fn catalog_menu(&self, cx: &mut Context<Self>) -> Option<Deferred> {
        let menu = self.menu.as_ref()?;
        let p = theme::palette(cx);
        let id = menu.target.instance_id.clone();
        let hidden = self.data.hidden.contains(&id);
        let target = menu.target.clone();
        let administrator = self.is_administrator(cx);
        let disconnect = self.catalog_disconnect(&target, cx);
        let hide = button(
            "global-context-hide",
            if hidden {
                tr(cx, "Show instance", "Mostrar instancia")
            } else {
                tr(cx, "Hide on this device", "Ocultar en este dispositivo")
            },
            self.busy,
            move |this: &mut Self, _, cx| this.set_hidden(id.clone(), !hidden, cx),
            cx,
        )
        .debug_selector(|| "global-context-hide".into())
        .w_full()
        .border_0();
        let mut items = div()
            .id("global-context-menu")
            .debug_selector(|| "global-context-menu".into())
            .role(gpui::Role::Menu)
            .aria_label(tr(
                cx,
                "Global instance actions",
                "Acciones de instancia Global",
            ))
            .track_focus(&self.menu_focus)
            .occlude()
            .w(px(260.))
            .p_1()
            .border_1()
            .border_color(rgb(p.border))
            .bg(rgb(p.elevated))
            .flex()
            .flex_col()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_catalog_menu(cx)))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_catalog_menu(cx);
                    cx.stop_propagation();
                }
            }))
            .child(hide);
        if let Some(target) = disconnect {
            let label = target.label(crate::i18n::is_english(cx));
            items = items.child(
                button(
                    "global-context-disconnect",
                    label,
                    self.busy,
                    move |this: &mut Self, _, cx| {
                        this.close_catalog_menu(cx);
                        this.request(Action::Disconnect(target.clone()), cx);
                    },
                    cx,
                )
                .debug_selector(|| "global-context-disconnect".into())
                .w_full()
                .border_0(),
            );
        }
        if administrator {
            items = items.child(
                button(
                    "global-context-delete",
                    tr(cx, "Delete from Global", "Eliminar de Global"),
                    self.busy || !self.data.can_retire,
                    move |this: &mut Self, _, cx| {
                        if this.is_administrator(cx) && this.data.can_retire {
                            this.close_catalog_menu(cx);
                            this.request(Action::Retire(target.clone()), cx);
                        }
                    },
                    cx,
                )
                .debug_selector(|| "global-context-delete".into())
                .w_full()
                .border_0()
                .text_color(rgb(p.danger)),
            );
            if !self.data.can_retire {
                items = items.child(
                    div()
                        .p_2()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .child(tr(
                            cx,
                            "Deletion requires the Global service update.",
                            "Eliminar requiere actualizar el servicio Global.",
                        )),
                );
            }
        }
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(items),
            )
            .priority(2),
        )
    }
}
