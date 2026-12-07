# Global: una cuenta de GitHub, amigos con Minecraft

**17/11: Worker junto a D1/R2 y ocho envíos.** D1 y R2 están en ENAM; sin
placement el Worker corría en el colo del cliente (SCL) y cada consulta D1
costaba ~150 ms. `-PlacementRegion aws:us-east-1` lo fija junto a los datos
(cabecera `cf-placement: remote-IAD`); el configurador conserva la región para el
mismo Worker/D1 y `none` la quita. `-ParallelUploads` admite 1–8 (R2 y Workers
Paid); el cliente acepta lo que anuncie `transfer-settings` hasta 8 y mantiene un
buffer de 4 MiB por envío. Clientes anteriores a este cambio aceptan como máximo 2:
no pueden publicar contra un servicio con más envíos (seguir/descargar no cambia).
Ver [GLOBAL_PLACEMENT_SLOTS_2026-11-17.md](../../docs/global/GLOBAL_PLACEMENT_SLOTS_2026-11-17.md).

**16/11: dos envíos R2 activos y cliente0.1.23 estable/Latest.** Worker96eb7605
con slots2/CPU1000ms en Workers Paid; datos/permisos/secretos conservados. Prueba
real128MiB/288 archivos:252,84→125,33s, ambas publicaciones y hashes correctos;
sin errores CPU/excepciones. No garantiza ese factor en otra conexión o pack.

**Modo paralelo R2 (Workers Paid, histórico 16/11; ahora 1–8, ver arriba):**
preparar con `-ParallelUploads 2` permitía dos envíos de hasta 4 MiB. El cliente negocia `transfer-settings`; un servicio
anterior devuelve 404 y conserva un envío. `transfer-capabilities` no cambia.
El configurador conserva este ajuste para el mismo Worker/D1, añade
`GLOBAL_UPLOAD_SLOTS=2` y un techo de CPU de 1000 ms. Confirmar Workers Paid antes
de desplegarlo. El modo predeterminado sigue en uno; no subir el tamaño del bloque.
Ver [GLOBAL_PARALLEL_UPLOADS_2026-11-16.md](../../docs/global/GLOBAL_PARALLEL_UPLOADS_2026-11-16.md).

**16/11: R2 activo; cliente 0.1.22 estable/Latest.**
Bucket privado GLOBAL_BUCKET, lectura autenticada por el servicio y compatibilidad
con GitHub existente. Envíos nuevos de hasta 4 MiB; R2 verifica el SHA-256 de cada
chunk mediante su checksum nativo para descargar de CPU al Worker. Tail real
confirmó exceededCpu con la comprobación anterior. D1/roles/secretos conservados,
sin migración. Prueba real de 1 GiB/1.956 archivos completada con reanudación;
segunda prueba completa en servicio final correcta. Detalle:
[GLOBAL_R2_2026-11-16.md](../../docs/global/GLOBAL_R2_2026-11-16.md).


**Etapa local del 16/11, sin desplegar: subidas agrupadas y reanudables.**
Hasta 32 chunks/16 MiB por asset para evitar un asset por configuración pequeña;
hashes y manifiestos anteriores conservados, lectura Range verificada y fallback
solo 404. D1 existente, sin migración ni nuevos secretos. Cuotas GitHub y permisos
se distinguen, con esperas/reintentos cancelables en el nuevo cliente. Reutiliza
primeras publicaciones pendientes del mismo dueño/metadata sin borrar contenido.
Los clientes anteriores deben actualizar para descargar datos agrupados. Detalle:
[GLOBAL_BATCHED_UPLOAD_2026-11-16.md](../../docs/global/GLOBAL_BATCHED_UPLOAD_2026-11-16.md).

