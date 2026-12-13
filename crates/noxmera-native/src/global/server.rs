//! The default server of a Global instance, chosen when publishing.
use super::*;

impl GlobalPanel {
    fn published_default(&self) -> Option<String> {
        self.data
            .details
            .as_ref()
            .and_then(|details| details.manifest.content.default_server.clone())
    }
    /// The default server to publish: chosen here, or else the published one.
    pub(super) fn effective_default_server(&self) -> Option<String> {
        self.default_server
            .clone()
            .unwrap_or_else(|| self.published_default())
    }
    pub(super) fn default_server_changed(&self) -> bool {
        self.default_server
            .as_ref()
            .is_some_and(|chosen| *chosen != self.published_default())
    }
    fn set_default_server(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.name.clone() else {
            return;
        };
        let server_name = self.default_server_name.read(cx).value();
        let address = self.default_server_address.read(cx).value();
        let server_name = if server_name.trim().is_empty() {
            address.trim().to_owned()
        } else {
            server_name
        };
        if let Err(error) = noxmera_core::servers::validate(&server_name, &address) {
            self.message = Some(error);
            cx.notify();
            return;
        }
        if self.busy {
            return;
        }
        self.busy = true;
        self.message = None;
        let (store, game) = (self.store.clone(), self.game.clone());
        self.server_task = Some(self.run(
            async move {
                tokio::task::spawn_blocking(move || {
                    global::add_default_server(&store, &name, &game, &server_name, &address)
                })
                .await
                .map_err(|_| "Could not save the server list".to_owned())?
            },
            |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(address) => {
                        this.default_server = Some(Some(address));
                        for input in [&this.default_server_name, &this.default_server_address] {
                            input.update(cx, |input, cx| input.set_value("", cx));
                        }
                        // The server may be new to the list: show it among the changes.
                        this.refresh(cx);
                    }
                    Err(error) => this.message = Some(error),
                }
            },
            cx,
        ));
        cx.notify();
    }

    /// Owners and editors pick the server new copies list first in Multiplayer.
    pub(super) fn default_server_view(&self, locked: bool, cx: &mut Context<Self>) -> gpui::Div {
        let p = theme::palette(cx);
        let bound = self.bound().is_some();
        let publisher = matches!(self.role(), Some(Role::Owner | Role::Editor));
        if !((!bound && self.can_make()) || (bound && publisher)) {
            return div();
        }
        let current = self.effective_default_server();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_size(crate::ui::typography::sm()).child(tr(
                cx,
                "Default server (optional)",
                "Servidor por defecto (opcional)",
            )))
            .child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).child(tr(
                cx,
                "Appears first in Multiplayer for people who install this instance. It is added to this instance's servers if it is not there.",
                "Aparece primero en Multijugador para quien instale esta instancia. Se añade a los servidores de esta instancia si no está.",
            )))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(180.)).child(self.default_server_name.clone()))
                    .child(div().w(px(220.)).child(self.default_server_address.clone()))
                    .child(button(
                        "global-set-default-server",
                        tr(cx, "Set as default", "Usar por defecto"),
                        locked,
                        |this: &mut Self, _, cx| this.set_default_server(cx),
                        cx,
                    )),
            )
            .children(current.map(|address| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(crate::ui::typography::xs())
                            .child(format!("{} {address}", tr(cx, "Default:", "Por defecto:"))),
                    )
                    .child(button(
                        "global-clear-default-server",
                        tr(cx, "Delete", "Eliminar"),
                        locked,
                        |this: &mut Self, _, cx| {
                            this.default_server = Some(None);
                            cx.notify();
                        },
                        cx,
                    ))
            }))
    }
}
