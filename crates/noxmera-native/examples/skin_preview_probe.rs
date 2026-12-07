//! Reproducible CPU-only rotation probe; no account, network or native window.
//! cargo run --locked --release -p noxmera-native --example skin_preview_probe -- target/skin-probe 1000
#[allow(dead_code)]
#[path = "../src/skin_render.rs"]
mod skin_render;

use image::{Rgba, RgbaImage};
use noxmera_core::skins::Model;
use skin_render::Pose;
use std::{hint::black_box, path::PathBuf, time::Instant};

fn main() {
    let output = PathBuf::from(std::env::args().nth(1).expect("output directory"));
    let frames: usize = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "1000".into())
        .parse()
        .expect("frame count");
    assert!(frames > 0);
    std::fs::create_dir_all(&output).unwrap();
    let mut skin = skin_render::fallback();
    // Include patterned opaque and transparent outer layers.
    for (x, y, pixel) in skin.enumerate_pixels_mut() {
        if pixel[3] == 0 && (x + y) % 3 == 0 {
            *pixel = Rgba([x as u8 * 3, y as u8 * 3, 160, 255]);
        }
    }
    let cape = RgbaImage::from_fn(64, 32, |x, y| Rgba([x as u8 * 3, y as u8 * 7, 120, 255]));
    skin.save(output.join("skin.png")).unwrap();
    cape.save(output.join("cape.png")).unwrap();
    for model in [Model::Classic, Model::Slim] {
        let mut timings = Vec::with_capacity(frames);
        let start = Instant::now();
        for frame in 0..frames {
            let pose = Pose {
                yaw: (frame % 360) as f32,
                pitch: (frame as f32 * 0.03).sin() * 60.,
                walk: frame as f32 * 0.18,
                elytra: false,
            };
            let frame_start = Instant::now();
            black_box(skin_render::bgra(skin_render::render(
                &skin,
                Some(&cape),
                model,
                pose,
                256,
                352,
            )));
            timings.push(frame_start.elapsed().as_secs_f64() * 1000.);
        }
        let elapsed = start.elapsed();
        timings.sort_by(f64::total_cmp);
        println!(
            "{model:?}: {frames} frames (raster + BGRA), mean {:.3} ms, p95 {:.3} ms, max {:.3} ms; 60 FPS budget 16.667 ms",
            elapsed.as_secs_f64() * 1000. / frames as f64,
            timings[((frames - 1) as f64 * 0.95).ceil() as usize],
            timings[frames - 1],
        );
        for (index, yaw) in [0., 45., 90., 135., 180., 225., 270., 315.]
            .into_iter()
            .enumerate()
        {
            skin_render::render(
                &skin,
                Some(&cape),
                model,
                Pose {
                    yaw,
                    pitch: 10.5,
                    walk: 1.,
                    elytra: false,
                },
                256,
                352,
            )
            .save(output.join(format!("{}-{index}.png", model.as_str())))
            .unwrap();
            skin_render::render(
                &skin,
                Some(&cape),
                model,
                Pose {
                    yaw,
                    pitch: 10.5,
                    walk: 1.,
                    elytra: true,
                },
                256,
                352,
            )
            .save(output.join(format!("{}-elytra-{index}.png", model.as_str())))
            .unwrap();
        }
    }
}
