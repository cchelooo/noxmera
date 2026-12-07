//! Static, click-through artwork behind the instance library; one image at a time.
use chrono::{Datelike, NaiveDate};
use gpui::{
    App, Bounds, Div, Entity, Pixels, Resource, RetainAllImageCache, canvas, div, point,
    prelude::*, px, size,
};
use noxmera_core::launcher_settings::{CatPack, CatScale, CatSettings};

macro_rules! artwork {
    ($($name:literal),* $(,)?) => {
        &[$((concat!("catpacks/", $name, ".png"),
            include_bytes!(concat!("../../../static/catpacks/", $name, ".png")).as_slice())),*]
    };
}
// Each pack uses the same normal/birthday/Halloween/Christmas order.
pub const ASSETS: &[(&str, &[u8])] = artwork![
    "kitteh",
    "kitteh-bday",
    "kitteh-spooky",
    "kitteh-xmas",
    "rory",
    "rory-bday",
    "rory-spooky",
    "rory-xmas",
    "rory-flat",
    "rory-flat-bday",
    "rory-flat-spooky",
    "rory-flat-xmas",
    "teawie",
    "teawie-bday",
    "teawie-spooky",
    "teawie-xmas",
];

fn variant_for(date: NaiveDate) -> usize {
    let near = |month, day, distance: u64| {
        date.signed_duration_since(NaiveDate::from_ymd_opt(date.year(), month, day).unwrap())
            .num_days()
            .unsigned_abs()
            <= distance
    };
    // Same date ranges and priority as Prism's built-in packs.
    if near(12, 25, 4) {
        3
    } else if near(10, 31, 4) {
        2
    } else if near(11, 1, 12) {
        1
    } else {
        0
    }
}
fn asset_for(pack: &CatPack, date: NaiveDate) -> &'static str {
    let variant = variant_for(date);
    let pack = CatPack::ALL
        .iter()
        .position(|candidate| candidate == pack)
        .unwrap_or(0);
    ASSETS[pack * 4 + variant].0
}

fn image_bounds(
    viewport: Bounds<Pixels>,
    natural: gpui::Size<f32>,
    scale: CatScale,
) -> Bounds<Pixels> {
    let available = size(
        f32::from(viewport.size.width),
        f32::from(viewport.size.height),
    );
    let extent = if scale == CatScale::Stretch {
        available
    } else {
        let factor = (available.width / natural.width).min(available.height / natural.height);
        let factor = if scale == CatScale::Fit {
            factor.min(1.)
        } else {
            factor
        };
        size(natural.width * factor, natural.height * factor)
    };
    let extent = size(px(extent.width.max(0.)), px(extent.height.max(0.)));
    Bounds::new(
        point(
            viewport.right() - extent.width,
            viewport.bottom() - extent.height,
        ),
        extent,
    )
}

pub struct CatBackground {
    date: NaiveDate,
    asset: Option<String>,
    cache: Option<Entity<RetainAllImageCache>>,
}
impl Default for CatBackground {
    fn default() -> Self {
        Self {
            date: chrono::Local::now().date_naive(),
            asset: None,
            cache: None,
        }
    }
}
impl CatBackground {
    pub fn clear(&mut self, window: &mut gpui::Window, cx: &mut App) {
        if let Some(cache) = self.cache.take() {
            cache.update(cx, |cache, cx| cache.clear(window, cx));
        }
        self.asset = None;
    }

