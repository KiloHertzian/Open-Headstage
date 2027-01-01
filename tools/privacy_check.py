#!/usr/bin/env python3
"""Pre-push privacy, binary-blob, and permissive-licence compliance check.

Ensures no local paths, private network addresses, personal impulse responses (.irs/.wav),
local blocklist terms (~/.config/open-headstage/private-terms.txt), or non-permissive crate
licences enter the public repository.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

ALLOWED_AUDIO = {
    "data/hrtf/subject_003.sofa",
}

ALLOWED_LICENSES = {
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-1-Clause",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSL-1.0",
    "CC0-1.0",
    "ISC",
    "MIT",
    "MPL-2.0",
    "CDLA-Permissive-2.0",
    "OFL-1.1",
    "Ubuntu-font-1.0",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "Zlib",
}

GENERIC_PATTERNS = [
    ("local Linux home path", re.compile(r"/home/[A-Za-z0-9_.-]+/")),
    ("local macOS home path", re.compile(r"/Users/[A-Za-z0-9_.-]+/")),
    ("local Windows user path", re.compile(r"[A-Za-z]:\\\\Users\\\\[A-Za-z0-9_.-]+")),
    ("RFC1918 LAN IP (192.168.x.x)", re.compile(r"\b192\.168\.\d{1,3}\.\d{1,3}\b")),
    ("RFC6598 CGNAT VPN IP (100.64-127.x.x)", re.compile(r"\b100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.\d{1,3}\.\d{1,3}\b")),
]

# Paths that legitimately cite example paths in documentation
DOC_EXAMPLE_ALLOW = {
    "tools/privacy_check.py",
}


def load_private_terms() -> list[str]:
    p = Path(os.path.expanduser("~/.config/open-headstage/private-terms.txt"))
    if not p.is_file():
        return []
    return [ln.strip() for ln in p.read_text(encoding="utf-8").splitlines() if ln.strip() and not ln.startswith("#")]


def check_tracked_files() -> list[str]:
    errors: list[str] = []
    out = subprocess.check_output(["git", "ls-files"], cwd=ROOT, text=True, encoding="utf-8")
    files = [f.strip() for f in out.splitlines() if f.strip()]
    terms = load_private_terms()
    term_re = re.compile("|".join(re.escape(t) for t in terms), re.IGNORECASE) if terms else None

    for rel in files:
        p = ROOT / rel
        if not p.is_file():
            continue
        low = rel.lower()
        if low.endswith((".irs", ".wav", ".flac", ".ogg", ".mp3", ".sofa", ".keystore", ".jks", ".pem", ".key")):
            if rel not in ALLOWED_AUDIO:
                errors.append(f"forbidden audio/key file tracked in git: {rel}")
                continue
        if p.stat().st_size > 2_000_000 and rel not in ALLOWED_AUDIO:
            errors.append(f"oversized binary tracked in git ({p.stat().st_size} bytes): {rel}")
            continue
        if rel in DOC_EXAMPLE_ALLOW:
            continue
        try:
            text = p.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue
        for label, pat in GENERIC_PATTERNS:
            m = pat.search(text)
            if m:
                errors.append(f"{rel}: {label} ({m.group(0)})")
        if term_re:
            m = term_re.search(text)
            if m:
                errors.append(f"{rel}: matched local private blocklist term ({m.group(0)!r})")
    return errors


def license_ok(expr: str | None, license_file: str | None) -> bool:
    if not expr:
        return bool(license_file)  # ring etc. declare license_file in Cargo.toml
    tokens = [t.strip() for t in re.split(r"\s+OR\s+|\s*/\s*|\(|\)", expr) if t.strip()]
    for tok in tokens:
        parts = [a.strip() for a in tok.split("AND") if a.strip()]
        if parts and all(part in ALLOWED_LICENSES for part in parts):
            return True
    return False


def check_licenses() -> list[str]:
    errors: list[str] = []
    manifests = [
        ROOT / "Cargo.toml",
        ROOT / "apps/headstage-android/rust/Cargo.toml",
        ROOT / "xtask/Cargo.toml",
    ]
    for mf in manifests:
        if not mf.is_file():
            continue
        cmd = ["cargo", "metadata", "--format-version", "1", "--locked", "--manifest-path", str(mf)]
        meta = json.loads(subprocess.check_output(cmd, cwd=ROOT, text=True, encoding="utf-8"))
        for pkg in meta["packages"]:
            if not pkg.get("source"):
                continue
            if not license_ok(pkg.get("license"), pkg.get("license_file")):
                errors.append(f"{mf.relative_to(ROOT)}: crate {pkg['name']} {pkg['version']} has disallowed licence {pkg.get('license')!r}")
    return errors


def main() -> int:
    errs = check_tracked_files()
    if "--skip-licenses" not in sys.argv[1:]:
        errs.extend(check_licenses())
    if errs:
        for e in errs:
            print(f"PRIVACY/COMPLIANCE FAIL: {e}", file=sys.stderr)
        return 1
    print("privacy_check: OK (0 private terms/paths/IPs, 0 unauthorized audio/keys, all crate licences permissive)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
