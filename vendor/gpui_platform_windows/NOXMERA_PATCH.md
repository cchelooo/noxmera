# GPUI Windows platform: window lifetime

Copied from the published crate `gpui_platform_windows` 0.3.0 (crates.io, source
repository `zed-industries/gpui`, tag `v0.3.0`). `Cargo.toml` and `LICENSE-APACHE`
are the published files, unchanged. Noxmera uses it through `[patch.crates-io]`
in the workspace `Cargo.toml`; the renderer lives in `../gpui_renderer_d3d11`.

Upstream 0.3.0 already marks a window destroyed on WM_DESTROY, skips the deferred
`DestroyWindow` after a native close and drops the activation callbacks when GPUI
releases the window, which covers most of the lifetime fixes Noxmera carried on
`gpui_windows` (Zed `fc9258b`). What is still patched, each marked `Noxmera:`:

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
