# Application artwork

The owner supplied `static/icons/noxmera.svg` on 2026-11-08. Keep that original
Illustrator SVG intact. These files are rasterizations of that artwork:

- `icon.png`: transparent 1024 px application icon.
- `logo.png`: transparent 128 px image embedded in the main header, displayed at 18 logical px (slightly taller than the N in Noxmera).
- `icon.ico` / `icon-monochrome.ico`: separate color / default dark palette 16, 20, 24, 32,
  40, 48, 64, 128 and 256 px PNG frames for Windows.
- `icon.icns`: 16 through 1024 px PNG frames for the macOS bundle.

Regenerate manually from the repository root:

```sh
cargo run --locked -p noxmera-native --example app_icons
```

The maintenance example uses the launcher's existing GPUI SVG renderer and image
encoder; no downloads or new dependencies are required. File generation stays
manual; runtime palette rendering only creates a bounded set of images in memory.
Windows EXE and Setup embed `icon.ico`; macOS packaging copies `icon.icns`.
The EXE also embeds `icon-monochrome.ico` as resource 2. Windows running-window
icons switch at runtime from Appearance → Logo and follow per-window DPI.
File/Setup icons remain color.

Monochrome uses `logo-template.svg`, generated from the original drawing with
semantic background/text/surface roles. Only the original `#343435` outline uses
theme text. Saturated faces use the theme background; secondary tones (including
`#B24EF9`, `#F77C7C` and `#8CC6ED`) use the panel color, without extra white highlights.
The active palette is rendered once in a background worker and shared by the header
and Windows icons. `logo-monochrome.png` is the default dark startup fallback.
Headers, previews, startup fallback and every Windows ICO/PNG size use this same
template, preserving all original paths, polygon coordinates, layering and framing.
The hand-drawn small SVG was removed because it changed the logo and moved the X.
The worker also renders a fixed set of physical UI sizes (18–128 px), selected by
the window's DPI. This avoids shrinking a 128 px texture to 18 px with GPU sampling.
Theme changes replace the cached set and explicitly evict all previous GPU images.
This is palette recoloring without grayscale conversion. The renderer uses embedded
templates; persistent Shell ICO files are handled separately below.

Windows Shell integration separately maintains two ICO files under the data folder's
appearance/windows-icons directory. Verified Noxmera shortcuts and window relaunch
properties follow the saved selection. Shell notifications occur only after real
file/link changes. See docs/ui/LOGO_SHELL_RENDERING_2026-11-09.md; this runtime ICO cache
is distinct from the bounded in-memory rendering cache described above.

Generation measures the SVG's visible bounds and recenters a square viewBox so
the artwork fills 95% of the icon height/width, preserving aspect ratio and alpha.
This reduces the original transparent margins without modifying the source SVG.
