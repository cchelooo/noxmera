//! Real Metal/text rendering without native windows, network or user data.
//! cargo run --release -p noxmera-native --example memory_probe -- /tmp/probe 20
//! The optional final argument is `paths` to draw vector paths too.
//! Measurements describe this fixture, not the full AppKit launcher.
// It borrows the app's source files and uses a small part of each.
#![cfg_attr(target_os = "macos", allow(dead_code))]
#[cfg(target_os = "macos")]
#[path = "../src/appearance_packs.rs"]
mod appearance_packs;
#[cfg(target_os = "macos")]
#[path = "../src/assets.rs"]
mod assets;
#[cfg(target_os = "macos")]
#[path = "../src/cat_background.rs"]
mod cat_background;
#[cfg(target_os = "macos")]
#[path = "../src/instance_icons.rs"]
mod instance_icons;
#[cfg(target_os = "macos")]
#[path = "../src/logo_art.rs"]
mod logo_art;
#[cfg(target_os = "macos")]
#[path = "../src/ui/typography.rs"]
mod typography;

// The shared files above read these app globals; the probe never sets them, so
// minimal stand-ins keep it free of settings, themes and the logo loader.
#[cfg(target_os = "macos")]
mod theme {
    #[derive(Clone, Copy, Default, PartialEq, Eq)]
    pub enum LogoMode {
        #[default]
        Color,
    }
    pub struct Theme {
        pub logo: LogoMode,
    }
    impl gpui::Global for Theme {}
}
#[cfg(target_os = "macos")]
mod logo {
    pub struct Artwork(pub Option<std::sync::Arc<super::logo_art::Artwork>>);
    impl gpui::Global for Artwork {}
}
#[cfg(target_os = "macos")]
mod settings {
    pub struct Preferences(pub noxmera_core::launcher_settings::LauncherSettings);
    impl gpui::Global for Preferences {}
}

