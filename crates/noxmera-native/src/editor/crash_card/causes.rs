//! What the notice says about each cause: a title that names the mod, and a line with the
//! reason.
use super::fixes::Details;
use crate::{
    editor::conflicts::short,
    i18n::{localized_format, tr},
};
use gpui::App;
use noxmera_core::crash_analysis::{Analysis, Cause, Missing};

/// The loader's wording of a version ("version 0.9.2+mc26.3 or later", "[11,)") as the
/// player would say it; `None` when any version will do.
pub(super) fn wanted(text: &str, cx: &App) -> Option<String> {
    let text = text.trim();
    if matches!(text, "" | "*" | "any version") {
        return None;
    }
    let later = |version: &str| {
        let version = short(version.trim());
        localized_format!(cx, "{version} or later", "{version} o posterior")
    };
    let between = |from: &str, to: &str| {
        let (from, to) = (short(from.trim()), short(to.trim()));
        localized_format!(cx, "between {from} and {to}", "entre {from} y {to}")
    };
    if let Some(version) = text.strip_prefix("any version after ") {
        let version = short(version);
        return Some(localized_format!(
            cx,
            "later than {version}",
            "posterior a {version}"
        ));
    }
    if let Some(version) = text.strip_prefix("any version before ") {
        let version = short(version);
        return Some(localized_format!(
            cx,
            "earlier than {version}",
            "anterior a {version}"
        ));
    }
    if let Some((from, to)) = text
        .strip_prefix("any version between ")
        .and_then(|range| range.split_once(" and "))
    {
        let bare = |side: &str| side.split(" (").next().unwrap_or(side).to_owned();
        return Some(between(&bare(from), &bare(to)));
    }
    if let Some((from, to)) = text
        .strip_prefix('[')
        .and_then(|range| range.strip_suffix([')', ']']))
        .and_then(|range| range.split_once(','))
        .filter(|(from, to)| !from.trim().is_empty() && !to.contains(','))
    {
        return Some(if to.trim().is_empty() {
            later(from)
        } else {
            between(from, to)
        });
    }
    let version = text.strip_prefix("version ").unwrap_or(text);
    if let Some(version) = version.strip_suffix(" or later") {
        return Some(later(version));
    }
    if let Some(version) = version.strip_suffix(" or earlier") {
        let version = short(version);
        return Some(localized_format!(
            cx,
            "{version} or earlier",
            "{version} o anterior"
        ));
    }
    Some(short(version).to_owned())
}
/// `Sodium 0.9.2 o posterior`.
pub(super) fn with_version(name: &str, version: &str, cx: &App) -> String {
    match wanted(version, cx) {
        Some(version) => format!("{name} {version}"),
        None => name.to_owned(),
    }
}
/// `Iris y Sodium`, but `Sodium e Iris`.
fn both(first: &str, second: &str, cx: &App) -> String {
    let sound = second.to_lowercase();
    if sound.starts_with('i') || sound.starts_with("hi") {
        localized_format!(cx, "{first} and {second}", "{first} e {second}")
    } else {
        localized_format!(cx, "{first} and {second}", "{first} y {second}")
    }
}
/// `Iris, Sodium y Lithium`.
pub(super) fn listed(names: &[String], cx: &App) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => {
            let first = first.join(", ");
            both(&first, last, cx)
        }
    }
}

fn missing(all: &[Missing], details: Option<&Details>, cx: &App) -> (String, String) {
    let names: Vec<_> = all
        .iter()
        .map(|item| Details::name_of(details, item))
        .collect();
    if let [one] = all {
        let name = &names[0];
        let askers = Details::askers_of(details, one);
        let off = details.is_some_and(|details| details.is_off(&one.id));
        let title = if off {
            localized_format!(
                cx,
                "Minecraft closed: {name} is disabled",
                "Minecraft se cerró: {name} está desactivado"
            )
        } else {
            localized_format!(
                cx,
                "Minecraft closed: {name} is missing",
                "Minecraft se cerró: falta {name}"
            )
        };
        let line = if let [asker] = askers.as_slice() {
            let needs = with_version(name, &one.version, cx);
            localized_format!(cx, "{asker} needs {needs}", "{asker} necesita {needs}")
        } else {
            let askers = listed(&askers, cx);
            localized_format!(cx, "{askers} need it", "{askers} lo necesitan")
        };
        return (title, line);
    }
    let count = all.len();
    let title = localized_format!(
        cx,
        "Minecraft closed: {count} mods are missing",
        "Minecraft se cerró: faltan {count} mods"
    );
    (title, listed(&names, cx))
}

