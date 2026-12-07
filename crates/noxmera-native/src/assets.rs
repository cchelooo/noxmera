//! Small, embedded icon families. Only visible icons are decoded/rasterized by GPUI.
use gpui::{App, AssetSource, Div, Global, SharedString, div, img, prelude::*, px, rgb, svg};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    sync::{Arc, RwLock},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IconPack {
    #[default]
    Lucide,
    PhosphorBold,
    Custom(String),
}
impl Global for IconPack {}
impl IconPack {
    pub fn key(&self) -> String {
        match self {
            Self::Lucide => "lucide".into(),
            Self::PhosphorBold => "phosphor_bold".into(),
            Self::Custom(name) => format!("custom:{name}"),
        }
    }
}

const EMBEDDED: &[(&str, &[u8])] = &[
    (
        "icons/noxmera.png",
        include_bytes!("../../../assets/app/logo.png"),
    ),
    (
        "icons/noxmera-monochrome.png",
        include_bytes!("../../../assets/app/logo-monochrome.png"),
    ),
    (
        "icons/lucide/minimize.svg",
        include_bytes!("../../../static/icons/lucide/minimize.svg"),
    ),
    (
        "icons/lucide/maximize.svg",
        include_bytes!("../../../static/icons/lucide/maximize.svg"),
    ),
    (
        "icons/lucide/restore.svg",
        include_bytes!("../../../static/icons/lucide/restore.svg"),
    ),
    (
        "icons/lucide/close.svg",
        include_bytes!("../../../static/icons/lucide/close.svg"),
    ),
    (
        "icons/lucide/sign-in.svg",
        include_bytes!("../../../static/icons/lucide/sign-in.svg"),
    ),
    (
        "icons/lucide/sign-out.svg",
        include_bytes!("../../../static/icons/lucide/sign-out.svg"),
    ),
    (
        "icons/lucide/settings.svg",
        include_bytes!("../../../static/icons/lucide/settings.svg"),
    ),
    (
        "icons/lucide/package.svg",
        include_bytes!("../../../static/icons/lucide/package.svg"),
    ),
    (
        "icons/lucide/arrow-left.svg",
        include_bytes!("../../../static/icons/lucide/arrow-left.svg"),
    ),
    (
        "icons/lucide/arrow-right.svg",
        include_bytes!("../../../static/icons/lucide/arrow-right.svg"),
    ),
    (
        "icons/lucide/chevron-up.svg",
        include_bytes!("../../../static/icons/lucide/chevron-up.svg"),
    ),
    (
        "icons/lucide/chevron-down.svg",
        include_bytes!("../../../static/icons/lucide/chevron-down.svg"),
    ),
    (
        "icons/lucide/reset.svg",
        include_bytes!("../../../static/icons/lucide/reset.svg"),
    ),
    (
        "icons/lucide/trash.svg",
        include_bytes!("../../../static/icons/lucide/trash.svg"),
    ),
    (
        "icons/lucide/help.svg",
        include_bytes!("../../../static/icons/lucide/help.svg"),
    ),
    (
        "icons/phosphor-bold/minimize.svg",
        include_bytes!("../../../static/icons/phosphor-bold/minimize.svg"),
    ),
    (
        "icons/phosphor-bold/maximize.svg",
        include_bytes!("../../../static/icons/phosphor-bold/maximize.svg"),
    ),
    (
        "icons/phosphor-bold/restore.svg",
        include_bytes!("../../../static/icons/phosphor-bold/restore.svg"),
    ),
    (
        "icons/phosphor-bold/close.svg",
        include_bytes!("../../../static/icons/phosphor-bold/close.svg"),
    ),
    (
        "icons/phosphor-bold/sign-in.svg",
        include_bytes!("../../../static/icons/phosphor-bold/sign-in.svg"),
    ),
    (
        "icons/phosphor-bold/sign-out.svg",
        include_bytes!("../../../static/icons/phosphor-bold/sign-out.svg"),
    ),
    (
        "icons/phosphor-bold/settings.svg",
        include_bytes!("../../../static/icons/phosphor-bold/settings.svg"),
    ),
    (
        "icons/phosphor-bold/package.svg",
        include_bytes!("../../../static/icons/phosphor-bold/package.svg"),
    ),
    (
        "icons/phosphor-bold/arrow-left.svg",
        include_bytes!("../../../static/icons/phosphor-bold/arrow-left.svg"),
    ),
    (
        "icons/phosphor-bold/arrow-right.svg",
        include_bytes!("../../../static/icons/phosphor-bold/arrow-right.svg"),
    ),
    (
        "icons/phosphor-bold/chevron-up.svg",
        include_bytes!("../../../static/icons/phosphor-bold/chevron-up.svg"),
    ),
    (
        "icons/phosphor-bold/chevron-down.svg",
        include_bytes!("../../../static/icons/phosphor-bold/chevron-down.svg"),
    ),
    (
        "icons/phosphor-bold/reset.svg",
        include_bytes!("../../../static/icons/phosphor-bold/reset.svg"),
    ),
    (
        "icons/phosphor-bold/trash.svg",
        include_bytes!("../../../static/icons/phosphor-bold/trash.svg"),
    ),
    (
        "icons/phosphor-bold/help.svg",
        include_bytes!("../../../static/icons/phosphor-bold/help.svg"),
    ),
    (
        "icons/instances/minecraft.png",
        include_bytes!("../../../static/icons/instances/minecraft.png"),
    ),
    (
        "icons/instances/fabric.svg",
        include_bytes!("../../../static/icons/instances/fabric.svg"),
    ),
    (
        "icons/instances/forge.png",
        include_bytes!("../../../static/icons/instances/forge.png"),
    ),
    (
        "icons/instances/neoforge.svg",
        include_bytes!("../../../static/icons/instances/neoforge.svg"),
    ),
    (
        "icons/instances/quilt.svg",
        include_bytes!("../../../static/icons/instances/quilt.svg"),
    ),
];