    pub fn render(
        &mut self,
        settings: &CatSettings,
        window: &mut gpui::Window,
        cx: &mut App,
    ) -> Option<Div> {
        if !settings.enabled || settings.opacity == 0 {
            self.clear(window, cx);
            return None;
        }
        let asset = if let CatPack::Custom(name) = &settings.pack {
            cx.try_global::<crate::appearance_packs::CustomPacks>()
                .and_then(|packs| packs.cats.get(name))
                .and_then(|images| {
                    images
                        .get(
                            ["cat.png", "cat-bday.png", "cat-spooky.png", "cat-xmas.png"]
                                [variant_for(self.date)],
                        )
                        .or_else(|| images.get("cat.png"))
                })
                .cloned()
        } else {
            Some(asset_for(&settings.pack, self.date).to_owned())
        };
        let Some(asset) = asset else {
            self.clear(window, cx);
            return None;
        };
        if self.asset.as_ref() != Some(&asset) {
            self.clear(window, cx);
            self.asset = Some(asset.clone());
            self.cache = Some(RetainAllImageCache::new(cx));
        }
        let cache = self.cache.as_ref().unwrap().clone();
        let scale = settings.scale;
        Some(
            div()
                .absolute()
                .inset_0()
                .opacity(f32::from(settings.opacity.min(100)) / 100.)
                .debug_selector(|| "cat-background".into())
                .child(
                    canvas(
                        move |bounds, window, cx| {
                            let resource = Resource::Embedded(asset.clone().into());
                            let image = cache
                                .update(cx, |cache, cx| cache.load(&resource, window, cx))?
                                .ok()?;
                            let natural = image.size(0);
                            let target = image_bounds(
                                bounds,
                                size(natural.width.0 as f32, natural.height.0 as f32),
                                scale,
                            );
                            Some((target, image))
                        },
                        |bounds, loaded, window, _| {
                            if let Some((target, image)) = loaded {
                                let _ = window.paint_image(
                                    bounds,
                                    target,
                                    Default::default(),
                                    image,
                                    0,
                                    false,
                                );
                            }
                        },
                    )
                    .size_full(),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AssetSource;

    #[derive(Default)]
    struct CacheLoader {
        background: CatBackground,
        settings: CatSettings,
    }
    impl gpui::Render for CacheLoader {
        fn render(
            &mut self,
            window: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            div()
                .relative()
                .size_full()
                .children(self.background.render(&self.settings, window, cx))
        }
    }

    #[test]
    fn original_artwork_and_seasonal_boundaries_match_each_pack() {
        for pack in CatPack::ALL {
            let prefix = format!("catpacks/{}", pack.key().replace('_', "-"));
            for (month, day, suffix) in [
                (1, 1, ""),
                (10, 19, ""),
                (10, 20, "-bday"),
                (10, 26, "-bday"),
                (10, 27, "-spooky"),
                (11, 4, "-spooky"),
                (11, 5, "-bday"),
                (11, 13, "-bday"),
                (11, 14, ""),
                (12, 20, ""),
                (12, 21, "-xmas"),
                (12, 29, "-xmas"),
                (12, 30, ""),
            ] {
                let date = NaiveDate::from_ymd_opt(2026, month, day).unwrap();
                assert_eq!(asset_for(&pack, date), format!("{prefix}{suffix}.png"));
            }
        }
        for (path, bytes) in ASSETS {
            assert_eq!(
                crate::assets::Assets::default()
                    .load(path)
                    .unwrap()
                    .unwrap()
                    .as_ref(),
                *bytes
            );
            let image = image::load_from_memory(bytes).unwrap().into_rgba8();
            assert!(image.width() <= 1024 && image.height() <= 1024, "{path}");
            assert!(image.pixels().any(|pixel| pixel[3] == 0), "{path}");
            assert!(image.pixels().any(|pixel| pixel[3] > 0), "{path}");
        }
    }

    #[test]
    fn scaling_is_anchored_inside_the_viewport_and_fit_does_not_enlarge() {
        let viewport = Bounds::new(point(px(10.), px(20.)), size(px(600.), px(400.)));
        for (scale, expected) in [
            (CatScale::Fit, size(px(400.), px(200.))),
            (CatScale::Fill, size(px(600.), px(300.))),
            (CatScale::Stretch, viewport.size),
        ] {
            let target = image_bounds(viewport, size(400., 200.), scale);
            assert_eq!(target.size, expected);
            assert_eq!(target.right(), viewport.right());
            assert_eq!(target.bottom(), viewport.bottom());
            assert!(target.left() >= viewport.left() && target.top() >= viewport.top());
        }
        for extent in [size(px(70.), px(35.)), size(px(0.), px(0.))] {
            let viewport = Bounds::new(point(px(0.), px(0.)), extent);
            for scale in [CatScale::Fit, CatScale::Fill, CatScale::Stretch] {
                assert_eq!(image_bounds(viewport, size(400., 200.), scale).size, extent);
            }
        }
    }

    #[gpui::test]
    fn disabling_and_switching_packs_releases_the_previous_image_cache(
        cx: &mut gpui::TestAppContext,
    ) {
        let handle = cx.open_window(size(px(400.), px(300.)), |_, _| CacheLoader::default());
        let draw = |cx: &mut gpui::TestAppContext| {
            cx.update_window(handle.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
        };
        draw(cx);
        handle
            .read_with(cx, |view, _| assert!(view.background.cache.is_none()))
            .unwrap();
        handle
            .update(cx, |view, _, _| view.settings.enabled = true)
            .unwrap();
        draw(cx);
        let first = handle
            .read_with(cx, |view, cx| {
                let cache = view.background.cache.as_ref().unwrap().clone();
                assert_eq!(cache.read(cx).len(), 1);
                cache
            })
            .unwrap();
        handle
            .update(cx, |view, _, _| view.settings.pack = CatPack::Teawie)
            .unwrap();
        draw(cx);
        let second = handle
            .read_with(cx, |view, cx| {
                assert!(first.read(cx).is_empty());
                let cache = view.background.cache.as_ref().unwrap().clone();
                assert_ne!(first.entity_id(), cache.entity_id());
                cache
            })
            .unwrap();
        handle
            .update(cx, |view, _, _| view.settings.opacity = 0)
            .unwrap();
        draw(cx);
        handle
            .read_with(cx, |view, cx| {
                assert!(view.background.cache.is_none());
                assert!(second.read(cx).is_empty());
            })
            .unwrap();
        handle
            .update(cx, |view, _, _| view.settings.opacity = 100)
            .unwrap();
        draw(cx);
        handle
            .update(cx, |view, _, _| view.settings.enabled = false)
            .unwrap();
        draw(cx);
        handle
            .read_with(cx, |view, _| assert!(view.background.cache.is_none()))
            .unwrap();
        cx.update_window(handle.into(), |_, window, _| window.remove_window())
            .unwrap();
        drop(first);
        drop(second);
        cx.run_until_parked();
    }
}
