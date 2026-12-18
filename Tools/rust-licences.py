#!/usr/bin/env python3
"""Écrit Packaging/linux/THIRD_PARTY_LICENSES.md : les notices des caisses liées aux programmes
livrés (fouine, fouined, fouine-ocr, fouine-speech), lues dans leurs sources. MIT et Apache-2.0
exigent que la notice accompagne chaque copie ; `fouine licenses --full` l'imprime.

À relancer après chaque changement de Cargo.lock : python3 Tools/rust-licences.py
"""
import hashlib
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "Packaging/linux/THIRD_PARTY_LICENSES.md"
SHIPPED = ["fouine-cli", "fouine-daemon", "fouine-ocr", "fouine-speech"]
NAMES = re.compile(r"^(licen[cs]e|copying|notice|unlicense|copyright)([-._].*)?$", re.I)


def metadata():
    text = subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked",
                           "--filter-platform", "x86_64-unknown-linux-gnu"],
                          cwd=ROOT, check=True, capture_output=True, text=True).stdout
    return json.loads(text)


def shipped_packages(meta):
    """Les paquets atteints par des dépendances normales : ni les outils de compilation, ni les essais."""
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    by_id = {p["id"]: p for p in meta["packages"]}
    todo = [p["id"] for p in meta["packages"] if p["name"] in SHIPPED and p["source"] is None]
    seen = set()
    while todo:
        pid = todo.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    return sorted((by_id[i] for i in seen if by_id[i]["source"] is not None), key=lambda p: (p["name"], p["version"]))


def texts(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    found = []
    for f in sorted(folder.iterdir()):
        if f.is_file() and NAMES.match(f.name):
            found.append(f.read_text(encoding="utf-8", errors="replace").strip())
    if package.get("license_file"):
        f = folder / package["license_file"]
        if f.is_file():
            found.append(f.read_text(encoding="utf-8", errors="replace").strip())
    return list(dict.fromkeys(found))


def main():
    packages = shipped_packages(metadata())
    groups = {}
    lines = ["# Third-party components of the Linux build", "",
             "Fouine is under the Fouine Source-Available Licence (`LICENSE`). The programs built from",
             "this repository (`fouine`, `fouined`, `fouine-ocr`, `fouine-speech`) link the crates below,",
             "which keep their own licences. Their notices follow, each text once, with the crates it",
             "covers. Generated from `Cargo.lock` by `Tools/rust-licences.py`.", "",
             "| Crate | Version | Licence |", "|---|---|---|"]
    bare = []
    for p in packages:
        lines.append(f"| {p['name']} | {p['version']} | {p.get('license') or 'see its files'} |")
        found = texts(p)
        if not found:
            bare.append(p)
        for t in found:
            key = hashlib.sha256(re.sub(r"\s+", " ", t).encode()).hexdigest()
            groups.setdefault(key, (t, []))[1].append(f"{p['name']} {p['version']}")
    lines += ["", "## Licence texts", ""]
    for text, crates in sorted(groups.values(), key=lambda g: g[1][0]):
        lines += [f"### {', '.join(crates)}", "", "```", text.replace("```", "'''"), "```", ""]
    if bare:
        lines += ["## Crates whose package carries no licence file", "",
                  "Their licence is the one declared above, in its standard text.", ""]
        lines += [f"- {p['name']} {p['version']} ({p.get('license')})" for p in bare]
        lines.append("")
    OUT.write_text("\n".join(lines))
    print(f"{OUT.relative_to(ROOT)}: {len(packages)} crates, {len(groups)} texts, {len(bare)} without a file", file=sys.stderr)


if __name__ == "__main__":
    main()