#[derive(Clone, Default)]
pub struct Assets {
    custom: Arc<RwLock<BTreeMap<String, Vec<u8>>>>,
}
impl Assets {
    pub fn replace_custom(&self, files: BTreeMap<String, Vec<u8>>) {
        *self.custom.write().expect("custom asset lock") = files;
    }
}
impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = self.custom.read().expect("custom asset lock").get(path) {
            return Ok(Some(Cow::Owned(bytes.clone())));
        }
        Ok(EMBEDDED
            .iter()
            .chain(crate::cat_background::ASSETS.iter())
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let prefix = format!("{}/", path.trim_end_matches('/'));
        Ok(EMBEDDED
            .iter()
            .chain(crate::cat_background::ASSETS.iter())
            .filter(|(name, _)| name.starts_with(&prefix))
            .map(|(name, _)| (*name).into())
            .collect())
    }
}

fn control_path(path: &str, pack: IconPack) -> &'static str {
    let name = match path {
        "icons/window-minimize.svg" => "minimize",
        "icons/window-maximize.svg" => "maximize",
        "icons/window-restore.svg" => "restore",
        "icons/window-close.svg" => "close",
        "icons/signin.svg" => "sign-in",
        "icons/signout.svg" => "sign-out",
        "icons/gear.svg" => "settings",
        "icons/arrowsmallleft.svg" => "arrow-left",
        "icons/arrowsmallright.svg" => "arrow-right",
        "icons/triangleup.svg" | "icons/chevronup.svg" => "chevron-up",
        "icons/triangledown.svg" | "icons/chevrondown.svg" => "chevron-down",
        "icons/reset.svg" => "reset",
        "icons/trash.svg" => "trash",
        "icons/help.svg" => "help",
        _ => "package",
    };
    let prefix = match pack {
        IconPack::Lucide | IconPack::Custom(_) => "icons/lucide/",
        IconPack::PhosphorBold => "icons/phosphor-bold/",
    };
    EMBEDDED
        .iter()
        .find(|(path, _)| {
            path.strip_prefix(prefix)
                .and_then(|name| name.strip_suffix(".svg"))
                == Some(name)
        })
        .expect("each built-in pack covers every control")
        .0
}

pub fn icon(path: &'static str, edge: f32, color: u32, cx: &App) -> gpui::Svg {
    let pack = cx.try_global::<IconPack>().cloned().unwrap_or_default();
    let fallback = control_path(path, pack.clone());
    let custom = if let IconPack::Custom(name) = &pack {
        cx.try_global::<crate::appearance_packs::CustomPacks>()
            .and_then(|packs| packs.icons.get(name))
            .and_then(|icons| icons.get(fallback.rsplit('/').next().unwrap()))
    } else {
        None
    };
    svg()
        .path(custom.cloned().unwrap_or_else(|| fallback.into()))
        .size(px(edge))
        .text_color(rgb(color))
}

pub fn instance_path(loader: Option<&str>) -> &'static str {
    let loader = loader.unwrap_or("vanilla");
    if loader.eq_ignore_ascii_case("fabric") {
        "icons/instances/fabric.svg"
    } else if loader.eq_ignore_ascii_case("forge") {
        "icons/instances/forge.png"
    } else if loader.eq_ignore_ascii_case("neoforge") {
        "icons/instances/neoforge.svg"
    } else if loader.eq_ignore_ascii_case("quilt") {
        "icons/instances/quilt.svg"
    } else {
        "icons/instances/minecraft.png"
    }
}

