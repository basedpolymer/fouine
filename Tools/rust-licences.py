#!/usr/bin/env python3
"""Écrit Packaging/linux/THIRD_PARTY_LICENSES.md : les notices de tout ce que livre
Packaging/linux/install.sh. Les caisses liées aux programmes (lus dans install.sh) et leurs
notices viennent de leurs sources ; le code natif (ce que lient les caisses `-sys`, les
bibliothèques posées à côté des programmes) de `NATIVE` et de Packaging/linux/licenses. MIT,
BSD et Apache-2.0 exigent que la notice accompagne chaque copie ; `fouine licenses --full`
l'imprime.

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
INSTALL = ROOT / "Packaging/linux/install.sh"
PKGBUILD = ROOT / "Packaging/linux/PKGBUILD"
TEXTS = ROOT / "Packaging/linux/licenses"
NAMES = re.compile(r"^(licen[cs]e|copying|notice|unlicense|copyright)([-._].*)?$", re.I)
# Plus bas dans une caisse : le code C qu'elle compile, les polices qu'elle embarque.
INNER = re.compile(r"^((licen[cs]e|copying|notice|unlicense|copyright|ofl|font_notice|third_party_notices)([-._].*)?"
                   r"|.+[-_](licen[cs]e|copying)(\.[a-z]+)?)$", re.I)
SKIP = {"tests", "test", "testdata", "examples", "benches", "fuzz", "docs", "doc", "target", ".git"}
CODE = {".rs", ".c", ".h", ".cc", ".cpp", ".py", ".toml", ".json", ".js", ".sh"}

# Le code natif : la clé `links` d'une caisse, ou un fichier que pose install.sh à côté des
# programmes. Chacun dit d'où viennent ses textes : « crate » (les fichiers de la caisse, plus
# bas), un fichier ou un dossier de Packaging/linux/licenses, ou rien. `version` : ce qui doit
# rester vrai pour que ces textes soient les bons (caisse et version, ou ligne du PKGBUILD).
NATIVE = {
    "cld2": ("CLD2, compiled into fouine by cld2-sys", "Apache-2.0", "crate", None),
    "libpdfium.so": ("PDFium 8206 (bblanchon/pdfium-binaries), loaded by fouine", "BSD-3-Clause, Apache-2.0 and the licences of its parts",
                     "pdfium", "PKGBUILD _pdfium=8206"),
    "libwebgpu_dawn.so": ("Dawn, the WebGPU of ONNX Runtime, loaded by fouine-ocr", "BSD-3-Clause", "dawn.txt", "ort-sys 2.0.0-rc.15"),
    "onig": ("Oniguruma, compiled in by onig_sys", "BSD-2-Clause", "crate", None),
    "onnxruntime": ("ONNX Runtime 1.31.0, linked into fouine-ocr by ort-sys", "MIT, and the licences of its parts",
                    "onnxruntime.txt", "ort-sys 2.0.0-rc.15"),
    "openssl": ("OpenSSL of the system, if native-tls is built in; not shipped", "Apache-2.0", None, None),
    "rayon-core": ("no native code (the key only keeps one copy of the crate)", "", None, None),
    "sqlite3": ("SQLite, compiled in by libsqlite3-sys", "public domain", None, None),
    "transcribe": ("transcribe.cpp and ggml, compiled into fouine-speech by transcribe-cpp-sys", "MIT", "crate", None),
    "transcribe_cpp": ("no native code of its own (transcribe-cpp-sys compiles it)", "", None, None),
    "wasm_bindgen": ("no native code (WebAssembly only)", "", None, None),
}


def metadata():
    text = subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked",
                           "--filter-platform", "x86_64-unknown-linux-gnu"],
                          cwd=ROOT, check=True, capture_output=True, text=True).stdout
    return json.loads(text)


def shipped_files():
    """Ce que install.sh pose dans bin/ et lib/fouine/ : programmes et bibliothèques."""
    return sorted(set(re.findall(r"\$root/(?:bin|lib/fouine)/([\w.+-]+)", INSTALL.read_text())))


def programs(meta, files):
    """Les paquets du dépôt dont un programme est livré, et les fichiers qui n'en sont pas."""
    members = [p for p in meta["packages"] if p["id"] in meta["workspace_members"]]
    bins = {t["name"]: p for p in members for t in p["targets"] if "bin" in t["kind"]}
    return {f: bins[f] for f in files if f in bins}, [f for f in files if f not in bins]


def linked(meta, roots):
    """Les paquets atteints par des dépendances normales, hors du dépôt : ni outils de
    compilation, ni essais. Une caisse prise d'un chemin (rune) en est."""
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    by_id = {p["id"]: p for p in meta["packages"]}
    todo, seen = [p["id"] for p in roots], set()
    while todo:
        pid = todo.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    ours = set(meta["workspace_members"])
    return sorted((by_id[i] for i in seen if i not in ours), key=lambda p: (p["name"], p["version"]))


