"""Writes SBOM.md, the list of every third-party crate in Cargo.lock with its licence.

Run `python3 tools/sbom.py` after every change of Cargo.lock. `python3 tools/sbom.py --check` only
says whether SBOM.md is up to date. Needs cargo, which downloads the crates that it does not have yet.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SBOM = ROOT / "SBOM.md"
HEAD = """# Software Bill of Materials (SBOM)

This lists every third-party crate in `Cargo.lock`, with the licence that the crate itself states.
Many of them are only used on other systems, for building or for tests, and are not part of the
plugin.

Not listed: libraries of the system that the plugin is linked with, such as `libmysofa`, and the
crates of `xtask`, a build tool that is not part of the workspace.

Written by `tools/sbom.py`. Do not edit it by hand.

| Crate | Version | License(s) |
| :--- | :--- | :--- |
"""


def licence(package):
    stated = package["license"]
    if not stated:
        file = package["license_file"]
        return f"see `{Path(file).name}` in the crate" if file else "not stated"
    if re.search(r"[()]| AND ", stated):
        return stated
    return " OR ".join(sorted(set(re.split(r"\s*/\s*| OR ", stated.strip())), key=str.lower))


def version(package):
    commit = re.search(r"#(\w{7})\w*$", package["source"])
    return package["version"] + (f" (git {commit[1]})" if commit else "")


def main():
    command = ["cargo", "metadata", "--format-version", "1", "--locked", "--all-features"]
    metadata = json.loads(subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout)
    # What has no source is part of this repo.
    crates = {(p["name"], version(p)): licence(p) for p in metadata["packages"] if p["source"]}
    locked = (ROOT / "Cargo.lock").read_text(encoding="utf-8").count("\nsource = ")
    assert len(crates) == locked, f"cargo names {len(crates)} crates, Cargo.lock {locked}"
    rows = [f"| {name} | {number} | {text} |\n" for (name, number), text in sorted(crates.items())]
    text = HEAD + "".join(rows)
    if "--check" not in sys.argv[1:]:
        SBOM.write_text(text, encoding="utf-8")
    elif SBOM.read_text(encoding="utf-8") != text:
        sys.exit("SBOM.md does not match Cargo.lock. Run: python3 tools/sbom.py")
    print(f"SBOM.md lists all {len(crates)} crates")


if __name__ == "__main__":
    main()
