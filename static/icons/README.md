# Noxmera icon assets

Only the artwork used by the launcher is bundled. No icon font, runtime package,
watcher or network request is needed to render these icons. Source SVG/PNG files,
notices and `sources.json` accompany desktop bundles in `IconAssets`.

- `lucide/`: Lucide 0.468.0, ISC; the upstream license also identifies the
  Feather-derived portions. The only SVG change is `stroke-width="2.5"` on the
  original 24-unit grid. This is the default UI family.
- `phosphor-bold/`: Phosphor Bold, MIT, unchanged SVG geometry. Selectable in
  Settings → Appearance → Icons. Both families use the same Noxmera filenames.
- `instances/minecraft.png`: original 128×128 release window icon from Mojang's
  Minecraft Java 1.21.4 asset index, SHA-1 verified. © Mojang AB / Microsoft;
  proprietary game artwork, not covered by the launcher or UI icon licenses.
  Used to identify Vanilla/unknown loaders, not as Noxmera's application logo.
  See [Minecraft Usage Guidelines](https://www.minecraft.net/usage-guidelines).
- Other `instances/` files: Fabric, Forge, NeoForge and Quilt artwork copied from
  Prism Launcher's resources without changing the drawings. SVGs are renamed to
  loader IDs; original metadata is retained. The accompanying Prism GPL v3 and
  `COPYING.md` notices are under `licenses/`. Keep these source files and notices
  with distributions. Original project names/logos remain their owners' marks.

Renaming a file does not change its authorship or license. These asset notices are
separate from the Rust source license. `sources.json` records exact upstream
commits/CDN URLs, local modifications and SHA-256 hashes for all downloaded files.
`scripts/fetch-icon-assets.ps1` is an explicit maintenance import, never part of
startup or the build. It is not needed to run/build from an existing checkout.

Only these two UI families are selectable. No complete Prism UI themes have been
imported; an additional family needs semantic mappings and its own license/source
review. Instance loader artwork is independent of the selected control family.
