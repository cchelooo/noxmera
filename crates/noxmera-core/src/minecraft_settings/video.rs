//! Versioned options codecs. Names/codecs checked against official clients; see NATIVE_SYNC.md.
use super::{Category, DEFINITIONS};

pub(super) fn release(version: &str) -> Option<u32> {
    // Pre-releases of a named release use its format; ambiguous weekly snapshots
    // deliberately receive only the common options instead of guessed new codecs.
    let mut parts = version.split('-').next()?.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next().unwrap_or("0").parse().ok()?;
    let patch: u32 = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() || minor > 99 || patch > 99 || major > 99 {
        return None;
    }
    Some(major * 10000 + minor * 100 + patch)
}

pub(super) fn schema(minecraft: &str) -> u32 {
    match release(minecraft).unwrap_or(0) {
        260300.. => 5023,
        260200.. => 4903,
        260100.. => 4786,
        12111.. => 4671,
        12109.. => 4554,
        12102.. => 4080,
        12101.. => 3955,
        12100.. => 3953,
        11903.. => 3218,
        _ => 2558,
    }
}

pub fn minimum_version(key: &str) -> Option<&'static str> {
    Some(match key {
        "preferredGraphicsBackend" => "26.2",
        "exclusiveFullscreen" => "26.1",
        "cutoutLeaves"
        | "improvedTransparency"
        | "textureFiltering"
        | "maxAnisotropyBit"
        | "weatherRadius"
        | "vignette"
        | "chunkSectionFadeInTime" => "1.21.11",
        "cloudRange" => "1.21.6",
        "inactivityFpsLimit" => "1.21.2",
        "menuBackgroundBlurriness" => "1.20.5",
        "simulationDistance" | "prioritizeChunkUpdates" | "showAutosaveIndicator" => "1.18",
        "entityDistanceScaling" => "1.16",
        "biomeBlendRadius" | "fullscreenResolution" => "1.13",
        "attackIndicator" => "1.9",
        "entityShadows" => "1.8",
        _ => return super::keybind(key).and_then(|k| k.since),
    })
}

pub(super) fn normalize(key: &str, value: &str, source_schema: Option<u32>) -> (String, String) {
    let value = value.trim_matches('"');
    match key {
        "menuBackgroundBlurriness"
            if source_schema.is_some_and(|v| v < 3943)
                || (source_schema.is_none() && value.contains('.')) =>
        {
            let converted = value
                .parse::<f64>()
                .ok()
                .filter(|v| (0.0..=1.0).contains(v))
                .map(|v| (v * 10.0).round().to_string())
                .unwrap_or_else(|| "invalid".into());
            (key.into(), converted)
        }
        "fancyGraphics" => (
            "graphicsPreset".into(),
            match value {
                "true" => "fancy",
                "false" => "fast",
                _ => value,
            }
            .into(),
        ),
        "graphicsMode" => (
            "graphicsPreset".into(),
            match value {
                "0" => "fast",
                "2" => "fabulous",
                "1" => "fancy",
                _ => value,
            }
            .into(),
        ),
        "ao" => (
            key.into(),
            match value {
                "0" => "false",
                "1" | "2" => "true",
                _ => value,
            }
            .into(),
        ),
        "lang" => (key.into(), value.to_ascii_lowercase()),
        _ => (key.into(), value.into()),
    }
}

pub(super) fn encode(key: &str, value: &str, minecraft: &str) -> Option<(String, String)> {
    if key == "lang" {
        return super::languages::serialized(value, minecraft).map(|value| (key.into(), value));
    }
    let version = release(minecraft).unwrap_or(0);
    let video = DEFINITIONS
        .iter()
        .any(|f| f.key == key && f.category == Category::Video);
    if video && version < 10702 {
        return None;
    }
    if let Some(minimum) = minimum_version(key)
        && version < release(minimum)?
    {
        return None;
    }
    if key == "fullscreenResolution" {
        let mode = resolution(value)?;
        let encoded = if version >= 260300 {
            serde_json::to_string(&mode).ok()?
        } else {
            format!(
                "{}x{}@{}:{}",
                mode.width,
                mode.height,
                mode.refresh_rate.round(),
                mode.red_bits + mode.green_bits + mode.blue_bits
            )
        };
        return Some((key.into(), encoded));
    }
    if key == "menuBackgroundBlurriness" && version < 12100 {
        return Some((key.into(), (value.parse::<f64>().ok()? / 10.0).to_string()));
    }
    if key == "graphicsPreset" && version < 12111 {
        return Some(if version >= 11600 {
            (
                "graphicsMode".into(),
                match value {
                    "fast" => "0",
                    "fabulous" => "2",
                    _ => "1",
                }
                .into(),
            )
        } else {
            ("fancyGraphics".into(), (value != "fast").to_string())
        });
    }
    if key == "ao" && version < 11903 {
        return Some((key.into(), if value == "true" { "2" } else { "0" }.into()));
    }
    // OptionInstance enums use a JSON codec. lang/fullscreenResolution are plain strings.
    let quoted = matches!(
        key,
        "preferredGraphicsBackend" | "graphicsPreset" | "inactivityFpsLimit"
    ) || (key == "renderClouds" && version >= 11900);
    Some((
        key.into(),
        if quoted {
            format!("\"{value}\"")
        } else {
            value.into()
        },
    ))
}

