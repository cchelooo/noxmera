//! The command line of a version: which libraries and arguments its rules allow on this
//! system, and the values that go in their `${name}` slots.
use super::models::{ArgumentValue, Library, Rule};
use std::borrow::Cow;

/// What the slots of the arguments are filled with.
pub struct LaunchMetadata {
    pub player_name: String,
    pub uuid: String,
    pub access_token: String,
    pub user_type: String,
    pub version_id: String,
    pub asset_index: String,
    pub game_directory: String,
    pub assets_root: String,
    pub natives_directory: String,
    pub classpath: String,
    pub library_directory: String,
    pub version_type: String,
    pub architecture: &'static str,
}

/// `group:name:version[:classifier][@extension]` as its path inside `libraries/`.
pub fn maven_to_path(coords: &str) -> Result<String, String> {
    let (coords, extension) = coords.split_once('@').unwrap_or((coords, "jar"));
    let parts: Vec<_> = coords.split(':').collect();
    if !(3..=4).contains(&parts.len())
        || parts
            .iter()
            .any(|part| part.is_empty() || part.contains(['/', '\\']))
    {
        return Err("Coordenadas Maven inválidas".into());
    }
    let classifier = parts
        .get(3)
        .map_or(String::new(), |part| format!("-{part}"));
    Ok(format!(
        "{}/{}/{}/{}-{}{}.{}",
        parts[0].replace('.', "/"),
        parts[1],
        parts[2],
        parts[1],
        parts[2],
        classifier,
        extension
    ))
}

pub fn get_library_path(lib: &Library) -> Result<String, String> {
    if let Some(artifact) = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref()) {
        return Ok(artifact.path.clone());
    }
    maven_to_path(&lib.name)
}

/// The architecture Java has to run as, which must be the one of the native libraries.
/// Versions from before LWJGL had ARM64 builds need Intel Java (Rosetta on a Mac).
pub fn game_architecture(libraries: &[Library]) -> &'static str {
    game_architecture_for(std::env::consts::OS, std::env::consts::ARCH, libraries)
}

fn game_architecture_for(os: &str, host_arch: &'static str, libraries: &[Library]) -> &'static str {
    if matches!(os, "macos" | "windows") && host_arch == "aarch64" {
        let arm_classifier = format!("natives-{os}-arm64");
        let has_arm_lwjgl = libraries.iter().any(|lib| {
            lib.name.starts_with("org.lwjgl:lwjgl:")
                && (lib.name.contains(&arm_classifier)
                    || lib
                        .downloads
                        .as_ref()
                        .and_then(|d| d.classifiers.as_ref())
                        .map(|c| c.contains_key(&arm_classifier))
                        .unwrap_or(false))
        });
        if !has_arm_lwjgl {
            return "x86_64";
        }
    }
    host_arch
}

pub fn is_correct_arch(classifier: &str, architecture: &str) -> bool {
    native_matches(classifier, std::env::consts::OS, architecture)
}

fn native_matches(classifier: &str, os: &str, architecture: &str) -> bool {
    let classifier = classifier.to_ascii_lowercase();
    let correct_os = match os {
        "windows" => classifier.contains("natives-windows"),
        "linux" => classifier.contains("natives-linux"),
        "macos" => classifier.contains("natives-macos") || classifier.contains("natives-osx"),
        _ => false,
    };
    if !correct_os {
        return false;
    }
    if classifier.contains("arm64") || classifier.contains("aarch64") {
        return architecture == "aarch64";
    }
    if classifier.contains("x86_64") || classifier.contains("x64") || classifier.ends_with("-64") {
        return architecture == "x86_64";
    }
    if classifier.contains("x86") || classifier.ends_with("-32") {
        return architecture == "x86";
    }
    // LWJGL names its Intel build for macOS without an architecture.
    match os {
        "macos" => architecture == "x86_64",
        // Legacy Windows/Linux jars contain both Intel variants; modern jars
        // without a suffix contain x64. Neither can be loaded by ARM Java.
        _ => matches!(architecture, "x86" | "x86_64"),
    }
}

pub fn should_use_artifact(lib: &Library, architecture: &str) -> bool {
    should_use_library(&lib.rules, architecture)
        && (!lib.name.contains(":natives-") || is_correct_arch(&lib.name, architecture))
}

pub fn should_use_library(rules: &Option<Vec<Rule>>, architecture: &str) -> bool {
    rules_match(rules, std::env::consts::OS, architecture)
}

fn rules_match(rules: &Option<Vec<Rule>>, os_name: &str, architecture: &str) -> bool {
    rules_match_version(rules, os_name, architecture, host_os_version())
}

fn host_os_version() -> Option<&'static str> {
    static VERSION: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    VERSION
        .get_or_init(|| {
            // Read once during preparation, never on the UI thread or in a timer.
            #[cfg(target_os = "macos")]
            let output = std::process::Command::new("/usr/bin/sw_vers")
                .arg("-productVersion")
                .output()
                .ok()?;
            #[cfg(target_os = "linux")]
            let output = std::process::Command::new("uname")
                .arg("-r")
                .output()
                .ok()?;
            #[cfg(target_os = "windows")]
            let output = {
                use std::os::windows::process::CommandExt;
                std::process::Command::new("cmd")
                    .args(["/C", "ver"])
                    .creation_flags(0x08000000)
                    .output()
                    .ok()?
            };
            if !output.status.success() {
                return None;
            }
            version_number(&output.stdout)
        })
        .as_deref()
}

