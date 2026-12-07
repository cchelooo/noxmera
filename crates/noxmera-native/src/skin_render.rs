//! Small on-demand software rasterizer. No webview, GPU context or idle render loop.
use image::{Rgba, RgbaImage};
use noxmera_core::skins::Model;
#[derive(Clone, Copy)]
pub struct Pose {
    pub yaw: f32,
    pub pitch: f32,
    pub walk: f32,
    pub elytra: bool,
}
impl Default for Pose {
    fn default() -> Self {
        Self {
            yaw: 22.5,
            pitch: 10.5,
            walk: 0.0,
            elytra: false,
        }
    }
}
#[derive(Clone, Copy)]
struct Vertex {
    x: f32,
    y: f32,
    z: f32,
    u: f32,
    v: f32,
}
struct Raster {
    image: RgbaImage,
    depth: Vec<f32>,
    yaw: (f32, f32),
    pitch: (f32, f32),
    scale: f32,
}
impl Raster {
    fn elytra_wing(&mut self, texture: &RgbaImage, mirrored: bool) {
        // Elytra atlas: 10 x 20 x 2, UV (22, 0), with one-unit deformation.
        // Rotate around the shoulder, and reflect geometry for the other wing
        // while retaining the same UVs so the artwork mirrors with it.
        let corners = [
            [-11., 1., 1.],
            [1., 1., 1.],
            [1., -21., 1.],
            [-11., -21., 1.],
            [-11., 1., -3.],
            [1., 1., -3.],
            [1., -21., -3.],
            [-11., -21., -3.],
        ];
        let faces = [
            ([0, 1, 2, 3], [24., 2., 10., 20.], 1.),
            ([5, 4, 7, 6], [36., 2., 10., 20.], 0.72),
            ([4, 0, 3, 7], [22., 2., 2., 20.], 0.78),
            ([1, 5, 6, 2], [34., 2., 2., 20.], 0.85),
            ([4, 5, 1, 0], [24., 0., 10., 2.], 1.),
            ([3, 2, 6, 7], [34., 0., 10., 2.], 0.6),
        ];
        let (s, c) = (std::f32::consts::PI / 12.).sin_cos();
        for (indices, [u, v, w, h], shade) in faces {
            let uv = [[u, v], [u + w, v], [u + w, v + h], [u, v + h]];
            let vertices = std::array::from_fn::<_, 4, _>(|i| {
                let [x, y, z] = corners[indices[i]];
                let (y, z) = (y * c - z * s, y * s + z * c);
                let (x, y) = (x * c - y * s + 5., x * s + y * c + 8.);
                self.project([if mirrored { -x } else { x }, y, z - 2.], uv[i])
            });
            self.triangle(vertices[0], vertices[1], vertices[2], texture, shade);
            self.triangle(vertices[0], vertices[2], vertices[3], texture, shade);
        }
    }
    fn project(&self, p: [f32; 3], uv: [f32; 2]) -> Vertex {
        let (sy, cy) = self.yaw;
        let (sp, cp) = self.pitch;
        let x = p[0] * cy + p[2] * sy;
        let z = -p[0] * sy + p[2] * cy;
        let y = p[1] * cp - z * sp;
        let z = p[1] * sp + z * cp;
        Vertex {
            x: self.image.width() as f32 / 2. + x * self.scale,
            y: self.image.height() as f32 / 2. - y * self.scale,
            z,
            u: uv[0],
            v: uv[1],
        }
    }
    fn triangle(&mut self, a: Vertex, b: Vertex, c: Vertex, texture: &RgbaImage, shade: f32) {
        let edge = |p: Vertex, q: Vertex, x: f32, y: f32| {
            (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x)
        };
        let area = edge(a, b, c.x, c.y);
        if area.abs() < 0.001 {
            return;
        }
        let x0 = a.x.min(b.x).min(c.x).floor().max(0.) as u32;
        let y0 = a.y.min(b.y).min(c.y).floor().max(0.) as u32;
        let x1 = a.x.max(b.x).max(c.x).ceil().min(self.image.width() as f32) as u32;
        let y1 = a.y.max(b.y).max(c.y).ceil().min(self.image.height() as f32) as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                let w0 = edge(b, c, x as f32 + 0.5, y as f32 + 0.5) / area;
                let w1 = edge(c, a, x as f32 + 0.5, y as f32 + 0.5) / area;
                let w2 = 1. - w0 - w1;
                if w0 < -0.0001 || w1 < -0.0001 || w2 < -0.0001 {
                    continue;
                }
                let z = a.z * w0 + b.z * w1 + c.z * w2;
                let index = (y * self.image.width() + x) as usize;
                if z <= self.depth[index] {
                    continue;
                }
                let u = (a.u * w0 + b.u * w1 + c.u * w2)
                    .floor()
                    .clamp(0., texture.width() as f32 - 1.) as u32;
                let v = (a.v * w0 + b.v * w1 + c.v * w2)
                    .floor()
                    .clamp(0., texture.height() as f32 - 1.) as u32;
                let mut pixel = *texture.get_pixel(u, v);
                if pixel[3] < 128 {
                    continue;
                }
                for i in 0..3 {
                    pixel[i] = (pixel[i] as f32 * shade) as u8;
                }
                pixel[3] = 255;
                self.image.put_pixel(x, y, pixel);
                self.depth[index] = z;
            }
        }
    }
    fn cube(
        &mut self,
        texture: &RgbaImage,
        center: [f32; 3],
        size: [f32; 3],
        uv: [f32; 2],
        rotation: [f32; 2],
        inflate: f32,
    ) {
        let [w, h, d] = size;
        let [tw, th, td] = size;
        let [u, v] = uv;
        let x = w / 2. + inflate;
        let y = h / 2. + inflate;
        let z = d / 2. + inflate;
        let corners = [
            [-x, y, z],
            [x, y, z],
            [x, -y, z],
            [-x, -y, z],
            [-x, y, -z],
            [x, y, -z],
            [x, -y, -z],
            [-x, -y, -z],
        ];
        let faces = [
            ([0, 1, 2, 3], [u + td, v + td, tw, th], 1.),
            ([5, 4, 7, 6], [u + td + tw + td, v + td, tw, th], 0.72),
            ([4, 0, 3, 7], [u, v + td, td, th], 0.78),
            ([1, 5, 6, 2], [u + td + tw, v + td, td, th], 0.85),
            ([4, 5, 1, 0], [u + td, v, tw, td], 1.),
            ([3, 2, 6, 7], [u + td + tw, v, tw, td], 0.6),
        ];
        let (s, c) = rotation[0].sin_cos();
        let (sy, cy) = rotation[1].sin_cos();
        for (indices, [u, v, uw, vh], shade) in faces {
            let tex = [[u, v], [u + uw, v], [u + uw, v + vh], [u, v + vh]];
            let vertices = std::array::from_fn::<_, 4, _>(|i| {
                let index = indices[i];
                let uv = tex[i];
                let mut p = corners[index];
                // Rotate limbs around the shoulder/hip, rather than their centre.
                let py = p[1] - h / 2.;
                let pz = p[2];
                p[1] = py * c - pz * s + h / 2.;
                p[2] = py * s + pz * c;
                p = [p[0] * cy + p[2] * sy, p[1], -p[0] * sy + p[2] * cy];
                self.project([p[0] + center[0], p[1] + center[1], p[2] + center[2]], uv)
            });
            self.triangle(vertices[0], vertices[1], vertices[2], texture, shade);
            self.triangle(vertices[0], vertices[2], vertices[3], texture, shade);
        }
    }
}
/// Expand pre-1.8 skins, mirroring the original arm/leg to the left limbs.
pub fn normalize(source: &RgbaImage) -> RgbaImage {
    let mut image = RgbaImage::new(64, 64);
    image::imageops::overlay(&mut image, source, 0, 0);
    if source.height() == 32 {
        for (sx, sy, dx, dy, w, h) in [
            (4, 16, 20, 48, 4, 4),
            (8, 16, 24, 48, 4, 4),
            (0, 20, 24, 52, 4, 12),
            (4, 20, 20, 52, 4, 12),
            (8, 20, 16, 52, 4, 12),
            (12, 20, 28, 52, 4, 12),
            (44, 16, 36, 48, 4, 4),
            (48, 16, 40, 48, 4, 4),
            (40, 20, 40, 52, 4, 12),
            (44, 20, 36, 52, 4, 12),
            (48, 20, 32, 52, 4, 12),
            (52, 20, 44, 52, 4, 12),
        ] {
            for y in 0..h {
                for x in 0..w {
                    image.put_pixel(dx + x, dy + y, *source.get_pixel(sx + w - 1 - x, sy + y));
                }
            }
        }
        // Old skins often filled the unused hat area; Minecraft treats that as absent.
        if (0..16).all(|y| (32..64).all(|x| image.get_pixel(x, y)[3] == 255)) {
            for y in 0..16 {
                for x in 32..64 {
                    image.get_pixel_mut(x, y)[3] = 0;
                }
            }
        }
    }
    for (x0, y0, x1, y1) in [(0, 0, 32, 16), (0, 16, 64, 32), (16, 48, 48, 64)] {
        for y in y0..y1 {
            for x in x0..x1 {
                image.get_pixel_mut(x, y)[3] = 255;
            }
        }
    }
    image
}
pub fn fallback() -> RgbaImage {
    let mut image = RgbaImage::new(64, 64);
    for (x0, y0, x1, y1, color) in [
        (0, 0, 32, 16, [170, 130, 100, 255]),
        (16, 16, 40, 32, [85, 105, 115, 255]),
        (40, 16, 56, 32, [170, 130, 100, 255]),
        (32, 48, 48, 64, [170, 130, 100, 255]),
        (0, 16, 16, 32, [65, 70, 80, 255]),
        (16, 48, 32, 64, [65, 70, 80, 255]),
    ] {
        for y in y0..y1 {
            for x in x0..x1 {
                image.put_pixel(x, y, Rgba(color));
            }
        }
    }
    for x in [10, 13] {
        image.put_pixel(x, 11, Rgba([30, 30, 30, 255]));
    }
    image
}
pub fn render(
    skin: &RgbaImage,
    cape: Option<&RgbaImage>,
    model: Model,
    pose: Pose,
    width: u32,
    height: u32,
) -> RgbaImage {
    let mut r = Raster {
        image: RgbaImage::new(width, height),
        depth: vec![f32::NEG_INFINITY; (width * height) as usize],
        yaw: pose.yaw.to_radians().sin_cos(),
        pitch: pose.pitch.to_radians().sin_cos(),
        scale: (height as f32 / 38.).min(width as f32 / 27.),
    };
    let arm = if model == Model::Slim { 3. } else { 4. };
    let walk = pose.walk.sin() * 0.45;
    let parts = [
        ([0., 12., 0.], [8., 8., 8.], [0., 0.], [32., 0.], 0.),
        ([0., 2., 0.], [8., 12., 4.], [16., 16.], [16., 32.], 0.),
        (
            [-4. - arm / 2., 2., 0.],
            [arm, 12., 4.],
            [40., 16.],
            [40., 32.],
            walk,
        ),
        (
            [4. + arm / 2., 2., 0.],
            [arm, 12., 4.],
            [32., 48.],
            [48., 48.],
            -walk,
        ),
        ([-2., -10., 0.], [4., 12., 4.], [0., 16.], [0., 32.], -walk),
        ([2., -10., 0.], [4., 12., 4.], [16., 48.], [0., 48.], walk),
    ];
    for (center, size, uv, _, swing) in parts {
        r.cube(skin, center, size, uv, [swing, 0.], 0.);
    }
    if let Some(cape) = cape {
        if pose.elytra {
            r.elytra_wing(cape, false);
            r.elytra_wing(cape, true);
        } else {
            // The lower edge tilts away from the back (negative Z), keeping the
            // cape outside the torso and legs as the player turns.
            // Cape atlases put the outward artwork at (1, 1), facing opposite
            // to a skin's front. Rotate the cape locally so that artwork faces
            // outwards, with the lower edge still tilting away from the body.
            r.cube(
                cape,
                [0., 0., -3.1],
                [10., 16., 1.],
                [0., 0.],
                [-0.12, std::f32::consts::PI],
                0.,
            );
        }
    }
    for (center, size, _, uv, swing) in parts {
        r.cube(
            skin,
            center,
            size,
            uv,
            [swing, 0.],
            if size[1] == 8. { 0.5 } else { 0.25 },
        );
    }
    r.image
}
pub fn bgra(mut image: RgbaImage) -> RgbaImage {
    for p in image.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    image
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn elytra_uses_wing_atlas_and_mirrors_both_wings_without_a_cape_panel() {
        let skin = RgbaImage::from_pixel(64, 64, Rgba([255, 0, 0, 255]));
        let mut cape = RgbaImage::new(64, 32);
        for y in 0..22 {
            for x in 22..46 {
                cape.put_pixel(x, y, Rgba([0, 0, 255, 255]));
            }
        }
        for model in [Model::Classic, Model::Slim] {
            let pose = Pose {
                yaw: 180.,
                pitch: 0.,
                elytra: true,
                ..Default::default()
            };
            let wings = render(&skin, Some(&cape), model, pose, 256, 352);
            let blue = |pixel: &Rgba<u8>| pixel[2] > 0 && pixel[0] == 0;
            assert!(
                wings
                    .enumerate_pixels()
                    .filter(|(x, _, p)| *x < 128 && blue(p))
                    .count()
                    > 500
            );
            assert!(
                wings
                    .enumerate_pixels()
                    .filter(|(x, _, p)| *x >= 128 && blue(p))
                    .count()
                    > 500
            );
            let flat = render(
                &skin,
                Some(&cape),
                model,
                Pose {
                    elytra: false,
                    ..pose
                },
                256,
                352,
            );
            assert!(!flat.pixels().any(blue));
            assert_ne!(wings, flat);
            assert_eq!(
                render(&skin, None, model, pose, 256, 352),
                render(
                    &skin,
                    None,
                    model,
                    Pose {
                        elytra: false,
                        ..pose
                    },
                    256,
                    352
                )
            );
            assert_eq!(wings.get_pixel(0, 0)[3], 0);
        }
    }
    #[test]
    fn renders_bounded_transparent_model_and_rotation_changes_view() {
        let skin = fallback();
        let a = render(&skin, None, Model::Classic, Pose::default(), 128, 192);
        let b = render(
            &skin,
            None,
            Model::Slim,
            Pose {
                yaw: 180.,
                pitch: 0.,
                walk: 1.,
                elytra: false,
            },
            128,
            192,
        );
        assert_eq!(a.len(), 128 * 192 * 4);
        assert_eq!(a.get_pixel(0, 0)[3], 0);
        assert!(a.pixels().filter(|p| p[3] > 0).count() > 3000);
        assert_ne!(a, b);
    }
    #[test]
    fn cape_remains_unbroken_over_the_back_and_upper_legs() {
        let skin = RgbaImage::from_pixel(64, 64, Rgba([255, 0, 0, 255]));
        let cape = RgbaImage::from_pixel(64, 32, Rgba([0, 0, 255, 255]));
        for yaw in [160., 180., 200.] {
            for walk in [0., 1., -1.] {
                let image = render(
                    &skin,
                    Some(&cape),
                    Model::Classic,
                    Pose {
                        yaw,
                        pitch: 0.,
                        walk,
                        elytra: false,
                    },
                    256,
                    352,
                );
                // A rear view must show a continuous cape through its lower edge,
                // rather than the legs cutting through its fabric.
                for y in 116..243 {
                    let pixel = image.get_pixel(128, y);
                    assert!(
                        pixel[2] > 0 && pixel[0] == 0,
                        "cape interrupted at yaw={yaw}, walk={walk}, y={y}: {pixel:?}"
                    );
                }
            }
        }
    }
    #[test]
    fn cape_back_shows_the_thumbnail_artwork_upright_and_unmirrored() {
        let skin = RgbaImage::new(64, 64);
        let mut cape = RgbaImage::from_pixel(64, 32, Rgba([255, 0, 255, 255]));
        for y in 1..17 {
            for x in 1..11 {
                let color = match (x < 6, y < 9) {
                    (true, true) => [255, 0, 0, 255],
                    (false, true) => [0, 255, 0, 255],
                    (true, false) => [0, 0, 255, 255],
                    (false, false) => [255, 255, 0, 255],
                };
                cape.put_pixel(x, y, Rgba(color));
            }
        }
        let image = render(
            &skin,
            Some(&cape),
            Model::Classic,
            Pose {
                yaw: 180.,
                pitch: 0.,
                walk: 0.,
                elytra: false,
            },
            256,
            352,
        );
        for (x, y, expected) in [
            (106, 130, [255, 0, 0, 255]),
            (150, 130, [0, 255, 0, 255]),
            (106, 220, [0, 0, 255, 255]),
            (150, 220, [255, 255, 0, 255]),
        ] {
            assert_eq!(image.get_pixel(x, y).0, expected);
        }
    }
    #[test]
    fn legacy_limbs_are_mirrored_and_hat_is_not_opaque_rectangle() {
        let mut old = RgbaImage::from_pixel(64, 32, Rgba([10, 20, 30, 255]));
        old.put_pixel(4, 20, Rgba([1, 2, 3, 255]));
        let new = normalize(&old);
        assert_eq!(new.dimensions(), (64, 64));
        assert_eq!(new.get_pixel(23, 52).0, [1, 2, 3, 255]);
        assert_eq!(new.get_pixel(40, 8)[3], 0);
    }
}