pub(super) fn valid_number(key: &str, value: f64) -> bool {
    let step = match key {
        "maxFps" => 10.0,
        "chunkSectionFadeInTime" => 0.05,
        "guiScale"
        | "biomeBlendRadius"
        | "renderDistance"
        | "simulationDistance"
        | "mipmapLevels"
        | "menuBackgroundBlurriness"
        | "cloudRange"
        | "weatherRadius" => 1.0,
        _ => return true,
    };
    (value / step - (value / step).round()).abs() < 1e-7
}

pub(super) fn valid_resolution(value: &str) -> bool {
    value.is_empty() || resolution(value).is_some()
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct VideoMode {
    width: u32,
    height: u32,
    red_bits: u32,
    green_bits: u32,
    blue_bits: u32,
    refresh_rate: f32,
}

fn resolution(value: &str) -> Option<VideoMode> {
    let mode: VideoMode = if value.starts_with('{') {
        serde_json::from_str(value).ok()?
    } else {
        let (dimensions, rate) = value.split_once('@')?;
        let (width, height) = dimensions.split_once('x')?;
        let (rate, depth) = rate.split_once(':')?;
        let depth: u32 = depth.parse().ok()?;
        if !depth.is_multiple_of(3) {
            return None;
        }
        VideoMode {
            width: width.parse().ok()?,
            height: height.parse().ok()?,
            red_bits: depth / 3,
            green_bits: depth / 3,
            blue_bits: depth / 3,
            refresh_rate: rate.parse().ok()?,
        }
    };
    ((1..=32768).contains(&mode.width)
        && (1..=32768).contains(&mode.height)
        && [mode.red_bits, mode.green_bits, mode.blue_bits]
            .iter()
            .all(|bits| (1..=32).contains(bits))
        && mode.refresh_rate.is_finite()
        && (1.0..=1000.0).contains(&mode.refresh_rate))
    .then_some(mode)
}

pub(super) fn display_resolution(value: &str) -> Option<String> {
    if value.is_empty() {
        return Some("Current".into());
    }
    resolution(value)
        .map(|mode| format!("{}×{} @ {} Hz", mode.width, mode.height, mode.refresh_rate))
}

pub(super) fn preset(name: &str) -> &'static [(&'static str, &'static str)] {
    match name {
        "fast" => &[
            ("biomeBlendRadius", "1"),
            ("renderDistance", "8"),
            ("prioritizeChunkUpdates", "0"),
            ("simulationDistance", "6"),
            ("ao", "false"),
            ("renderClouds", "fast"),
            ("particles", "1"),
            ("mipmapLevels", "2"),
            ("entityShadows", "false"),
            ("entityDistanceScaling", "0.75"),
            ("menuBackgroundBlurriness", "2"),
            ("cloudRange", "32"),
            ("cutoutLeaves", "false"),
            ("improvedTransparency", "false"),
            ("weatherRadius", "5"),
            ("maxAnisotropyBit", "1"),
            ("textureFiltering", "0"),
        ],
        "fancy" => &[
            ("biomeBlendRadius", "2"),
            ("renderDistance", "16"),
            ("prioritizeChunkUpdates", "1"),
            ("simulationDistance", "12"),
            ("ao", "true"),
            ("renderClouds", "true"),
            ("particles", "0"),
            ("mipmapLevels", "4"),
            ("entityShadows", "true"),
            ("entityDistanceScaling", "1"),
            ("menuBackgroundBlurriness", "5"),
            ("cloudRange", "64"),
            ("cutoutLeaves", "true"),
            ("improvedTransparency", "false"),
            ("weatherRadius", "10"),
            ("maxAnisotropyBit", "1"),
            ("textureFiltering", "1"),
        ],
        "fabulous" => &[
            ("biomeBlendRadius", "2"),
            ("renderDistance", "32"),
            ("prioritizeChunkUpdates", "1"),
            ("simulationDistance", "12"),
            ("ao", "true"),
            ("renderClouds", "true"),
            ("particles", "0"),
            ("mipmapLevels", "4"),
            ("entityShadows", "true"),
            ("entityDistanceScaling", "1.25"),
            ("menuBackgroundBlurriness", "5"),
            ("cloudRange", "128"),
            ("cutoutLeaves", "true"),
            ("improvedTransparency", "true"),
            ("weatherRadius", "10"),
            ("maxAnisotropyBit", "2"),
            ("textureFiltering", "2"),
        ],
        _ => &[],
    }
}

