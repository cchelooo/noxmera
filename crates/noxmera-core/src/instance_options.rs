//! Per-instance launch overrides, independent of the UI and shell.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LaunchSettings {
    pub game_window: Option<GameWindow>,
    pub console: Option<ConsoleWindow>,
    pub game_time: Option<GameTime>,
    pub auto_join: Option<AutoJoin>,
    pub java_arguments: String,
    /// Distinguishes an explicitly empty override from inherited arguments.
    pub override_java_arguments: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GameWindow {
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub hide_launcher: bool,
    /// Closes the main window while the game runs (frees its memory) and opens it
    /// again when the game exits; wins over `hide_launcher`.
    pub close_launcher: bool,
    pub quit_launcher: bool,
}
impl Default for GameWindow {
    fn default() -> Self {
        Self {
            width: 854,
            height: 480,
            fullscreen: false,
            hide_launcher: false,
            close_launcher: false,
            quit_launcher: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ConsoleWindow {
    pub show_on_launch: bool,
    pub show_on_crash: bool,
    pub close_on_exit: bool,
}
impl Default for ConsoleWindow {
    fn default() -> Self {
        Self {
            show_on_launch: true,
            show_on_crash: true,
            close_on_exit: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GameTime {
    pub show: bool,
    pub record: bool,
}
impl Default for GameTime {
    fn default() -> Self {
        Self {
            show: true,
            record: true,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "target", rename_all = "snake_case")]
pub enum AutoJoin {
    Server(String),
    World(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitPresentation {
    pub show_console: bool,
    pub close_console: bool,
    pub restore_launcher: bool,
    pub quit_launcher: bool,
}
impl LaunchSettings {
    pub fn exit_presentation(&self, failed: bool, other_games: bool) -> ExitPresentation {
        let show_console = failed && self.console().show_on_crash;
        let quit_launcher = self.window().quit_launcher && !other_games && !show_console;
        ExitPresentation {
            show_console,
            close_console: self.console().close_on_exit && !show_console,
            restore_launcher: (self.window().hide_launcher || self.window().close_launcher)
                && !other_games
                && !quit_launcher,
            quit_launcher,
        }
    }

    pub fn window(&self) -> GameWindow {
        self.game_window.clone().unwrap_or_default()
    }
    pub fn console(&self) -> ConsoleWindow {
        self.console.clone().unwrap_or_default()
    }
    pub fn time(&self) -> GameTime {
        self.game_time.clone().unwrap_or_default()
    }
    pub fn validate(&self) -> Result<(), String> {
        let window = self.window();
        if !(320..=16384).contains(&window.width) || !(200..=16384).contains(&window.height) {
            return Err(
                "El tamaño de ventana debe estar entre 320×200 y 16384×16384 píxeles".into(),
            );
        }
        if let Some(join) = &self.auto_join {
            match join {
                AutoJoin::Server(server) => {
                    server_address(server)?;
                }
                AutoJoin::World(world) => {
                    crate::storage::validate_name(world)?;
                }
            }
        }
        java_arguments(&self.java_arguments)?;
        Ok(())
    }
}
/// Quoting groups JVM arguments; no shell expansion, commands or environment substitution.
pub fn java_arguments(value: &str) -> Result<Vec<String>, String> {
    if value.len() > 8192 || value.chars().any(char::is_control) {
        return Err(
            "Los argumentos Java admiten hasta 8192 bytes sin caracteres de control".into(),
        );
    }
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut chars = value.chars().peekable();
    for ch in chars.by_ref() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                args.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if quote.is_some() {
        return Err("Los argumentos Java contienen comillas sin cerrar".into());
    }
    if !current.is_empty() {
        args.push(current);
    }
    if args.len() > 128 {
        return Err("Demasiados argumentos Java (máximo 128)".into());
    }
    for arg in &args {
        if !arg.starts_with('-')
            || arg.starts_with("-Xms")
            || arg.starts_with("-Xmx")
            || matches!(
                arg.as_str(),
                "-cp" | "-classpath" | "--class-path" | "-jar" | "-m" | "--module"
            )
            || arg.starts_with("--class-path=")
            || arg.starts_with("--module=")
        {
            return Err("Usa Memory para -Xms/-Xmx; los argumentos deben ser opciones JVM sin sustituir el classpath o la clase principal".into());
        }
    }
    Ok(args)
}
pub fn server_address(value: &str) -> Result<(String, u16), String> {
    if value.is_empty()
        || value.len() > 255
        || value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\' | '?' | '#'))
    {
        return Err("Introduce un servidor como host:puerto, sin URL ni espacios".into());
    }
    let (host, port) = if let Some(bracketed) = value.strip_prefix('[') {
        let (host, suffix) = bracketed.split_once(']').ok_or("Dirección IPv6 inválida")?;
        host.parse::<std::net::Ipv6Addr>()
            .map_err(|_| "Dirección IPv6 inválida")?;
        let port = if suffix.is_empty() {
            25565
        } else {
            suffix
                .strip_prefix(':')
                .ok_or("Puerto inválido")?
                .parse()
                .map_err(|_| "Puerto inválido")?
        };
        (host.to_owned(), port)
    } else if let Some((host, port)) = value.rsplit_once(':') {
        if host.contains(':') {
            return Err("Usa [IPv6]:puerto".into());
        }
        (
            host.to_owned(),
            port.parse().map_err(|_| "Puerto inválido")?,
        )
    } else {
        (value.to_owned(), 25565)
    };
    if host.is_empty()
        || port == 0
        || (!host.contains(':')
            && !host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
    {
        return Err("Dirección o puerto de servidor inválidos".into());
    }
    Ok((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoting_is_literal_and_launch_owned_arguments_cannot_be_replaced() {
        assert_eq!(
            java_arguments(r#"-XX:+UseG1GC "-Dlabel=two words" -Dpath=C:\Java"#).unwrap(),
            ["-XX:+UseG1GC", "-Dlabel=two words", r"-Dpath=C:\Java"]
        );
        for invalid in [
            "-Xmx8G",
            "-Xms1G",
            "-jar bad.jar",
            "@args",
            "--class-path=other",
            "\"-Dbad",
            "-Dfoo\nbar",
        ] {
            assert!(java_arguments(invalid).is_err(), "{invalid}");
        }
    }
    #[test]
    fn defaults_and_server_validation_are_bounded() {
        assert!(LaunchSettings::default().validate().is_ok());
        assert_eq!(
            server_address("localhost").unwrap(),
            ("localhost".into(), 25565)
        );
        assert_eq!(
            server_address("[::1]:25566").unwrap(),
            ("::1".into(), 25566)
        );
        for value in [
            "",
            "host:0",
            "http://host",
            "host:abc",
            "host:65536",
            "../world",
            "host name",
        ] {
            assert!(server_address(value).is_err());
        }
    }
    #[test]
    fn crashes_keep_logs_visible_and_other_games_prevent_quitting() {
        let settings = LaunchSettings {
            game_window: Some(GameWindow {
                hide_launcher: true,
                quit_launcher: true,
                ..Default::default()
            }),
            console: Some(ConsoleWindow {
                close_on_exit: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let crash = settings.exit_presentation(true, false);
        assert!(crash.show_console && crash.restore_launcher);
        assert!(!crash.close_console && !crash.quit_launcher);
        assert!(!settings.exit_presentation(false, true).quit_launcher);
        let normal = settings.exit_presentation(false, false);
        assert!(normal.close_console && normal.quit_launcher);
        assert!(!normal.show_console && !normal.restore_launcher);
    }
    #[test]
    fn a_launcher_closed_while_playing_comes_back_unless_it_quits_or_others_play() {
        let closed = |quit| LaunchSettings {
            game_window: Some(GameWindow {
                close_launcher: true,
                quit_launcher: quit,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(
            closed(false)
                .exit_presentation(false, false)
                .restore_launcher
        );
        assert!(
            !closed(false)
                .exit_presentation(false, true)
                .restore_launcher
        );
        let quits = closed(true).exit_presentation(false, false);
        assert!(quits.quit_launcher && !quits.restore_launcher);
        // A crash shows the console, so the launcher comes back instead of quitting.
        let crash = closed(true).exit_presentation(true, false);
        assert!(crash.restore_launcher && !crash.quit_launcher);
        // Saved before this option existed: stays off.
        let old: GameWindow = serde_json::from_str(r#"{"hideLauncher":true}"#).unwrap();
        assert!(old.hide_launcher && !old.close_launcher);
    }
}
