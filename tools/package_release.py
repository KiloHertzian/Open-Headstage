#!/usr/bin/env python3
"""Automated, licence-compliant release builder and packager for Open Headstage.

Works identically on:
  - GitHub Actions native runners (windows-2022, macos-14, ubuntu-24.04)
  - Local Linux machines (native Linux x86_64 + cross-compiled Windows x86_64 via cargo-xwin)

Usage:
  python tools/package_release.py --target windows --version v0.6.0 --out dist
  python tools/package_release.py --target macos   --version v0.6.0 --out dist
  python tools/package_release.py --target linux   --version v0.6.0 --out dist
"""

from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

TARGETS = {
    "windows": "x86_64-pc-windows-msvc",
    "macos": "aarch64-apple-darwin",
    "linux": "x86_64-unknown-linux-gnu",
}

SAFETY_TXT = """Open Headstage — Hearing Safety & Warranty Notice

Hearing safety:
  Start playback at a low volume and keep a safe hardware volume ceiling on your headphones or
  audio interface. Custom impulse responses (.irs/.wav), room presets, and equalizers alter peak
  levels and tonal balance. Automatic K-weighted loudness matching and overload protection are
  active, but you use custom filters and impulse responses at your own risk.

No warranty:
  Licensed under the Apache License, Version 2.0 (see LICENSE). Unless required by applicable law
  or agreed to in writing, software distributed under the License is distributed on an "AS IS"
  BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.

Third-party attributions:
  Fonts, studio artwork, ear measurements (SADIE II / Surrey / CIPIC), AutoEq headphone data, and
  open-source Rust crates keep their own licences — see LICENSES.md and the NOTICES/ folder.
"""

README_WINDOWS = """Open Headstage for Windows (x86_64)
===================================

Included in this archive:
  - Open-Headstage.exe     Standalone app (captures Windows system audio automatically via WASAPI
                           loopback — no virtual audio cable or driver install required)
  - Open Headstage.clap    64-bit CLAP plug-in for REAPER, Bitwig, Studio One, FL Studio, etc.
  - LICENSE, NOTICE, LICENSES.md, SAFETY.txt, and NOTICES/ (mandatory third-party attributions)

Quick start (Standalone):
  1. Set a comfortable volume ceiling on your headphones first.
  2. Double-click Open-Headstage.exe.
  3. Open the "Studio & Chain" button to adjust the Computed Studio, test SADIE II ear profiles in
     a blind A/B test, or load your own 4-channel room .wav or stereo .irs/.wav filter.
  4. Important: If Windows outputs to a virtual loopback cable instead of physical headphones, pick
     your physical headphones explicitly in the Output selector to avoid feedback.

Quick start (DAW CLAP plug-in):
  Copy "Open Headstage.clap" into:
    C:\\Program Files\\Common Files\\CLAP\\
  Place it last on your monitor/master bus, and bypass it before rendering your final mix.

Adding measured studio rooms (CC BY-SA 4.0, WDR / TH Koeln):
  Run `python tools/make_rooms.py CR1` from a source checkout, or place converted 4-channel room
  .wav files in `%APPDATA%\\open-headstage\\rooms\\presets\\`.
"""

README_MACOS = """Open Headstage for macOS (Apple Silicon arm64)
==============================================

Included in this archive:
  - Open Headstage.app     Standalone macOS app
  - Open Headstage.clap    Native Apple Silicon CLAP bundle for REAPER, Bitwig, Ableton Live, etc.
  - LICENSE, NOTICE, LICENSES.md, SAFETY.txt, and NOTICES/ (mandatory third-party attributions)

Quick start (DAW CLAP plug-in — no driver needed):
  Copy "Open Headstage.clap" into `/Library/Audio/Plug-Ins/CLAP/` or `~/Library/Audio/Plug-Ins/CLAP/`.

Quick start (System-wide audio):
  1. Install a virtual 2-channel audio output driver separately (for example BlackHole 2ch, GPLv3,
     from https://existential.audio/blackhole/ — not bundled with Open Headstage).
  2. Move "Open Headstage.app" to `/Applications` and open it. (Because builds are not yet signed
     with a paid Apple Developer ID, right-click -> Open on first launch, or run:
     `xattr -dr com.apple.quarantine "/Applications/Open Headstage.app"`.)
  3. Open Headstage automatically captures `BlackHole 2ch` and plays out to your physical
     headphones or speakers. Switch macOS Sound Output to `BlackHole 2ch` whenever you want all
     Mac audio routed through the virtual studio.
"""