/// The version in the output of `ver` or its Unix counterparts. Windows puts it after a
/// translated label in the console's code page ("Versión" is not UTF-8 there), so only the
/// number has to be readable.
fn version_number(output: &[u8]) -> Option<String> {
    regex::Regex::new(r"\d+(?:\.\d+)+[^\s\]]*")
        .ok()?
        .find(&String::from_utf8_lossy(output))
        .map(|version| version.as_str().to_owned())
}

fn rules_match_version(
    rules: &Option<Vec<Rule>>,
    os_name: &str,
    architecture: &str,
    version: Option<&str>,
) -> bool {
    if let Some(rules_vec) = rules {
        if rules_vec.is_empty() {
            return true;
        }

        let mut allow = false;

        let current_os = match os_name {
            "windows" => "windows",
            "macos" => "osx",
            "linux" => "linux",
            _ => "unknown",
        };

        for rule in rules_vec {
            let mut applies = true;

            if let Some(os) = &rule.os
                && os.name.as_deref().is_some_and(|name| name != current_os)
            {
                applies = false;
            }

            if let Some(arch) = rule.os.as_ref().and_then(|os| os.arch.as_deref()) {
                let matches = match arch {
                    "x86_64" | "amd64" | "x64" => architecture == "x86_64",
                    "aarch64" | "arm64" => architecture == "aarch64",
                    other => other == architecture,
                };
                if !matches {
                    applies = false;
                }
            }

            if let Some(pattern) = rule.os.as_ref().and_then(|os| os.version.as_deref()) {
                applies &= version.is_some_and(|version| {
                    regex::Regex::new(pattern).is_ok_and(|regex| regex.is_match(version))
                });
            }

            if let Some(features) = &rule.features {
                for (feature, required_val) in features {
                    let my_val = match feature.as_str() {
                        "has_custom_resolution" => true,
                        // Demo mode, Quick Play and whatever Mojang adds later.
                        _ => false,
                    };

                    if *required_val != my_val {
                        applies = false;
                    }
                }
            }

            if applies {
                allow = rule.action == "allow";
            }
        }
        return allow;
    }
    true
}

