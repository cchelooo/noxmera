# GPUI Metal: smaller resource reservations

Source: Zed `crates/gpui_apple` at
[`fc9258b4632544c0819953c59e2c31b9e92ea362`](https://github.com/zed-industries/zed/tree/fc9258b4632544c0819953c59e2c31b9e92ea362/crates/gpui_apple).
License: Apache-2.0, preserved in LICENSE-APACHE. The other local GPUI patch is
`../gpui_macos`, for window lifetime. Every Git dependency stays at the same
pinned revision. No user Cargo checkout is modified.

`resource-budgets.patch` records the exact source changes, including tests:

- Instance buffers start at 256 KiB instead of 2 MiB. Existing growth/alignment
  and the 256 MiB maximum are unchanged. The pool retains at most two **idle**
  buffers; in-flight buffers remain owned until Metal completes their commands.
- Atlas pages start at 512 × 512 instead of 1024 × 1024. Glyph and image pixels
  retain their original resolution. Larger tiles get larger pages and full pages
  spill into additional textures using the existing allocator.
- Path intermediate textures are allocated only for scenes containing paths,
  reused while their size matches, and released for scenes without paths. Zero
  dimensions release resources and never allocate invalid Metal textures.
  Four-sample MSAA, shaders, color formats and blending remain unchanged.

Changes apply only to the macOS Metal backend. The retained CPU/GPU memory
depends on actual content and driver accounting. Reservation reductions are not
equivalent to a fixed decrease in RSS.

The manifests expand the original workspace dependencies, retaining their
versions/features. Build scripts, shader source and public crate entry are
unchanged. Source formatting follows rustfmt; existing Cocoa deprecation and
macro-cfg warnings are allowed for this dependency. Noxmera's workspace is
checked with Clippy `-D warnings`.

Validation without native windows:

```sh
python3 scripts/test-metal.py
cargo run --locked --release -p noxmera-native --example memory_probe -- /tmp/probe 0
cargo run --locked --release -p noxmera-native --example memory_probe -- /tmp/probe-paths 0 paths
cargo run --locked --release -p noxmera-native --example memory_probe -- /tmp/probe-stress 0 stress
```

The standalone tests run an exact source copy, using only dependency versions
from the application's lockfile. The temporary manifest omits the disabled
benchmark feature to avoid resolving benchmark-only dependencies. Python 3.11+
is required for this optional test helper. Metal tests exercise buffer growth,
retention, atlas paging/oversized tiles/eviction and lazy texture reuse/resize.
The probe uses real fonts and Metal in a test window, with a synthetic fixture:
it does **not** measure the full AppKit launcher. See docs/PERFORMANCE_REVIEW.md
for A/B results and limitations. Repeat these checks when upgrading GPUI.