**Ampliación desplegada el 15 de noviembre: configuración de modpacks.**
Worker `405e6989-af10-4f9b-bc0e-6952401e3ecf`, verificado a las 04:37 Santiago.
Contenido, revisiones, roles y publicadores D1 conservados; ambos secretos cifrados
existentes presentes. Sin migración. Status público correcto; capacidad protegida
con 401 sin sesión. Node 27/27 y siete integraciones Rust/Worker correctas.
`GET /v1/pack-capabilities` y `GET/POST /v1/instances/:id/pack` negocian
`content.pack_files`, omitido cuando está vacío. Comparte archivos seleccionados
de config/defaultconfigs, scripts/KubeJS, datapacks y otras carpetas explícitas;
conserva hashes, chunks de 4 MiB, permisos, revisión y rollback. No copia cuentas,
mundos ni opciones personales. Sin migración D1 ni nuevos secretos.
Cuando un pack contiene configuración, clientes anteriores reciben 409 con
indicación de actualizar, para evitar instalaciones incompletas. Los contratos
anteriores siguen disponibles para packs sin esa extensión. Manifiesto acotado
a 1,5 MiB y 4.096 archivos adicionales; sigue el total de 8 GiB por instancia.
Ver [GLOBAL_LARGE_MODPACKS_2026-11-15.md](../../docs/global/GLOBAL_LARGE_MODPACKS_2026-11-15.md).

**Ampliación del 13 de noviembre:** catálogo CurseForge autenticado mediante la
sesión Minecraft existente. La aplicación no necesita una clave CF en cada PC.
`GET /v1/curseforge/categories`, búsquedas/detalles/archivos bajo `mods`, y POST de
lotes `mods`, `mods/files` y `fingerprints/432`. Rutas y parámetros permitidos,
Minecraft gameId 432, cuerpos/tamaños acotados; sin caché ni redirects. Respeta
isAvailable/downloadUrl y mantiene descargas directas desde la URL CDN oficial.
Clave como secreto cifrado CURSEFORGE_API_KEY (nunca vars, Git o bundle); límites
por UUID y global mediante rates existente, sin migración. Requiere nuevo launcher;
las claves locales explícitas continúan funcionando. Worker desplegado:
783b7eb3-21ac-46b2-9798-cfacfcacf9bf, 13/11 23:51:36 America/Santiago.
Datos/permisos de Global y secreto GitHub conservados. Se activa también la retirada
administrativa preparada anteriormente, con UUID original/CAS y confirmación.
Detalle: [CURSEFORGE_SERVICE_JAR_LIMIT_2026-11-13.md](../../docs/catalog/CURSEFORGE_SERVICE_JAR_LIMIT_2026-11-13.md).

**Servicio actualizado el 12 de noviembre:** publicación seleccionada,
servidores y resource packs ZIP con activación/orden. Extensión negociada por
`GET /v1/content-capabilities` y `GET/POST /v1/instances/:id/content`; la lectura
v1 anterior conserva sus campos exactos y las publicaciones antiguas no pueden
descartar contenido extendido. Usa la D1 actual, sin migraciones ni secretos nuevos.
Worker `b67688a3-e42f-4c7d-a31b-e2e0c3e663c8`, desplegado con autorización del
usuario. D1, contenido, permisos y secreto existentes conservados; status/catálogo
v1 sin cambios. Worker, cliente y recuperación comprobados con fixtures aisladas.
Login real confirmó capacidad compartida activa. El launcher **0.1.18 está
publicado estable/Latest**. Detalle:
[GLOBAL_SELECTED_CONTENT_2026-11-12.md](../../docs/global/GLOBAL_SELECTED_CONTENT_2026-11-12.md).

Despliegue anterior (1 de noviembre): retirada con limpieza GitHub desplegada,
Worker `a9ddc113-7128-4f82-b807-f3ae1f2db701`. Tablas `global_writes`/
`global_cleanup`, cron cada 5 min y reintentos seguros ante fallos parciales.
El dueño retira release/assets/tag y global/<id>, conservando copias locales y
reportes. Las dos publicaciones antiguas zsurvival se limpiaron con confirmación
explícita, sin modificar Latest del launcher. No se encolan otras retrospectivamente.
El generador de configuración y el ejemplo incluyen el cron. Detalle y pruebas:
[GLOBAL_RETIRE_UPDATES_2026-11-01.md](../../docs/global/GLOBAL_RETIRE_UPDATES_2026-11-01.md).
Las versiones/despliegues de las secciones inferiores conservan historia previa.

