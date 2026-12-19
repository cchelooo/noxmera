# Noxmera Launcher

Noxmera es un launcher de Minecraft Java para Windows y macOS. Tienes todas tus instancias en un solo lugar, cada una con su versión de Minecraft, sus mods y sus mundos. Instala mods y modpacks sin salir del launcher, trae lo que ya usas en otros launchers y lleva tus teclas y ajustes a todas tus instancias.

## Descarga

### Windows

1. Abre la [última versión para Windows x64](https://github.com/cchelooo/noxmera/releases/latest) y descarga el instalador `Noxmera-Setup`. Si prefieres no instalar nada, usa el [ZIP portable](https://github.com/cchelooo/noxmera/releases/latest/download/Noxmera-windows-x64.zip) y abre `Noxmera.exe`.
2. Si Windows muestra «Windows protegió su PC», pulsa **Más información → Ejecutar de todas formas**. Solo pasa la primera vez.

Noxmera se actualiza solo: cuando hay una versión nueva, te avisa y la instalas desde **Ajustes → General → Actualizador**.

### macOS (Apple Silicon: M1 o posterior)

1. Abre la [versión para macOS](https://github.com/cchelooo/noxmera/releases/tag/v1.3.2), descarga `Noxmera-1.3.2-macos-arm64.dmg`, ábrelo y arrastra **Noxmera** a **Aplicaciones**.
2. La primera vez, macOS dice que no puede comprobar la app. Cierra el aviso, ve a **Ajustes del Sistema → Privacidad y seguridad** y pulsa **Abrir igualmente**. Solo pasa la primera vez.

En Mac todavía no se actualiza solo: cuando haya una versión nueva, descarga el DMG nuevo y reemplaza la app. Tus instancias y cuentas se conservan.

### Primeros pasos

En **Ajustes → Cuentas**, inicia sesión con tu cuenta de Microsoft que tiene Minecraft Java. Puedes añadir varias y elegir con cuál jugar.

## Tus instancias

- **Nueva instancia** crea una instancia con la versión de Minecraft y el modloader que elijas: Vanilla, Fabric, Forge o NeoForge. Noxmera descarga el Java que necesita cada versión.
- Ordena la biblioteca en grupos y elige cómo se ve: tamaño de las tarjetas, filas o cuadrícula y orden por nombre o por última partida.
- Pulsa una instancia para jugar. Con clic derecho tienes todo lo demás: editar, renombrar, cambiar el icono o el grupo, exportar, compartir o eliminar.
- Lo eliminado va a la Papelera, así que puedes recuperarlo.

## Mods y modpacks

- **Catálogo.** Busca mods, modpacks, packs de recursos, shaders y data packs de Modrinth y CurseForge, con filtros por versión, modloader y categoría. Noxmera instala también las dependencias que faltan. En la ficha de un modpack, la pestaña **Mods** muestra qué mods trae la versión elegida.
- **Modpacks.** Instala un modpack como instancia nueva o añádelo a una instancia que ya tienes. Antes de aplicar ves qué mods se añaden, cuáles ya tenías y, si hay dos versiones del mismo mod, eliges cuál mantener. Tu configuración se respeta.
- **Mods que no funcionan juntos.** Si dos mods chocan, Noxmera te avisa antes de aplicar y te propone arreglos: no añadir uno, usar otra versión, desactivar uno de los tuyos o descargar una versión que funcione con ambos.
- **Actualizar un modpack.** En los modpacks instalados desde el catálogo, **Buscar actualización** trae la versión nueva y conserva tus archivos.
- **Optimizar instancia.** En **Editar → Ajustes** te sugiere mods de rendimiento compatibles con tu instancia.

## Editor de instancias

Abre **Editar** en cualquier instancia para gestionar todo lo que tiene:

- **Mods**, packs de recursos y shaders: añade, activa, desactiva o elimina, también arrastrando archivos a la ventana. Puedes hacerlo con Minecraft abierto. Pulsa el título de una columna para ordenar por nombre, versión, fecha, autor o estado.
- **Mundos**: copias de seguridad, también automáticas antes de cambios importantes, para restaurarlos cuando quieras; y data packs de cada mundo.
- **Servidores**, **capturas** y **schematics** de Litematica.
- **Consola**: si Minecraft se cierra con un error, Noxmera te explica la causa en simple y, cuando puede, te ofrece descargar o desactivar el mod culpable y volver a intentarlo.
- **Ajustes** de la instancia: memoria, Java, tamaño de la ventana del juego y más.

## Sync: tus teclas y ajustes en todas tus instancias

Configura tus teclas y ajustes una vez y úsalos en todas tus instancias, también en las nuevas y en las que descargues.

1. Abre **Sync** en la barra lateral. En **Ajustes de Minecraft → Atajos** configura tus teclas, o pulsa **Importar desde instancia** para traerlas de una instancia que ya tienes configurada.
2. Marca **Aplicar a instancias nuevas** y guarda. Desde ahí, cada instancia nueva empieza con tus teclas y ajustes desde la primera partida.
3. Para una instancia que ya tienes, abre **Editar → Ajustes → General → Aplicar mi Sync**.

Sync también guarda los ajustes y teclas de Sodium, Sodium Extra, Xaero's Minimap y World Map, Litematica, JEI, REI y EMI, y las teclas de cualquier otro mod en **Ajustes extra**. Si activas **Sincronizar los cambios hechos en el juego**, lo que cambies dentro de Minecraft llega a tus otras instancias.

## Importar y exportar

- **Importar** trae tus instancias de Prism Launcher, CurseForge, MultiMC y Modrinth App, con sus mods, mundos y ajustes. También instala archivos `.mrpack` de Modrinth y ZIP de CurseForge.
- **Exportar ZIP**, desde el clic derecho de una instancia, guarda una copia completa para moverla o guardarla.

## Juega con tus amigos

- **Compartir enlace.** Desde el clic derecho de una instancia, crea un enlace válido durante dos horas. Tu amigo lo abre o lo pega en **Importar → Importar desde enlace** y recibe una copia igual, con su icono.
- **Global.** Reúne instancias publicadas para descargar. Elige una y pulsa **Descargar seleccionada**. Tu copia queda vinculada: al abrir Noxmera revisa si hay cambios y, si los hay, los instala con **Actualizar y lanzar**. Tus mundos, cuentas y teclas siempre se quedan en tu equipo.

## Skins y capas

En **Skins** ves tu skin en 3D, la cambias por una de tu biblioteca, la añades desde un archivo o la copias de otro jugador, y eliges tu capa.

## A tu manera

- **Apariencia**: tema oscuro, claro o uno propio, que puedes editar, importar y exportar; paquetes de iconos y, si quieres, un gato que acompaña tu biblioteca.
- **Atajos de teclado** configurables, y **Ctrl+K** para ir a cualquier página, ajuste o instancia escribiendo su nombre.
- En español o en inglés.

## Ayuda

Si algo falla, cuéntanos en **#ayuda-y-feedback** de Discord qué intentabas hacer y qué mensaje apareció. Las novedades de cada versión están en sus [notas](https://github.com/cchelooo/noxmera/releases).

## Código fuente

Noxmera es software libre con licencia [GPL-3.0](LICENSE): puedes ver el código, compilarlo y modificarlo, y quien distribuya una versión modificada debe compartir también su código con la misma licencia.

Para compilarlo en Windows necesitas [Rust](https://rustup.rs) (la versión exacta está en `rust-toolchain.toml`) y Visual Studio Build Tools con el SDK de Windows:

```powershell
./scripts/doctor-windows.ps1                 # comprueba los requisitos
cargo build --release -p noxmera-native      # target/release/noxmera-native.exe
./scripts/verify-windows.ps1                 # formato, Clippy y pruebas
```

En macOS necesitas Rust y las herramientas de línea de comandos de Xcode (`xcode-select --install`):

```sh
bash scripts/doctor.sh                       # comprueba los requisitos
python3 scripts/bundle-macos.py --dmg        # target/release/bundle/Noxmera.app y el DMG
bash scripts/verify.sh                       # formato, Clippy y pruebas
```

`services/global/` tiene el servicio de Global y Compartir enlace (Cloudflare Worker); el launcher compilado por tu cuenta usa el mismo servicio de Noxmera.
