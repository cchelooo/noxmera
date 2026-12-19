# GPUI Metal (macOS): smaller resource reservations

Copied from the published crate `gpui_platform_apple` 0.3.0 (crates.io, source
repository `zed-industries/gpui`, tag `v0.3.0`). `Cargo.toml` and `LICENSE-APACHE` are
the published files, unchanged. Noxmera uses it through `[patch.crates-io]` in the
workspace `Cargo.toml`. It ports to 0.3.0 the Metal part of the patch Noxmera kept for
the older GPUI (`git show 0d6ea1d:vendor/gpui_apple/NOXMERA_PATCH.md`).

Changes, each marked `Noxmera:` in the source:

- `metal_renderer.rs`: instance buffers start at 256 KiB instead of 2 MiB, and the pool
  every window shares keeps at most two idle buffers (`MAX_IDLE_INSTANCE_BUFFERS`).
  Larger scenes still spill into more buffers and the size still doubles on demand up
  to 256 MiB; buffers in flight stay owned until Metal completes them. Test:
  `instance_pool_starts_small_and_keeps_two_idle_buffers`.
- `metal_atlas.rs`: shared atlas pages start at 512² instead of 1024². Atlases are per
  window and each BGRA page reserved 4 MiB even for a few glyphs and icons. Content over
  512 px already gets a texture of its own size upstream, and full pages keep adding
  pages as before. Three reuse tests use tiles of half their upstream size (32 and
  250 px) so they still fill one page the same way.

Not needed any more:

- The window lifetime patch of the old `gpui_macos`: 0.3.0 drops the AccessKit adapter
  in `MacWindow::drop`, which was the retain cycle it broke.
- Lazy path textures: 0.3.0 draws curves in tiles with analytic coverage, without the
  four-sample intermediate textures.
- The depth buffer that cost ~8 MiB per window on Windows is `Memoryless` on Apple GPUs
  (tile memory, no backing store), so it is kept. An Intel Mac would still pay for it.

Tests of this crate, from the workspace root (Python 3.11+, no network after
`cargo fetch --locked`):

```sh
python3 scripts/test-metal.py
```

Measured with the release app (A/B, same Mac): docs/platform/MACOS_REVIEW_2026-12-18.md.
Repeat the tests and the measurement when upgrading GPUI.
