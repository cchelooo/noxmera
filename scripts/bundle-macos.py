#!/usr/bin/env python3
"""Build the native app with Cargo and package/sign it using macOS system tools.

--dmg also makes the disk image people download: the app next to a link to
Applications. Signed ad hoc, not notarized (no Apple Developer account): the first
start needs System Settings → Privacy & Security → Open Anyway.
"""
import argparse
import json
import platform
import plistlib
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dmg", action="store_true", help="Also build the disk image")
    args = parser.parse_args()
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
    # The data folder (Application Support/Noxmera Launcher) and the identifier below do
    # not depend on this name.
    contents = target / "release/bundle/Noxmera.app/Contents"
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
        "CFBundleName": "Noxmera", "CFBundleDisplayName": "Noxmera",
        "CFBundleIdentifier": "com.noxmera.native", "CFBundleExecutable": "noxmera-native",
        "CFBundlePackageType": "APPL", "CFBundleShortVersionString": version,
        "CFBundleVersion": "1", "CFBundleIconFile": "icon.icns",
        "NSHighResolutionCapable": True, "NSPrincipalClass": "NSApplication",
        "LSMinimumSystemVersion": "11.0", "LSApplicationCategoryType": "public.app-category.games",
    }
    (contents / "Info.plist").write_bytes(plistlib.dumps(metadata))
    subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-", str(contents.parent)], check=True)
    print(f"Native app: {contents.parent}")
    if args.dmg:
        print(f"Disk image: {disk_image(contents.parent, version)}")


def disk_image(app, version):
    architecture = {"arm64": "arm64", "x86_64": "x64"}[platform.machine()]
    output = app.parent / f"Noxmera-{version}-macos-{architecture}.dmg"
    with tempfile.TemporaryDirectory(prefix="noxmera-dmg-") as temporary:
        staging = Path(temporary) / "Noxmera"
        staging.mkdir()
        # ditto keeps the signature, extended attributes and symlinks intact.
        subprocess.run(["/usr/bin/ditto", str(app), str(staging / app.name)], check=True)
        (staging / "Applications").symlink_to("/Applications")
        output.unlink(missing_ok=True)
        subprocess.run(["/usr/bin/hdiutil", "create", "-volname", "Noxmera", "-srcfolder",
                        str(staging), "-fs", "HFS+", "-format", "UDZO", "-ov", str(output)],
                       check=True, stdout=subprocess.DEVNULL)
    subprocess.run(["/usr/bin/hdiutil", "verify", str(output)], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return output


if __name__ == "__main__":
    main()
