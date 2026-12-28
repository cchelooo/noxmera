//! The monochrome logo in the theme's colors: one current palette, one worker and explicit
//! GPU image eviction on replacement. The color logo is an embedded PNG, so with it nothing
//! is rendered: the artwork and what is left of rendering it take ~1.3 MiB at rest.
use crate::{logo_art, theme};
use gpui::{App, AppContext, Context, Entity, Global, Task};
use std::sync::Arc;

#[derive(Default)]
pub struct Artwork(pub Option<Arc<logo_art::Artwork>>);
impl Global for Artwork {}
struct Owner {
    loader: Entity<Loader>,
}
impl Global for Owner {}
struct Loader {
    /// `None` while the color logo is in use.
    wanted: Option<logo_art::Colors>,
    task: Option<Task<()>>,
    renderer: gpui::SvgRenderer,
}
pub fn colors(cx: &App) -> logo_art::Colors {
    if !cx.has_global::<theme::Theme>() {
        return logo_art::DARK;
    }
    let p = theme::palette(cx);
    logo_art::Colors {
        background: p.background,
        text: p.text,
        surface: p.panel,
    }
}
pub fn init(cx: &mut App) {
    cx.set_global(Artwork::default());
    let renderer = cx.svg_renderer().clone();
    let loader = cx.new(|cx| {
        cx.observe_global::<theme::Theme>(|this: &mut Loader, cx| this.changed(false, cx))
            .detach();
        Loader {
            wanted: None,
            task: None,
            renderer,
        }
    });
    loader.update(cx, |this, cx| this.changed(false, cx));
    cx.set_global(Owner { loader });
}
/// Settings shows the monochrome logo before it is applied. The next theme change decides
/// whether the artwork stays.
pub fn preview(cx: &mut App) {
    if let Some(owner) = cx.try_global::<Owner>() {
        let loader = owner.loader.clone();
        loader.update(cx, |this, cx| this.changed(true, cx));
    }
}
impl Loader {
    fn changed(&mut self, preview: bool, cx: &mut Context<Self>) {
        let monochrome = preview
            || cx
                .try_global::<theme::Theme>()
                .is_some_and(|theme| theme.logo == theme::LogoMode::Monochrome);
        let wanted = monochrome.then(|| colors(cx));
        if self.wanted == wanted {
            return;
        }
        self.wanted = wanted;
        match wanted {
            Some(colors) if self.task.is_none() => self.start(colors, cx),
            // The running job starts over with these colors when it ends.
            Some(_) => {}
            None => publish(None, cx),
        }
    }
    fn start(&mut self, colors: logo_art::Colors, cx: &mut Context<Self>) {
        let renderer = self.renderer.clone();
        let work = cx
            .background_executor()
            .spawn(async move { logo_art::bake(colors, &renderer) });
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.task = None;
                if this.wanted == Some(colors) {
                    match result {
                        Ok(art) => publish(Some(Arc::new(art)), cx),
                        Err(error) => log::warn!("Could not render theme logo: {error}"),
                    }
                } else if let Some(latest) = this.wanted {
                    this.start(latest, cx);
                }
            });
        }));
    }
}

fn publish(art: Option<Arc<logo_art::Artwork>>, cx: &mut App) {
    let old = cx.global::<Artwork>().0.clone();
    if old.is_none() && art.is_none() {
        return;
    }
    cx.set_global(Artwork(art));
    for image in old.iter().flat_map(|old| old.ui.values()) {
        crate::images::release(image.clone(), cx);
    }
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{IntoElement, prelude::*, px};

    #[gpui::test]
    fn rapid_theme_changes_keep_latest_palette_and_evict_the_old_texture(
        cx: &mut gpui::TestAppContext,
    ) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            let mut theme = theme::Theme::default_at(root.path());
            theme.logo = theme::LogoMode::Monochrome;
            cx.set_global(theme);
            init(cx);
        });
        cx.run_until_parked();
        let old = cx.read(|cx| cx.global::<Artwork>().0.clone().unwrap());
        assert_eq!(old.colors, logo_art::DARK);
        let window = cx.add_empty_window();
        window.draw(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(128.), px(128.)),
            |_, _| {
                gpui::div()
                    .flex()
                    .size_full()
                    .child(gpui::img(old.ui[&18].clone()).size(px(18.)))
                    .into_any_element()
            },
        );
        window.update(|window, _| assert!(window.has_image_atlas_entry(&old.ui[&18])));
        // 18 and 32 px, the sizes the interface draws, at scales 1 and 2.
        for edge in [18, 32, 36, 64] {
            assert_eq!(
                old.ui[&edge].as_bytes(0).unwrap().len(),
                edge as usize * edge as usize * 4
            );
        }
        for index in 0..12 {
            window.cx.update(|cx| {
                let mut theme = cx.global::<theme::Theme>().clone();
                let mut palette = theme::colors(theme::ThemeMode::Light);
                palette.background = 0x102030 + index;
                palette.text = 0xf0e0d0;
                palette.panel = 0x304050;
                theme.custom = Some(theme::NamedTheme {
                    name: "Test".into(),
                    palette,
                });
                cx.set_global(theme);
            });
        }
        window.cx.run_until_parked();
        let latest = window
            .cx
            .read(|cx| cx.global::<Artwork>().0.clone().unwrap());
        assert_eq!(latest.colors.background, 0x10203b);
        assert_eq!(latest.colors.text, 0xf0e0d0);
        assert_ne!(latest.ui[&18].id, old.ui[&18].id);
        assert_eq!(latest.colors.surface, 0x304050);
        window.update(|window, _| assert!(!window.has_image_atlas_entry(&old.ui[&18])));
        // The small sizes blend the thin shapes; the largest one keeps every plain color.
        let largest = latest.ui.values().next_back().unwrap();
        let pixels = largest.as_bytes(0).unwrap().as_chunks::<4>().0;
        for color in [
            latest.colors.background,
            latest.colors.text,
            latest.colors.surface,
        ] {
            let bgra = [color as u8, (color >> 8) as u8, (color >> 16) as u8, 255];
            let near = |pixel: &[u8; 4]| pixel.iter().zip(bgra).all(|(a, b)| a.abs_diff(b) <= 4);
            assert!(pixels.iter().any(near), "{color:06x}");
        }
        assert!(pixels.iter().any(|pixel| pixel[3] == 0));
        #[cfg(target_os = "windows")]
        assert_eq!(latest.icons.len(), logo_art::SIZES.len());
    }

    #[gpui::test]
    fn the_color_logo_keeps_no_artwork_except_for_a_preview(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            cx.set_global(theme::Theme::default_at(root.path()));
            init(cx);
        });
        cx.run_until_parked();
        let ready = |cx: &gpui::TestAppContext| cx.read(|cx| cx.global::<Artwork>().0.is_some());
        assert!(!ready(cx));
        cx.update(preview);
        cx.run_until_parked();
        assert!(ready(cx));
        // Any theme change without the monochrome logo ends the preview.
        cx.update(|cx| cx.global_mut::<theme::Theme>().mode = theme::ThemeMode::Light);
        cx.run_until_parked();
        assert!(!ready(cx));
        cx.update(|cx| cx.global_mut::<theme::Theme>().logo = theme::LogoMode::Monochrome);
        cx.run_until_parked();
        assert!(ready(cx));
    }
}