/// Fills in the `${name}` slots of an argument in a single pass, so a value that has
/// `${…}` of its own (a folder can be named like that) stays as it is. Unknown slots
/// are kept too.
pub fn expand_string(text: &str, meta: &LaunchMetadata) -> String {
    let mut expanded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let Some(length) = rest[start..].find('}') else {
            break;
        };
        let end = start + length + 1;
        expanded.push_str(&rest[..start]);
        match slot_value(&rest[start + 2..end - 1], meta) {
            Some(value) => expanded.push_str(&value),
            None => expanded.push_str(&rest[start..end]),
        }
        rest = &rest[end..];
    }
    expanded.push_str(rest);
    expanded
}

fn slot_value<'a>(name: &str, meta: &'a LaunchMetadata) -> Option<Cow<'a, str>> {
    Some(match name {
        "auth_player_name" => meta.player_name.as_str().into(),
        "auth_uuid" => meta.uuid.as_str().into(),
        "auth_access_token" => meta.access_token.as_str().into(),
        // Versions up to 1.6 take both in one argument.
        "auth_session" => format!("token:{}:{}", meta.access_token, meta.uuid).into(),
        "user_type" => meta.user_type.as_str().into(),
        "user_properties" => "{}".into(),
        "auth_xuid" => "xuid".into(),
        "clientid" => "minecraft".into(),
        "version_name" => meta.version_id.as_str().into(),
        "version_type" => meta.version_type.as_str().into(),
        "game_directory" => meta.game_directory.as_str().into(),
        "assets_root" => meta.assets_root.as_str().into(),
        "assets_index_name" => meta.asset_index.as_str().into(),
        // Old versions read the assets by name, not by hash.
        "game_assets" => format!("{}/virtual/{}", meta.assets_root, meta.asset_index).into(),
        "library_directory" => meta.library_directory.as_str().into(),
        "natives_directory" => meta.natives_directory.as_str().into(),
        "classpath" => meta.classpath.as_str().into(),
        "classpath_separator" => if cfg!(windows) { ";" } else { ":" }.into(),
        "launcher_name" => "Noxmera Launcher".into(),
        "launcher_version" => env!("CARGO_PKG_VERSION").into(),
        // Only a starting size: the instance's own window options come after.
        "resolution_width" => "854".into(),
        "resolution_height" => "480".into(),
        // Quick Play is not offered, so its rules never ask for these.
        "quickPlayPath" | "quickPlaySingleplayer" | "quickPlayMultiplayer" | "quickPlayRealms" => {
            "".into()
        }
        _ => return None,
    })
}

pub fn parse_args_list(args: &[ArgumentValue], meta: &LaunchMetadata) -> Vec<String> {
    let mut result = Vec::new();
    for arg in args {
        process_arg_value(arg, meta, &mut result);
    }
    result
}

