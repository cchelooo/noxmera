//! Optional connection override. Normal installations always use the bundled URL.
use crate::{theme, ui::button::button, ui::input::TextInput};
use gpui::{Context, Entity, Render, Task, div, prelude::*, rgb};
use noxmera_core::{InstanceStore, LauncherPaths, global::ServiceSettings};
pub struct Connection {
    store: InstanceStore,
    input: Entity<TextInput>,
    busy: bool,
    ready: bool,
    message: Option<String>,
    task: Option<Task<()>>,
}
use crate::i18n::tr;
impl Connection {
    pub fn new(root: std::path::PathBuf, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(ServiceSettings::default_endpoint(), 2048, cx));
        let store = InstanceStore::new(LauncherPaths::new(root));
        let read = store.clone();
        let work = cx
            .background_executor()
            .spawn(async move { ServiceSettings::load(&read) });
        let task = cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.ready = true;
                match result {
                    Ok(settings) => this
                        .input
                        .update(cx, |input, cx| input.set_value(&settings.endpoint, cx)),
                    Err(error) => this.message = Some(crate::i18n::message(cx, &error)),
                }
                cx.notify();
            });
        });
        Self {
            store,
            input,
            busy: true,
            ready: false,
            message: None,
            task: Some(task),
        }
    }
    pub fn busy(&self) -> bool {
        self.busy
    }
    fn save(&mut self, reset: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let previous = self.input.read(cx).value();
        let settings = ServiceSettings {
            endpoint: if reset {
                String::new()
            } else {
                previous.trim().into()
            },
        };
        let store = self.store.clone();
        self.busy = true;
        self.message = None;
        let work = cx.background_executor().spawn(async move {
            settings.save(&store)?;
            ServiceSettings::load(&store)
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(settings) => {
                        if this.input.read(cx).value() == previous {
                            this.input
                                .update(cx, |input, cx| input.set_value(&settings.endpoint, cx));
                        }
                        this.message = Some(tr(
                            cx,
                            "Saved. Use Refresh in Global to reconnect.",
                            "Guardado. Pulsa Actualizar vista en Global para reconectar.",
                        ));
                    }
                    Err(error) => {
                        log::warn!("Global connection settings: {error}");
                        this.message = Some(crate::i18n::message(cx, &error));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
impl Render for Connection {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let mut root = div()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(crate::ui::typography::sm());
        if self.ready {
            let note = tr(
                cx,
                "Global connects automatically. Change this address only for troubleshooting. Saved immediately; accounts and installed packs are kept.",
                "Global se conecta automáticamente. Cambia esta dirección solo para resolver problemas. Se guarda al pulsar Guardar conexión y conserva cuentas e instancias.",
            );
            root = root
                .child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .child(note),
                )
                .child(self.input.clone())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(button(
                            "settings-global-save",
                            tr(cx, "Save connection", "Guardar conexión"),
                            self.busy,
                            |this: &mut Self, _, cx| this.save(false, cx),
                            cx,
                        ))
                        .child(button(
                            "settings-global-default",
                            tr(cx, "Restore default", "Restaurar predeterminada"),
                            self.busy,
                            |this: &mut Self, _, cx| this.save(true, cx),
                            cx,
                        )),
                );
        } else {
            root = root.child(crate::ui::progress::loading(
                "settings-global-loading",
                tr(cx, "Loading connection…", "Cargando conexión…"),
                cx,
            ));
        }
        root.children(self.message.clone().map(|message| {
            crate::ui::motion::notice(
                &message,
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .child(crate::i18n::shown(cx, &message)),
                cx,
            )
        }))
    }
}