def read(f):
    return f.read_text(encoding="utf-8", errors="replace").strip()


def depot(folder):
    """Le dépôt d'une caisse prise d'un chemin ou de git : là sont sa licence et ses notices."""
    for d in [folder, *folder.parents]:
        if (d / ".git").exists() or (d / "Cargo.lock").exists():
            return d
    return None


def texts(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    found = [read(f) for f in sorted(folder.iterdir()) if f.is_file() and NAMES.match(f.name)]
    if package.get("license_file") and (folder / package["license_file"]).is_file():
        found.append(read(folder / package["license_file"]))
    if not found and (package["source"] is None or package["source"].startswith("git+")):
        top = depot(folder)
        if top and top != folder:
            found += [read(f) for f in sorted(top.iterdir()) if f.is_file() and (NAMES.match(f.name) or INNER.match(f.name))]
    for f in sorted(folder.rglob("*")):
        rel = f.relative_to(folder)
        if (f.is_file() and INNER.match(f.name) and f.suffix.lower() not in CODE and not SKIP & set(rel.parts[:-1])
                and (len(rel.parts) > 1 or not NAMES.match(f.name))):
            found.append(read(f))
    return list(dict.fromkeys(t for t in found if t))


def native_texts(where):
    path = TEXTS / where
    files = sorted(f for f in path.rglob("*") if f.is_file()) if path.is_dir() else [path]
    return [(str(f.relative_to(TEXTS)), read(f)) for f in files]


def main():
    meta = metadata()
    progs, others = programs(meta, shipped_files())
    packages = linked(meta, progs.values())
    versions = {f"{p['name']} {p['version']}" for p in packages}
    keys = sorted({p["links"] for p in packages if p.get("links")} | set(others))
    unknown = [k for k in keys if k not in NATIVE]
    if unknown:
        sys.exit(f"native code without an entry in NATIVE: {unknown}")
    for k in keys:
        v = NATIVE[k][3]
        if v and not (v in versions or v.startswith("PKGBUILD ") and v[9:] in PKGBUILD.read_text()):
            sys.exit(f"{k}: its texts were taken for {v}, which is no longer built: update Packaging/linux/licenses and NATIVE")

    names = ", ".join(f"`{n}`" for n in progs)
    lines = ["# Third-party components of the Linux build", "",
             "Fouine is under the Fouine Source-Available Licence (`LICENSE`). The programs built from",
             f"this repository ({names}) link the crates below, which keep their own licences,",
             "and native code built outside Cargo. Their notices follow, each text once, with what it",
             "covers. Generated from `Cargo.lock` and `Packaging/linux/install.sh` by `Tools/rust-licences.py`.", "",
             "| Crate | Version | Licence |", "|---|---|---|"]
    groups, bare = {}, []
    for p in packages:
        lines.append(f"| {p['name']} | {p['version']} | {p.get('license') or 'see its files'} |")
        found = texts(p)
        if not found:
            bare.append(p)
        for t in found:
            key = hashlib.sha256(re.sub(r"\s+", " ", t).encode()).hexdigest()
            groups.setdefault(key, (t, []))[1].append(f"{p['name']} {p['version']}")
    lines += ["", "## Native code", "",
              "| Native code | Component | Licence | Texts |", "|---|---|---|---|"]
    for k in keys:
        what, licence, where, _ = NATIVE[k]
        shown = {"crate": "with its crate, below", None: "none to ship"}.get(where, f"`licenses/{where}`, below")
        lines.append(f"| {k} | {what} | {licence or '—'} | {shown} |")
    lines += ["", "## Licence texts", ""]
    for text, crates in sorted(groups.values(), key=lambda g: g[1][0]):
        lines += [f"### {', '.join(crates)}", "", "```", text.replace("```", "'''"), "```", ""]
    for k in keys:
        where = NATIVE[k][2]
        if where in ("crate", None):
            continue
        for name, text in native_texts(where):
            lines += [f"### {k}: licenses/{name}", "", "```", text.replace("```", "'''"), "```", ""]
    if bare:
        lines += ["## Crates whose package carries no licence file", "",
                  "Their licence is the one declared above, in its standard text.", ""]
        lines += [f"- {p['name']} {p['version']} ({p.get('license')})" for p in bare]
        lines.append("")
    OUT.write_text("\n".join(lines))
    print(f"{OUT.relative_to(ROOT)}: {len(progs)} programs, {len(packages)} crates, {len(groups)} texts, "
          f"{len(keys)} native, {len(bare)} crates without a file", file=sys.stderr)


if __name__ == "__main__":
    main()
