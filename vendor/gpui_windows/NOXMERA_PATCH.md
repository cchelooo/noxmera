# Local Windows window lifetime and renderer budgets

Copied from Zed commit `fc9258b4632544c0819953c59e2c31b9e92ea362`.
The dependency declarations expand that workspace's original values. The lock
changes only gpui_windows from its git source to this path, without changing any
dependency version or enabling new features. Upstream's LICENSE-APACHE symlink
is materialized from the repository's full license text; the Windows package
already includes this same GPUI Apache license.

- `WindowsWindow::drop` verifies that deferred destruction still owns the HWND's
  userdata identity. A native WM_CLOSE or owner destruction can have already
  destroyed it, and the OS may have reused the numeric handle.
- OLE drag/drop registration is released exactly once, while WM_DESTROY still
  owns a valid HWND. Normal deferred destruction uses the same registration flag.
- Dropping GPUI's window marks it closing immediately. Queued resizes hold a Weak
  reference and verify both lifetime and HWND identity before calling Win32.
  Resizing preserves activation and z-order. This prevents callbacks to a GPUI
  window that was removed while its HWND destruction waited in the task queue.
- Platform destruction marks its dispatcher shutting down before destroying the
  message-only window. Late foreground work follows upstream's existing
  closed-receiver policy for non-Send futures. Unexpected wake failures while the
  dispatcher is alive are still reported; this is not a general log filter.
- Queued activation notifications hold a Weak reference and check closing state
  before dispatch. Closing a visible Settings/editor window can otherwise call
  GPUI after its removal. The extended lifetime probe reproduces three errors
  before this guard and zero after it (six close cycles).
- Full-window path intermediate textures (BGRA resolved + 4x MSAA) are created
  only for actual path batches, released on a path-free scene, and invalidated on
  resize/device recreation. The path SRV is explicitly unbound after use so the
  device context does not keep it alive. MSAA quality and swap-chain buffers are
  unchanged. Native `windows_renderer_probe` checks path/no-path transitions,
  resize and recreation by reading back seven real DirectX frames.

- Atlas pages start at 512² instead of upstream's 1024² (`directx_atlas.rs`).
  Atlases are per window and each BGRA/RGBA page used to reserve 4 MiB even for
  a few glyphs and icons. Content larger than 512 still gets a page of its own
  size (up to the D3D11 limit), and full pages keep adding new ones exactly as
  before. Swap-chain buffers stay at 3. The upstream reuse test uses a 350 px
  tile so it still exercises one shared page. Measured on 17/11: idle private
  ~-7 MiB, Settings/editor open ~-15 MiB, catalog ~-5 MiB, pixel-identical UI.

- `clipboard.rs` writes `ClipboardEntry::ExternalPaths` as CF_HDROP (DROPFILES,
  wide paths, double NUL); upstream ignored it. Reading CF_HDROP is unchanged.
  Used by the Schematics explorer so copied files paste in Windows Explorer.

RAM comparisons and reproduction commands: `docs/RAM_WINDOWS_2026-11-14.md` in
the launcher repository. The texture budget is 20 bytes/pixel before driver
alignment; it is not a guarantee of the same reduction in private/resident RAM.

The native `window_lifetime_probe` exercises normal and native close, a denied
close followed by an allowed close, queued resize and executor retention past
quit. It uses hidden windows and an explicitly new fixture directory. The initial
native close reproduced six invalid-handle errors; adding queued resize exposed
nine `window not found` errors. Both cases pass after these lifetime fixes.
The debug DirectX SDK-layer availability message is outside these close-error
targets and is reported separately by the probe.

Primary Win32 references:

- [WM_CLOSE and default destruction](https://learn.microsoft.com/en-us/windows/win32/learnwin32/closing-the-window)
- [DestroyWindow and destruction messages](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-destroywindow)
- [RevokeDragDrop registration ownership](https://learn.microsoft.com/en-us/windows/win32/api/ole2/nf-ole2-revokedragdrop)

Keep this patch scoped when updating the pinned GPUI revision. Do not bypass the
application's should-close guards or change its QuitMode::Explicit policy.