fn process_arg_value(arg: &ArgumentValue, meta: &LaunchMetadata, result: &mut Vec<String>) {
    match arg {
        ArgumentValue::String(s) => {
            result.push(expand_string(s, meta));
        }
        ArgumentValue::Complex(obj) => {
            let mut allow = true;
            if let Some(rules_arr) = obj.get("rules").and_then(|v| v.as_array())
                && let Ok(rules) =
                    serde_json::from_value::<Vec<Rule>>(serde_json::Value::Array(rules_arr.clone()))
            {
                allow = should_use_library(&Some(rules), meta.architecture);
            }

            if allow && let Some(val) = obj.get("value") {
                if let Some(s) = val.as_str() {
                    result.push(expand_string(s, meta));
                } else if let Some(arr) = val.as_array() {
                    for v in arr {
                        if let Some(s) = v.as_str() {
                            result.push(expand_string(s, meta));
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(name: &str) -> Library {
        serde_json::from_value(serde_json::json!({"name": name})).unwrap()
    }

    #[test]
    fn apple_silicon_uses_arm_java_only_with_matching_lwjgl() {
        let modern = vec![library("org.lwjgl:lwjgl:3.3.3:natives-macos-arm64")];
        let legacy = vec![library("org.lwjgl:lwjgl:3.2.1")];
        assert_eq!(
            game_architecture_for("macos", "aarch64", &modern),
            "aarch64"
        );
        assert_eq!(game_architecture_for("macos", "aarch64", &legacy), "x86_64");
        assert_eq!(game_architecture_for("macos", "x86_64", &modern), "x86_64");
        assert_eq!(
            game_architecture_for("linux", "aarch64", &legacy),
            "aarch64"
        );
    }

    #[test]
    fn macos_native_jars_do_not_mix_intel_and_arm() {
        assert!(native_matches("natives-macos-arm64", "macos", "aarch64"));
        assert!(!native_matches("natives-macos", "macos", "aarch64"));
        assert!(!native_matches("natives-macos-arm64", "macos", "x86_64"));
        assert!(native_matches("natives-macos", "macos", "x86_64"));
        assert!(native_matches("natives-osx", "macos", "x86_64"));
        assert!(!native_matches("natives-windows", "macos", "x86_64"));
        assert!(native_matches("natives-linux", "linux", "x86_64"));
    }

    #[test]
    fn windows_natives_do_not_mix_32_bit_64_bit_and_arm() {
        assert!(native_matches("natives-windows-32", "windows", "x86"));
        assert!(!native_matches("natives-windows-32", "windows", "x86_64"));
        assert!(native_matches("natives-windows-64", "windows", "x86_64"));
        assert!(!native_matches("natives-windows-64", "windows", "x86"));
        assert!(!native_matches("natives-windows", "windows", "aarch64"));
        assert!(native_matches(
            "natives-windows-arm64",
            "windows",
            "aarch64"
        ));
        assert!(!native_matches(
            "natives-windows-arm64",
            "windows",
            "x86_64"
        ));
        assert!(!native_matches("natives-linux", "windows", "x86_64"));
        let legacy = vec![library("org.lwjgl:lwjgl:3.2.1")];
        let modern = vec![library("org.lwjgl:lwjgl:3.3.3:natives-windows-arm64")];
        assert_eq!(
            game_architecture_for("windows", "aarch64", &legacy),
            "x86_64"
        );
        assert_eq!(
            game_architecture_for("windows", "aarch64", &modern),
            "aarch64"
        );
    }

    #[test]
    fn architecture_only_mojang_rules_are_parsed_and_checked() {
        let rules: Option<Vec<Rule>> =
            serde_json::from_str(r#"[{"action":"allow","os":{"arch":"x86"}}]"#).unwrap();
        assert!(!rules_match(&rules, "macos", "aarch64"));
        assert!(!rules_match(&rules, "macos", "x86_64"));
        assert!(rules_match(&rules, "windows", "x86"));
    }

    #[test]
    fn library_rules_respect_os_and_last_matching_action() {
        let rules: Option<Vec<Rule>> = serde_json::from_str(
            r#"[{"action":"allow"},{"action":"disallow","os":{"name":"osx"}}]"#,
        )
        .unwrap();
        assert!(!rules_match(&rules, "macos", "aarch64"));
        assert!(rules_match(&rules, "linux", "x86_64"));
    }

    #[test]
    fn legacy_lwjgl_rules_only_select_debug_build_on_macos_10_5() {
        let normal: Option<Vec<Rule>> = serde_json::from_value(serde_json::json!([
            {"action":"allow"},
            {"action":"disallow","os":{"name":"osx","version":r"^10\.5\.\d$"}}
        ]))
        .unwrap();
        let debug: Option<Vec<Rule>> = serde_json::from_value(serde_json::json!([
            {"action":"allow","os":{"name":"osx","version":r"^10\.5\.\d$"}}
        ]))
        .unwrap();
        for version in ["10.15.7", "14.7.1", "26.0.1"] {
            assert!(rules_match_version(
                &normal,
                "macos",
                "x86_64",
                Some(version)
            ));
            assert!(!rules_match_version(
                &debug,
                "macos",
                "x86_64",
                Some(version)
            ));
        }
        assert!(!rules_match_version(
            &normal,
            "macos",
            "x86_64",
            Some("10.5.8")
        ));
        assert!(rules_match_version(
            &debug,
            "macos",
            "x86_64",
            Some("10.5.8")
        ));
        assert!(!rules_match_version(&debug, "macos", "x86_64", None));
        assert!(rules_match_version(
            &normal,
            "linux",
            "x86_64",
            Some("6.8.1")
        ));
        assert!(!rules_match_version(
            &debug,
            "linux",
            "x86_64",
            Some("10.5.8")
        ));
    }

    #[test]
    fn the_system_version_is_read_behind_any_translated_label() {
        for (output, version) in [
            (
                &b"\r\nMicrosoft Windows [Version 10.0.26100.9711]\r\n"[..],
                "10.0.26100.9711",
            ),
            // Spanish Windows, code page 850.
            (
                b"\r\nMicrosoft Windows [Versi\xa2n 10.0.22631.4317]\r\n",
                "10.0.22631.4317",
            ),
            (b"14.7.1\n", "14.7.1"),
            (b"6.8.1-arch1-1\n", "6.8.1-arch1-1"),
        ] {
            assert_eq!(version_number(output).as_deref(), Some(version));
        }
        assert_eq!(version_number(b"Microsoft Windows"), None);
        let rules: Option<Vec<Rule>> = serde_json::from_str(
            r#"[{"action":"allow","os":{"name":"windows","version":"^10\\."}}]"#,
        )
        .unwrap();
        let spanish = version_number(b"Microsoft Windows [Versi\xa2n 10.0.22631.4317]");
        assert!(rules_match_version(
            &rules,
            "windows",
            "x86_64",
            spanish.as_deref()
        ));
    }

    fn metadata() -> LaunchMetadata {
        LaunchMetadata {
            player_name: "Player".into(),
            uuid: "uuid".into(),
            access_token: "token".into(),
            user_type: "msa".into(),
            version_id: "1.21.1".into(),
            asset_index: "17".into(),
            game_directory:
                "/Users/test/Library/Application Support/Noxmera Launcher/instances/Test".into(),
            assets_root: "/Users/test/Library/Application Support/Noxmera Launcher/assets".into(),
            natives_directory: "/Users/test/Library/Application Support/Noxmera Launcher/natives"
                .into(),
            classpath: "/a b/client.jar:/a b/lwjgl.jar".into(),
            library_directory: "/a b".into(),
            version_type: "release".into(),
            architecture: "aarch64",
        }
    }

    #[test]
    fn slots_are_filled_once_and_unknown_ones_stay() {
        let mut meta = metadata();
        meta.game_directory = "/games/${classpath}".into();
        assert_eq!(
            expand_string("--gameDir=${game_directory}", &meta),
            "--gameDir=/games/${classpath}"
        );
        assert_eq!(
            expand_string("${auth_session}|${new_slot}|${user_type}${", &meta),
            "token:token:uuid|${new_slot}|msa${"
        );
        assert_eq!(expand_string("plain", &meta), "plain");
        assert_eq!(expand_string("${quickPlayPath}", &meta), "");
    }

    #[test]
    fn macos_jvm_options_and_paths_with_spaces_survive_expansion() {
        let meta = metadata();
        let args: Vec<ArgumentValue> = serde_json::from_str(
            r#"[
            {"rules":[{"action":"allow","os":{"name":"osx"}}],"value":["-XstartOnFirstThread"]},
            {"rules":[{"action":"allow","os":{"arch":"x86"}}],"value":"-Xss1M"},
            "-Djava.library.path=${natives_directory}","-cp","${classpath}"
        ]"#,
        )
        .unwrap();
        let expanded = parse_args_list(&args, &meta);
        assert!(!expanded.contains(&"-Xss1M".to_string()));
        assert!(expanded.contains(&format!("-Djava.library.path={}", meta.natives_directory)));
        assert_eq!(expanded.last(), Some(&meta.classpath));
        #[cfg(target_os = "macos")]
        assert_eq!(expanded.first().unwrap(), "-XstartOnFirstThread");
    }
}