pub(super) fn headline(
    analysis: &Analysis,
    details: Option<&Details>,
    cx: &App,
) -> (String, String) {
    let Some(cause) = &analysis.cause else {
        return rate_limit(analysis, cx);
    };
    let failed = || {
        tr(
            cx,
            "Minecraft closed because of an error",
            "Minecraft se cerró por un error",
        )
    };
    match cause {
        Cause::MissingDependency { .. } if !analysis.missing.is_empty() => {
            missing(&analysis.missing, details, cx)
        }
        Cause::MissingDependency {
            requester,
            dependency,
            version,
        } => {
            let needs = with_version(dependency, version, cx);
            let line = localized_format!(
                cx,
                "{requester} needs {needs}",
                "{requester} necesita {needs}"
            );
            (failed(), line)
        }
        Cause::WrongDependency {
            requester,
            dependency,
            version,
            present,
            ..
        } => {
            let present = short(present);
            let title = localized_format!(
                cx,
                "Minecraft closed: {requester} does not work with {dependency} {present}",
                "Minecraft se cerró: {requester} no funciona con {dependency} {present}"
            );
            let needs = with_version(dependency, version, cx);
            (
                title,
                localized_format!(cx, "Needs {needs}", "Necesita {needs}"),
            )
        }
        Cause::Incompatible { first, second } => {
            let both = both(first, second, cx);
            let title = localized_format!(
                cx,
                "Minecraft closed: {both} do not work together",
                "Minecraft se cerró: {both} no funcionan juntos"
            );
            let line = tr(
                cx,
                "Only one of them can stay",
                "Solo puede quedar uno de los dos",
            );
            (title, line)
        }
        Cause::Duplicate { id, .. } => {
            let name = details.and_then(|details| details.parts.first());
            let name = name.map_or(id, |part| &part.name);
            let title = localized_format!(
                cx,
                "Minecraft closed: {name} is repeated",
                "Minecraft se cerró: {name} está repetido"
            );
            (title, tr(cx, "Keep only one copy", "Deja solo una copia"))
        }
        Cause::Mixin { id } => {
            let name = details.and_then(|details| details.parts.first());
            let name = name.map_or(id, |part| &part.name);
            let title = localized_format!(
                cx,
                "Minecraft closed: {name} failed while loading",
                "Minecraft se cerró: {name} falló al cargarse"
            );
            let line = tr(
                cx,
                "It may not be for this Minecraft version, or clash with another mod",
                "Puede que no sea para esta versión de Minecraft o que choque con otro mod",
            );
            (title, line)
        }
        Cause::JavaTooOld { required } => {
            let title = match required {
                Some(version) => localized_format!(
                    cx,
                    "Minecraft closed: a mod needs Java {version} or later",
                    "Minecraft se cerró: un mod necesita Java {version} o posterior"
                ),
                None => tr(
                    cx,
                    "Minecraft closed: a mod needs a newer Java",
                    "Minecraft se cerró: un mod necesita un Java más nuevo",
                ),
            };
            let line = tr(
                cx,
                "Choose a newer one in the instance settings",
                "Elige uno más nuevo en los ajustes de la instancia",
            );
            (title, line)
        }
        Cause::OutOfMemory => (
            tr(
                cx,
                "Minecraft closed: it ran out of memory",
                "Minecraft se cerró: se quedó sin memoria",
            ),
            tr(
                cx,
                "Give it more RAM in the instance settings",
                "Dale más RAM en los ajustes de la instancia",
            ),
        ),
        Cause::ShutdownHang => (
            tr(
                cx,
                "Minecraft took too long to close",
                "Minecraft tardó en cerrarse",
            ),
            tr(
                cx,
                "It closed by itself after a few seconds, with your game already saved. A mod usually leaves something running on exit. Nothing to do unless it happens while you play.",
                "Se cerró solo a los pocos segundos, con tu partida ya guardada. Suele ser un mod que deja algo abierto al salir. No hace falta hacer nada, salvo que pase mientras juegas.",
            ),
        ),
        Cause::Suspected => {
            let names: Vec<_> = analysis
                .suspects
                .iter()
                .map(|suspect| {
                    if suspect.name.is_empty() {
                        &suspect.id
                    } else {
                        &suspect.name
                    }
                })
                .cloned()
                .collect();
            let names = listed(&names, cx);
            let line = localized_format!(
                cx,
                "The crash report points at {names}, but it is not certain",
                "El informe del error señala a {names}, pero no es seguro"
            );
            (failed(), line)
        }
        Cause::Unknown { description } => {
            let line = match description {
                Some(text) => localized_format!(
                    cx,
                    "No clear cause was found. The report says: “{text}”",
                    "No se encontró una causa clara. El informe dice: «{text}»"
                ),
                None => tr(
                    cx,
                    "No clear cause was found",
                    "No se encontró una causa clara",
                ),
            };
            (failed(), line)
        }
    }
}

/// Mojang's 429: not a crash, and it can come with one.
pub(super) fn rate_limit(analysis: &Analysis, cx: &App) -> (String, String) {
    let title = tr(
        cx,
        "Mojang limited the requests of this session",
        "Mojang limitó las consultas de esta partida",
    );
    let mut line = tr(
        cx,
        "Your skin or joining servers may fail until you restart.",
        "Tu skin o la entrada a servidores pueden fallar hasta reiniciar.",
    );
    if analysis.essential {
        line.push(' ');
        line.push_str(&tr(
            cx,
            "Essential queries Mojang on its own at startup and often causes this.",
            "Essential consulta a Mojang por su cuenta al arrancar y suele provocarlo.",
        ));
    }
    (title, line)
}
