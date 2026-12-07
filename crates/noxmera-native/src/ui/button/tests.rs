use super::*;
use crate::{
    theme::{self, Theme, ThemeMode},
    ui::input::TextInput,
    ui::select::{OptionItem, Select},
};
use gpui::{Entity, Render};

#[test]
fn button_labels_remove_ellipsis_without_changing_inner_punctuation() {
    for (label, expected) in [
        ("Export sync...", "Export sync"),
        ("Buscar…", "Buscar"),
        ("Manage Java…  ", "Manage Java"),
        ("Version 1.2.3", "Version 1.2.3"),
    ] {
        assert_eq!(label_without_ellipsis(label).as_ref(), expected);
    }
}
struct Probe {
    input: Entity<TextInput>,
    select: Entity<Select>,
    compact: bool,
}
impl Render for Probe {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let normal = button("plain", "Button", false, |_, _, _| {}, cx)
            .debug_selector(|| "probe-plain".into());
        let active = accent_button("action", "Action", false, |_, _, _| {}, cx)
            .debug_selector(|| "probe-action".into());
        let disabled = accent_button("disabled", "Disabled", true, |_, _, _| {}, cx)
            .debug_selector(|| "probe-disabled".into());
        div()
            .size_full()
            .flex()
            .items_start()
            .p_4()
            .text_size(px(19.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(90.))
                            .debug_selector(|| "probe-input".into())
                            .child(self.input.clone()),
                    )
                    .child(
                        div()
                            .w(px(120.))
                            .debug_selector(|| "probe-select".into())
                            .child(self.select.clone()),
                    )
                    .child(normal.when(self.compact, |b| b.h(px(32.))))
                    .child(active.when(self.compact, |b| b.h(px(32.))))
                    .child(disabled.when(self.compact, |b| b.h(px(32.)))),
            )
    }
}
#[gpui::test]
fn shared_controls_align_and_accent_hover_uses_the_theme_while_disabled_stays_still(
    cx: &mut gpui::TestAppContext,
) {
    let temp = tempfile::tempdir().unwrap();
    cx.update(|cx| {
        cx.set_global(Theme::default_at(temp.path()));
        crate::ui::input::init(cx);
    });
    let view = cx.open_window(gpui::size(px(760.), px(300.)), |_, cx| {
        let select = cx.new(|cx| Select::without_search("Probe", cx));
        select.update(cx, |select, cx| {
            select.set_items(
                vec![OptionItem::new("one".into(), "Choice".into())],
                Some("one".into()),
                cx,
            )
        });
        Probe {
            input: cx.new(|cx| TextInput::new("Input", 32, cx)),
            select,
            compact: false,
        }
    });
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        for custom in [false, true] {
            cx.update(|cx| {
                let theme = cx.global_mut::<Theme>();
                theme.mode = mode;
                theme.custom = custom.then(|| {
                    let mut palette = theme::colors(mode);
                    palette.action_hover = 0x56344c;
                    theme::NamedTheme {
                        name: "Test".into(),
                        palette,
                    }
                });
            });
            cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
            let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
            let input = visual.debug_bounds("probe-input").unwrap();
            for id in [
                "probe-select",
                "probe-plain",
                "probe-action",
                "probe-disabled",
            ] {
                let bounds = visual.debug_bounds(id).unwrap();
                assert_eq!(bounds.size.height, px(40.));
                assert_eq!(bounds.top(), input.top());
            }
            let action = visual.debug_bounds("probe-action").unwrap();
            visual.simulate_mouse_move(action.center(), None, Default::default());
            cx.update_window(view.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                let p = theme::palette(cx);
                assert!(
                    window
                        .painted_quads()
                        .iter()
                        .any(|q| q.background == gpui::solid_background(rgb(p.action_hover)))
                );
                assert!(
                    !window
                        .painted_quads()
                        .iter()
                        .any(|q| q.background == gpui::solid_background(rgb(p.hover)))
                );
            })
            .unwrap();
            let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
            let disabled = visual.debug_bounds("probe-disabled").unwrap();
            visual.simulate_mouse_move(disabled.center(), None, Default::default());
            cx.update_window(view.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                let p = theme::palette(cx);
                assert!(
                    !window
                        .painted_quads()
                        .iter()
                        .any(|q| q.background == gpui::solid_background(rgb(p.action_hover)))
                );
                assert!(
                    window
                        .painted_quads()
                        .iter()
                        .any(|q| q.background == gpui::solid_background(rgb(p.action_bg)))
                );
            })
            .unwrap();
        }
    }
    view.update(cx, |this, _, cx| {
        this.compact = true;
        this.select
            .update(cx, |select, cx| select.set_compact(true, cx));
        cx.notify();
    })
    .unwrap();
    cx.update_window(view.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
    let mut visual = gpui::VisualTestContext::from_window(view.into(), cx);
    for id in [
        "probe-select",
        "probe-plain",
        "probe-action",
        "probe-disabled",
    ] {
        assert_eq!(visual.debug_bounds(id).unwrap().size.height, px(32.));
    }
}
