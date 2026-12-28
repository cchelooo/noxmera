//! Interface strings only. User names, mod descriptions and game logs keep their original text.
use crate::theme::Theme;
use gpui::{App, SharedString};

pub fn is_english(cx: &App) -> bool {
    cx.global::<Theme>().language.is_english()
}
/// Text written in both languages at the call site, in the current UI language.
pub fn tr(cx: &App, english: &str, spanish: &str) -> String {
    if is_english(cx) { english } else { spanish }.to_owned()
}
/// [`tr`] for element labels, which take a [`SharedString`].
pub fn tr_shared(cx: &App, english: &str, spanish: &str) -> SharedString {
    tr(cx, english, spanish).into()
}
pub fn text(cx: &App, spanish: impl AsRef<str>) -> SharedString {
    let spanish = match spanish.as_ref() {
        "Change group" => "Cambiar grupo",
        other => other,
    };
    if !is_english(cx) {
        return match spanish {
            "Mod actions" => "Acciones de mods",
            "World actions" => "Acciones del mundo",
            "Server actions" => "Acciones del servidor",
            "Schematic actions" => "Acciones de schematics",
            "Cancel" => "Cancelar",
            "Applying settings…" => "Aplicando ajustes…",
            "Add files" => "Añadir archivos",
            "Refresh" => "Refrescar",
            "Graphics tests" => "Pruebas gráficas",
            "Copy" => "Copiar",
            "Paste" => "Pegar",
            "Export" => "Exportar",
            "Copied" => "Copiados",
            "Pasted" => "Pegados",
            "Exported" => "Exportados",
            "Export schematics to" => "Exportar schematics a",
            "New folder" => "Nueva carpeta",
            "Open" => "Abrir",
            "Move" => "Mover",
            "Up" => "Subir",
            "TYPE" => "TIPO",
            "SIZE" => "TAMAÑO",
            "MODIFIED" => "MODIFICADO",
            "Folder" => "Carpeta",
            "Sponge schematic" => "Schematic de Sponge",
            "Structure" => "Estructura",
            "Other file" => "Otro archivo",
            "Folder name" => "Nombre de la carpeta",
            "Name" => "Nombre",
            "Move to" => "Mover a",
            "Move here" => "Mover aquí",
            "Create" => "Crear",
            "Folder created" => "Carpeta creada",
            "Renamed" => "Renombrado",
            "Moved" => "Movidos",
            "Deleted" => "Eliminados",
            "Empty folder. Add schematic files or drop them here." => "Carpeta vacía. Añade archivos de schematics o suéltalos aquí.",
            "Add schematics (.litematic, .schem, .schematic, .nbt)" => "Añadir schematics (.litematic, .schem, .schematic, .nbt)",
            "A file or folder with that name already exists" => "Ya existe un archivo o carpeta con ese nombre",
            "The items are already in that folder" => "Los elementos ya están en esa carpeta",
            "This folder no longer exists" => "Esta carpeta ya no existe",
            "Installed" => "Instalado",
            "Enable" => "Activar",
            "Disable" => "Desactivar",
            "View homepage" => "Ver página del mod",
            "Export list" => "Exportar lista",
            "No description is included in this file." => "Este archivo no incluye una descripción.",
            "Supported Sodium families: 0.2, 0.4, 0.5, 0.7, 0.8 and 0.9." => "Versiones de Sodium admitidas: 0.2, 0.4, 0.5, 0.7, 0.8 y 0.9.",
            "Litematica Settings" => "Ajustes de Litematica",
            "JEI Settings" => "Ajustes de JEI",
            "REI Settings" => "Ajustes de REI",
            "EMI Settings" => "Ajustes de EMI",
            "Load Sodium Extra config" => "Cargar configuración de Sodium Extra",
            "Animations" => "Animaciones",
            "Details" => "Detalles",
            "Rendering" => "Renderizado",
            "Extra" => "Extra",
            "Top left" => "Arriba a la izquierda",
            "Top right" => "Arriba a la derecha",
            "Bottom left" => "Abajo a la izquierda",
            "Bottom right" => "Abajo a la derecha",
            "Background" => "Fondo",
            "Shadow" => "Sombra",
            "None" => "Ninguno",
            "Defaults" => "Predeterminados",
            "Cylindrical" => "Cilíndrica",
            "Planar" => "Plana",
            "Sodium Mods Settings" => "Ajustes de Sodium Mods",
            "Xaero's Settings" => "Ajustes de Xaero’s",
            "Load Xaero config" => "Cargar configuración de Xaero’s",
            "Server name" => "Nombre del servidor",
            "Server address" => "Dirección del servidor",
            "Edit" => "Editar",
            "Add server" => "Añadir servidor",
            "Edit server" => "Editar servidor",
            "Join server" => "Entrar al servidor",
            "Move up" => "Subir",
            "Move down" => "Bajar",
            "Preview unavailable" => "Vista previa no disponible",
            "No screenshots yet. Take one in Minecraft with F2." => "No hay capturas. Haz una en Minecraft con F2.",
            "No saved servers. Add one to get started." => "No hay servidores guardados. Añade uno para comenzar.",
            "Enter a server name of up to 128 characters" => "Introduce un nombre de servidor de hasta 128 caracteres",
            "File changed outside the launcher. Refresh and try again." => "El archivo cambió fuera del launcher. Refresca la lista e inténtalo de nuevo.",
            "Invalid servers.dat; file kept" => "servers.dat no es válido; se conserva el archivo",
            "Unassigned" => "Sin asignar",
            "Minimap" => "Minimapa",
            "Radar" => "Radar",
            "Waypoints" => "Puntos de ruta",
            "World Map" => "Mapa del mundo",
            "Square" => "Cuadrado",
            "Circle" => "Círculo",
            "Load Sodium config" => "Cargar configuración de Sodium",
            "Load Litematica config" => "Cargar configuración de Litematica",
            "Sodium-specific options. Shared video options are in Minecraft Settings." => "Opciones propias de Sodium. Los ajustes de vídeo compartidos están en Minecraft Settings.",
            "Only compatible Sodium options are applied. Running instances are skipped." => "Solo se aplican opciones compatibles de Sodium. Se omiten las instancias en ejecución.",
            "Saved. Future inheritance follows the checkbox above." => "Guardado. La herencia futura depende de la casilla superior.",
            "Quality" => "Calidad",
            "Performance" => "Rendimiento",
            "Advanced" => "Avanzado",
            "Weather quality" => "Calidad del clima",
            "Leaves quality" => "Calidad de las hojas",
            "Enable clouds" => "Activar nubes",
            "Use Minecraft" => "Usar Minecraft",
            "Cloud quality" => "Calidad de las nubes",
            "Hide covered fluid surfaces" => "Ocultar superficies de fluidos cubiertas",
            "Improved fluid shaping" => "Forma mejorada de fluidos",
            "Closest-point entity sorting" => "Ordenar entidades por el punto más cercano",
            "Pixel filtering" => "Filtrado de píxeles",
            "Nearest" => "Más cercano",
            "Linear" => "Lineal",
            "Chunk builder threads (0 = Auto)" => "Hilos para construir chunks (0 = automático)",
            "Defer chunk updates" => "Aplazar actualizaciones de chunks",
            "Always" => "Siempre",
            "One frame" => "Un fotograma",
            "Zero frames" => "Cero fotogramas",
            "Animate only visible textures" => "Animar solo texturas visibles",
            "Entity culling" => "Ocultar entidades no visibles",
            "Particle culling" => "Ocultar partículas no visibles",
            "Fog occlusion" => "Oclusión por niebla",
            "Block face culling" => "Ocultar caras de bloques no visibles",
            "Use no-error OpenGL context" => "Contexto OpenGL sin comprobación de errores",
            "Translucent quad splitting" => "Dividir polígonos translúcidos",
            "Safe" => "Seguro",
            "Unlimited" => "Sin límite",
            "Advanced staging buffers" => "Búferes de transferencia avanzados",
            "CPU render-ahead limit" => "Límite de fotogramas adelantados de CPU",
            "Chunk memory allocator" => "Asignación de memoria de chunks",
            "Async" => "Asíncrona",
            "Swap" => "Intercambio",
            "Direct memory access" => "Acceso directo a memoria",
            "Vertex array objects" => "Objetos de matrices de vértices",
            "Chunk multi-draw" => "Dibujo múltiple de chunks",
            "Compact vertex format" => "Formato compacto de vértices",
            "Video Settings" => "Ajustes de vídeo",
            "Minecraft language" => "Idioma de Minecraft",
            "Search languages…" => "Buscar idiomas…",
            "Only compatible settings and languages are applied to each Minecraft version." => "Solo se aplican los ajustes e idiomas compatibles con cada versión de Minecraft.",
            "Exclusive fullscreen mode" => "Modo de pantalla completa exclusiva",
            "Max framerate (260 = Unlimited, step 10)" => "FPS máximos (260 = sin límite, pasos de 10)",
            "Reduce FPS when" => "Reducir FPS al estar",
            "Minimized" => "Minimizado",
            "GUI scale (0 = Auto)" => "Escala de interfaz (0 = automática)",
            "Exclusive fullscreen" => "Pantalla completa exclusiva",
            "Brightness (%)" => "Brillo (%)",
            "Graphics API" => "API gráfica",
            "Vulkan (experimental)" => "Vulkan (experimental)",
            "Graphics preset" => "Preajuste gráfico",
            "Custom" => "Personalizado",
            "Fast" => "Rápido",
            "Fancy" => "Detallado",
            "Fabulous" => "Fabuloso",
            "Biome blend radius (0 = Off)" => "Radio de mezcla de biomas (0 = desactivado)",
            "Render distance (chunks)" => "Distancia de renderizado (chunks)",
            "Chunk builder" => "Construcción de chunks",
            "Threaded" => "En paralelo",
            "Semi-blocking" => "Semibloqueante",
            "Fully blocking" => "Bloqueante",
            "Simulation distance (chunks)" => "Distancia de simulación (chunks)",
            "Smooth lighting" => "Iluminación suave",
            "Clouds" => "Nubes",
            "Particles" => "Partículas",
            "Decreased" => "Reducidas",
            "Minimal" => "Mínimas",
            "Mipmap levels" => "Niveles de mipmap",
            "Entity shadows" => "Sombras de entidades",
            "Entity distance (%)" => "Distancia de entidades (%)",
            "Menu background blur" => "Desenfoque del fondo del menú",
            "Cloud distance (chunks)" => "Distancia de nubes (chunks)",
            "See-through leaves" => "Hojas transparentes",
            "Improved transparency" => "Transparencia mejorada",
            "Texture filtering" => "Filtrado de texturas",
            "Anisotropic" => "Anisotrópico",
            "Anisotropic filtering" => "Filtrado anisotrópico",
            "Weather effect radius (blocks)" => "Radio del clima (bloques)",
            "Autosave indicator" => "Indicador de guardado automático",
            "Show vignette" => "Mostrar viñeta",
            "Attack indicator" => "Indicador de ataque",
            "Crosshair" => "Mira",
            "Hotbar" => "Barra rápida",
            "Chunk fade (seconds, step 0.05)" => "Transición de chunks (segundos, pasos de 0.05)",
            "Provider" => "Proveedor",
            "Architecture" => "Arquitectura",
            "Java version" => "Versión Java",
            "Java installations" => "Instalaciones Java",
            "Search Java installations" => "Buscar instalaciones Java",
            "Search…" => "Buscar…",
            "Width (pixels)" => "Ancho (píxeles)",
            "Height (pixels)" => "Alto (píxeles)",
            "Auto-join target" => "Destino de entrada automática",
            "Java arguments" => "Argumentos de Java",
            "Java executable" => "Ejecutable de Java",
            "Initial memory (MiB)" => "Memoria inicial (MiB)",
            "Maximum memory (MiB)" => "Memoria máxima (MiB)",
            "Mods require a modloader." => "Los mods requieren un modloader.",
            "At least 64 MiB. Initial memory cannot exceed maximum memory." => "Al menos 64 MiB. La memoria inicial no puede superar la máxima.",
            "Changes take effect the next time you launch this instance." => "Los cambios se aplican al siguiente lanzamiento de esta instancia.",
            "Minimize" => "Minimizar",
            "Maximize" => "Maximizar",
            "Restore" => "Restaurar",
            "Close" => "Cerrar",
            "Preview cape as elytra" => "Ver la capa como elytra",
            "Apply to already created instances" => "Aplicar a instancias ya creadas",
            "Save your preferences. Existing instances change only when selected below." => "Guarda tus preferencias. Las instancias existentes cambian solo al marcarlas abajo.",
            "On Save, applies this profile to existing instances. Running instances are skipped." => "Al guardar, aplica el perfil a las instancias existentes. Se omiten las que están en ejecución.",
            "Assets" => "Recursos",

            "Explore Modrinth" => "Explorar Modrinth",
            "Category (soon) ▾" => "Categoría (pronto) ▾",
            "Minecraft (soon) ▾" => "Minecraft (pronto) ▾",
            "Modloader (soon) ▾" => "Modloader (pronto) ▾",
            "All versions" => "Todas las versiones",
            "All loaders" => "Todos los loaders",
            "Not applicable" => "No aplica",
            "Search versions…" => "Buscar versiones…",
            "Search loaders…" => "Buscar loaders…",
            "Loading Minecraft versions…" => "Cargando versiones de Minecraft…",
            "Deselect instance to edit filters." => "Desmarca la instancia para editar filtros.",
            "Select a Minecraft version to filter CurseForge by modloader." => {
                "Selecciona una versión de Minecraft para filtrar CurseForge por modloader."
            }
            "Category" => "Categoría",
            "Environment" => "Entorno",
            "Language" => "Idioma",
            "All environments" => "Todos los entornos",
            "Client" => "Cliente",
            "Server" => "Servidor",
            "All categories" => "Todas las categorías",
            "Search categories…" => "Buscar categorías…",
            "Loading categories…" => "Cargando categorías…",
            "Categories" => "Categorías",
            "More options" => "Más opciones",
            "More options below" => "Hay más opciones abajo",
            "Search pages, settings, instances or mods…" => "Busca páginas, ajustes, instancias o mods…",
            "↑ ↓ to choose | Enter to open | Esc to close" => "↑ ↓ para elegir | Enter para abrir | Esc para cerrar",
            "Add mod, modpack, resource pack or data pack to pick the type." => {
                "Añade mod, modpack, pack de recursos o pack de datos para elegir el tipo."
            }
            "Features" => "Características",
            "Resolutions" => "Resoluciones",
            "Performance impact" => "Impacto en el rendimiento",
            "Clear filters" => "Quitar filtros",
            "Remove filter" => "Quitar filtro",
            "Click once to require, twice to exclude." => "Un clic para exigir, dos para excluir.",
            "Type" => "Tipo",
            "Type:" => "Tipo:",
            "Instance" => "Instancia",
            "Instance:" => "Instancia:",
            "All instances" => "Todas las instancias",
            "Search instances…" => "Buscar instancias…",
            "No matching instances" => "No hay instancias que coincidan",
            "Search type…" => "Buscar tipo…",
            "Player" => "Jugador",
            "Search player…" => "Buscar jugador…",
            "Mod" => "Mod",
            "Modpack" => "Modpack",
            "Resource pack" => "Pack de recursos",
            "Data pack" => "Pack de datos",
            "Instances:" => "Instancias:",
            "Select again to clear." => "Pulsa otra vez para desmarcar.",
            "No instances yet." => "Aún no hay instancias.",
            "You cannot import a modpack into an existing instance." => {
                "No puedes importar un modpack a una instancia existente."
            }
            "Deselect instance" => "Desmarcar instancia",
            "or switch to" => "o cambia a",
            "Vanilla cannot load mods. Select an instance with a modloader." => {
                "Vanilla no carga mods. Selecciona una instancia con modloader."
            }
            "All versions and loaders | Select an instance to filter." => {
                "Todas las versiones y loaders | Selecciona una instancia para filtrar."
            }
            "Download file" => "Descargar archivo",
            "Abort" => "Abortar",
            "Downloading file…" => "Descargando archivo…",
            "File saved." => "Archivo guardado.",
            "CONTENT" => "CONTENIDO",
            "FILES" => "ARCHIVOS",
            "Import" => "Importar",
            "Sync" => "Sincronizar",
            "Minecraft Settings" => "Ajustes de Minecraft",
            "Share your preferences between new instances." => {
                "Comparte tus preferencias entre instancias nuevas."
            }
            "Save once, use in new instances. Existing instances keep their settings." => {
                "Guarda una vez y úsalo en instancias nuevas. Las existentes conservan sus ajustes."
            }
            "Apply to new instances" => "Aplicar a instancias nuevas",
            "Controls" => "Controles",
            "Keybinds" => "Atajos",
            "Sounds" => "Sonidos",
            "Accessibility" => "Accesibilidad",
            "Load options.txt" => "Cargar options.txt",
            "Vanilla defaults" => "Valores de Minecraft",
            "Clear" => "Quitar",
            "Press a key or mouse button. Esc unbinds it." => {
                "Pulsa una tecla o botón del ratón. Esc la deja sin asignar."
            }
            "Saved. New instances will use this profile." => {
                "Guardado. Las instancias nuevas usarán este perfil."
            }
            "Saved. Automatic import is disabled." => {
                "Guardado. La importación automática está desactivada."
            }
            "Loaded into the editor. Save to apply to new instances." => {
                "Cargado en el editor. Guarda para aplicarlo a instancias nuevas."
            }
            "FOV (30–110°)" => "FOV (30–110°)",
            "Sensitivity (0–200%)" => "Sensibilidad (0–200%)",
            "Forward" => "Avanzar",
            "Back" => "Volver",
            "Left" => "Izquierda",
            "Right" => "Derecha",
            "Jump" => "Saltar",
            "Sneak" => "Agacharse",
            "Sprint" => "Correr",
            "Attack / destroy" => "Atacar / destruir",
            "Use / place" => "Usar / colocar",
            "Pick block" => "Seleccionar bloque",
            "Inventory" => "Inventario",
            "Drop item" => "Soltar objeto",
            "Swap offhand" => "Intercambiar mano secundaria",
            "Chat" => "Chat",
            "Command" => "Comando",
            "Player list" => "Lista de jugadores",
            "Perspective" => "Perspectiva",
            "Screenshot" => "Captura de pantalla",
            "Fullscreen" => "Pantalla completa",
            "Advancements" => "Progresos",
            "Master volume (%)" => "Volumen general (%)",
            "Music (%)" => "Música (%)",
            "Jukebox / note blocks (%)" => "Tocadiscos / bloques musicales (%)",
            "Weather (%)" => "Clima (%)",
            "Blocks (%)" => "Bloques (%)",
            "Hostile creatures (%)" => "Criaturas hostiles (%)",
            "Friendly creatures (%)" => "Criaturas amistosas (%)",
            "Players (%)" => "Jugadores (%)",
            "Ambient (%)" => "Ambiente (%)",
            "Voice (%)" => "Voz (%)",
            "UI (%)" => "Interfaz (%)",
            "Auto-jump" => "Salto automático",
            "View bobbing" => "Balanceo de cámara",
            "Subtitles" => "Subtítulos",
            "Directional audio" => "Audio direccional",
            "Toggle sneak" => "Alternar agacharse",
            "Toggle sprint" => "Alternar correr",
            "Invert vertical mouse" => "Invertir eje vertical del ratón",
            "High contrast" => "Alto contraste",
            "High contrast block outline" => "Contorno de bloque con alto contraste",
            "Hide lightning flashes" => "Ocultar destellos de rayos",
            "Narrator shortcut" => "Atajo del narrador",
            "Narrator" => "Narrador",
            "Off" => "Desactivado",
            "All" => "Todo",
            "System" => "Sistema",
            "FOV effects (%)" => "Efectos de FOV (%)",
            "Distortion effects (%)" => "Efectos de distorsión (%)",
            "Darkness effects (%)" => "Efectos de oscuridad (%)",
            "Damage tilt (%)" => "Inclinación por daño (%)",
            "Glint speed (%)" => "Velocidad del brillo (%)",
            "Glint strength (%)" => "Intensidad del brillo (%)",
            "Text background opacity (%)" => "Opacidad del fondo del texto (%)",
            "Chat opacity (%)" => "Opacidad del chat (%)",
            "Chat scale (%)" => "Escala del chat (%)",
            "Notification time multiplier" => "Multiplicador de duración de avisos",
            "Panorama speed (%)" => "Velocidad del panorama (%)",
            "Hotbar 1" => "Barra rápida 1",
            "Hotbar 2" => "Barra rápida 2",
            "Hotbar 3" => "Barra rápida 3",
            "Hotbar 4" => "Barra rápida 4",
            "Hotbar 5" => "Barra rápida 5",
            "Hotbar 6" => "Barra rápida 6",
            "Hotbar 7" => "Barra rápida 7",
            "Hotbar 8" => "Barra rápida 8",
            "Hotbar 9" => "Barra rápida 9",
            "Skins" => "Skins",
            "Capes" => "Capas",
            "Reset" => "Restablecer",
            "Remove from Sync" => "Quitar de Sync",
            "Sync changes made in the game" => "Sincronizar los cambios hechos en el juego",
            "When Minecraft closes, the settings you changed inside the game are saved to this profile and reach your other instances before their next launch. Nothing is written into an instance that is running." => "Al cerrar Minecraft, los ajustes que cambiaste dentro del juego se guardan en este perfil y llegan a tus otras instancias antes de su próxima partida. Nunca se escribe en una instancia abierta.",
            "Instances you create, install or import from now on start with these settings. Running the game later never resets them." => "Las instancias que crees, instales o importes desde ahora empiezan con estos ajustes. Jugar después nunca los restablece.",
            "On Save, writes these settings into every instance you already have, except those that are running. Settings a version or mod lacks are skipped." => "Al guardar, escribe estos ajustes en todas tus instancias, salvo las que estén abiertas. Se omiten los ajustes que una versión o un mod no tenga.",
            "Share command history between instances" => "Compartir el historial de comandos entre instancias",
            "The chat's recent commands (arrow up) are kept for all your instances: written before Minecraft starts and gathered when it closes, 50 at most. Commands with passwords or codes (/login, /register, /2fa…) are never kept." => "Los comandos recientes del chat (flecha arriba) se comparten entre tus instancias: se escriben antes de abrir Minecraft y se recogen al cerrarlo, como máximo 50. Nunca se guardan comandos con contraseñas o códigos (/login, /register, /2fa…).",
            "Extras Settings" => "Ajustes extra",
            "Search mods or keys…" => "Buscar mods o teclas…",
            "Other mods" => "Otros mods",
            "Remove all" => "Quitar todo",
            "Load from instance" => "Cargar desde instancia",
            "Mods without full support: applied when the mod is installed." => "Mods sin soporte completo: se aplican si el mod está instalado.",
            "Remove from Sync. Your instances keep the key they have; load the instance again to bring it back." => "Quitar del Sync. Tus instancias conservan la tecla que tienen; vuelve a cargar la instancia para recuperarla.",
            "Loading instances…" => "Cargando instancias…",
            "Brings the keys of that instance's mods, with their names and icons." => "Trae las teclas de los mods de esa instancia, con sus nombres e iconos.",
            "Settings of mods that Noxmera does not fully support yet. Each one is applied only when its mod is installed and Minecraft lists it; Noxmera does not check them against each mod version like the other Sync settings." => "Ajustes de mods que Noxmera aún no soporta del todo. Cada uno se aplica solo cuando su mod está instalado y Minecraft lo lista; Noxmera no los revisa según la versión de cada mod como el resto de Sync.",
            "Load the options.txt of an instance with mods to bring their keys." => "Carga el options.txt de una instancia con mods para traer sus teclas.",
            "Apply changes" => "Aplicar cambios",
            "Classic" => "Clásico",
            "Slim" => "Delgado",
            "Animation" => "Animación",
            "Switch to texture" => "Ver textura",
            "Switch to model" => "Ver modelo",
            "Skin texture" => "Textura de skin",
            "3D skin preview; drag to rotate" => "Vista 3D; arrastra para girar",
            "No cape" => "Sin capa",
            "Active" => "En uso",
            "Newest first" => "Más recientes primero",
            "Oldest first" => "Más antiguas primero",
            "Add from file" => "Añadir desde archivo",
            "Copy from player" => "Copiar de jugador",
            "Add from URL" => "Añadir desde URL",
            "Open folder" => "Abrir carpeta",
            "Add a skin to start your library." => "Añade una skin para iniciar tu biblioteca.",
            "Add skin (.png)" => "Añadir skin (.png)",
            "Add skin" => "Añadir skin",
            "Loading…" => "Cargando…",
            "Local library" => "Biblioteca local",
            "Skin actions" => "Acciones de la skin",
            "Rename skin" => "Renombrar skin",
            "Delete skin" => "Eliminar skin",
            "Skin name must contain 1–80 characters without control characters" => {
                "El nombre debe contener de 1 a 80 caracteres sin caracteres de control"
            }
            "Could not open skin image" => "No se pudo abrir la imagen de la skin",
            "Could not rename skin" => "No se pudo renombrar la skin",
            "Could not delete skin" => "No se pudo eliminar la skin",
            "Could not delete skin image" => "No se pudo eliminar la imagen de la skin",
            "Could not delete skin metadata" => "No se pudieron eliminar los datos de la skin",
            "HTTPS skin URL" => "URL HTTPS de la skin",
            "Minecraft player name" => "Nombre del jugador",
            "Appearance updated" => "Apariencia actualizada",
            "Sign in to manage your Minecraft appearance" => {
                "Inicia sesión para cambiar tu apariencia de Minecraft"
            }
            other => return exact_message(false, other),
        }
        .to_owned()
        .into();
    }
    match spanish {
        "Reintentar" => "Retry".into(),
        "La lista cambió. Pulsa Refrescar." => "The list changed. Refresh to reload.".into(),
        "Copiar" => "Copy".into(),
        "Copiar semilla" => "Copy Seed".into(),
        "Hacer copia" => "Back up".into(),
        "Exportar ZIP" => "Export ZIP".into(),
        "Compartir enlace" => "Share link".into(),
        "Cambiar icono" => "Change icon".into(),
        "Copias" => "Backups".into(),
        "No hay archivos que se puedan añadir aquí" => "There are no files that can be added here".into(),
        "Última partida" => "Last played".into(),
        "Nombre del mundo" => "World name".into(),
        "Renombrar mundo" => "Rename world".into(),
        "Mundo renombrado" => "World renamed".into(),
        "Mundo añadido" => "World added".into(),
        "Mundos eliminados" => "Worlds deleted".into(),
        "Semilla copiada" => "Seed copied".into(),
        "Añadir mundo (carpeta o ZIP)" => "Add world (folder or ZIP)".into(),
        "No hay mundos. Añade una carpeta o un ZIP." => "No worlds yet. Add a folder or ZIP.".into(),
        "Añadir packs (.zip)" => "Add packs (.zip)".into(),
        "No hay packs. Usa Añadir para importar archivos .zip." => "No packs yet. Use Add to import .zip files.".into(),
        "Archivos actualizados" => "Files updated".into(),
        "Archivo exportado" => "File exported".into(),
        "Buscar…" => "Search…".into(),
        "Versión" => "Version".into(),
        "Buscando archivos…" => "Searching…".into(),
        "No se encontraron archivos" => "No files found".into(),
        "Selecciona un elemento para leer su descripción." => "Select an item to read its description.".into(),
        "Seleccionar para descargar" => "Select for download".into(),
        "Cambiar grupo" => "Change group".into(),
        "Packs de recursos" => "Resource packs".into(),
        "Packs de shaders" => "Shader packs".into(),
        "Mundos" => "Worlds".into(),
        "Servidores" => "Servers".into(),
        "Capturas" => "Screenshots".into(),
        "Relevancia / popularidad" => "Relevance / popularity".into(),
        "Más descargados" => "Most downloaded".into(),
        "Actualizados recientemente" => "Recently updated".into(),
        "Más recientes" => "Newest".into(),
        "Cancelar" => "Cancel".into(),
        "La configuración cambió en otra ventana. Recarga antes de guardar" => "The configuration changed in another window. Reload before saving".into(),
        "El grupo admite hasta 64 caracteres, sin controles ni < >" => "A group may have up to 64 characters, without control characters or < >".into(),
        "Guardar" => "Save".into(),
        "Eliminar" => "Delete".into(),
        "Lanzar" => "Launch".into(),
        "Actualizar y lanzar" => "Update & launch".into(),
        "Parar" => "Kill".into(),
        "Cerrar" => "Close".into(),
        "Controles de Minecraft" => "Minecraft controls".into(),
        "Minecraft no está en ejecución" => "Minecraft is not running".into(),
        "No se pudo terminar Minecraft" => "Could not terminate Minecraft".into(),
        "Minecraft terminado" => "Minecraft terminated".into(),
        "Minecraft cerrado" => "Minecraft closed".into(),
        "Editar" => "Edit".into(),
        "Ampliar imagen" => "Enlarge image".into(),
        "Renombrar" => "Rename".into(),
        "Change group" => "Change group".into(),
        "Ajustes" => "Settings".into(),
        "Tema" => "Theme".into(),
        "Idioma" => "Language".into(),
        "Fuente de consola" => "Console font".into(),
        "Fuente del texto" => "Text font".into(),
        "Fuente de los títulos" => "Title font".into(),
        "Buscar fuente…" => "Search fonts…".into(),
        "Las carpetas deben tener una ruta absoluta o relativa válida" => "Folders must have a valid absolute or relative path".into(),
        "Oscuro" => "Dark".into(),
        "Claro" => "Light".into(),
        "Instancias" => "Instances".into(),
        "INSTANCIAS" => "INSTANCES".into(),
        "RECIENTES" => "RECENTS".into(),
        "Añadir cuenta" => "Add account".into(),
        "Cuenta activa actualizada" => "Active account updated".into(),
        "+ Nueva instancia" => "+ New instance".into(),
        "Sin instancias" => "No instances".into(),
        "Sin sesión" => "Signed out".into(),
        "Cargando…" => "Loading…".into(),
        "Cerrar sesión" => "Sign out".into(),
        "No disponible" => "Unavailable".into(),
        "Activado" => "Enabled".into(),
        "Desactivado" => "Disabled".into(),
        "Mostrar grupo" => "Expand group".into(),
        "Ocultar grupo" => "Collapse group".into(),
        "Seleccionar grupo" => "Select group".into(),
        "Cargando instancias…" => "Loading instances…".into(),
        "No hay instancias todavía." => "No instances yet.".into(),
        "Instancias anteriores" => "Previous instances".into(),
        "Instancias siguientes" => "Next instances".into(),
        "Renombrar instancia" => "Rename instance".into(),
        "Eliminar instancia" => "Delete instance".into(),
        "Nombre del grupo" => "Group name".into(),
        "Nuevo nombre" => "New name".into(),
        "Acciones de la instancia" => "Instance actions".into(),
        "Biblioteca actualizada" => "Library refreshed".into(),
        "Cierra Minecraft antes de modificar esta instancia" => "Close Minecraft before changing this instance".into(),
        "La preparación del juego se interrumpió" => "Game preparation was interrupted".into(),
        "No se pudo abrir la carpeta de la instancia" => "Could not open the instance folder".into(),
        "Cuenta de Minecraft" => "Minecraft account".into(),
        "Inicia sesión con Microsoft para usar tu cuenta de Minecraft Java." => "Sign in with Microsoft to use your Minecraft Java account.".into(),
        "Abre la página de Microsoft e introduce este código:" => "Open the Microsoft page and enter this code:".into(),
        "Abrir Microsoft" => "Open Microsoft".into(),
        "Copiar código" => "Copy code".into(),
        "Actualizar" => "Refresh".into(),
        "Cambiar cuenta" => "Switch account".into(),
        "Comprobar sesión" => "Check session".into(),
        "Preparando el cliente de Minecraft…" => "Preparing the Minecraft client…".into(),
        "Descargando metadatos de Minecraft…" => "Downloading Minecraft metadata…".into(),
        "Preparando bibliotecas…" => "Preparing libraries…".into(),
        "Preparando índice de assets…" => "Preparing resource index…".into(),
        "Comprobando assets locales…" => "Checking cached resources…".into(),
        "Descargando assets faltantes…" => "Downloading missing resources…".into(),
        "Assets listos" => "Resources ready".into(),
        "Localizando Java…" => "Locating Java…".into(),
        "Comprobando sesión e iniciando Java…" => "Checking session and starting Java…".into(),
        "Esperando a Mojang para cargar tu skin…" => "Waiting for Mojang so your skin loads…".into(),
        "Minecraft iniciado" => "Minecraft started".into(),
        "Comprobando sesión…" => "Checking session…".into(),
        "Iniciar sesión" => "Sign in".into(),
        "La operación de cuenta no pudo terminar" => "The account operation could not finish".into(),
        "No hay sesión guardada" => "No saved session".into(),
        "No se pudo cancelar el login" => "Could not cancel sign-in".into(),
        "No se pudo cerrar la sesión" => "Could not sign out".into(),
        "No se pudo guardar la cuenta" => "Could not save the account".into(),
        "No se pudo guardar la sesión" => "Could not save the session".into(),
        "No se pudo leer la cuenta" => "Could not read the account".into(),
        "Sesión cerrada" => "Signed out".into(),
        "Sesión iniciada" => "Signed in".into(),
        "Sesión válida" => "Session valid".into(),
        "Solicitando código de Microsoft…" => "Requesting Microsoft code…".into(),
        "Abriendo el inicio de sesión de Microsoft…" => "Opening Microsoft sign-in…".into(),
        "No se pudo abrir el retorno local de Microsoft" => "Could not open the local Microsoft callback".into(),
        "Retorno local no disponible" => "Local callback unavailable".into(),
        "No se pudo preparar el inicio de sesión" => "Could not prepare sign-in".into(),
        "No se pudo recibir la respuesta de Microsoft" => "Could not receive the Microsoft response".into(),
        "Autorización cancelada o rechazada en Microsoft" => "Authorization cancelled or declined in Microsoft".into(),
        "El inicio de sesión caducó. Inténtalo de nuevo" => "Sign-in expired. Try again".into(),
        "Solicitud cancelada" => "Request cancelled".into(),
        "Alpha y Beta" => "Alpha and Beta".into(),
        "Automático" => "Automatic".into(),
        "Buscando Java compatible…" => "Looking for compatible Java…".into(),
        "Cargando versiones compatibles…" => "Loading compatible versions…".into(),
        "Consultando requisito…" => "Checking requirement…".into(),
        "Crear instancia" => "Create instance".into(),
        "Descargar y crear" => "Download and create".into(),
        "Distribución de Java" => "Java distribution".into(),
        "Elige una distribución de Java para continuar." => "Choose a Java distribution to continue.".into(),
        "Elige una versión compatible del modloader o usa Vanilla." => "Choose a compatible modloader version or use Vanilla.".into(),
        "Esta versión usa Java Intel y necesitará Rosetta para jugar." => "This version uses Intel Java and will need Rosetta to play.".into(),
        "Guardando instancia…" => "Saving instance…".into(),
        "Java requerido" => "Required Java".into(),
        "No hay paquetes disponibles para este sistema y versión de Java." => "No packages are available for this system and Java version.".into(),
        "No hay versiones de este loader para el Minecraft elegido." => "There are no loader versions for the selected Minecraft version.".into(),
        "No se encontró Java compatible. Elige una distribución para descargarlo." => "No compatible Java found. Choose a distribution to download.".into(),
        "No se pudo determinar Minecraft o Java. Reintenta cargar las versiones." => "Could not determine Minecraft or Java. Try loading versions again.".into(),
        "Nombre" => "Name".into(),
        "Nombre de la instancia" => "Instance name".into(),
        "Nueva instancia" => "New instance".into(),
        "Preparando los datos de Minecraft y Java…" => "Preparing Minecraft and Java data…".into(),
        "Recargar versiones" => "Reload versions".into(),
        "Reintentar Java" => "Retry Java".into(),
        "Reintentar loader" => "Retry loader".into(),
        "Seleccionar versión de Minecraft" => "Select Minecraft version".into(),
        "Seleccionar versión del modloader" => "Select modloader version".into(),
        "Sin determinar" => "Unknown".into(),
        "Versión de Minecraft" => "Minecraft version".into(),
        "Versión del modloader" => "Modloader version".into(),
        "Buscar versión…" => "Search versions…".into(),
        "Sin resultados" => "No results".into(),
        "Mi instancia" => "My instance".into(),
        "Anterior" => "Previous".into(),
        "Siguiente" => "Next".into(),
        "Buscando…" => "Searching…".into(),
        "Buscar" => "Search".into(),
        "Buscar mods en Modrinth" => "Search mods on Modrinth".into(),
        "Explorar Modrinth" => "Explore Modrinth".into(),
        "Abrir registro completo" => "Open full log".into(),
        "Esperando los logs de Minecraft…" => "Waiting for Minecraft logs…".into(),
        "Minecraft detenido | último registro" => "Minecraft stopped | last log".into(),
        "Preparando Minecraft" => "Preparing Minecraft".into(),
        "Preparando Minecraft…" => "Preparing Minecraft…".into(),
        "Registro de Minecraft" => "Minecraft log".into(),
        "Ruta de registro inválida" => "Invalid log path".into(),
        "Se muestran las líneas recientes. El registro completo se conserva en disco." => "Recent lines are shown here. The complete log is kept on disk.".into(),
        "Seguir logs" => "Follow logs".into(),
        "Todavía no existe un registro" => "No log yet".into(),
        "Configuración guardada" => "Settings saved".into(),
        "Consola" => "Console".into(),
        "Editor de Instancia" => "Instance editor".into(),
        "Elegir ejecutable" => "Choose executable".into(),
        "Guardar cambios" => "Save changes".into(),
        "Memoria de Minecraft" => "Minecraft memory".into(),
        "Recargar" => "Reload".into(),
        "Selecciona el ejecutable de Java" => "Select the Java executable".into(),
        "Selección automática" => "Automatic selection".into(),
        "Buscando mods…" => "Searching mods…".into(),
        "Cargando descripción y versiones…" => "Loading description and versions…".into(),
        "Comprobando dependencias…" => "Checking dependencies…".into(),
        "El autor no permite descargar este archivo desde el launcher. Usa Ver en el sitio." => "The author does not allow downloading this file through the launcher. Use View on website.".into(),
        "El enlace del proyecto no es válido" => "Invalid project link".into(),
        "Este proyecto no incluye una descripción." => "This project has no description.".into(),
        "No hay versiones compatibles con esta instancia." => "No versions are compatible with this instance.".into(),
        "No se encontraron mods" => "No mods found".into(),
        "Ordenar por" => "Sort by".into(),
        "Quitar de la descarga" => "Remove from download".into(),
        "Revisar e instalar" => "Review and install".into(),
        "Se muestran hasta 500 versiones compatibles." => "Up to 500 compatible versions are shown.".into(),
        "Selecciona un mod para leer su descripción." => "Select a mod to read its description.".into(),
        "Seleccionar mod para descargar" => "Select mod for download".into(),
        "Ver en el sitio" => "View on website".into(),
        "Versión seleccionada" => "Selected version".into(),
        "Buscar mods…" => "Search mods…".into(),
        "Buscar orden…" => "Search sort options…".into(),
        "Confirmar descarga" => "Confirm download".into(),
        "La descarga se interrumpió" => "Download was interrupted".into(),
        "La operación se interrumpió" => "Operation was interrupted".into(),
        "No se pudo leer la descripción" => "Could not read the description".into(),
        "No se pudo leer la instancia" => "Could not read the instance".into(),
        "Ordenar" => "Sort".into(),
        "Cancelando descarga…" => "Aborting download…".into(),
        "Guardando archivos…" => "Saving files…".into(),
        "Descarga cancelada. Se eliminaron los archivos temporales." => "Download aborted. Temporary files were removed.".into(),
        "Preparando descarga…" => "Preparing download…".into(),
        "Versión del mod" => "Mod version".into(),
        "Comprobando dependencias y mods instalados…" => "Checking dependencies and installed mods…".into(),
        "Contraer" => "Collapse".into(),
        "Expandir" => "Expand".into(),
        "Dependencia requerida" => "Required dependency".into(),
        "Descargar" => "Download".into(),
        "Descargar dependencias" => "Download dependencies".into(),
        "Excluido" => "Excluded".into(),
        "Hay dependencias excluidas. Los mods pueden no funcionar sin ellas." => "Some dependencies are excluded. Mods may not work without them.".into(),
        "Instalar" => "Install".into(),
        "Seleccionado" => "Selected".into(),
        "Ya instalado" => "Already installed".into(),
        "Ya instalado: no se descargará" => "Already installed: will not be downloaded".into(),
        "AUTOR" => "AUTHOR".into(),
        "Activar" => "Enable".into(),
        "Añadir" => "Add".into(),
        "Añadir mods (.jar)" => "Add mods (.jar)".into(),
        "Carpeta" => "Folder".into(),
        "Cierra Minecraft antes de modificar sus mods" => "Close Minecraft before changing its mods".into(),
        "Desactivar" => "Disable".into(),
        "Exportar" => "Export".into(),
        "ESTADO" => "STATUS".into(),
        "FECHA" => "DATE".into(),
        "ICONO" => "ICON".into(),
        "Leyendo mods…" => "Reading mods…".into(),
        "Mod exportado" => "Mod exported".into(),
        "Mods actualizados" => "Mods refreshed".into(),
        "NOMBRE" => "NAME".into(),
        "No hay mods. Usa Añadir para importar archivos .jar." => "No mods yet. Use Add to import .jar files.".into(),
        "No se pudo abrir la carpeta" => "Could not open the folder".into(),
        "Refrescar" => "Refresh".into(),
        "VERSIÓN" => "VERSION".into(),
        "Relevancia" => "Relevance".into(),
        "Descargas" => "Downloads".into(),
        "Más nuevos" => "Newest".into(),
        "Actualizados" => "Updated".into(),
        "Seguidores" => "Followers".into(),
        _ => exact_message(true, spanish),
    }
}
/// Text the table above lacks may be a core message (status lines, errors kept
/// in a field and drawn later): look it up there too, exact text only, so a
/// label never pays for the `{}` patterns on every frame.
fn exact_message(english: bool, text: &str) -> SharedString {
    message_table().exact[usize::from(!english)]
        .get(text)
        .map_or_else(|| text.to_owned(), |found| (*found).to_owned())
        .into()
}

