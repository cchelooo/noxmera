#!/usr/bin/env python3
"""Test the patched Metal renderer offscreen, without opening native windows."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


def main():
    if sys.platform != "darwin":
        print("Metal regression tests require macOS; skipped.")
        return
    root = Path(__file__).resolve().parent.parent
    # The vendor crate is excluded from the app workspace. Test an exact source
    # copy with the app's lockfile, sharing build artifacts but no Cargo edits.
    with tempfile.TemporaryDirectory(prefix="noxmera-metal-tests-") as temporary:
        crate = Path(temporary) / "gpui_platform_apple"
        shutil.copytree(root / "vendor/gpui_platform_apple", crate)
        # Cargo resolves every *root* feature into a lockfile, even disabled
        # benchmarks. This test root exposes only the features used by the app
        # tests, so the app lockfile suffices without adding Criterion et al.
        manifest = crate / "Cargo.toml"
        manifest.write_text(manifest.read_text().replace(
            'bench-support = ["gpui/bench-support"]\n', "")
            + '\n[profile.dev]\ndebug = 1\n')
        shutil.copy2(root / "Cargo.lock", crate / "Cargo.lock")
        environment = os.environ.copy()
        environment["CARGO_TARGET_DIR"] = str(root / "target")
        # Prune workspace-only packages from the seeded lockfile. Refuse any
        # dependency/version not already present in the application lockfile.
        subprocess.run([
            "cargo", "metadata", "--offline", "--manifest-path", str(manifest),
            "--features", "runtime_shaders,test-support", "--format-version", "1",
        ], env=environment, check=True, stdout=subprocess.DEVNULL)
        # Not tomllib: the Python that ships with macOS (3.9) does not have it.
        def identities(path):
            packages = path.read_text().split("[[package]]")[1:]
            return {tuple(re.findall(r'^(name|version|source) = "(.*)"$', package, re.M))
                    for package in packages}
        extra = identities(crate / "Cargo.lock") - identities(root / "Cargo.lock")
        if extra:
            raise SystemExit(f"Metal tests introduced unlocked dependencies: {extra}")
        subprocess.run([
            "cargo", "test", "--locked", "--offline", "--manifest-path",
            str(crate / "Cargo.toml"), "--features", "runtime_shaders,test-support", "--lib",
        ], env=environment, check=True)


if __name__ == "__main__":
    main()