README_LINUX = """Open Headstage for Linux (x86_64, PipeWire)
===========================================

Included in this archive:
  - headstage-live          Standalone PipeWire virtual studio sink & desktop app
  - Open Headstage.clap     64-bit CLAP plug-in (`~/.clap/Open Headstage.clap`)
  - open-headstage.desktop  Desktop launcher entry
  - LICENSE, NOTICE, LICENSES.md, SAFETY.txt, and NOTICES/ (mandatory third-party attributions)

System runtime packages required:
  PipeWire (`libpipewire-0.3`), OpenGL/Wayland or X11, and `libmysofa` (for custom .sofa files in
  the CLAP plug-in).
"""

DESKTOP_ENTRY = """[Desktop Entry]
Type=Application
Name=Open Headstage
Comment=Speakers in a real studio, heard on the headphones you own
Exec=headstage-live
Terminal=false
Categories=AudioVideo;Audio;
"""

MACOS_APP_PLIST = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDisplayName</key>
    <string>Open Headstage</string>
    <key>CFBundleExecutable</key>
    <string>headstage-live</string>
    <key>CFBundleIdentifier</key>
    <string>org.openheadstage.live</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Open Headstage</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>{version}</string>
    <key>CFBundleVersion</key>
    <string>{version}</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSMicrophoneUsageDescription</key>
    <string>Open Headstage reads virtual loopback audio (such as BlackHole 2ch) to place system audio in a virtual studio room on your headphones.</string>
</dict>
</plist>
"""

MACOS_CLAP_PLIST = """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>English</string>
    <key>CFBundleExecutable</key>
    <string>Open Headstage</string>
    <key>CFBundleIdentifier</key>
    <string>org.openheadstage.clap</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Open Headstage</string>
    <key>CFBundlePackageType</key>
    <string>BNDL</string>
    <key>CFBundleShortVersionString</key>
    <string>{version}</string>
    <key>CFBundleVersion</key>
    <string>{version}</string>
    <key>CSResourcesFileMapped</key>
    <true/>
