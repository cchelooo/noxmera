//! «Compartir enlace» for one instance: share it for two hours, copy the link,
//! see the time left and stop sharing. One shared instance per player.
use crate::{runtime::NetworkRuntime, theme, ui::button::button};
use gpui::{
    App, ClipboardItem, Context, FocusHandle, Render, Role, Task, Window, div, prelude::*, px, rgb,
};
use noxmera_core::{
    InstanceStore,
    global::{self, ProgressUpdate, ShareStatus},
    mod_catalog::DownloadControl,
};
use std::{sync::Arc, time::Duration};

use crate::i18n::tr;

/// Shared-instance errors (from the service and the core) in the UI language.
pub(crate) fn share_error(cx: &App, error: &str) -> String {
    if crate::i18n::is_english(cx) {
        return error.into();
    }
    if let Some(rest) = error.strip_prefix("This instance has ")
        && let Some(megabytes) = rest.strip_suffix(
            " MB of files that are not on Modrinth or CurseForge; the limit is 500 MB",
        )
    {
        return format!(
            "Esta instancia tiene {megabytes} MB de archivos que no están en Modrinth ni CurseForge; el límite es 500 MB."
        );
    }
    let spanish = match error {
        "You are already sharing an instance; stop sharing it first" => {
            "Ya estás compartiendo una instancia; deja de compartirla primero."
        }
        "Too many shared instances; try again later" => {
            "Compartiste demasiadas instancias seguidas; inténtalo más tarde."
        }
        "Sharing is full right now; try again later" => {
            "El espacio para compartir está lleno ahora mismo; inténtalo más tarde."
        }
        "This shared instance has expired" => "Este enlace caducó. Pide uno nuevo.",
        "This link belongs to another Noxmera service" => {
            "Este enlace es de otro servicio de Noxmera."
        }
        "This instance has too many configuration files to share" => {
            "Esta instancia tiene demasiados archivos de configuración para compartirla."
        }
        "A shared instance can upload at most 500 MB" => {
            "Una instancia compartida puede subir como máximo 500 MB."
        }
        "Sign in with Minecraft to use Global" => {
            "Inicia sesión con Minecraft para compartir o importar enlaces."
        }
        "Could not connect to Global" => "No se pudo conectar con el servicio de Noxmera.",
        _ if error.starts_with("A shared file does not match its hash") => {
            "Un archivo compartido llegó dañado. Vuelve a intentarlo."
        }
        _ if error.starts_with("Invalid shared") => "El enlace contiene datos no válidos.",
        _ => return crate::i18n::message(cx, error),
    };
    spanish.into()
}

#[derive(Clone, PartialEq, Debug)]
enum State {
    Loading,
    /// Nothing shared: this instance can be shared.
    Idle,
    /// This instance is shared.
    Mine(ShareStatus),
    /// Another instance (or an unfinished upload) is shared.
    Other(ShareStatus),
    Working,
}

pub struct ShareWindow {
    focus: FocusHandle,
    store: InstanceStore,
    runtime: NetworkRuntime,
    name: String,
    state: State,
    message: Option<String>,
    progress: Option<ProgressUpdate>,
    control: Option<DownloadControl>,
    task: Option<Task<()>>,
    _ticker: Task<()>,
}

pub fn open(store: InstanceStore, runtime: NetworkRuntime, name: String, cx: &mut App) {
    let title: gpui::SharedString =
        format!("{}: {name}", tr(cx, "Share link", "Compartir enlace")).into();
    let bounds = gpui::Bounds::centered(None, gpui::size(px(560.), px(360.)), cx);
    crate::window_state::open(
        "share-instance",
        cx,
        gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            window_min_size: Some(gpui::size(px(440.), px(300.))),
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
            let view = cx.new(|cx| ShareWindow::new(store, runtime, name, cx));
            view.update(cx, |this, cx| this.load(cx));
            let focus = view.read(cx).focus.clone();
            focus.focus(window, cx);
            view
        },
        |result, _| {
            if let Err(error) = result {
                log::warn!("Could not open the share window: {error}");
            }
        },
    );
}