pub fn affects_preset(key: &str) -> bool {
    preset("fancy").iter().any(|&(field, _)| field == key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::minecraft_settings::{SharedSettings, languages, merge_options};

    #[test]
    fn graphics_formats_follow_client_versions_and_string_codecs() {
        let mut profile = SharedSettings::default();
        profile.set_graphics_preset("fabulous").unwrap();
        profile
            .values
            .insert("preferredGraphicsBackend".into(), "vulkan".into());
        for (version, schema, graphics) in [
            ("1.12.2", "", "fancyGraphics:true\n"),
            ("1.21.1", "version:3955\n", "graphicsMode:2\n"),
            ("1.21.9", "version:4554\n", "graphicsMode:2\n"),
            ("1.21.11", "version:4671\n", "graphicsPreset:\"fabulous\"\n"),
            ("26.1", "version:4786\n", "graphicsPreset:\"fabulous\"\n"),
            ("26.2", "version:4903\n", "graphicsPreset:\"fabulous\"\n"),
            ("26.3", "version:5023\n", "graphicsPreset:\"fabulous\"\n"),
        ] {
            let output = profile.options_for(version).unwrap();
            assert!(output.starts_with(schema), "{version}");
            assert!(output.contains(graphics), "{version}");
            assert_eq!(
                output.contains("preferredGraphicsBackend:\"vulkan\"\n"),
                release(version).unwrap() >= 260200
            );
            assert_eq!(
                output.contains("exclusiveFullscreen:"),
                release(version).unwrap() >= 260100
            );
            assert_eq!(
                output.contains("textureFiltering:"),
                release(version).unwrap() >= 12111
            );
            assert!(output.contains(if version == "1.12.2" {
                "renderClouds:true\n"
            } else {
                "renderClouds:\"true\"\n"
            }));
            assert!(output.contains(if version == "1.12.2" {
                "ao:2\n"
            } else {
                "ao:true\n"
            }));
        }
    }

    #[test]
    fn intermediate_features_and_ambiguous_snapshots_are_conservative() {
        let profile = SharedSettings::default();
        for (version, key, present) in [
            ("1.17.1", "simulationDistance", false),
            ("1.18", "simulationDistance", true),
            ("1.21.1", "inactivityFpsLimit", false),
            ("1.21.2", "inactivityFpsLimit", true),
            ("1.21.5", "cloudRange", false),
            ("1.21.6", "cloudRange", true),
            ("1.20.4", "menuBackgroundBlurriness", false),
            ("1.20.5", "menuBackgroundBlurriness", true),
            ("26.2-pre-1", "preferredGraphicsBackend", true),
            ("25w12a", "preferredGraphicsBackend", false),
            ("b1.7.3", "renderDistance", false),
        ] {
            assert_eq!(
                profile
                    .options_for(version)
                    .unwrap()
                    .lines()
                    .any(|l| l.starts_with(&format!("{key}:"))),
                present,
                "{version}: {key}"
            );
        }
    }

    #[test]
    fn imports_legacy_aliases_and_json_enums_without_changing_numeric_precision() {
        let profile = SharedSettings::from_options("graphicsMode:0\nao:2\nrenderClouds:\"fast\"\nlang:es_ES\nentityDistanceScaling:1.23456789\n").unwrap();
        assert_eq!(profile.values["graphicsPreset"], "fast");
        assert_eq!(profile.values["cutoutLeaves"], "false");
        assert_eq!(profile.values["vignette"], "false");
        assert_eq!(profile.values["ao"], "true");
        assert_eq!(profile.values["renderClouds"], "fast");
        assert_eq!(profile.values["lang"], "es_es");
        assert_eq!(profile.values["entityDistanceScaling"], "1.23456789");
        assert_eq!(
            SharedSettings::from_options("fancyGraphics:false")
                .unwrap()
                .values["graphicsPreset"],
            "fast"
        );
        assert_eq!(
            SharedSettings::from_options("graphicsPreset:\"custom\"")
                .unwrap()
                .values["graphicsPreset"],
            "custom"
        );
        for invalid in [
            "ao:garbage",
            "graphicsMode:3",
            "lang:made_up",
            "preferredGraphicsBackend:directx",
            "renderDistance:12.5",
            "maxFps:123",
            "textureFiltering:3",
        ] {
            assert!(SharedSettings::from_options(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn language_catalog_uses_native_names_and_target_availability() {
        assert!(
            languages::LANGUAGES
                .iter()
                .any(|l| l.code == "es_cl" && l.label.contains("Chile"))
        );
        assert_eq!(
            languages::LANGUAGES
                .iter()
                .filter(|l| languages::supported(l.code, "26.3"))
                .count(),
            143
        );
        assert_eq!(
            languages::serialized("es_es", "1.8.9").as_deref(),
            Some("es_ES")
        );
        assert_eq!(
            languages::serialized("es_es", "1.12.2").as_deref(),
            Some("es_es")
        );
        assert!(languages::serialized("lzh", "1.12.2").is_none());
        assert_eq!(languages::serialized("lzh", "26.3").as_deref(), Some("lzh"));
        let mut profile = SharedSettings::default();
        profile.values.insert("lang".into(), "lzh".into());
        assert!(!profile.options_for("1.12.2").unwrap().contains("lang:"));
        assert!(
            merge_options(&profile, "1.12.2", "lang:es_es\n")
                .unwrap()
                .contains("lang:es_es\n")
        );
    }

    #[test]
    fn integer_steps_resolution_and_presets_match_minecraft_units() {
        let mut profile = SharedSettings::default();
        for preset in ["fast", "fancy", "fabulous", "custom"] {
            profile.set_graphics_preset(preset).unwrap();
            profile.validate().unwrap();
        }
        profile.set_graphics_preset("fast").unwrap();
        assert_eq!(profile.values["renderDistance"], "8");
        assert_eq!(profile.values["textureFiltering"], "0");
        profile.set_graphics_preset("fabulous").unwrap();
        assert_eq!(profile.values["renderDistance"], "32");
        assert_eq!(profile.values["improvedTransparency"], "true");
        assert_eq!(profile.values["maxAnisotropyBit"], "2");
        let field = DEFINITIONS
            .iter()
            .find(|d| d.key == "fullscreenResolution")
            .unwrap();
        assert_eq!(
            field.parse_display("1920×1080 @ 144 Hz").unwrap(),
            "1920x1080@144:24"
        );
        assert_eq!(
            field.display_value("1920x1080@144:30"),
            "1920×1080 @ 144 Hz"
        );
        assert_eq!(
            field
                .edit_value("1920x1080@144:30", "1920×1080 @ 144 Hz")
                .unwrap(),
            "1920x1080@144:30"
        );
        assert_eq!(field.parse_display("Current").unwrap(), "");
        assert!(field.parse_display("0x1080@60").is_err());
        let distance = DEFINITIONS
            .iter()
            .find(|d| d.key == "renderDistance")
            .unwrap();
        assert!(distance.parse_display("12.1").is_err());
        let fade = DEFINITIONS
            .iter()
            .find(|d| d.key == "chunkSectionFadeInTime")
            .unwrap();
        assert!(fade.parse_display("0.73").is_err());
        assert_eq!(fade.parse_display("0.75").unwrap(), "0.75");
    }

    #[test]
    fn menu_blur_converts_the_pre_1_21_scale_and_avoids_a_second_data_fix() {
        for (options, expected) in [
            ("version:3837\nmenuBackgroundBlurriness:0.5\n", "5"),
            ("version:3837\nmenuBackgroundBlurriness:1.0\n", "10"),
            ("version:3955\nmenuBackgroundBlurriness:1\n", "1"),
            ("menuBackgroundBlurriness:0.5\n", "5"),
        ] {
            let profile = SharedSettings::from_options(options).unwrap();
            assert_eq!(profile.values["menuBackgroundBlurriness"], expected);
        }
        let profile = SharedSettings::default();
        assert!(
            profile
                .options_for("1.20.5")
                .unwrap()
                .contains("menuBackgroundBlurriness:0.5\n")
        );
        let newer = profile.options_for("1.21").unwrap();
        assert!(newer.starts_with("version:3953\n"));
        assert!(newer.contains("menuBackgroundBlurriness:5\n"));
        let mut profile =
            SharedSettings::from_options("graphicsPreset:\"custom\"\nimprovedTransparency:true\n")
                .unwrap();
        assert!(
            profile
                .options_for("1.21.1")
                .unwrap()
                .contains("graphicsMode:2\n")
        );
        profile
            .values
            .insert("improvedTransparency".into(), "false".into());
        profile.values.insert("cutoutLeaves".into(), "false".into());
        assert!(
            profile
                .options_for("1.21.1")
                .unwrap()
                .contains("graphicsMode:0\n")
        );
    }

    #[test]
    fn fullscreen_mode_roundtrips_sdl_json_and_legacy_text_and_current_removes_override() {
        let raw = r#"{"width":2560,"height":1440,"red_bits":10,"green_bits":10,"blue_bits":10,"refresh_rate":59.94}"#;
        let mut profile =
            SharedSettings::from_options(&format!("fullscreenResolution:{raw}\n")).unwrap();
        let field = DEFINITIONS
            .iter()
            .find(|d| d.key == "fullscreenResolution")
            .unwrap();
        assert_eq!(field.display_value(raw), "2560×1440 @ 59.94 Hz");
        assert_eq!(field.edit_value(raw, "2560×1440 @ 59.94 Hz").unwrap(), raw);
        let modern = profile.options_for("26.3").unwrap();
        let mode = modern
            .lines()
            .find_map(|l| l.strip_prefix("fullscreenResolution:"))
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(mode).unwrap()["red_bits"],
            10
        );
        assert!(
            profile
                .options_for("26.2")
                .unwrap()
                .contains("fullscreenResolution:2560x1440@60:30\n")
        );
        profile
            .values
            .insert("fullscreenResolution".into(), "1920x1080@144:24".into());
        let output = profile.options_for("26.3").unwrap();
        let mode = output
            .lines()
            .find_map(|l| l.strip_prefix("fullscreenResolution:"))
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(mode).unwrap()["refresh_rate"],
            144.0
        );
        profile
            .values
            .insert("fullscreenResolution".into(), String::new());
        assert!(
            !profile
                .options_for("26.3")
                .unwrap()
                .contains("fullscreenResolution:")
        );
        let previous = format!("version:5023\nfullscreenResolution:{raw}\n");
        assert!(
            !merge_options(&profile, "26.3", &previous)
                .unwrap()
                .contains("fullscreenResolution:")
        );
        for bad in [
            r#"{"width":0}"#,
            r#"{"width":1920,"height":1080,"red_bits":8,"green_bits":8,"blue_bits":8,"refresh_rate":0}"#,
            "1920x1080@60:25",
        ] {
            assert!(!valid_resolution(bad));
        }
    }

    #[test]
    fn existing_files_require_real_migration_before_new_graphics_are_written() {
        let profile = SharedSettings::default();
        for old in [
            "version:2558\nfov:0.5\n",
            "version:4903\ngraphicsPreset:\"fast\"\n",
            "fov:0.5\n",
        ] {
            assert!(
                merge_options(&profile, "26.3", old)
                    .unwrap_err()
                    .contains("Launch Minecraft once")
            );
        }
        let created = merge_options(&profile, "26.3", "").unwrap();
        assert!(created.contains("version:5023\n"));
        let previous = "version:5023\nlang:es_es\nresourcePacks:[\"file/test.zip\"]\nkey_mod.test:key.keyboard.x\nlastServer:example:25565\n";
        let merged = merge_options(&profile, "26.3", previous).unwrap();
        for line in previous.lines().filter(|l| !l.starts_with("lang:")) {
            assert!(merged.lines().any(|l| l == line));
        }
        assert!(merged.contains("lang:en_us\n"));
    }
}
