//! Settings → Accounts, and the account the rest of the launcher asks for. Sign-in goes
//! through the browser, or through a code to type there if no local port can be opened.
use crate::{
    images,
    runtime::{NetworkRuntime, Request},
    theme,
    ui::button::button,
};
use gpui::{
    ClipboardItem, Context, IntoElement, Render, RenderImage, Role, Task, Window, div, prelude::*,
    rgb,
};
use noxmera_core::{
    accounts::{AccountRevision, AccountStore, MinecraftProfile},
    auth::{AuthService, BrowserLogin, DeviceLogin},
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
mod rows;
use crate::i18n::tr_shared as tr;

#[derive(Clone)]
struct Summary {
    name: String,
    uuid: String,
    skin_url: String,
    seconds: Option<u64>,
}
struct AccountState {
    /// The account in use; it is also in `saved`.
    summary: Option<Summary>,
    /// What was on disk when this was read. A write that finds something else gives up,
    /// since another window or launcher changed it.
    revision: AccountRevision,
    saved: Vec<Summary>,
    time_error: Option<String>,
}
struct Prompt {
    /// Only when signing in with a code.
    code: Option<String>,
    uri: String,
    revision: AccountRevision,
}
enum PendingLogin {
    Browser(BrowserLogin),
    Device(DeviceLogin),
}

pub struct Accounts {
    runtime: NetworkRuntime,
    store: AccountStore,
    current: Option<AccountState>,
    prompt: Option<Prompt>,
    busy: bool,
    message: Option<String>,
    error: Option<String>,
    task: Option<Task<()>>,
    head_task: Option<Task<()>>,
    /// By skin URL, so accounts with the same skin share one image.
    heads: HashMap<String, Arc<RenderImage>>,
    fallback_head: Option<Arc<RenderImage>>,
}

fn summary(profile: MinecraftProfile, seconds: Option<u64>) -> Summary {
    Summary {
        name: profile.name,
        uuid: profile.uuid,
        skin_url: profile.skin_url,
        seconds,
    }
}
fn read_account(store: &AccountStore) -> Result<AccountState, String> {
    let restoration = store.restore_instance_history();
    let snapshot = store.load()?;
    let times = store.played_times();
    let time_error = restoration.err().or_else(|| times.as_ref().err().cloned());
    let make_summary = |profile: MinecraftProfile| {
        let seconds = times
            .as_ref()
            .ok()
            .and_then(|times| times.get(&profile.uuid.replace('-', "").to_ascii_lowercase()))
            .copied();
        summary(profile, seconds)
    };
    Ok(AccountState {
        summary: snapshot.profile.map(make_summary),
        revision: snapshot.revision,
        saved: snapshot.accounts.into_iter().map(make_summary).collect(),
        time_error,
    })
}

impl Accounts {
    pub fn new(store: AccountStore, runtime: NetworkRuntime, cx: &mut Context<Self>) -> Self {
        let mut this = Self::unloaded(store, runtime, cx);
        this.reload(cx);
        this
    }
    // Fixtures can exercise local UI without starting Tokio/account requests.
    fn unloaded(store: AccountStore, runtime: NetworkRuntime, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.clear_head(cx)).detach();
        Self {
            runtime,
            store,
            current: None,
            prompt: None,
            busy: false,
            message: None,
            error: None,
            task: None,
            head_task: None,
            heads: HashMap::new(),
            fallback_head: None,
        }
    }
    #[cfg(test)]
    pub(crate) fn fixture(
        store: AccountStore,
        runtime: NetworkRuntime,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::unloaded(store, runtime, cx)
    }
    pub fn name(&self) -> Option<&str> {
        self.current
            .as_ref()?
            .summary
            .as_ref()
            .map(|account| account.name.as_str())
    }
    pub fn uuid(&self) -> Option<&str> {
        self.current
            .as_ref()?
            .summary
            .as_ref()
            .map(|account| account.uuid.as_str())
    }
    pub fn head(&self) -> Option<Arc<RenderImage>> {
        self.current
            .as_ref()?
            .summary
            .as_ref()
            .and_then(|account| self.heads.get(&account.skin_url))
            .cloned()
            .or_else(|| self.fallback_head.clone())
    }
    pub fn busy(&self) -> bool {
        self.busy
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Shows these accounts, frees the heads nobody uses any more and downloads the new ones
    /// one at a time.
    fn set_current(&mut self, current: AccountState, cx: &mut Context<Self>) {
        if current.summary.is_some() {
            self.ensure_fallback_head();
        }
        self.head_task = None;
        let mut urls: Vec<String> = current
            .summary
            .iter()
            .chain(current.saved.iter())
            .map(|p| p.skin_url.clone())
            .filter(|url| !url.is_empty())
            .collect();
        let mut unique = HashSet::new();
        urls.retain(|url| unique.insert(url.clone()));
        let stale: Vec<_> = self
            .heads
            .keys()
            .filter(|url| !unique.contains(*url))
            .cloned()
            .collect();
        for url in stale {
            if let Some(image) = self.heads.remove(&url) {
                images::release(image, cx);
            }
        }
        self.current = Some(current);
        urls.retain(|url| !self.heads.contains_key(url));
        if urls.is_empty() {
            return;
        }
        let (sender, mut receiver) = tokio::sync::mpsc::channel(2);
        let mut request = self.runtime.spawn(async move {
            for url in urls {
                if let Ok(head) = images::player_head(&url).await {
                    let head = image::imageops::resize(
                        &head,
                        64,
                        64,
                        image::imageops::FilterType::Nearest,
                    );
                    if sender.send((url, head)).await.is_err() {
                        break;
                    }
                }
            }
        });
        self.head_task = Some(cx.spawn(async move |this, cx| {
            while let Some((url, head)) = receiver.recv().await {
                let _ = this.update(cx, |this, cx| {
                    if this
                        .current
                        .as_ref()
                        .is_some_and(|c| c.saved.iter().any(|p| p.skin_url == url))
                    {
                        this.heads
                            .insert(url, Arc::new(RenderImage::new([image::Frame::new(head)])));
                        cx.notify();
                    }
                });
            }
            let _ = (&mut request.handle).await;
        }));
    }
    fn clear_head(&mut self, cx: &mut gpui::App) {
        for (_, image) in self.heads.drain() {
            images::release(image, cx);
        }
        if let Some(image) = self.fallback_head.take() {
            images::release(image, cx);
        }
    }
    /// One operation at a time on the network thread. Replacing or dropping `task` cancels it.
    fn request<T: Send + 'static>(
        &mut self,
        mut request: Request<Result<T, String>>,
        apply: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.error = None;
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = (&mut request.handle)
                .await
                .map_err(|_| "La operación de cuenta no pudo terminar".to_string())
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(result) => apply(this, result, cx),
                    Err(error) => {
                        log::warn!("Account operation failed: {error}");
                        this.prompt = None;
                        this.message = None;
                        this.error = Some(crate::i18n::message(cx, &error));
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Like [`Self::request`] for work that only touches the disk.
    fn local<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        apply: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        self.error = None;
        let task = cx.background_executor().spawn(async move { work() });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(value) => apply(this, value, cx),
                    Err(error) => {
                        this.error = Some(crate::i18n::message(cx, &error));
                        this.message = None;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let store = self.store.clone();
        self.local(
            move || read_account(&store),
            |this, current, cx| this.set_current(current, cx),
            cx,
        );
    }
    pub(crate) fn login(&mut self, cx: &mut Context<Self>) {
        self.start_login(false, cx);
    }
    fn start_login(&mut self, with_code: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.message = Some(
            if with_code {
                "Solicitando código de Microsoft…"
            } else {
                "Abriendo el inicio de sesión de Microsoft…"
            }
            .into(),
        );
        let store = self.store.clone();
        let request = self.runtime.spawn(async move {
            let revision =
                tokio::task::spawn_blocking(move || store.load().map(|snapshot| snapshot.revision))
                    .await
                    .map_err(|_| "No se pudo leer la cuenta")??;
            let service = AuthService::default();
            let login = if with_code {
                PendingLogin::Device(service.begin().await?)
            } else {
                match service.begin_browser().await {
                    Ok(login) => PendingLogin::Browser(login),
                    Err(_) => PendingLogin::Device(service.begin().await?),
                }
            };
            Ok((login, revision))
        });
        self.request(
            request,
            |this, (login, revision), cx| this.wait_login(login, revision, cx),
            cx,
        );
    }
    fn show_login(
        &mut self,
        code: Option<String>,
        uri: String,
        revision: AccountRevision,
        cx: &mut Context<Self>,
    ) {
        if let Some(code) = &code {
            cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
        }
        cx.open_url(&uri);
        self.prompt = Some(Prompt {
            code,
            uri,
            revision,
        });
    }
    fn wait_login(
        &mut self,
        login: PendingLogin,
        revision: AccountRevision,
        cx: &mut Context<Self>,
    ) {
        match &login {
            PendingLogin::Browser(login) => {
                self.show_login(None, login.authorization_url().into(), revision.clone(), cx);
                self.message = Some(tr(cx,
                    "Choose your Microsoft account in the browser. This request expires in 5 minutes.",
                    "Elige tu cuenta Microsoft en el navegador. Esta solicitud caduca en 5 minutos.").to_string());
            }
            PendingLogin::Device(login) => {
                self.show_login(
                    Some(login.response.user_code.clone()),
                    login.response.verification_uri.clone(),
                    revision.clone(),
                    cx,
                );
                self.message = Some(crate::i18n::localized_format!(
                    cx,
                    "Code copied. Paste it on the Microsoft page. Expires in {} minutes.",
                    "Código copiado. Pégalo en la página de Microsoft. Caduca en {} minutos.",
                    login.response.expires_in.div_ceil(60)
                ));
            }
        }
        let store = self.store.clone();
        let request = self.runtime.spawn(async move {
            let service = AuthService::default();
            let profile = match login {
                PendingLogin::Browser(login) => service.wait_browser(login).await?,
                PendingLogin::Device(login) => service.wait(login).await?,
            };
            tokio::task::spawn_blocking(move || {
                store.save(&profile, &revision)?;
                read_account(&store)
            })
            .await
            .map_err(|_| "No se pudo guardar la cuenta")?
        });
        self.request(
            request,
            |this, current, cx| {
                this.set_current(current, cx);
                this.prompt = None;
                this.message = Some("Sesión iniciada".into());
            },
            cx,
        );
    }
    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.task = None;
        self.busy = false;
        self.message = Some("Solicitud cancelada".into());
        let prompt = self.prompt.take();
        let store = self.store.clone();
        self.local(
            move || {
                if let Some(prompt) = prompt {
                    store.cancel_login(&prompt.revision)?;
                }
                read_account(&store)
            },
            |this, current, cx| this.set_current(current, cx),
            cx,
        );
    }
    fn validate_account(&mut self, uuid: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.message = Some("Comprobando sesión…".into());
        let store = self.store.clone();
        let read = store.clone();
        let request = self.runtime.spawn(async move {
            let snapshot = tokio::task::spawn_blocking(move || read.load())
                .await
                .map_err(|_| "No se pudo leer la cuenta")??;
            let profile = snapshot
                .accounts
                .into_iter()
                .find(|p| p.uuid == uuid)
                .ok_or("La cuenta ya no está guardada")?;
            let profile = AuthService::default().validate(profile).await?;
            if !profile
                .uuid
                .replace('-', "")
                .eq_ignore_ascii_case(&uuid.replace('-', ""))
            {
                return Err("La sesión pertenece a otra cuenta. Inicia sesión de nuevo".into());
            }
            tokio::task::spawn_blocking(move || {
                store.update_profile(&profile, &snapshot.revision)?;
                read_account(&store)
            })
            .await
            .map_err(|_| "No se pudo guardar la sesión")?
        });
        self.request(
            request,
            |this, current, cx| {
                this.set_current(current, cx);
                this.message = Some("Sesión válida".into());
            },
            cx,
        );
    }
    fn activate(&mut self, uuid: String, cx: &mut Context<Self>) {
        self.change_account(uuid, false, cx);
    }
    fn logout_account(&mut self, uuid: String, cx: &mut Context<Self>) {
        self.change_account(uuid, true, cx);
    }
    fn change_account(&mut self, uuid: String, logout: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(current) = &self.current else {
            return;
        };
        let expected = current.revision.clone();
        let store = self.store.clone();
        self.local(
            move || {
                if logout {
                    store.logout_account(&uuid, &expected)?;
                } else {
                    store.set_active(&uuid, &expected)?;
                }
                read_account(&store)
            },
            move |this, current, cx| {
                this.set_current(current, cx);
                this.message = Some(
                    if logout {
                        "Sesión cerrada"
                    } else {
                        "Cuenta activa actualizada"
                    }
                    .into(),
                );
            },
            cx,
        );
    }
}

impl Render for Accounts {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let mut view = self.render_rows(cx);
        if let Some(prompt) = &self.prompt {
            let code = prompt.code.clone();
            let uri = prompt.uri.clone();
            view = view.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .bg(rgb(palette.elevated))
                    .border_1()
                    .border_color(rgb(palette.border))
                    .rounded_none()
                    .child(div().child(if code.is_some() {
                        if cfg!(target_os = "macos") {
                            tr(
                                cx,
                                "Code copied. Paste it into Microsoft with Cmd+V.",
                                "Código copiado. Pégalo en Microsoft con Cmd+V.",
                            )
                        } else {
                            tr(
                                cx,
                                "Code copied. Paste it into Microsoft with Ctrl+V.",
                                "Código copiado. Pégalo en Microsoft con Ctrl+V.",
                            )
                        }
                    } else {
                        tr(
                            cx,
                            "Finish signing in on the Microsoft page, then return here.",
                            "Completa el inicio de sesión en la página de Microsoft y vuelve aquí.",
                        )
                    }))
                    .when_some(code.clone(), |view, code| {
                        view.child(
                            div()
                                .id("device-user-code")
                                .role(Role::Label)
                                .aria_label(code.clone())
                                .text_size(crate::ui::typography::xxl())
                                .child(code),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .gap_3()
                            .child(button(
                                "open-verification",
                                crate::i18n::text(cx, "Abrir Microsoft"),
                                false,
                                move |_: &mut Self, _, cx| cx.open_url(&uri),
                                cx,
                            ))
                            .when_some(code, |view, code| {
                                view.child(button(
                                    "copy-device-code",
                                    crate::i18n::text(cx, "Copiar código"),
                                    false,
                                    move |_: &mut Self, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code.clone(),
                                        ))
                                    },
                                    cx,
                                ))
                            }),
                    ),
            );
        }
        let mut controls = div().flex().gap_3().flex_wrap();
        if self.busy {
            // Never allow logout/refresh concurrently with an active login.
            controls = controls.child(button(
                "cancel-login",
                crate::i18n::text(cx, "Cancelar"),
                false,
                |this: &mut Self, _, cx| this.cancel(cx),
                cx,
            ));
        } else {
            controls = controls
                .child(crate::ui::button::accent_button(
                    "login",
                    crate::i18n::text(cx, "Añadir cuenta"),
                    false,
                    |this: &mut Self, _, cx| this.login(cx),
                    cx,
                ))
                .child(button(
                    "login-with-code",
                    tr(cx, "Sign in with a code", "Iniciar sesión con código"),
                    false,
                    |this: &mut Self, _, cx| this.start_login(true, cx),
                    cx,
                ))
                .child(button(
                    "refresh-account",
                    crate::i18n::text(cx, "Actualizar"),
                    false,
                    |this: &mut Self, _, cx| this.reload(cx),
                    cx,
                ));
        }
        view = view.child(controls);
        if let Some(message) = &self.message {
            view = view.child(crate::ui::motion::notice(
                message,
                div()
                    .id("account-status")
                    .role(Role::Label)
                    .aria_label(crate::i18n::text(cx, message.as_str()))
                    .text_color(rgb(palette.muted))
                    .child(crate::i18n::text(cx, message.as_str())),
                cx,
            ));
        }
        if let Some(error) = &self.error {
            view = view.child(crate::ui::motion::notice(
                error,
                div()
                    .id("account-error")
                    .role(Role::Label)
                    .aria_label(crate::i18n::text(cx, error.as_str()))
                    .text_color(rgb(palette.danger))
                    .child(crate::i18n::text(cx, error.as_str())),
                cx,
            ));
        }
        view
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn browser_opens_automatically_and_code_fallback_copies_only_its_code(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        let paths = noxmera_core::LauncherPaths::new(root.path());
        let store = AccountStore::new(paths);
        let revision = store.load().unwrap().revision;
        cx.update(|cx| {
            cx.set_global(crate::theme::Theme::default_at(root.path()));
            cx.write_to_clipboard(ClipboardItem::new_string("existing clipboard".into()));
        });
        let view = cx.open_window(gpui::size(gpui::px(640.), gpui::px(440.)), |_, cx| {
            Accounts::fixture(store, NetworkRuntime::new().unwrap(), cx)
        });
        let browser =
            "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize?state=FAKE";
        view.update(cx, |this, _, cx| {
            this.show_login(None, browser.into(), revision.clone(), cx);
            this.busy = true;
            assert!(this.prompt.as_ref().unwrap().code.is_none());
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "existing clipboard"
            );
        })
        .unwrap();
        assert_eq!(cx.opened_url().as_deref(), Some(browser));
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        view.update(cx, |this, _, cx| {
            this.show_login(
                Some("TEST-CODE".into()),
                "https://microsoft.com/devicelogin".into(),
                revision,
                cx,
            );
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().unwrap(),
                "TEST-CODE"
            );
        })
        .unwrap();
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://microsoft.com/devicelogin")
        );
        cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        view.update(cx, |this, _, cx| this.cancel(cx)).unwrap();
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert!(this.prompt.is_none());
            assert!(!this.busy);
            assert!(this.error.is_none());
        })
        .unwrap();
    }
}