/// Keep dynamic values out of the translation catalog, including names which match UI labels.
macro_rules! localized_format {
    ($cx:expr, $english:literal, $spanish:literal $(, $($args:tt)*)?) => {
        if crate::i18n::is_english($cx) {
            format!($english $(, $($args)*)?)
        } else {
            format!($spanish $(, $($args)*)?)
        }
    };
}
pub(crate) use localized_format;

#[cfg(test)]
mod core_errors;
mod messages;

/// Core and launcher messages in the UI language. Values in `{}` slots (names, paths, numbers)
/// are kept as written; unknown text is returned unchanged.
pub fn message(cx: &App, text: &(impl std::fmt::Display + ?Sized)) -> String {
    message_for(is_english(cx), &text.to_string())
}
/// A stored status or error line in the UI language: core messages (with their
/// `{}` values) first, then the label table. Drawing through this also follows
/// a language change made after the line was stored.
pub fn shown(cx: &App, line: &(impl std::fmt::Display + ?Sized)) -> SharedString {
    let line = line.to_string();
    let translated = message_for(is_english(cx), &line);
    if translated == line {
        text(cx, line)
    } else {
        translated.into()
    }
}

struct MessageTable {
    /// Exact text in each source language: index 0 = Spanish source, 1 = English source.
    exact: [std::collections::HashMap<&'static str, &'static str>; 2],
    /// `{}` patterns as (literal pieces, translation), most specific first.
    patterns: [Vec<(Vec<&'static str>, &'static str)>; 2],
}

