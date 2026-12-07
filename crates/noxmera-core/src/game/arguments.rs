use super::models::{ArgumentValue, Library, Rule};

// --- ESTRUCTURA DE CONTEXTO ---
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

// --- JAVA Y PATHS ---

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

// Java y las librerías nativas deben usar la misma arquitectura. Las versiones
// antiguas sin LWJGL ARM64 necesitan Java Intel y Rosetta en Apple Silicon.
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
    // LWJGL publica las variantes Intel de macOS sin sufijo de arquitectura.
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
            let text = String::from_utf8(output.stdout).ok()?;
            // cmd's version is surrounded by a localized label; Unix returns it directly.
            regex::Regex::new(r"\d+(?:\.\d+)+[^\s\]]*")
                .ok()?
                .find(text.trim())
                .map(|version| version.as_str().to_owned())
        })
        .as_deref()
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

            // 1. Verificar OS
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

            // 2. Verificar Features
            if let Some(features) = &rule.features {
                for (feature, required_val) in features {
                    let my_val = match feature.as_str() {
                        "is_demo_user" => false,
                        "has_custom_resolution" => true, // Soportamos resolución
                        _ => false,                      // Por defecto false a todo lo desconocido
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

// --- ARGUMENTOS ---

pub fn expand_string(val: &str, meta: &LaunchMetadata) -> String {
    #[cfg(target_os = "windows")]
    let separator = ";";
    #[cfg(not(target_os = "windows"))]
    let separator = ":";

    val.replace("${auth_player_name}", &meta.player_name)
        .replace("${auth_uuid}", &meta.uuid)
        .replace("${auth_access_token}", &meta.access_token)
        .replace(
            "${auth_session}",
            &format!("token:{}:{}", meta.access_token, meta.uuid),
        )
        .replace("${version_name}", &meta.version_id)
        .replace("${game_directory}", &meta.game_directory)
        .replace("${assets_root}", &meta.assets_root)
        .replace(
            "${game_assets}",
            &format!("{}/virtual/{}", meta.assets_root, meta.asset_index),
        )
        .replace("${assets_index_name}", &meta.asset_index)
        // --- CORRECCIONES CLAVE ---
        .replace("${user_type}", &meta.user_type) // Usar el valor del struct
        .replace("${user_properties}", "{}")
        .replace("${auth_xuid}", "xuid")
        // --------------------------
        .replace("${version_type}", &meta.version_type)
        .replace("${library_directory}", &meta.library_directory)
        .replace("${classpath_separator}", separator)
        .replace("${classpath}", &meta.classpath)
        .replace("${natives_directory}", &meta.natives_directory)
        .replace("${launcher_name}", "Noxmera Launcher")
        .replace("${launcher_version}", "1.0.0")
        .replace("${resolution_width}", "854")
        .replace("${resolution_height}", "480")
        .replace("${clientid}", "minecraft")
        // QuickPlay vacíos
        .replace("${quickPlayPath}", "")
        .replace("${quickPlaySingleplayer}", "")
        .replace("${quickPlayMultiplayer}", "")
        .replace("${quickPlayRealms}", "")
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
    fn macos_jvm_options_and_paths_with_spaces_survive_expansion() {
        let meta = LaunchMetadata {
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
        };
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
