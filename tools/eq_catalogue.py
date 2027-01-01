"""Writes the list of headphones that comes with the app, from the AutoEq repository.

Run `python3 tools/eq_catalogue.py <folder>`. The folder keeps the downloads (about 5 MB), so a
second run needs no network. To move to a newer state of AutoEq, change COMMIT and use a new folder.

For every group of headphones the list says who measured them, on what rig, in what form, and
whether AutoEq has the measurement or only the finished correction.
"""

import collections
import csv
import json
import re
import sys
import urllib.parse
import urllib.request
import zlib
from pathlib import Path

COMMIT = "7ae0f56d53074872b028649617a22bbb4232feb7"
OUT = Path(__file__).resolve().parents[1] / "crates/headstage-eq-store/data/catalogue.z"
RAW = f"https://raw.githubusercontent.com/jaakkopasanen/AutoEq/{COMMIT}/"
TREES = "https://api.github.com/repos/jaakkopasanen/AutoEq/git/trees/"

FORMS = ["over-ear", "in-ear", "earbud"]
# How good AutoEq says each source is, best first (dbtools/update_result_indexes.py). The rest
# come after these.
BEST = [
    ("oratory1990", ""),
    ("crinacle", "GRAS 43AG-7"),
    ("HypetheSonics", "GRAS RA0045"),
    ("crinacle", "711"),
    ("Kuulokenurkka", ""),
    ("Super Review", ""),
    ("Rtings", "Bruel & Kjaer 5128"),
    ("HypetheSonics", "Bruel & Kjaer 5128"),
    ("HypetheSonics", ""),
]
LAST = [("Rtings", "HMS II.3"), ("Innerfidelity", ""), ("Headphone.com Legacy", ""), ("crinacle", "EARS + 711")]


def rig_key(text):
    """The rig as crates/headstage-eq-store/src/names.rs spells it."""
    text = text.replace(" ", "").upper()
    if "EARS+711" in text:
        return "ears-711"
    if "43AG-7" in text:
        return "gras-43ag-7"
    if "RA0045" in text:
        return "gras-ra0045"
    if "43AC" in text or "711" in text:  # The GRAS 43AC holds a coupler of the 711 kind.
        return "iec-711"
    if "45BC" in text or "43AG" in text:
        return "gras-45"
    if "5128" in text:
        return "bk-5128"
    if "4620" in text:
        return "bk-4620"
    if "HMS" in text:
        return "hms-ii3"
    return "unknown"


def download(url, file):
    if not file.exists():
        request = urllib.request.Request(url, headers={"User-Agent": "open-headstage"})
        with urllib.request.urlopen(request, timeout=60) as answer:
            data = answer.read()
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(data)
    return file.read_text(encoding="utf-8")


def tree(sha, folder, everything=False):
    found = json.loads(download(TREES + sha + "?recursive=1" * everything, folder / "trees" / f"{sha}.json"))
    assert not found["truncated"], sha
    return found["tree"]


def main():
    folder = Path(sys.argv[1])
    index = download(RAW + "results/INDEX.md", folder / "INDEX.md")
    paths = [urllib.parse.unquote(p) for p in re.findall(r"^- \[.*\]\(\./(.*)\) by ", index, re.M)]
    assert len(paths) == index.count("\n- ["), "a line of the index was not understood"

    results = next(x["sha"] for x in tree(COMMIT, folder) if x["path"] == "results")
    files = set()
    for part in tree(results, folder):
        if part["type"] == "tree":
            files |= {f"{part['path']}/{x['path']}" for x in tree(part["sha"], folder, True)}

    # The rig of each headphone, where the folder of the result does not name it.
    rigs = collections.defaultdict(collections.Counter)
    for person in sorted({p.split("/")[0] for p in paths}):
        if person in ("Innerfidelity", "Headphone.com Legacy"):
            continue  # AutoEq's crawlers for these two set the rig to HMS II.3 for all.
        table = download(
            RAW + urllib.parse.quote(f"measurements/{person}/name_index.tsv"),
            folder / "rigs" / f"{person}.tsv",
        )
        for row in csv.DictReader(table.splitlines(), delimiter="\t"):
            if row["rig"] and row["form"] != "ignore":
                key = rig_key(row["rig"])
                rigs[person, row["form"], row["name"]][key] += 1
                rigs[person, row["form"]][key] += 1

    groups = collections.defaultdict(list)
    dropped = 0
    for path in paths:
        person, place, name = path.split("/")
        form = next(f for f in FORMS if place.endswith(f))
        named = place[: -len(form)].strip()
        if f"{path}/{name} ParametricEQ.txt" not in files:
            dropped += 1
            continue
        if named:
            rig = rig_key(named)
        elif person in ("Innerfidelity", "Headphone.com Legacy"):
            rig = "hms-ii3"
        else:
            known = rigs.get((person, form, name)) or rigs.get((person, form))
            rig = known.most_common(1)[0][0] if known else "unknown"
        has = "measured" if f"{path}/{name}.csv" in files else "correction-only"
        groups[person, place, rig, form, has].append(name)

    def order(group):
        person, place, rig, form, _ = group
        source = (person, place[: -len(form)].strip())
        rank = BEST.index(source) if source in BEST else len(BEST) + (source in LAST)
        return (rank, FORMS.index(form), group)

    lines = ["headstage-eq-catalogue 1", COMMIT]
    for group in sorted(groups, key=order):
        lines.append("@" + "\t".join(group))
        lines += sorted(groups[group])
    text = "\n".join(lines) + "\n"
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_bytes(zlib.compress(text.encode(), 9))
    count = sum(map(len, groups.values()))
    print(f"{count} headphones in {len(groups)} groups, {OUT.stat().st_size} bytes; left out {dropped} without a correction")
    by_rig = collections.Counter()
    for (_, _, rig, form, has), names in groups.items():
        by_rig[rig, form, has] += len(names)
    for key, number in sorted(by_rig.items()):
        print(number, *key)


main()