impl ShareWindow {
    fn new(
        store: InstanceStore,
        runtime: NetworkRuntime,
        name: String,
        cx: &mut Context<Self>,
    ) -> Self {
        // The time left only needs a refresh now and then.
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(20))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        Self {
            focus: cx.focus_handle(),
            store,
            runtime,
            name,
            state: State::Loading,
            message: None,
            progress: None,
            control: None,
            task: None,
            _ticker: ticker,
        }
    }
    fn classify(&self, status: Option<ShareStatus>) -> State {
        match status {
            None => State::Idle,
            Some(status)
                if status.ready
                    && global::shared_instance(&self.store).as_deref() == Some(&self.name) =>
            {
                State::Mine(status)
            }
            Some(status) => State::Other(status),
        }
    }
    fn load(&mut self, cx: &mut Context<Self>) {
        self.state = State::Loading;
        let mut request = self.runtime.spawn(global::my_share(self.store.clone()));
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|_| "Interrupted".to_owned())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(status) => this.state = this.classify(status),
                    Err(error) => {
                        this.state = State::Idle;
                        this.message = Some(share_error(cx, &error));
                    }
                }
                cx.notify();
            });
        }));
    }
    fn share(&mut self, cx: &mut Context<Self>) {
        if self.state != State::Idle {
            return;
        }
        let control = DownloadControl::default();
        self.state = State::Working;
        self.message = None;
        self.control = Some(control.clone());
        let (send, mut events) = tokio::sync::watch::channel(None);
        let progress: Arc<dyn Fn(ProgressUpdate) + Send + Sync> = Arc::new(move |value| {
            let _ = send.send(Some(value));
        });
        let mut request = self.runtime.spawn(global::share_instance(
            self.store.clone(),
            self.name.clone(),
            control,
            progress,
        ));
        self.task = Some(cx.spawn(async move |this, cx| {
            while events.changed().await.is_ok() {
                let value = events.borrow_and_update().clone();
                if this
                    .update(cx, |this, cx| {
                        this.progress = value;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = (&mut request.handle)
                .await
                .map_err(|_| "Interrupted".to_owned())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.progress = None;
                this.control = None;
                match result {
                    Ok(status) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(status.link.clone()));
                        this.message = Some(tr(
                            cx,
                            "Link copied. Paste it in Discord or WhatsApp.",
                            "Enlace copiado. Pégalo en Discord o WhatsApp.",
                        ));
                        this.state = State::Mine(status);
                    }
                    Err(error) => {
                        this.message = Some(share_error(cx, &error));
                        // An interrupted upload may still hold the slot: show it.
                        this.load(cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn stop(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, State::Mine(_) | State::Other(_)) {
            return;
        }
        self.state = State::Working;
        self.message = None;
        let mut request = self.runtime.spawn(global::stop_sharing(self.store.clone()));
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|_| "Interrupted".to_owned())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.state = State::Idle;
                        this.message = Some(tr(
                            cx,
                            "Stopped sharing; its files were deleted.",
                            "Se dejó de compartir; sus archivos se borraron.",
                        ));
                    }
                    Err(error) => {
                        this.message = Some(share_error(cx, &error));
                        this.load(cx);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

impl Render for ShareWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let mut body = div()
            .id("share-window")
            .debug_selector(|| "share-window".into())
            .role(Role::Dialog)
            .track_focus(&self.focus)
            .on_action(|_: &crate::CloseWindow, window, _| window.remove_window())
            .on_key_down(crate::shortcuts::close_on_escape)
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(p.background))
            .text_color(rgb(p.text))
            .child(div().text_size(crate::ui::typography::sm()).text_color(rgb(p.muted)).child(tr(
                cx,
                "Anyone with the link can install a copy of this instance for 2 hours. Mods download from Modrinth and CurseForge; only configuration and files no catalog has are uploaded (up to 500 MB). Worlds, accounts and your options are never shared. You can share one instance at a time.",
                "Quien tenga el enlace puede instalar una copia de esta instancia durante 2 horas. Los mods se bajan de Modrinth y CurseForge; solo se suben la configuración y los archivos que no están en ningún catálogo (hasta 500 MB). Nunca se comparten mundos, cuentas ni tus opciones. Puedes compartir una instancia a la vez.",
            )));
        match self.state.clone() {
            State::Loading => {
                body = body.child(crate::ui::progress::loading(
                    "share-loading",
                    tr(cx, "Checking…", "Comprobando…"),
                    cx,
                ));
            }
            State::Working => {
                let fraction = self
                    .progress
                    .as_ref()
                    .and_then(|progress| progress.bytes)
                    .filter(|(_, total)| *total > 0)
                    .map(|(done, total)| done as f32 / total as f32);
                body = body
                    .child(
                        div()
                            .text_size(crate::ui::typography::sm())
                            .truncate()
                            .child(self.progress.as_ref().map_or_else(
                                || tr(cx, "Working…", "Trabajando…"),
                                |progress| progress.message.clone(),
                            )),
                    )
                    .child(crate::ui::progress::bar("share-progress", fraction, cx));
                if let Some(control) = self.control.clone() {
                    body = body.child(div().flex().justify_end().child(button(
                        "share-cancel",
                        tr(cx, "Cancel", "Cancelar"),
                        false,
                        move |_: &mut Self, _, _| {
                            control.abort();
                        },
                        cx,
                    )));
                }
            }
            State::Idle => {
                body = body.child(div().flex().justify_end().child(button(
                    "share-start",
                    tr(cx, "Share link", "Compartir enlace"),
                    false,
                    |this: &mut Self, _, cx| this.share(cx),
                    cx,
                )));
            }
            State::Mine(status) => {
                let link = status.link.clone();
                body = body
                    .child(
                        div()
                            .p_2()
                            .border_1()
                            .border_color(rgb(p.border))
                            .text_size(crate::ui::typography::sm())
                            .truncate()
                            .child(status.link.clone()),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::typography::sm())
                            .text_color(rgb(p.muted))
                            .child(format!(
                                "{} {}",
                                tr(cx, "Expires in", "Caduca en"),
                                crate::instance_import::remaining(status.expires, cx)
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(button(
                                "share-stop",
                                tr(cx, "Stop sharing", "Dejar de compartir"),
                                false,
                                |this: &mut Self, _, cx| this.stop(cx),
                                cx,
                            ))
                            .child(button(
                                "share-copy",
                                tr(cx, "Copy link", "Copiar enlace"),
                                false,
                                move |this: &mut Self, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                                    this.message = Some(tr(cx, "Link copied.", "Enlace copiado."));
                                    cx.notify();
                                },
                                cx,
                            )),
                    );
            }
            State::Other(status) => {
                let text = if status.ready {
                    format!(
                        "{} «{}» ({} {}). {}",
                        tr(cx, "You are already sharing", "Ya estás compartiendo"),
                        status.name,
                        tr(cx, "expires in", "caduca en"),
                        crate::instance_import::remaining(status.expires, cx),
                        tr(
                            cx,
                            "Stop sharing it to share this one.",
                            "Deja de compartirla para compartir esta."
                        )
                    )
                } else {
                    tr(
                        cx,
                        "A previous share did not finish uploading. Stop it to share this instance.",
                        "Un compartido anterior no terminó de subirse. Detenlo para compartir esta instancia.",
                    )
                };
                body = body
                    .child(div().text_size(crate::ui::typography::sm()).child(text))
                    .child(div().flex().justify_end().child(button(
                        "share-stop-other",
                        tr(cx, "Stop sharing", "Dejar de compartir"),
                        false,
                        |this: &mut Self, _, cx| this.stop(cx),
                        cx,
                    )));
            }
        }
        if let Some(message) = &self.message {
            body = body.child(crate::ui::motion::notice(
                message,
                div()
                    .text_size(crate::ui::typography::sm())
                    .child(crate::i18n::shown(cx, &message)),
                cx,
            ));
        }
        crate::platform::window_frame(
            tr(cx, "Share link", "Compartir enlace").into(),
            None,
            body,
            window,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn every_state_draws_and_errors_read_in_spanish(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(noxmera_core::LauncherPaths::new(root.path()));
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            cx.set_global(crate::settings::Preferences(Default::default()));
            crate::ui::input::init(cx);
        });
        let runtime = NetworkRuntime::new().unwrap();
        let window = cx.open_window(gpui::size(px(560.), px(360.)), |_, cx| {
            ShareWindow::new(store, runtime, "Pack".into(), cx)
        });
        let status = ShareStatus {
            token: "a".repeat(32),
            name: "Other".into(),
            expires: u64::MAX / 2,
            ready: true,
            link: format!("https://global.test/s/{}", "a".repeat(32)),
        };
        for state in [
            State::Loading,
            State::Idle,
            State::Working,
            State::Mine(status.clone()),
            State::Other(status.clone()),
            State::Other(ShareStatus {
                ready: false,
                ..status.clone()
            }),
        ] {
            window
                .update(cx, |this, _, cx| {
                    this.state = state;
                    cx.notify();
                })
                .unwrap();
            cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
        // A share of this instance is recognised only through the local record.
        window
            .update(cx, |this, _, _| {
                assert!(matches!(
                    this.classify(Some(status.clone())),
                    State::Other(_)
                ));
                assert_eq!(this.classify(None), State::Idle);
            })
            .unwrap();
        cx.update(|cx| {
            let message = share_error(
                cx,
                "This instance has 612 MB of files that are not on Modrinth or CurseForge; the limit is 500 MB",
            );
            if !crate::i18n::is_english(cx) {
                assert!(message.contains("612 MB"), "{message}");
                assert_eq!(
                    share_error(cx, "This shared instance has expired"),
                    "Este enlace caducó. Pide uno nuevo."
                );
            }
        });
    }
}