El creador conecta **una sola cuenta de GitHub** al servicio. Los amigos únicamente
inician sesión con su cuenta de Minecraft en Noxmera. No necesitan GitHub, Node,
Wrangler ni saber programar. Cada copia descargada conserva sus controles,
preferencias y mundos; Global administra mods, contenido compartido y el icono.
Las descargas aplican los perfiles personales guardados y habilitados en Sync del
equipo receptor, después de la configuración del modpack seleccionada expresamente.

## Cambios de 0.1.9 (servicio desplegado)

El administrador definido por `PUBLISHER_UUID` puede conceder/quitar **OP** desde
Global → Publicadores (OP). Los jugadores aparecen tras abrir Global e iniciar sesión
con Minecraft. OP permite crear packs propios, sin conceder administración del servicio
ni permisos sobre packs ajenos. Quitar OP bloquea nuevas creaciones; conserva packs
existentes y permisos por instancia. Sigue siendo necesario revocar un editor en el
pack correspondiente para retirarle esa facultad.

El esquema idempotente añade `publishers` y `artwork`; aplicar `schema.sql` a la
misma D1 antes de desplegar este Worker. No reemplazar la base ni el secreto GitHub.
Los endpoints nuevos son `capabilities`, `publishers` y `instances/:id/artwork`.
`status`, catálogo y manifiestos v1 conservan su formato para clientes 0.1.8.
El icono se guarda como chunk inmutable en la release GitHub del pack: PNG 128×128,
máximo 256 KiB, hash comprobado y decodificación acotada en el cliente. Las referencias
integradas no necesitan archivo. Un pack publicado antes de 0.1.9 debe publicar una
actualización desde el nuevo launcher para compartir su icono personalizado.

Esta etapa está comprobada con el Worker real sobre SQLite/HTTP loopback y con
Wrangler dry-run. **Las dos tablas y el Worker nuevo se desplegaron en producción
el 1 de noviembre**, versión `018540d9-ed94-44cc-b056-bc64c60991d8`. Login real del
administrador confirmó acceso al panel OP y modo legacy desactivado; contenido previo
preservado. No se concedió OP automáticamente ni se publicaron packs al desplegar.
El launcher 0.1.11 está publicado como estable/Latest desde el 1 de noviembre.
Global → Refresh → Publishers (OP) permite gestionar los permisos. Ver
[RELEASE_0.1.11_2026-11-01.md](../../docs/releases/verification/RELEASE_0.1.11_2026-11-01.md).

