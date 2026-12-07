# GPUI macOS: window lifetime fix

Source: Zed `crates/gpui_macos` at
[`fc9258b4632544c0819953c59e2c31b9e92ea362`](https://github.com/zed-industries/zed/tree/fc9258b4632544c0819953c59e2c31b9e92ea362/crates/gpui_macos).
License: Apache-2.0, preserved in LICENSE-APACHE. The extracted renderer is also
vendored as `gpui_apple`; see its NOXMERA_PATCH.md. Other Zed dependencies retain
that same pinned Git revision.

## Functional change

`MacWindow::drop` now stops frame requests, takes/drops the AccessKit adapter,
detaches the backing layer, and drops the renderer outside the state mutex.
AccessKit's SubclassingAdapter retains the window's content view; that view
contains the GPUI view whose ivar retains Arc<MacWindowState>, which owns that
adapter. External AppKit/AX references can also outlive the logical GPUI window.
The upstream renderer's destroy method is a no-op, so its GPU resources could
remain owned by this shared state after the window was removed.

The renderer is now optional in the state so GPU resources are dropped at
logical close, independently of delayed native view destruction. Late native
resize/layer callbacks tolerate an absent renderer; makeBackingLayer returns an
empty CALayer for a retained closed view, since AppKit requires a non-nil value.
The view is retained while detaching it from its parent. Calls that require a live
window's atlas retain that invariant. Accessibility stays enabled.

The exact source diff is in [window-lifetime.patch](window-lifetime.patch).
The unmodified source is available at the pinned link above. Apart from this
lifetime change in src/window.rs (including its test-only error-context import),
source files are unchanged. Cargo.toml
expands the original workspace dependency declarations so this crate can be
used as a standalone Cargo patch. It preserves their versions/features and
allows upstream legacy Cocoa deprecation/macro-cfg warnings for this dependency.
The application remains checked with Clippy -D warnings.

The patch is intentionally local and reproducible, rather than modifying a
user's Cargo Git cache. Remove the vendor override when upgrading to an upstream
revision that fixes the ownership cycle, after repeating the window reopen/close
RAM and accessibility checks documented in docs/PERFORMANCE_REVIEW.md.