</dict>
</plist>
"""


def run(cmd: list[str], env: dict[str, str] | None = None) -> None:
    print("+", " ".join(cmd), flush=True)
    subprocess.run(cmd, cwd=ROOT, env=env, check=True)


def find_cargo_xwin() -> str | None:
    direct = shutil.which("cargo-xwin")
    if direct:
        return direct
    local_tool = Path.home() / ".local/share/open-headstage/tools/cargo-xwin"
    if local_tool.is_file():
        return str(local_tool)
    return None


def sanitized_env() -> dict[str, str]:
    env = os.environ.copy()
    cargo_home = env.get("CARGO_HOME", str(Path.home() / ".cargo"))
    remaps = [
        f"--remap-path-prefix={ROOT}=.",
        f"--remap-path-prefix={cargo_home}=cargo",
        f"--remap-path-prefix={Path.home()}=~",
    ]
    existing = env.get("RUSTFLAGS", "").strip()
    env["RUSTFLAGS"] = (existing + " " + " ".join(remaps)).strip()
    return env


def build_binaries(target_os: str, triple: str) -> Path:
    env = sanitized_env()
    if target_os == "windows" and sys.platform != "win32":
        xwin = find_cargo_xwin()
        if not xwin:
            sys.exit("Cross-compiling to Windows from non-Windows requires cargo-xwin (`cargo install cargo-xwin`).")
        env["PATH"] = str(Path(xwin).parent) + os.pathsep + env.get("PATH", "")
        run([xwin, "xwin", "build", "--release", "--locked", "--target", triple, "-p", "headstage-live"], env=env)
        run([xwin, "xwin", "build", "--release", "--locked", "--target", triple, "--lib", "-p", "open-headstage"], env=env)
    else:
        run(["cargo", "build", "--release", "--locked", "--target", triple, "-p", "headstage-live"], env=env)
        run(["cargo", "build", "--release", "--locked", "--target", triple, "--lib", "-p", "open-headstage"], env=env)
    return ROOT / "target" / triple / "release"


def write_sha256(archive: Path) -> Path:
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    sha_path = archive.with_name(archive.name + ".sha256")
    sha_path.write_text(f"{digest}  {archive.name}\n", encoding="utf-8")
    return sha_path


def copy_common_legal(stage: Path, notices_live: Path, notices_plugin: Path) -> None:
    for name in ("LICENSE", "NOTICE", "LICENSES.md"):
        shutil.copy2(ROOT / name, stage / name)
    (stage / "SAFETY.txt").write_text(SAFETY_TXT, encoding="utf-8")
    notices_out = stage / "NOTICES"
    notices_out.mkdir(parents=True, exist_ok=True)
    shutil.copy2(notices_live / "THIRD_PARTY_NOTICES.txt", notices_out / "THIRD_PARTY_NOTICES-app.txt")
    shutil.copy2(notices_plugin / "THIRD_PARTY_NOTICES.txt", notices_out / "THIRD_PARTY_NOTICES-clap-plugin.txt")
    lib_html = notices_live / "COPYRIGHT-library.html"
    if lib_html.is_file():
        shutil.copy2(lib_html, notices_out / lib_html.name)
    relay_tool = ROOT / "tools/personal_stream_relay.py"
    if relay_tool.is_file():
        tools_out = stage / "tools"
        tools_out.mkdir(parents=True, exist_ok=True)
        shutil.copy2(relay_tool, tools_out / "personal_stream_relay.py")


def copy_optional_presets(stage: Path, presets_dir: Path | None) -> None:
    if not presets_dir:
        return
    if not presets_dir.is_dir():
        sys.exit(f"--presets directory does not exist: {presets_dir}")
    dest = stage / "rooms" / "presets"
    dest.mkdir(parents=True, exist_ok=True)
    for item in sorted(presets_dir.iterdir()):
        if item.is_file() and (item.suffix.lower() in (".wav", ".json") or item.name == "SOURCES.md"):
            if item.suffix.lower() == ".irs":
                sys.exit(f"Refusing private .irs file in release archive: {item}")
            sidecar = presets_dir / f"{item.stem}.json"
            if sidecar.is_file():
                meta_txt = sidecar.read_text(encoding="utf-8", errors="ignore")
                if '"personal_only": true' in meta_txt or "BY-NC" in meta_txt.upper():
                    print(f"Skipping non-commercial / personal-testing preset: {item.name}", flush=True)
                    continue
            shutil.copy2(item, dest / item.name)


def zip_directory(folder: Path, out_zip: Path) -> None:
    with zipfile.ZipFile(out_zip, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for path in sorted(folder.rglob("*")):
            if path.is_file():
                rel = path.relative_to(folder.parent)
                info = zipfile.ZipInfo(rel.as_posix())
                info.compress_type = zipfile.ZIP_DEFLATED
                mode = 0o755 if os.access(path, os.X_OK) or path.suffix in (".exe", ".clap") else 0o644
                info.external_attr = (mode & 0xFFFF) << 16
                zf.writestr(info, path.read_bytes())


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--target", choices=TARGETS, required=True)
    parser.add_argument("--version", default="v0.6.0", help="release version label (e.g. v0.6.0)")
    parser.add_argument("--out", type=Path, default=ROOT / "target/dist", help="output directory for archives")
    parser.add_argument("--presets", type=Path, help="optional directory of CC BY-SA 4.0 room presets to include")
    args = parser.parse_args()

    triple = TARGETS[args.target]
    clean_ver = args.version.lstrip("v")

    # 1. Compliance & privacy gates (fail closed before compiling or packaging).
    run([sys.executable, str(ROOT / "tools/sbom.py"), "--check"])
    run([sys.executable, str(ROOT / "tools/privacy_check.py")])

    notices_live = ROOT / "target/notices" / f"live-{args.target}"
    notices_plugin = ROOT / "target/notices" / f"plugin-{args.target}"
    run([sys.executable, str(ROOT / "tools/notices.py"), "live", "--target", triple, "--out", str(notices_live)])
    run([sys.executable, str(ROOT / "tools/notices.py"), "plugin", "--target", triple, "--out", str(notices_plugin)])

    # 2. Build release binaries.
    rel_dir = build_binaries(args.target, triple)

    # 3. Stage & compress archive.
    out_dir = args.out.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    base_name = f"Open-Headstage-{args.version}-{args.target}-{'arm64' if args.target == 'macos' else 'x86_64'}"

    with tempfile.TemporaryDirectory(prefix="oh-pkg-") as td:
        stage = Path(td) / base_name
        stage.mkdir(parents=True, exist_ok=True)
        copy_common_legal(stage, notices_live, notices_plugin)
        copy_optional_presets(stage, args.presets)

        if args.target == "windows":
            shutil.copy2(rel_dir / "headstage-live.exe", stage / "Open-Headstage.exe")
            shutil.copy2(rel_dir / "open_headstage.dll", stage / "Open Headstage.clap")
            (stage / "README-WINDOWS.txt").write_text(README_WINDOWS, encoding="utf-8")
            archive = out_dir / f"{base_name}.zip"
            zip_directory(stage, archive)

        elif args.target == "macos":
            app = stage / "Open Headstage.app" / "Contents"
            (app / "MacOS").mkdir(parents=True, exist_ok=True)
            (app / "Resources").mkdir(parents=True, exist_ok=True)
            shutil.copy2(rel_dir / "headstage-live", app / "MacOS/headstage-live")
            os.chmod(app / "MacOS/headstage-live", 0o755)
            shutil.copytree(stage / "NOTICES", app / "Resources/NOTICES")
            shutil.copy2(stage / "SAFETY.txt", app / "Resources/SAFETY.txt")
            (app / "Info.plist").write_text(MACOS_APP_PLIST.format(version=clean_ver), encoding="utf-8")

            clap = stage / "Open Headstage.clap" / "Contents"
            (clap / "MacOS").mkdir(parents=True, exist_ok=True)
            (clap / "Resources").mkdir(parents=True, exist_ok=True)
            shutil.copy2(rel_dir / "libopen_headstage.dylib", clap / "MacOS/Open Headstage")
            os.chmod(clap / "MacOS/Open Headstage", 0o755)
            shutil.copytree(stage / "NOTICES", clap / "Resources/NOTICES")
            shutil.copy2(stage / "SAFETY.txt", clap / "Resources/SAFETY.txt")
            (clap / "Info.plist").write_text(MACOS_CLAP_PLIST.format(version=clean_ver), encoding="utf-8")

            if sys.platform == "darwin" and shutil.which("codesign"):
                subprocess.run(["codesign", "--force", "--deep", "--sign", "-", str(stage / "Open Headstage.app")], check=True)
                subprocess.run(["codesign", "--force", "--deep", "--sign", "-", str(stage / "Open Headstage.clap")], check=True)

            (stage / "README-MACOS.txt").write_text(README_MACOS, encoding="utf-8")
            archive = out_dir / f"{base_name}.zip"
            zip_directory(stage, archive)

        else:
            shutil.copy2(rel_dir / "headstage-live", stage / "headstage-live")
            os.chmod(stage / "headstage-live", 0o755)
            shutil.copy2(rel_dir / "libopen_headstage.so", stage / "Open Headstage.clap")
            os.chmod(stage / "Open Headstage.clap", 0o755)
            (stage / "open-headstage.desktop").write_text(DESKTOP_ENTRY, encoding="utf-8")
            (stage / "README-LINUX.txt").write_text(README_LINUX, encoding="utf-8")
            archive = out_dir / f"{base_name}.tar.gz"
            with tarfile.open(archive, "w:gz") as tf:
                tf.add(stage, arcname=base_name)

        sha = write_sha256(archive)
        print(f"Packaged: {archive} ({archive.stat().st_size // 1024} KB)")
        print(f"SHA-256:  {sha.read_text(encoding='utf-8').strip()}")


if __name__ == "__main__":
    main()