El pequeño servicio usa Cloudflare Workers + D1 y los archivos se alojan en las
releases públicas del repositorio de descargas. No necesita VPS ni un computador
encendido. Workers y D1 ofrecen planes gratuitos con cuotas; comprobar los límites
vigentes antes de activar: [Workers](https://developers.cloudflare.com/workers/platform/pricing/)
y [D1](https://developers.cloudflare.com/d1/platform/pricing/). El servicio inicial
se desplegó el 1 de noviembre de 2026 en
`https://noxmera-global.noxmera-launcher.workers.dev/`, dirección pública por defecto
del launcher. El secreto GitHub ya está configurado y el login del dueño está
verificado con el core real; la comprobación del 1 de noviembre encontró un pack
publicado en el catálogo.
No se ha medido su CPU con una subida real. El tamaño de chunk de 4 MiB
mantiene acotada la memoria; no garantiza encajar en toda cuota del plan gratuito.

## Activación única del creador

Estos pasos publican un servicio y modifican una base remota: ejecutarlos cuando
el propietario decida activarlo. Los tests locales no los ejecutan.

1. Crear/iniciar sesión en Cloudflare y habilitar el subdominio gratuito
   `workers.dev`. Crear una base D1 llamada `noxmera-global` y copiar su Database ID.
2. Obtener el UUID real de la cuenta Minecraft del creador. Crear en GitHub un
   token de granularidad fina limitado a **un repositorio público de descargas**,
   con permiso **Contents: read and write**. No usar el repositorio privado de
   fuente. El permiso de escritura sirve para manifests y assets de releases.
3. Preparar el archivo local ignorado desde la raíz del proyecto:

   ```powershell
   ./scripts/prepare-global-service.ps1 -PublisherUuid '<UUID>' -DatabaseId '<ID D1>'
   ```

4. Solo en el equipo del creador: instalar Node y usar la CLI oficial Wrangler.
   Dentro de `services/global`, iniciar sesión y revisar la cuenta seleccionada:

   ```powershell
   npx wrangler login
   npx wrangler whoami
   npx wrangler d1 execute noxmera-global --remote --file schema.sql
   npx wrangler deploy
   npx wrangler secret put GITHUB_TOKEN
   ```

   El último comando pide el token directamente en la terminal. Nunca incluirlo
   en el código, un ZIP, `wrangler.jsonc`, el EXE ni un mensaje del chat. Wrangler
   lo guarda como secreto del Worker. Si falta el secreto, las publicaciones fallan;
   no se publica ningún pack automáticamente al desplegar. Esquema idempotente de
   creación, **no** migrador de futuras versiones de esquema.
   Alternativa desde el panel: Worker → Settings → Variables and Secrets → Add,
   **Type: Secret**, nombre `GITHUB_TOKEN`. Si el panel propone un bloque `vars`
   que contiene el token, se agregó como texto: eliminar esa entrada y crearla
   como Secret. El token nunca debe copiarse a la configuración del proyecto.
5. Copiar la dirección pública `https://noxmera-global.<subdominio>.workers.dev/`.
   Probar `/v1/status` y luego un pack de prueba con la cuenta Minecraft real.
   Confirmar autenticación, subida, descarga, permisos y tiempo de CPU antes de
   usarlo con el grupo; hasta ahora solo se han probado upstreams simulados.
6. En el launcher, Global → Connection permite guardar otra URL. La dirección
   pública del servicio de Noxmera ya es el valor por defecto; los amigos no deben
   configurarla. Para otra instalación se puede compilar con la variable
   `NOXMERA_GLOBAL_ENDPOINT` igual a su URL pública. Ninguna
   credencial de GitHub/Cloudflare entra en el launcher. Un ajuste local explícito
   de Connection tiene prioridad sobre el valor compilado.

Referencias oficiales: [Wrangler](https://developers.cloudflare.com/workers/wrangler/commands/),
[secretos](https://developers.cloudflare.com/workers/configuration/secrets/),
[permisos de releases](https://docs.github.com/en/rest/releases/releases#create-a-release).

## Comportamiento

- Solo el UUID configurado crea publicaciones nuevas. Cada instancia tiene ID,
  propietario, revisiones y lista de permisos independientes.
- Los amigos descargan desde Global. El servicio registra su UUID/nombre verificado
  cuando reportan una instalación; esto no es telemetría de disco ni prueba de que
  aún conserven todos los archivos. La lista muestra la última revisión reportada.
- El dueño puede dar permisos de editor o bloquear updates **de esa instancia**.
  Los editores no pueden conceder permisos ni bloquear al propietario.
- Update instance publica una revisión si cambian los mods; Minecraft y loader
  deben coincidir. Para cambiarlos se crea otra instancia Global.
- Noxmera revisa los mods antes de lanzar una copia seguida; si está actualizada,
  no relee ni hashea toda la colección. También hay actualización manual.
  Un error de red o bloqueo deja disponible la copia local. La recuperación de
  una transacción inconsistente sí debe completarse antes de lanzar.
- Los mods que el amigo añadió se conservan. Una colisión con un archivo editado
  localmente detiene el update con un mensaje en lugar de sobrescribirlo.
- Stop following quita el vínculo local. Stop being global retira la publicación
  del catálogo y futuras revisiones; ninguna de las dos acciones borra las copias.

## Identidad, integridad y límites

El launcher obtiene de Mojang un certificado de jugador y el perfil público firmado.
Con la clave privada del certificado firma un nonce de un uso, el origen de Global
y su UUID. El Worker verifica la firma V2 de Mojang (UUID/expiración/clave pública),
la posesión de la clave privada y el nombre del perfil firmado. Emite una sesión
Global de una hora. El token Minecraft **solo** se envía a Mojang; la clave privada
solo existe en memoria del cliente y nunca entra al Worker ni se guarda en disco.
Esto evita depender de `/hasJoined`, que Mojang rechazó con HTTP 403 desde Cloudflare.
La ruta antigua de prueba de sesión se conserva para compatibilidad.

Las claves públicas de confianza vienen de `api.minecraftservices.com/publickeys`,
se actualizan cada seis horas y tienen un fallback público incluido en el Worker.
El certificado debe estar vigente y el perfil firmado tener menos de 24 horas;
se rechazan otra identidad/origen/nonce o certificados alterados. Se requiere una
cuenta con Minecraft Java que pueda obtener certificados; escribir un UUID o usar
una cuenta offline no demuestra su propiedad. El login real con el core ya se probó.

D1 guarda hashes de tokens Global y los permisos por ID de instancia. Las lecturas
y escrituras autenticadas no siguen redirects. Las descargas de assets no llevan
bearer y solo aceptan GitHub y sus dominios de assets en redirects. Cada chunk y
JAR se verifica antes de activar una revisión. Publicaciones concurrentes usan CAS;
retirar el permiso de editor durante una subida impide activar esa revisión.

Límites de aplicación: 128 instancias publicadas del creador, 2.048 miembros por
instancia, 128 editores, 2.048 JARs, 512 MiB/JAR y 8 GiB/pack, con JSON hasta 1 MiB.
Los límites reales de GitHub/Cloudflare pueden ser menores. Los chunks tienen
nombre inmutable por SHA-256; una release prerelease `noxmera-global-<id>` por
instancia no sustituye `releases/latest` del actualizador del launcher. No hay
limpieza automática de chunks antiguos, drafts fallidos ni manifests huérfanos;
las cuotas deben revisarse antes de muchos packs/updates.

GitHub es **público**: los archivos y manifests publicados pueden leerse fuera del
launcher. La blacklist revoca futuras actualizaciones servidas por Noxmera; no
hace privados los archivos públicos ni borra copias existentes. No existe aquí
una garantía de revocación de descargas externas.

Las actualizaciones usan staging, hashes y journal para cambiar únicamente `mods/`
y su recibo. Un corte antes del recibo restaura la carpeta anterior y conserva
el reemplazo interrumpido para inspección. Configs/teclas/mundos quedan fuera de
la transacción. Import/export de copias no transporta vínculos ni journals Global.

## Pruebas locales, sin cuentas reales

Node 24+ únicamente para el servicio/tests (la fixture usa `node:sqlite`). No hay
dependencias npm ni Node en el launcher Rust/GPUI.

```powershell
./scripts/test-global-service.ps1 -Node './target/setup/node/node.exe' -RustFixture
```

`worker.test.mjs` importa el Worker real con SQLite en memoria y simula únicamente
Mojang/GitHub. `http-fixture.mjs` sirve ese Worker en loopback; la prueba Rust publica,
instala y actualiza packs temporales, comprueba integridad, conflictos, cancelación,
conservación de archivos y alcance de blacklist. Sus sesiones precargadas y rutas
de fallo existen solo en tests y no se despliegan con `src/worker.mjs`.

# Mejora de publicación del 17 de noviembre de 2026

Servicio desplegado c08e5a2e-3939-4575-809b-2e2eec9f3fe8: R2 Local Uploads
activo y hasta4puts R2 por lote sobre el frame existente. El launcher conserva
dos envíos de4MiB. Ante fallo se drenan los puts empezados antes de liberar
leases/gates; checksums nativos y validaciones intactos. Cleanup admite hasta
4MiB de metadata de releases antiguas sin ampliar el límite normal de1MiB.
Node38/38, diez integraciones y Verify655/48 correctos. Ensayo1,075GB con mismo
coredebug: transferencia752,261→475,521s (-36,79%), inicial907,761→643,383s
(-29,12%). Delta pequeño no mejoró; no generalizar a GUI/otros equipos. Probes
retirados y Global vacío; roles/secretos y releases de launcher conservados.
Ver [medición y límites](../../docs/global/GLOBAL_PUBLICATION_SPEED_2026-11-17.md).
