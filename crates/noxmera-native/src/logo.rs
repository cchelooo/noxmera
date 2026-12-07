//! One current palette, one worker and explicit GPU image eviction on replacement.
use crate::{logo_art, theme};
use gpui::{App, AppContext, Context, Entity, Global, Task};
use std::sync::Arc;

#[derive(Default)]
pub struct Artwork(pub Option<Arc<logo_art::Artwork>>);
impl Global for Artwork {}
struct Owner {
    _loader: Entity<Loader>,
}
impl Global for Owner {}
struct Loader {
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
        cx.observe_global::<theme::Theme>(|this: &mut Loader, cx| this.changed(cx))
            .detach();
        Loader {
            wanted: None,
            task: None,
            renderer,
        }
    });
    loader.update(cx, |this, cx| this.changed(cx));
    cx.set_global(Owner { _loader: loader });
}
impl Loader {
    fn changed(&mut self, cx: &mut Context<Self>) {
        let colors = colors(cx);
        if self.wanted == Some(colors) {
            return;
        }
        self.wanted = Some(colors);
        if self.task.is_none() {
            self.start(colors, cx);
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
                        Ok(art) => {
                            let old = cx.global::<Artwork>().0.clone();
                            cx.set_global(Artwork(Some(Arc::new(art))));
                            if let Some(old) = old {
                                crate::images::release(old.header.clone(), cx);
                                for image in old.ui.values() {
                                    crate::images::release(image.clone(), cx);
                                }
                            }
                            cx.refresh_windows();
                        }
                        Err(error) => log::warn!("Could not render theme logo: {error}"),
                    }
                } else if let Some(latest) = this.wanted {
                    this.start(latest, cx);
                }
            });
        }));
    }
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
            cx.set_global(theme::Theme::default_at(root.path()));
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
                    .child(gpui::img(old.header.clone()).size(px(64.)))
                    .child(gpui::img(old.ui[&18].clone()).size(px(18.)))
                    .into_any_element()
            },
        );
        window.update(|window, _| assert!(window.has_image_atlas_entry(&old.header)));
        window.update(|window, _| assert!(window.has_image_atlas_entry(&old.ui[&18])));
        for edge in [18, 23, 27, 32, 36, 40, 48, 64] {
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
        assert_ne!(latest.header.id, old.header.id);
        window.update(|window, _| assert!(!window.has_image_atlas_entry(&old.header)));
        assert_eq!(latest.colors.surface, 0x304050);
        window.update(|window, _| assert!(!window.has_image_atlas_entry(&old.ui[&18])));
        let decoded = image::load_from_memory(&latest.icons[&128])
            .unwrap()
            .into_rgba8();
        for color in [
            latest.colors.background,
            latest.colors.text,
            latest.colors.surface,
        ] {
            let rgb = [(color >> 16) as u8, (color >> 8) as u8, color as u8];
            assert!(
                decoded
                    .pixels()
                    .any(|pixel| pixel.0 == [rgb[0], rgb[1], rgb[2], 255])
            );
        }
        assert!(decoded.pixels().any(|pixel| pixel[3] == 0));
        assert_eq!(latest.icons.len(), logo_art::SIZES.len());
    }
}
