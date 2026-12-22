#!/usr/bin/env python3
"""Tire le lexique français-anglais de Fouine de la moisson de `moissonne.py`.

    python3 Tools/lexique/construit.py <dossier de travail> [--seuls]

Écrit `crates/fouine-core/lexique/fr-en.tsv`, une paire par ligne ; un « f » ou un « e » derrière : elle ne se lit
que depuis le français, ou que depuis l'anglais (un autre nom se tape, mais ne se cherche pas à la place du nom
ordinaire). Règle : mieux vaut un trou qu'un faux ami.
Une paire n'entre que si chacun de ses deux termes désigne d'abord cette notion-là ; un mot seul passe en plus
par `courants.txt`. `ajouts.txt` l'emporte sur tout. `--seuls` imprime les mots seuls sans parenté, à relire.
"""
import json, re, sys, unicodedata
from collections import defaultdict
from difflib import SequenceMatcher
from pathlib import Path

ICI = Path(__file__).resolve().parent
SORTIE = ICI.parents[1] / "crates/fouine-core/lexique/fr-en.tsv"
TERME = re.compile(r"[^\W\d_][\w'’ -]*[\w]")
ARTICLES = set("de d du des le la les l un une a au aux en et of the an and".split())
MOTS, LETTRES = 6, 60
# Sous ce nombre de Wikipédia, une notion n'apporte plus ses autres noms.
AUTRES_NOMS = 20


def replie(s):
    s = unicodedata.normalize("NFD", s.lower().replace("œ", "oe").replace("æ", "ae"))
    return "".join(c for c in s if not unicodedata.combining(c))


def mots(s):
    return re.findall(r"[^\W_]+", replie(s))


def cle(s):
    """À peu près celle de `stem.rs` : assez pour voir que deux noms sont le même."""
    m = mots(s)
    return " ".join(re.sub(r"(?<=\w\w\w)(s|x|es)$", "", w) for i, w in enumerate(m) if i + 1 == len(m) or w not in ARTICLES)


def valable(s):
    return bool(s and 3 <= len(s) <= LETTRES and TERME.fullmatch(s) and len(mots(s)) <= MOTS and s.isascii() | all(ord(c) < 0x250 or c == "’" for c in s)
                and not re.search(r"\d", s.rsplit(" ", 1)[0]) and not re.fullmatch(r"\S*\d\S*", s))


def sigle(s):
    return sum(c.isupper() for c in s) > 1 and " " not in s


def sections(nom):
    out, ou = {"fr": set(), "en": set()}, None
    for l in (ICI / nom).read_text().splitlines():
        l = l.split("#")[0].strip()
        if l.startswith("["):
            ou = out[l.strip("[]")]
        elif l:
            ou.update(cle(m) for m in l.split())
    return out


def ajouts():
    for l in (ICI / "ajouts.txt").read_text().splitlines():
        l = l.split("#")[0].strip()
        if l:
            fr, signe, en = re.split(" ([=><]) ", l)
            sens = {"=": "", ">": "f", "<": "e"}[signe]
            for e in en.split(" / "):
                yield fr.strip(), e.strip(), sens


def tete(s, anglais):
    """Le nom que le reste précise : le dernier mot avant « of » en anglais, le premier en français."""
    m = [m for m in mots(re.split(r" (?:of|in|for) ", s)[0] if anglais else s) if m not in ARTICLES]
    return m[-1 if anglais else 0] if m else ""


def meme_chose(autre, nom, anglais):
    """« leg muscle » n'est pas « human leg », ni « étant donné » une quantification : un autre nom ne vaut que si
    sa tête est dans le nom principal. De vrais synonymes tombent avec (les plus courants sont dans `ajouts.txt`)."""
    t = tete(autre, anglais)
    return any(t[:5] == m[:5] if len(t) > 4 else t == m for m in mots(nom)) or any(parente(t, m) >= 0.72 for m in mots(nom))