fn message_table() -> &'static MessageTable {
    static TABLE: std::sync::OnceLock<MessageTable> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = MessageTable {
            exact: Default::default(),
            patterns: Default::default(),
        };
        for &(spanish, english) in messages::MESSAGES {
            for (source, (from, to)) in [(spanish, english), (english, spanish)]
                .into_iter()
                .enumerate()
            {
                if from.contains("{}") {
                    table.patterns[source].push((from.split("{}").collect(), to));
                } else {
                    table.exact[source].entry(from).or_insert(to);
                }
            }
        }
        for patterns in &mut table.patterns {
            let literal = |pieces: &[&str]| pieces.iter().map(|piece| piece.len()).sum::<usize>();
            patterns.sort_by_key(|(pieces, _)| std::cmp::Reverse(literal(pieces)));
        }
        table
    })
}

/// [`message`] without an app, for the update helper.
pub fn message_for(english: bool, text: &str) -> String {
    translate_message(message_table(), usize::from(!english), text, 0)
        .unwrap_or_else(|| text.to_owned())
}

/// `source` is the language the text may be written in: 0 Spanish (English UI), 1 English.
fn translate_message(table: &MessageTable, source: usize, text: &str, depth: u8) -> Option<String> {
    if depth > 2 || text.trim().is_empty() {
        return None;
    }
    if text.contains('\n') {
        let mut changed = false;
        let lines: Vec<String> = text
            .split('\n')
            .map(|line| match translate_message(table, source, line, depth) {
                Some(line) => {
                    changed = true;
                    line
                }
                None => line.to_owned(),
            })
            .collect();
        return changed.then(|| lines.join("\n"));
    }
    if let Some(found) = table.exact[source].get(text) {
        return Some((*found).to_owned());
    }
    for (pieces, translation) in &table.patterns[source] {
        let Some(values) = message_values(pieces, text) else {
            continue;
        };
        let mut output = String::with_capacity(translation.len() + text.len());
        let mut values = values.into_iter();
        for (index, piece) in translation.split("{}").enumerate() {
            if index > 0 {
                let value = values.next().unwrap_or_default();
                match translate_message(table, source, value, depth + 1) {
                    Some(value) => output.push_str(&value),
                    None => output.push_str(value),
                }
            }
            output.push_str(piece);
        }
        return Some(output);
    }
    // Launcher context around a core error: "context: error".
    let (head, tail) = text.split_once(": ")?;
    let head_translated = translate_message(table, source, head, depth + 1);
    let tail_translated = translate_message(table, source, tail, depth + 1);
    if head_translated.is_none() && tail_translated.is_none() {
        return None;
    }
    Some(format!(
        "{}: {}",
        head_translated.as_deref().unwrap_or(head),
        tail_translated.as_deref().unwrap_or(tail)
    ))
}

