#!/usr/bin/env python3
"""Build the native app with Cargo and package/sign it using macOS system tools."""
import json
import plistlib
import shutil
import subprocess
import sys
from pathlib import Path


def main():
    if sys.platform != "darwin":
        raise SystemExit("The .app bundle requires macOS. Elsewhere use cargo build --locked --release.")
    root = Path(__file__).resolve().parent.parent
    subprocess.run(["cargo", "build", "--locked", "-p", "noxmera-native", "--release"], cwd=root, check=True)
    metadata_json = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=root, text=True)
    workspace = json.loads(metadata_json)
    target = Path(workspace["target_directory"])
    version = next(package["version"] for package in workspace["packages"]
                   if package["name"] == "noxmera-native")
    contents = target / "release/bundle/Noxmera Native.app/Contents"
    (contents / "MacOS").mkdir(parents=True, exist_ok=True)
    (contents / "Resources").mkdir(parents=True, exist_ok=True)
    executable = contents / "MacOS/noxmera-native"
    staged = executable.with_suffix(".new")
    shutil.copy2(target / "release/noxmera-native", staged)
    staged.chmod(0o755)
    # A running app may still map its previous executable. Never truncate it.
    staged.replace(executable)
    shutil.copy2(root / "assets/app/icon.icns", contents / "Resources/icon.icns")
    notices = "\n\n".join(font + "\n\n" + (root / "static/fonts" / font / "OFL.txt").read_text()
                           for font in ("press-start-2p", "nunito"))
    (contents / "Resources/FONT_LICENSES.txt").write_text(notices)
    shutil.copy2(root / "LICENSE", contents / "Resources/LICENSE.txt")
    shutil.copy2(root / "vendor/gpui_platform_windows/LICENSE-APACHE", contents / "Resources/GPUI_LICENSE.txt")
    shutil.copytree(root / "static/licenses", contents / "Resources/ThirdPartyLicenses", dirs_exist_ok=True)
    shutil.copytree(root / "static/icons", contents / "Resources/IconAssets", dirs_exist_ok=True)
    shutil.copytree(root / "static/catpacks", contents / "Resources/CatPackAssets", dirs_exist_ok=True)
    # Keep the app identity stable so upgrades retain the existing account/data paths.
    metadata = {
        "CFBundleName": "Noxmera Native", "CFBundleDisplayName": "Noxmera Native",
        "CFBundleIdentifier": "com.noxmera.native", "CFBundleExecutable": "noxmera-native",
        "CFBundlePackageType": "APPL", "CFBundleShortVersionString": version,
        "CFBundleVersion": "1", "CFBundleIconFile": "icon.icns",
        "NSHighResolutionCapable": True, "NSPrincipalClass": "NSApplication",
    }
    (contents / "Info.plist").write_bytes(plistlib.dumps(metadata))
    subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-", str(contents.parent)], check=True)
    print(f"Native app: {contents.parent}")


if __name__ == "__main__":
    main()