def candidates(n):
    """Les paires d'une notion et leur sens, la plus sûre d'abord."""
    fr, en = n["fr"], n["en"]
    # « The left » : la moisson l'écrit avec son article.
    if re.match(r"(the|la|le|les) ", f"{fr} ".lower()) or re.match(r"the ", (en or "").lower()):
        return
    # « technicien ou technicienne ».
    if " ou " in fr:
        return
    if not (valable(fr) and valable(en)) or (fr[0].isupper() and en[0].isupper()) or (en[0].isupper() and " " not in en):
        return
    yield fr, en, ""
    if n["n"] < AUTRES_NOMS:
        return
    autres = lambda v, nom: [a for a in v if valable(a) and " " in cle(a) and len(mots(a)) <= 4 and not a[0].isupper() and cle(a) != cle(nom)]
    for a in autres(n["aen"], en)[:3]:
        if meme_chose(a, en, True):
            yield fr, a, "e"
    for a in autres(n["afr"], fr)[:4]:
        if meme_chose(a, fr, False):
            yield a, en, "f"


def parente(fr, en):
    return SequenceMatcher(None, replie(fr), replie(en)).ratio()


def main():
    travail = Path(sys.argv[1])
    notions = [json.loads(l) for l in (travail / "notions.jsonl").open()]
    notions = sorted({n["id"]: n for n in notions if n["fr"] and n["en"]}.values(), key=lambda n: (-n["n"], n["id"]))
    courants, a_la_main = sections("courants.txt"), list(ajouts())
    # La notion que chaque nom désigne d'abord : celle dont c'est le nom principal, puis la plus connue.
    premiere = {"fr": {}, "en": {}}
    for principal in (True, False):
        for n in notions:
            for l in ("fr", "en"):
                for nom in [n[l]] if principal else n["a" + l]:
                    premiere[l].setdefault(cle(nom), n["id"])
    # Un mot seul qui nomme aussi une autre notion connue, sous un autre nom dans l'autre langue, est à double sens.
    porteurs = {"fr": defaultdict(dict), "en": defaultdict(dict)}
    for n in notions:
        for l, autre in (("fr", "en"), ("en", "fr")):
            porteurs[l][cle(n[l])].setdefault(cle(n[autre]), n["n"])
    ambigu = lambda l, k: sum(v * 5 >= max(porteurs[l][k].values()) for v in porteurs[l][k].values()) > 1
    # Ce mot, dans l'autre langue, y nomme une autre notion à peu près aussi connue.
    ailleurs = lambda l, k, n: k in porteurs[l] and premiere[l][k] != n["id"] and max(porteurs[l][k].values()) * 5 >= n["n"]
    pris = {"fr": {cle(f) for f, _, _ in a_la_main}, "en": {cle(e) for _, e, _ in a_la_main}}
    paires, seuls = {}, []
    for f, e, sens in a_la_main:
        paires.setdefault((cle(f), cle(e)), (f, e, sens))
    for n in notions:
        for f, e, sens in candidates(n):
            kf, ke = cle(f), cle(e)
            if kf == ke or kf in pris["fr"] or ke in pris["en"] or (kf, ke) in paires:
                continue
            if premiere["fr"][kf] != n["id"] or premiere["en"][ke] != n["id"]:
                continue
            simples = [(l, k) for l, k in (("fr", kf), ("en", ke)) if " " not in k]
            if any(k in courants[l] or ambigu(l, k) for l, k in simples) or sigle(f) or sigle(e):
                continue
            # « pain », « four » : un mot français qui est aussi un mot anglais d'un autre sens.
            if any(ailleurs(l, k, n) for l, k in (("en", kf), ("fr", ke)) if " " not in k):
                continue
            # « congestion », « network congestion » : le mot seul dit plus que cette notion-là.
            if len(simples) == 1 and any(parente(a, b) > 0.7 for a in kf.split() for b in ke.split()):
                continue
            if len(simples) == 2 and parente(f, e) < 0.6:
                seuls.append((n["n"], f, e))
            paires[kf, ke] = (f, e, sens)
    if "--seuls" in sys.argv:
        print("\n".join(f"{f}={e}" for _, f, e in seuls))
        return
    # Même clé française : l'ordre d'entrée, le plus sûr d'abord, est gardé.
    lignes = ["\t".join(filter(None, p)).replace("’", "'") + "\n" for _, p in sorted(paires.items(), key=lambda p: p[0][0])]
    SORTIE.write_text("".join(lignes))
    print(f"{len(lignes)} paires, {SORTIE.stat().st_size / 1e6:.2f} Mo, dont {sum(1 for k in paires if ' ' not in k[0] + k[1])} mots seuls")


if __name__ == "__main__":
    main()
