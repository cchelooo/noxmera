//! Account management shared by Settings and the main account entry point.
use super::*;
use gpui::{Div, img, px};

fn text(cx: &gpui::App, en: &str, es: &str) -> gpui::SharedString {
    if crate::i18n::is_english(cx) {
        en.to_owned().into()
    } else {
        es.to_owned().into()
    }
}
fn account_action(
    id: (&'static str, usize),
    label: gpui::SharedString,
    disabled: bool,
    width: f32,
    action: impl Fn(&mut Accounts, &mut Window, &mut Context<Accounts>) + 'static,
    cx: &mut Context<Accounts>,
) -> gpui::Stateful<Div> {
    crate::ui::button::control(id, label.clone(), disabled, action, cx)
        .debug_selector(move || format!("{}-{}", id.0, id.1))
        .w(px(width))
        .min_w_0()
        .h(px(36.))
        .px_2()
        .py_0()
        .flex()
        .items_center()
        .justify_center()
        .text_size(crate::ui::typography::sm())
        .child(
            div()
                .debug_selector(move || format!("{}-label-{}", id.0, id.1))
                .min_w_0()
                .truncate()
                .child(label),
        )
}
impl Accounts {
    pub(super) fn ensure_fallback_head(&mut self) {
        if self.fallback_head.is_none() {
            let face =
                image::imageops::crop_imm(&crate::skin_render::fallback(), 8, 8, 8, 8).to_image();
            let face = image::imageops::resize(&face, 64, 64, image::imageops::FilterType::Nearest);
            self.fallback_head = Some(Arc::new(RenderImage::new([image::Frame::new(
                crate::skin_render::bgra(face),
            )])));
        }
    }
    pub(super) fn render_rows(&mut self, cx: &mut Context<Self>) -> Div {
        let p = theme::palette(cx);
        self.ensure_fallback_head();
        let mut root = div().w_full().min_w_0().flex().flex_col().gap_3().child(
            div()
                .text_size(crate::ui::typography::sm())
                .text_color(rgb(p.muted))
                .child(text(
                    cx,
                    "Choose the account used for new launches.",
                    "Elige la cuenta para los próximos lanzamientos.",
                )),
        );
        if let Some(current) = &self.current {
            for (index, account) in current.saved.iter().enumerate() {
                let active = current
                    .summary
                    .as_ref()
                    .is_some_and(|p| p.uuid == account.uuid);
                let activate = account.uuid.clone();
                let validate = account.uuid.clone();
                let logout = account.uuid.clone();
                let uuid = account.uuid.clone();
                let head = self
                    .heads
                    .get(&account.skin_url)
                    .cloned()
                    .or_else(|| self.fallback_head.clone())
                    .unwrap();
                let duration = account
                    .seconds
                    .map(|seconds| {
                        if seconds < 60 {
                            format!("{seconds} s")
                        } else {
                            crate::ui::panels::format_duration(seconds, true)
                        }
                    })
                    .unwrap_or_else(|| {
                        if current.time_error.is_some() {
                            text(cx, "Unavailable", "No disponible").to_string()
                        } else {
                            "0 s".into()
                        }
                    });
                let info = div()
                    .flex_1()
                    .min_w(px(128.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .map(crate::ui::typography::title(
                                crate::ui::typography::DISPLAY_LABEL,
                                16.,
                                cx,
                            ))
                            .child(account.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(crate::ui::typography::sm())
                            .text_color(rgb(p.muted))
                            .child(format!(
                                "{}: {duration}",
                                text(cx, "Total time played", "Tiempo total jugado")
                            )),
                    )
                    .child(
                        crate::ui::button::control(
                            ("copy-account-uuid", index),
                            text(cx, "Copy UUID", "Copiar UUID"),
                            false,
                            move |_: &mut Self, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(uuid.clone()))
                            },
                            cx,
                        )
                        .p_0()
                        .debug_selector(move || format!("copy-account-uuid-{index}"))
                        .border_0()
                        .bg(rgb(p.panel))
                        .w_full()
                        .truncate()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.muted))
                        .child(format!("UUID: {}", account.uuid)),
                    );
                let actions = div()
                    .debug_selector(move || format!("account-actions-{index}"))
                    .w(px(344.))
                    .max_w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        account_action(
                            ("activate-account", index),
                            text(
                                cx,
                                if active { "Active" } else { "Use account" },
                                if active { "Activa" } else { "Usar cuenta" },
                            ),
                            self.busy || active,
                            96.,
                            move |this, _, cx| this.activate(activate.clone(), cx),
                            cx,
                        )
                        .text_color(rgb(if active {
                            p.action
                        } else {
                            p.text
                        })),
                    )
                    .child(account_action(
                        ("validate-account", index),
                        crate::i18n::text(cx, "Comprobar sesión"),
                        self.busy,
                        132.,
                        move |this, _, cx| this.validate_account(validate.clone(), cx),
                        cx,
                    ))
                    .child(
                        account_action(
                            ("logout-account", index),
                            crate::i18n::text(cx, "Cerrar sesión"),
                            self.busy,
                            100.,
                            move |this, _, cx| this.logout_account(logout.clone(), cx),
                            cx,
                        )
                        .text_color(rgb(p.danger)),
                    );
                root = root.child(
                    div()
                        .id(("saved-account", index))
                        .debug_selector(move || format!("saved-account-{index}"))
                        .w_full()
                        .min_w_0()
                        .border_1()
                        .border_color(rgb(p.border))
                        .bg(rgb(p.panel))
                        .p_4()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .debug_selector(move || format!("account-head-{index}"))
                                .size(px(64.))
                                .flex_shrink_0()
                                .child(img(head).size_full()),
                        )
                        .child(info)
                        .child(actions),
                );
            }
            if current.saved.is_empty() {
                root = root.child(div().text_size(crate::ui::typography::sm()).child(text(
                    cx,
                    "No saved accounts. Sign in to add one.",
                    "No hay cuentas guardadas. Inicia sesión para añadir una.",
                )));
            }
            if let Some(error) = &current.time_error {
                root = root.child(
                    div()
                        .text_size(crate::ui::typography::xs())
                        .text_color(rgb(p.warning))
                        .child(crate::i18n::shown(cx, &error)),
                );
            }
        }
        root.child(div().text_size(crate::ui::typography::xs()).text_color(rgb(p.muted)).child(text(cx, "Account changes apply immediately. Signing out removes only that saved session.", "Los cambios de cuentas se aplican al instante. Cerrar sesión elimina solo esa sesión guardada.")))
    }
}