/// The application's own artwork stays independent of the selected control pack.
pub fn app_logo(edge: f32, window: &gpui::Window, cx: &App) -> Div {
    logo_variant(edge, cx.global::<crate::theme::Theme>().logo, window, cx)
        .relative()
        .top(px(-1.))
}

pub fn logo_variant(
    edge: f32,
    mode: crate::theme::LogoMode,
    window: &gpui::Window,
    cx: &App,
) -> Div {
    let source = if mode == crate::theme::LogoMode::Color {
        gpui::ImageSource::from("icons/noxmera.png")
    } else if let Some(art) = cx
        .try_global::<crate::logo::Artwork>()
        .and_then(|art| art.0.as_ref())
    {
        gpui::ImageSource::from(if edge <= 48. {
            let physical = (edge * window.scale_factor()).round() as u32;
            art.ui
                .iter()
                .min_by_key(|(size, _)| size.abs_diff(physical))
                .map(|(_, image)| image.clone())
                .unwrap_or_else(|| art.header.clone())
        } else {
            art.header.clone()
        })
    } else {
        gpui::ImageSource::from("icons/noxmera-monochrome.png")
    };
    div()
        .size(px(edge))
        .flex_shrink_0()
        .child(img(source).size_full().object_fit(gpui::ObjectFit::Contain))
}

/// One shared embedded image per loader, independent of instance count and UI pack.
pub fn instance(loader: Option<&str>, edge: f32) -> Div {
    instance_with(loader, edge, false)
}

/// `grayscale`: the instance is waiting (see `instance_icons::render_with`).
pub fn instance_with(loader: Option<&str>, edge: f32, grayscale: bool) -> Div {
    div().size(px(edge)).flex_shrink_0().child(
        img(instance_path(loader))
            .grayscale(grayscale)
            .size_full()
            .object_fit(gpui::ObjectFit::Contain),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn builtin_artwork_decodes_with_the_native_renderer(cx: &mut gpui::TestAppContext) {
        let renderer = cx.update(|cx| cx.svg_renderer().clone());
        for (path, bytes) in EMBEDDED {
            if path.ends_with(".svg") {
                let image = renderer
                    .render_single_frame(bytes, 1.)
                    .unwrap_or_else(|error| panic!("{path}: {error}"));
                assert!(
                    image
                        .as_bytes(0)
                        .unwrap()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|pixel| pixel[3] != 0),
                    "{path}"
                );
            } else {
                let image = image::load_from_memory(bytes)
                    .unwrap_or_else(|error| panic!("{path}: {error}"));
                assert_eq!((image.width(), image.height()), (128, 128), "{path}");
            }
        }
    }

    #[test]
    fn every_control_and_loader_resolves_to_an_embedded_asset() {
        for pack in [IconPack::Lucide, IconPack::PhosphorBold] {
            for path in [
                "icons/window-minimize.svg",
                "icons/window-maximize.svg",
                "icons/window-restore.svg",
                "icons/window-close.svg",
                "icons/signin.svg",
                "icons/signout.svg",
                "icons/gear.svg",
                "icons/package.svg",
                "icons/arrowsmallleft.svg",
                "icons/arrowsmallright.svg",
                "icons/triangleup.svg",
                "icons/triangledown.svg",
                "icons/chevronup.svg",
                "icons/chevrondown.svg",
            ] {
                let resolved = control_path(path, pack.clone());
                assert!(
                    Assets::default().load(resolved).unwrap().is_some(),
                    "{resolved}"
                );
                if pack == IconPack::Lucide {
                    assert!(
                        std::str::from_utf8(
                            Assets::default().load(resolved).unwrap().unwrap().as_ref()
                        )
                        .unwrap()
                        .contains("stroke-width=\"2.5\"")
                    );
                }
            }
        }
        for (loader, expected) in [
            (None, "minecraft.png"),
            (Some("vanilla"), "minecraft.png"),
            (Some("FABRIC"), "fabric.svg"),
            (Some("Forge"), "forge.png"),
            (Some("NeoForge"), "neoforge.svg"),
            (Some("quilt"), "quilt.svg"),
            (Some("unknown"), "minecraft.png"),
        ] {
            let path = instance_path(loader);
            assert!(path.ends_with(expected));
            assert!(Assets::default().load(path).unwrap().is_some());
        }
        assert!(
            Assets::default()
                .load("icons/unknown.svg")
                .unwrap()
                .is_none()
        );
    }
}
