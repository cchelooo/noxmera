use super::*;
use gpui::{TestAppContext, VisualTestContext, WindowHandle};
use noxmera_core::LauncherPaths;
use std::{cell::Cell, rc::Rc};

fn low(games: usize) -> Low {
    Low {
        shortage: Shortage {
            free: 3277,
            needs: 6041,
            seen: true,
        },
        games: (0..games)
            .map(|index| Game {
                name: format!("COBBLEVERSE - Pokemon Adventure [Cobblemon] {index}"),
                icon: None,
                loader: Some("fabric".into()),
                used: 6144,
            })
            .collect(),
    }
}
fn show(
    root: &std::path::Path,
    size: gpui::Size<gpui::Pixels>,
    low: Low,
    cx: &mut TestAppContext,
) -> (WindowHandle<LowMemory>, Rc<Cell<bool>>) {
    cx.update(|cx| {
        cx.set_global(theme::Theme::default_at(root));
        cx.set_global(crate::settings::Preferences(LauncherSettings::default()));
    });
    let launched = Rc::new(Cell::new(false));
    let flag = launched.clone();
    let store = InstanceStore::new(LauncherPaths::new(root));
    let window = cx.open_window(size, move |_, cx| {
        let launch = Box::new(move |_: &mut App| flag.set(true));
        LowMemory::new(store, Default::default(), "Pack".into(), low, launch, cx)
    });
    draw(window, cx);
    (window, launched)
}
fn draw(window: WindowHandle<LowMemory>, cx: &mut TestAppContext) {
    cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
        .unwrap();
}
fn click(window: WindowHandle<LowMemory>, selector: &'static str, cx: &mut TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let bounds = visual.debug_bounds(selector).unwrap();
    visual.simulate_click(bounds.center(), Default::default());
    cx.run_until_parked();
}

#[gpui::test]
fn opening_anyway_starts_the_game_and_cancelling_does_not(cx: &mut TestAppContext) {
    for (selector, starts) in [("low-memory-open", true), ("low-memory-cancel", false)] {
        let root = tempfile::tempdir().unwrap();
        let size = gpui::size(px(520.), px(340.));
        let (window, launched) = show(root.path(), size, low(1), cx);
        click(window, selector, cx);
        assert_eq!(launched.get(), starts);
        assert!(window.update(cx, |_, _, _| ()).is_err(), "it closes");
        let settings = LauncherSettings::load(root.path()).unwrap();
        assert!(settings.warn_low_memory);
    }
}
#[gpui::test]
fn it_can_be_hidden_for_good(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let size = gpui::size(px(520.), px(340.));
    let (window, launched) = show(root.path(), size, low(0), cx);
    click(window, "low-memory-hide", cx);
    click(window, "low-memory-cancel", cx);
    assert!(!launched.get());
    let settings = LauncherSettings::load(root.path()).unwrap();
    assert!(!settings.warn_low_memory);
    let shown = cx.update(|cx| cx.global::<crate::settings::Preferences>().0.clone());
    assert!(!shown.warn_low_memory);
    let store = InstanceStore::new(LauncherPaths::new(root.path()));
    assert_eq!(check(&store, &Default::default(), "Pack"), None);
}
#[gpui::test]
fn freeing_memory_is_told_and_the_buttons_stay_in_a_small_window(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let size = gpui::size(px(400.), px(280.));
    let (window, launched) = show(root.path(), size, low(6), cx);
    let inside = |cx: &mut TestAppContext| {
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        for selector in ["low-memory-hide", "low-memory-cancel", "low-memory-open"] {
            let bounds = visual.debug_bounds(selector).unwrap();
            assert!(bounds.right() <= size.width, "{selector}: {bounds:?}");
            assert!(bounds.bottom() <= size.height, "{selector}: {bounds:?}");
        }
    };
    inside(cx);
    window
        .update(cx, |this, _, cx| {
            this.show(None, cx);
            assert!(this.enough);
        })
        .unwrap();
    draw(window, cx);
    inside(cx);
    // Something else took it again.
    window
        .update(cx, |this, _, cx| {
            this.show(Some(low(1)), cx);
            assert!(!this.enough && this.low.games.len() == 1);
        })
        .unwrap();
    draw(window, cx);
    click(window, "low-memory-open", cx);
    assert!(launched.get());
}