/// Values filling the `{}` slots of `pieces`, or None when the text does not follow the pattern.
fn message_values<'a>(pieces: &[&str], text: &'a str) -> Option<Vec<&'a str>> {
    let (first, rest) = pieces.split_first()?;
    let (last, middle) = rest.split_last()?;
    let mut position = first.len();
    if !text.starts_with(first) || text.len() < first.len() + last.len() || !text.ends_with(last) {
        return None;
    }
    let end = text.len() - last.len();
    let mut values = Vec::with_capacity(pieces.len() - 1);
    for piece in middle {
        if piece.is_empty() {
            values.push(&text[position..position]);
            continue;
        }
        // Each slot holds at least one character.
        let start = position + text[position..end].chars().next()?.len_utf8();
        let found = text[start..end].find(piece)? + start;
        values.push(&text[position..found]);
        position = found + piece.len();
    }
    if position > end {
        return None;
    }
    values.push(&text[position..end]);
    Some(values)
}

/// Translate known launcher-generated catalog errors without translating project names or remote text.
pub fn catalog_error(cx: &App, error: &str) -> String {
    catalog_error_for(is_english(cx), error)
}
fn catalog_error_for(english: bool, error: &str) -> String {
    if !english {
        return message_for(false, error);
    }
    for (spanish, translated) in [
        (
            "Falta el inventario original del modpack",
            "The original modpack inventory is missing",
        ),
        (
            "El inventario no corresponde a la versión instalada",
            "The inventory does not match the installed modpack version",
        ),
        (
            "El modpack instalado cambió. Busca la actualización de nuevo",
            "The installed modpack changed. Check for updates again",
        ),
        (
            "Ningún archivo seleccionado coincide con el tamaño y SHA-1 que requiere el modpack",
            "None of the selected files match the size and SHA-1 required by this modpack",
        ),
        (
            "El archivo seleccionado cambió o no coincide con el modpack",
            "The selected file changed or does not match the modpack",
        ),
        (
            "Faltan archivos manuales del modpack",
            "Some manual modpack files are still missing",
        ),
        (
            "Faltan archivos del manifiesto CurseForge",
            "Some files from the CurseForge manifest are missing",
        ),
        (
            "Faltan proyectos del manifiesto CurseForge",
            "Some projects from the CurseForge manifest are missing",
        ),
        (
            "CurseForge devolvió un archivo que no corresponde al manifiesto",
            "CurseForge returned a file that does not match the manifest",
        ),
        (
            "Una dependencia necesita instalación manual",
            "A dependency needs manual installation",
        ),
        (
            "Una dependencia no identifica su proyecto ni versión; necesita instalación manual",
            "A dependency has no project or version; manual installation is required",
        ),
        ("Dependencia sin proyecto", "Dependency has no project"),
        (
            "No hay una versión compatible de una dependencia requerida",
            "No compatible version of a required dependency is available",
        ),
        (
            "No puedes seleccionar dos versiones del mismo proyecto",
            "You cannot select two versions of the same project",
        ),
        (
            "El tipo de archivo no corresponde a esta sección",
            "The file type does not match this section",
        ),
        ("Tamaño de descarga inválido", "Invalid download size"),
        (
            "El mod declara demasiadas dependencias",
            "The mod declares too many dependencies",
        ),
        ("Plan de instalación inválido", "Invalid installation plan"),
        ("La instancia cambió", "The instance changed"),
        (
            "Los mods de la instancia cambiaron. Revisa los cambios de nuevo.",
            "The instance's mods changed. Review the changes again.",
        ),
        (
            "La selección supera 1 GiB de descargas. Instala menos mods a la vez",
            "The selection exceeds 1 GiB of downloads. Install fewer mods at once",
        ),
        (
            "Esta instancia necesita Fabric, Quilt, Forge o NeoForge para instalar mods",
            "This instance needs Fabric, Quilt, Forge or NeoForge to install mods",
        ),
        (
            "El Minecraft o modloader de la instancia cambió. Vuelve a abrir Descargar",
            "The instance's Minecraft version or modloader changed. Reopen Download",
        ),
        (
            "No se pudieron comprobar los mods instalados",
            "Could not check installed mods",
        ),
        (
            "Cierra Minecraft para actualizar o reemplazar mods",
            "Close Minecraft to update or replace mods",
        ),
    ] {
        if error == spanish {
            return translated.into();
        }
    }
    for (prefix, translated) in [
        (
            "Conflicto al actualizar el modpack: ",
            "Modpack update conflict: ",
        ),
        ("Añadir archivo del pack: ", "Add pack file: "),
        ("Reemplazar archivo del pack: ", "Replace pack file: "),
        ("Retirar archivo del pack: ", "Remove pack file: "),
        ("Conservar archivo local: ", "Keep local file: "),
        ("Conservar mod desactivado: ", "Keep disabled mod: "),
        ("Versión del loader: ", "Loader version: "),
        (
            "Un mod local ocupa la ruta ",
            "A local mod already uses the path ",
        ),
        (
            "La actualización incluye un mod desactivado localmente: ",
            "The update includes a locally disabled mod: ",
        ),
        (
            "Una dependencia requiere otra versión de ",
            "A dependency requires a different version of ",
        ),
        (
            "Las dependencias requieren versiones distintas de ",
            "Dependencies require different versions of ",
        ),
        (
            "Dos selecciones descargan el mismo archivo: ",
            "Two selections download the same file: ",
        ),
        (
            "La selección y sus dependencias superan ",
            "The selection and its dependencies exceed ",
        ),
        ("Selecciona entre 1 y ", "Select between 1 and "),
    ] {
        if let Some(value) = error.strip_prefix(prefix) {
            return format!("{translated}{value}");
        }
    }
    for (suffix, translated) in [
        (
            " no permite descargar ese archivo desde el launcher",
            " does not allow downloading this file from the launcher",
        ),
        (
            " declara una incompatibilidad con otro mod de la selección",
            " declares an incompatibility with another selected mod",
        ),
    ] {
        if let Some(value) = error.strip_suffix(suffix) {
            return format!("{value}{translated}");
        }
    }
    message_for(true, error)
}
#[cfg(test)]
mod catalog_error_tests {
    use super::*;
    #[test]
    fn dependency_conflict_uses_ui_language_and_keeps_mod_names() {
        let error = "Una dependencia requiere otra versión de Sodium";
        assert_eq!(
            catalog_error_for(true, error),
            "A dependency requires a different version of Sodium"
        );
        assert_eq!(catalog_error_for(false, error), error);
        assert_eq!(
            catalog_error_for(
                true,
                "Las dependencias requieren versiones distintas de Opciones"
            ),
            "Dependencies require different versions of Opciones"
        );
        assert_eq!(
            catalog_error_for(true, "remote API: descripción del proyecto"),
            "remote API: descripción del proyecto"
        );
        // Nvidium 26.1 asks for a Sodium built only for 26.1.2.
        assert_eq!(
            catalog_error_for(
                true,
                "La versión seleccionada no es compatible con la instancia"
            ),
            "The selected version is not compatible with the instance"
        );
    }
}
#[cfg(test)]
mod message_tests {
    use super::*;
    #[test]
    fn core_messages_follow_the_ui_language_both_ways() {
        assert_eq!(
            message_for(true, "Archivo ZIP truncado"),
            "Truncated ZIP file"
        );
        assert_eq!(
            message_for(false, "Invalid cache limit"),
            "Límite de caché no válido"
        );
        // Text already in the UI language and unknown text stay unchanged.
        assert_eq!(
            message_for(true, "Invalid cache limit"),
            "Invalid cache limit"
        );
        assert_eq!(
            message_for(false, "Archivo ZIP truncado"),
            "Archivo ZIP truncado"
        );
        assert_eq!(
            message_for(true, "Some remote failure"),
            "Some remote failure"
        );
    }
    #[test]
    fn placeholders_keep_names_and_paths() {
        assert_eq!(
            message_for(true, "Entrada ZIP duplicada: mods/Opciones.jar"),
            "Duplicate ZIP entry: mods/Opciones.jar"
        );
        assert_eq!(
            message_for(
                false,
                "Local mod changed; preserve or remove it before updating: a.jar"
            ),
            "mod local cambiado; consérvalo o quítalo antes de actualizar: a.jar"
        );
        assert_eq!(
            message_for(
                true,
                "Sodium 0.6 requiere Fabric API >=0.100; disponible 0.90 (beta)"
            ),
            "Sodium 0.6 requires Fabric API >=0.100; available 0.90 (beta)"
        );
        // Values that are themselves messages are translated too.
        assert_eq!(
            message_for(true, "No se pudo restaurar mods: Importación cancelada"),
            "Could not restore mods: Import cancelled"
        );
    }
    #[test]
    fn context_prefixes_and_lines_are_translated_separately() {
        assert_eq!(
            message_for(true, "Mi instancia: Importación detenida"),
            "Mi instancia: Import stopped"
        );
        assert_eq!(
            message_for(false, "Sodium config not found\nXaero not installed"),
            "No se encontró la configuración de Sodium\nXaero no está instalado"
        );
    }
    #[test]
    fn labels_fall_back_to_core_messages_both_ways() {
        assert_eq!(
            exact_message(true, "No se pudo leer la skin"),
            "Could not read skin"
        );
        assert_eq!(
            exact_message(false, "Could not read skin"),
            "No se pudo leer la skin"
        );
        // Names and unknown text stay as written.
        assert_eq!(exact_message(true, "Sodium Plus"), "Sodium Plus");
    }
    #[test]
    fn every_message_has_a_translation() {
        for &(spanish, english) in messages::MESSAGES {
            assert_eq!(
                spanish.matches("{}").count(),
                english.matches("{}").count(),
                "{spanish} / {english}"
            );
            for (source, text) in [(0, spanish), (1, english)] {
                if text.contains("{}") {
                    continue;
                }
                // Duplicated texts may resolve to another pair with the same meaning.
                assert!(
                    translate_message(message_table(), source, text, 0).is_some(),
                    "{text}"
                );
            }
        }
    }
}
