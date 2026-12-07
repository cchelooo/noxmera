use super::models::{ArgumentValue, VersionDetails};
use crate::{
    Instance,
    instance_options::{AutoJoin, GameWindow},
};
use std::path::Path;

fn supports(details: &VersionDetails, flag: &str) -> bool {
    details
        .arguments
        .as_ref()
        .and_then(|args| args.game.as_ref())
        .is_some_and(|args| {
            args.iter().any(|arg| match arg {
                ArgumentValue::String(value) => value == flag,
                ArgumentValue::Complex(value) => value.get("value").is_some_and(|value| {
                    value.as_str() == Some(flag)
                        || value.as_array().is_some_and(|items| {
                            items.iter().any(|item| item.as_str() == Some(flag))
                        })
                }),
            })
        })
}
fn replace_pair(args: &mut Vec<String>, flag: &str, value: String) {
    let mut index = 0;
    while index < args.len() {
        if args[index] == flag {
            args.remove(index);
            if index < args.len() {
                args.remove(index);
            }
        } else {
            index += 1;
        }
    }
    args.extend([flag.into(), value]);
}
pub(super) fn game_arguments(
    instance: &Instance,
    vanilla: &VersionDetails,
    game: &Path,
    args: &mut Vec<String>,
) -> Result<(), String> {
    let settings = &instance.launch_settings;
    settings.validate()?;
    let modern_main = vanilla.main_class == "net.minecraft.client.main.Main";
    if let Some(window) = &settings.game_window {
        if modern_main || vanilla.arguments.is_some() {
            replace_pair(args, "--width", window.width.to_string());
            replace_pair(args, "--height", window.height.to_string());
            if window.fullscreen && !args.iter().any(|arg| arg == "--fullscreen") {
                args.push("--fullscreen".into());
            }
        } else if window.fullscreen
            || (window.width, window.height)
                != (GameWindow::default().width, GameWindow::default().height)
        {
            return Err(
                "Esta versión antigua no admite estos ajustes de ventana desde el launcher".into(),
            );
        }
    }
    match &settings.auto_join {
        Some(AutoJoin::Server(server)) if supports(vanilla, "--quickPlayMultiplayer") => {
            replace_pair(args, "--quickPlayMultiplayer", server.clone());
        }
        Some(AutoJoin::Server(server)) if modern_main => {
            let (host, port) = crate::instance_options::server_address(server)?;
            replace_pair(args, "--server", host);
            replace_pair(args, "--port", port.to_string());
        }
        Some(AutoJoin::World(world)) if supports(vanilla, "--quickPlaySingleplayer") => {
            let path = crate::storage::safe_relative(game, &format!("saves/{world}"))?;
            if !path.is_dir() {
                return Err("El mundo de auto-join ya no existe en esta instancia".into());
            }
            replace_pair(args, "--quickPlaySingleplayer", world.clone());
        }
        Some(_) => return Err("Esta versión no admite auto-join al destino seleccionado".into()),
        None => {}
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modern_and_legacy_join_resolution_and_worlds_use_actual_supported_flags() {
        let root = tempfile::tempdir().unwrap();
        let modern: VersionDetails = serde_json::from_value(serde_json::json!({"mainClass":"net.minecraft.client.main.Main","libraries":[],"arguments":{"game":[{"rules":[{"action":"allow","features":{"is_quick_play_multiplayer":true}}],"value":["--quickPlayMultiplayer","${quickPlayMultiplayer}"]},"--quickPlaySingleplayer"]}})).unwrap();
        let mut instance = Instance::new("Fixture".into(), "1.21.1".into());
        instance.launch_settings.game_window = Some(GameWindow {
            width: 1280,
            height: 720,
            fullscreen: true,
            ..Default::default()
        });
        instance.launch_settings.auto_join = Some(AutoJoin::Server("localhost:25566".into()));
        let mut args = vec![
            "--width".into(),
            "854".into(),
            "--height".into(),
            "480".into(),
        ];
        game_arguments(&instance, &modern, root.path(), &mut args).unwrap();
        assert_eq!(
            args,
            [
                "--width",
                "1280",
                "--height",
                "720",
                "--fullscreen",
                "--quickPlayMultiplayer",
                "localhost:25566"
            ]
        );
        let legacy: VersionDetails = serde_json::from_value(
            serde_json::json!({"mainClass":"net.minecraft.client.main.Main","libraries":[]}),
        )
        .unwrap();
        let mut args = vec![];
        game_arguments(&instance, &legacy, root.path(), &mut args).unwrap();
        assert!(
            args.windows(4)
                .any(|args| args == ["--server", "localhost", "--port", "25566"])
        );
        instance.launch_settings.auto_join = Some(AutoJoin::World("My world".into()));
        assert!(game_arguments(&instance, &modern, root.path(), &mut vec![]).is_err());
        std::fs::create_dir_all(root.path().join("saves/My world")).unwrap();
        let mut args = vec![];
        game_arguments(&instance, &modern, root.path(), &mut args).unwrap();
        assert!(
            args.windows(2)
                .any(|args| args == ["--quickPlaySingleplayer", "My world"])
        );
        assert!(game_arguments(&instance, &legacy, root.path(), &mut vec![]).is_err());
    }
}
