//! Import → «Importar desde enlace»: a shared-instance link (pasted, or opened
//! from Discord through `noxmera://share/…`) previews and installs a copy.
use super::*;
use crate::ui::input::TextInput;
use noxmera_core::{
    global::{self, ShareLink, SharePreview},
    mod_catalog::{DownloadControl, DownloadProgress},
};

pub(super) struct LinkImport {
    input: gpui::Entity<TextInput>,
    preview: Option<(ShareLink, SharePreview)>,
    working: bool,
    progress: Option<DownloadProgress>,
    control: Option<DownloadControl>,
    message: Option<String>,
    task: Option<Task<()>>,
}

/// "1 h 05 min" / "12 min" until `expires` (Unix seconds).
pub(crate) fn remaining(expires: u64, cx: &gpui::App) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let minutes = expires.saturating_sub(now).div_ceil(60);
    if minutes == 0 {
        return tr(cx, "expired", "caducado");
    }
    if minutes >= 60 {
        format!("{} h {:02} min", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} min")
    }
}

impl ImportPanel {
    pub fn with_runtime(mut self, runtime: crate::runtime::NetworkRuntime) -> Self {
        self.runtime = Some(runtime);
        self
    }
    fn link_state(&mut self, cx: &mut Context<Self>) -> &mut LinkImport {
        self.link.get_or_insert_with(|| LinkImport {
            input: cx.new(|cx| TextInput::new("https://…/s/…", 512, cx)),
            preview: None,
            working: false,
            progress: None,
            control: None,
            message: None,
            task: None,
        })
    }
    pub(super) fn show_link(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.view = None;
        self.link_state(cx);
        cx.notify();
    }
    /// Opens a link that arrived from outside (Discord, a browser).
    pub fn open_link(&mut self, text: &str, cx: &mut Context<Self>) {
        self.show_link(cx);
        let input = self.link_state(cx).input.clone();
        input.update(cx, |input, cx| input.set_value(text.trim(), cx));
        self.preview_link(cx);
    }
    fn preview_link(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        let store = self.store.clone();
        let state = self.link_state(cx);
        if state.working {
            return;
        }
        let text = state.input.read(cx).value();
        let Some(link) = ShareLink::parse(&text) else {
            state.preview = None;
            state.message = Some(tr(
                cx,
                "That is not a Noxmera share link.",
                "Eso no es un enlace para compartir de Noxmera.",
            ));
            cx.notify();
            return;
        };
        state.working = true;
        state.message = None;
        state.preview = None;
        let request_link = link.clone();
        let mut request = runtime.spawn(global::preview_share(store, request_link));
        state.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|_| "Interrupted".to_owned())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                let state = this.link_state(cx);
                state.working = false;
                match result {
                    Ok(preview) => state.preview = Some((link, preview)),
                    Err(error) => {
                        state.message = Some(crate::share_window::share_error(cx, &error))
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn install_link(&mut self, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.clone() else {
            return;
        };
        let store = self.store.clone();
        let state = self.link_state(cx);
        let Some((link, _)) = state.preview.clone() else {
            return;
        };
        if state.working {
            return;
        }
        let control = DownloadControl::default();
        state.working = true;
        state.message = None;
        state.control = Some(control.clone());
        let (send, mut events) = tokio::sync::watch::channel(None);
        let progress: noxmera_core::mod_catalog::DownloadProgressCallback =
            Arc::new(move |value| {
                let _ = send.send(Some(value));
            });
        let mut request = runtime.spawn(global::install_share(store, link, control, progress));
        state.task = Some(cx.spawn(async move |this, cx| {
            while events.changed().await.is_ok() {
                let value = events.borrow_and_update().clone();
                if this
                    .update(cx, |this, cx| {
                        this.link_state(cx).progress = value;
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
                let state = this.link_state(cx);
                state.working = false;
                state.progress = None;
                state.control = None;
                match result {
                    Ok(instance) => {
                        state.preview = None;
                        state.input.update(cx, |input, cx| input.set_value("", cx));
                        state.message = Some(format!(
                            "{} «{}».",
                            tr(cx, "Installed", "Instalada"),
                            instance.name
                        ));
                        cx.emit(Imported);
                    }
                    Err(error) => {
                        state.message = Some(crate::share_window::share_error(cx, &error));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn link_view(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let p = theme::palette(cx);
        let available = self.runtime.is_some();
        let state = self.link_state(cx);
        let (working, input) = (state.working, state.input.clone());
        let preview = state.preview.clone();
        let message = state.message.clone();
        let progress = state.progress.clone();
        let control = state.control.clone();
        let mut view = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).child(tr(
                cx,
                "Paste a link someone shared with \u{201c}Share link\u{201d}. It installs a copy of their instance; links last 2 hours.",
                "Pega un enlace que alguien compartió con «Compartir enlace». Instala una copia de su instancia; los enlaces duran 2 horas.",
            )))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(420.)).max_w_full().child(input))
                    .child(button(
                        "import-link-open",
                        tr(cx, "Open", "Abrir"),
                        working || !available,
                        |this: &mut Self, _, cx| this.preview_link(cx),
                        cx,
                    )),
            );
        if let Some((_, preview)) = preview {
            let loader = preview
                .loader
                .as_deref()
                .map(|loader| format!(" | {loader}"))
                .unwrap_or_default();
            view = view
                .child(div().text_size(crate::ui::typography::sm()).child(format!(
                    "«{}» {} {}",
                    preview.name,
                    tr(cx, "shared by", "compartida por"),
                    preview.owner
                )))
                .child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .child(format!(
                            "Minecraft {}{loader} | {} {} | {} {} | {} {}",
                            preview.minecraft,
                            preview.mods,
                            tr(cx, "downloads from Modrinth", "descargas de Modrinth"),
                            preview.files,
                            tr(cx, "shared files", "archivos compartidos"),
                            tr(cx, "expires in", "caduca en"),
                            remaining(preview.expires, cx)
                        )),
                )
                .child(div().flex().gap_2().child(button(
                    "import-link-install",
                    tr(cx, "Install", "Instalar"),
                    working,
                    |this: &mut Self, _, cx| this.install_link(cx),
                    cx,
                )));
        }
        if let Some(progress) = progress {
            let fraction = (progress.total_bytes > 0).then(|| {
                (progress.downloaded_bytes + progress.reused_bytes) as f32
                    / progress.total_bytes as f32
            });
            view = view.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(crate::ui::progress::bar("import-link-progress", fraction, cx).flex_1())
                    .children(control.map(|control| {
                        button(
                            "import-link-cancel",
                            tr(cx, "Cancel", "Cancelar"),
                            false,
                            move |_: &mut Self, _, _| {
                                control.abort();
                            },
                            cx,
                        )
                    })),
            );
            view = view.child(
                div()
                    .text_size(crate::ui::typography::xs())
                    .text_color(rgb(p.muted))
                    .truncate()
                    .child(progress.file),
            );
        } else if working {
            view = view.child(crate::ui::progress::loading(
                "import-link-loading",
                tr(cx, "Working…", "Trabajando…"),
                cx,
            ));
        }
        view.children(message.map(|message| {
            crate::ui::motion::notice(
                &message,
                div()
                    .text_size(crate::ui::typography::sm())
                    .child(crate::i18n::shown(cx, &message)),
                cx,
            )
        }))
    }
}
