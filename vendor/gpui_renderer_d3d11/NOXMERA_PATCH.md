# GPUI Direct3D 11 renderer: memory budgets and GPU log

Copied from the published crate `gpui_renderer_d3d11` 0.3.0 (crates.io, source
repository `zed-industries/gpui`, tag `v0.3.0`). `Cargo.toml` and
`LICENSE-APACHE` are the published files, unchanged. Noxmera uses it through
`[patch.crates-io]` in the workspace `Cargo.toml`.

Changes, each marked `Noxmera:` or described here:

- `directx_atlas.rs`: shared atlas pages start at 512² instead of 1024². Atlases
  are per window and every BGRA/RGBA page reserved 4 MiB even for a few glyphs and
  icons. Full pages keep adding pages as before. The reuse test uses 240 px tiles so
  it still exercises one shared page.
- `directx_atlas.rs` `dedicated_threshold`: on a GPU, images above 256 px (512
  upstream) get a texture of their own size. Two 320×180 screenshots filled a 1 MiB
  page. With 24 screenshots, NVIDIA: 3.7 MiB less private memory while open, 3.1 less
  after closing and 4 MB less GPU memory. WARP keeps 512: it saved 2.7 MiB while open
  but kept 1.7 more after closing (six rounds on WARP, two on NVIDIA).
- `directx_devices.rs`: logs only the adapter actually selected, as
  `Selected GPU: <name>; vendor_id=…; device_id=…`, instead of `Using GPU:` for
  every adapter tried. `noxmera-native/src/diagnostics.rs` strips that line from
  error reports unless the user opts in to sharing hardware.
- `directx_devices.rs` `get_adapter`: who draws comes from `NOXMERA_RENDERER`
  (`gpu`, `cpu`, `auto`; set by the launcher from Settings → Advanced). `cpu` uses
  the WARP adapter; `auto` keeps the first adapter unless it has under 1 GiB of
  dedicated memory (an integrated GPU drawing from system RAM), and then uses WARP.
  Either falls back to the hardware adapters if WARP cannot be created. Measured at
  rest: NVIDIA 66 MiB private, WARP 22, Intel Arc 204–212
  (docs/performance/RAM_OTHER_LAUNCHERS_2026-12-11.md).
- `directx_devices.rs` `get_device`: GPUs are created with
  `D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS`, so the driver starts
  no worker threads. NVIDIA at rest: 2.4 MiB less private and resident memory and 22
  threads instead of 38; the time per frame does not change. Never on WARP, which
  rasterizes with those threads: a normal scene took 216 ms instead of 95, a heavy one
  1250 instead of 250.
- `directx_renderer.rs`, `shaders.hlsl`, `build.rs`: no depth buffer. Upstream 0.3.0
  gives every window a D32 depth buffer and draws opaque rectangles first, front to
  back, so covered pixels are not painted twice. At 944×632 that cost 8.8 MB of GPU
  memory and about 8.4 MiB of private memory per launcher window on NVIDIA (four
  times the texture's nominal size). Quads are painted in order again, as before
  0.3.0: the depth texture and states, the opaque pass with its shader and the
  per-batch depth ranges are removed. Output is the same; only overdraw changes.
- `directx_renderer.rs` `Drop for D3D11Renderer`: unbinds the closing window's
  resources from the immediate context (shared by every window) and flushes it.
  Otherwise they stay alive until another window draws. After closing the editor:
  20.9 MB of GPU memory with it, 31.1 MB without (four runs each).

The on-demand full-window MSAA path textures that Noxmera patched into the old
`gpui_windows` renderer are gone: 0.3.0 draws paths as tiles with analytic
coverage, so there is nothing left to allocate lazily.

RAM is measured with `scripts/profile-windows.ps1` (same scenario before and
after); `windows_renderer_probe` reads back real DirectX frames with and without
paths and across resizes.