#[cfg(target_os = "macos")]
mod probe {
    use super::{assets, typography};
    use gpui::{
        Context, HeadlessAppContext, PathBuilder, Render, RenderImage, Window, canvas, div, img,
        point, prelude::*, px, rgb, size,
    };
    use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice};
    use std::{path::PathBuf, sync::Arc, time::Duration};

    struct Fixture {
        image: Arc<RenderImage>,
        paths: bool,
        stress: bool,
    }
    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .bg(rgb(0x090909))
                .text_color(rgb(0xeeeeee))
                .font_family(typography::BODY)
                .text_size(px(16.))
                .p_6()
                .flex()
                .gap_6()
                .child(
                    div()
                        .w(px(190.))
                        .h_full()
                        .bg(rgb(0x111111))
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(
                            div()
                                .font_family(typography::DISPLAY)
                                .text_size(px(14.))
                                .child("Noxmera"),
                        )
                        .children(
                            [
                                "MINECRAFT",
                                "Instances",
                                "Skins",
                                "CONTENT",
                                "Modrinth",
                                "FILES",
                                "Sync",
                                "LIBRARY",
                            ]
                            .map(|label| div().h(px(32.)).child(label)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(img(self.image.clone()).size(px(32.)))
                                .child("cchelo")
                                .child(assets::icon("icons/signout.svg", 22., 0xffffff, cx)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child("ungrouped ──────────────────────")
                        .child(div().flex().gap_3().children((0..2).map(|i| {
                            div()
                                .w(px(140.))
                                .h(px(140.))
                                .border_1()
                                .border_color(rgb(0x333333))
                                .bg(rgb(0x111111))
                                .p_3()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .child(assets::icon("icons/package.svg", 64., 0xaaaaaa, cx))
                                .child(format!("26.{}", i + 2))
                                .child("26.3 fabric")
                        })))
                        .child(
                            div()
                                .flex()
                                .gap_3()
                                .child(assets::icon("icons/gear.svg", 24., 0xffffff, cx))
                                .child(assets::icon("icons/chevronup.svg", 24., 0xffffff, cx)),
                        )
                        .child(img(self.image.clone()).w(px(128.)).h(px(128.)))
                        .when(self.stress, |element| {
                            element.child(
                                canvas(
                                    |_, _, _| (),
                                    |bounds, _, window, _| {
                                        for i in 0..3000 {
                                            window.paint_quad(gpui::fill(
                                                gpui::Bounds::new(
                                                    bounds.origin
                                                        + point(
                                                            px((i % 100) as f32 * 2.),
                                                            px((i / 100) as f32 * 2.),
                                                        ),
                                                    size(px(2.), px(2.)),
                                                ),
                                                rgb(0x448800 + i),
                                            ));
                                        }
                                    },
                                )
                                .w(px(200.))
                                .h(px(60.)),
                            )
                        })
                        .when(self.paths, |element| {
                            element.child(
                                canvas(
                                    |_, _, _| (),
                                    |bounds, _, window, _| {
                                        let mut path = PathBuilder::fill();
                                        path.move_to(bounds.origin);
                                        path.line_to(bounds.origin + point(px(100.), px(5.)));
                                        path.line_to(bounds.origin + point(px(43.), px(55.)));
                                        path.line_to(bounds.origin);
                                        window.paint_path(path.build().unwrap(), rgb(0x64dd99));
                                    },
                                )
                                .w(px(160.))
                                .h(px(60.)),
                            )
                        }),
                )
        }
    }

    pub fn run() {
        let args: Vec<_> = std::env::args().skip(1).collect();
        let output = PathBuf::from(args.first().expect("output directory required"));
        let hold: u64 = args.get(1).map_or(0, |s| s.parse().expect("hold seconds"));
        assert!(hold <= 60);
        let stress = args.get(2).is_some_and(|s| s == "stress");
        let paths = stress || args.get(2).is_some_and(|s| s == "paths");
        std::fs::create_dir_all(&output).unwrap();
        let platform = gpui_platform::current_platform(true);
        let mut cx = HeadlessAppContext::with_platform(
            platform.text_system(),
            Arc::new(assets::Assets::default()),
            gpui_platform::current_headless_renderer,
        );
        cx.update(|cx| typography::init(cx));
        // Deterministic BGRA checkerboard covers image atlas uploads without remote assets.
        let pixels = image::RgbaImage::from_fn(64, 64, |x, y| {
            image::Rgba(if (x / 8 + y / 8) % 2 == 0 {
                [70, 140, 210, 255]
            } else {
                [180, 80, 40, 255]
            })
        });
        let image = Arc::new(RenderImage::new([image::Frame::new(pixels)]));
        let handle = cx
            .open_window(size(px(960.), px(640.)), |_, cx| {
                cx.new(|_| Fixture {
                    image,
                    paths,
                    stress,
                })
            })
            .unwrap();
        // Same renderer across size changes: tests reuse/resize of intermediate textures.
        for (width, height) in [(960, 640), (720, 480), (1440, 900), (960, 640)] {
            objc2::rc::autoreleasepool(|_| {
                cx.update_window(handle.into(), |_, window, cx| {
                    window.resize(size(px(width as f32), px(height as f32)));
                    window.bounds_changed(cx);
                    window.draw(cx).clear(cx);
                })
                .unwrap();
                cx.run_until_parked();
                cx.update_window(handle.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                })
                .unwrap();
                cx.capture_screenshot(handle.into())
                    .unwrap()
                    .save(output.join(format!("{width}x{height}.png")))
                    .unwrap();
            });
        }
        let allocated = MTLCreateSystemDefaultDevice()
            .expect("Metal device required")
            .currentAllocatedSize();
        let resources = serde_json::json!({
            "metal_device_allocated_bytes": allocated,
            "fixture": if stress { "stress" } else if paths { "paths" } else { "plain" },
            "scope": "offscreen fixture; includes renderer resources, excludes AppKit windows",
        });
        std::fs::write(
            output.join("resources.json"),
            serde_json::to_vec_pretty(&resources).unwrap(),
        )
        .unwrap();
        println!(
            "READY pid={} paths={paths} metal_bytes={allocated}",
            std::process::id()
        );
        std::thread::sleep(Duration::from_secs(hold));
    }
}

#[cfg(target_os = "macos")]
fn main() {
    probe::run();
}
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("This probe currently requires macOS Metal.");
}
