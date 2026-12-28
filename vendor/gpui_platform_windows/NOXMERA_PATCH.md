# GPUI Windows platform: window lifetime

Copied from the published crate `gpui_platform_windows` 0.3.0 (crates.io, source
repository `zed-industries/gpui`, tag `v0.3.0`). `Cargo.toml` and `LICENSE-APACHE`
are the published files, unchanged. Noxmera uses it through `[patch.crates-io]`
in the workspace `Cargo.toml`; the renderer lives in `../gpui_renderer_d3d11`.

Upstream 0.3.0 already marks a window destroyed on WM_DESTROY, skips the deferred
`DestroyWindow` after a native close and drops the activation callbacks when GPUI
releases the window, which covers most of the lifetime fixes Noxmera carried on
`gpui_windows` (Zed `fc9258b`). What is still patched, each marked `Noxmera:`:

- `vsync.rs`, `platform.rs` `begin_vsync_thread`: optional frame cap from
  `NOXMERA_MAX_FPS` (set by the launcher from Settings → Advanced). The vsync thread
  still wakes on every vblank but invalidates the windows only once the cap's interval
  has passed (2 ms slack, so a cap equal to the screen rate skips nothing).
- `window.rs` `resize`: the queued `SetWindowPos` holds a `Weak` reference and
  checks that the window is not destroyed and still owns its HWND (the number may
  be reused). Resizing keeps activation and z-order (`SWP_NOACTIVATE |
  SWP_NOZORDER`).
- `window.rs` / `events.rs`: the OLE drop target is revoked exactly once, while the
  HWND is still live: in WM_DESTROY for a native close, or before the deferred
  `DestroyWindow`. Upstream skipped `RevokeDragDrop` when Windows destroyed the
  window first.
- `window.rs` `Drop`: the resize, move and display callbacks are dropped with the
  window, like upstream does for activation. A resize queued before the drop
  reached WM_SIZE after GPUI had removed the window (`window not found`, three
  per `window_lifetime_probe` run).
- `dispatcher.rs` / `platform.rs`: dropping the platform marks the dispatcher
  shutting down before the message-only window is destroyed. Late foreground work
  follows upstream's closed-receiver policy for non-Send futures (forgotten, not
  dropped on a worker), and a failed wake is logged only while the dispatcher is
  alive.

- `window.rs` / `events.rs`: dragging files out of a window, backported from upstream
  `main` (#316, merged 10/12, after 0.3.0). GPUI 0.3.0 already has the core side
  (`on_drag(…).external_drag_payload(…)`, `PlatformWindow::start_external_drag`); this
  adds the Windows implementation: `CF_HDROP` data and `SHDoDragDrop` with
  `DROPEFFECT_COPY`, started from a posted `WM_GPUI_START_EXTERNAL_DRAG`. Upstream's
  core change (relative paths made absolute in `FileDragPaths::new`) is not needed:
  `drop_files_global` leaves relative paths out and Noxmera only drags absolute ones.
- `window.rs` `DragEnter`: a file dragged in from another app first reports a mouse
  move without buttons, so a drop right after a key press is not ignored. Upstream
  fixed it in gpui's `window.rs` instead (#323: `FileDrop` sets the input modality to
  mouse); drop this when updating to a GPUI that has #323.

- `window.rs` `WindowsWindow::new`: the window is created on the display it was asked for, at
  the bounds it will have. Upstream creates it where Windows chooses (`CW_USEDEFAULT`, the
  primary display) and then sets its placement; with another DPI there, Windows scales those
  bounds once more: a maximized window went back to 1.5 times its size, and one across two
  displays opened somewhere else.
- `window.rs` `WindowBorderOffset` / `events.rs`: the border is measured in WM_SIZE, once the
  frame has the new DPI, and never while maximized or minimized. Upstream measures it at the
  start of WM_DPICHANGED, still with the old frame, so `window_bounds()` was off by the
  difference (6 px from 150 % to 100 %) until the next start.

The CF_HDROP clipboard patch of the old crate is not carried: on Windows the app
copies files only through `noxmera-native/src/file_clipboard.rs` (CF_HDROP plus
PNG/CF_DIB for a picture), and tests use GPUI's test clipboard.

Check with the native probes (hidden windows, new fixture directories):

```powershell
cargo run --release -p noxmera-native --example window_lifetime_probe -- <new-dir>
cargo run --release -p noxmera-native --example close_time_probe -- <new-dir>
```

When updating GPUI, copy the new published crate, reapply only what upstream still
lacks and repeat the probes. Do not bypass the application's should-close guards
or change its `QuitMode::Explicit` policy.
