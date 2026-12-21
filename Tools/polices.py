#!/usr/bin/env python3
"""Fait les polices de l'application (`crates/fouine-app/polices/*.otf`) depuis New Computer Modern, au CTAN.

    curl -LO https://mirrors.ctan.org/fonts/newcomputermodern.zip && unzip newcomputermodern.zip
    uv run --with fonttools python3 Tools/polices.py newcomputermodern/otf crates/fouine-app/polices

Douze fichiers OTF du CTAN, réduits aux écritures que l'application compose (latin, grec, cyrillique, accents
combinants, symboles) et renommés, comme le demande la licence GUST pour une œuvre dérivée. Trois retouches :
 - NewCMSans10-Bold 8.1.1 n'a pas de « " » : deux traits droits, comme dans la graisse Book ;
 - les symboles que les polices de texte n'ont pas viennent de NewCMMath, dans une police de secours à part ;
 - les indices et exposants (H₂O, 10⁻⁶), que rien n'offre, sont les chiffres du corps 8 réduits.
"""
import sys
from pathlib import Path

from fontTools import subset
from fontTools.misc.transform import Transform
from fontTools.pens.t2CharStringPen import T2CharStringPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

VERSION = "8.1.1"
TEXTE = [
    ("NewCMSans10-Book", "Sans", "Regular"), ("NewCMSans10-Bold", "Sans", "Bold"), ("NewCMSans10-BookOblique", "Sans", "Italic"),
    ("NewCM10-Book", "Roman", "Regular"), ("NewCM10-BookItalic", "Roman", "Italic"), ("NewCM10-Bold", "Roman", "Bold"),
    ("NewCM10-BoldItalic", "Roman", "Bold Italic"),
    ("NewCMMono10-Book", "Mono", "Regular"), ("NewCMMono10-BookItalic", "Mono", "Italic"), ("NewCMMono10-Bold", "Mono", "Bold"),
]
SYMBOLES = [("NewCMMath-Book", "NewCM08-Book", "Regular"), ("NewCMMath-Bold", "NewCM10-Bold", "Bold")]


def suite(*bornes):
    return {c for a, b in bornes for c in range(a, b + 1)}


# Hébreu, arménien, géorgien, cherokee et zones privées restent au CTAN.
LETTRES = suite((0x20, 0x52F), (0x1E00, 0x1FFF), (0x2000, 0x214F), (0x2150, 0x218F), (0x2190, 0x23FF), (0x25A0, 0x27BF), (0xFB00, 0xFB06))
# Les lettres mathématiques d'un PDF (𝑥, ℝ, 𝛼) sont des caractères à elles.
MATHS = suite((0x3C, 0x3E), (0x2002, 0x200A), (0x202F, 0x202F), (0x2016, 0x2016), (0x2030, 0x2037), (0x2100, 0x214F), (0x2190, 0x23FF), (0x25A0, 0x27BF), (0x27E0, 0x27FF),
              (0x2A00, 0x2AFF), (0x1D400, 0x1D7FF))
EXPOSANTS = dict(zip("⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ⁿ", "0123456789+−=()n"))
INDICES = dict(zip("₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₓ", "0123456789+−=()x"))


def ajoute(f, code, nom, dessine, chasse):
    """Un glyphe neuf dans une police CFF ; `dessine` reçoit le crayon."""
    cff = f["CFF "].cff
    haut = cff.topDictIndex[0]
    crayon = T2CharStringPen(chasse, None)
    dessine(crayon)
    trait = crayon.getCharString(private=haut.Private, globalSubrs=cff.GlobalSubrs)
    # `CharStrings` range par numéro ; la liste des noms suit.
    haut.CharStrings.charStringsIndex.append(trait)
    haut.CharStrings.charStrings[nom] = len(haut.CharStrings.charStringsIndex) - 1
    haut.charset.append(nom)
    f.setGlyphOrder(haut.charset)
    f["hmtx"][nom] = (round(chasse), 0)
    f["maxp"].numGlyphs = len(haut.charset)
    pose(f, code, nom)


def pose(f, code, nom):
    for t in f["cmap"].tables:
        if t.isUnicode() and (code < 0x10000 or t.format == 12): t.cmap[code] = nom


def reduit(f, codes, traits=()):
    o = subset.Options()
    o.layout_features, o.hinting, o.notdef_outline, o.name_IDs, o.name_languages = list(traits), True, True, ["*"], ["*"]
    o.drop_tables += ["FFTM", "PfEd", "MATH", "DSIG"] + ([] if traits else ["GSUB", "GPOS", "GDEF"])
    s = subset.Subsetter(o)
    s.populate(unicodes=codes)
    s.subset(f)


def nomme(f, source, famille, style):
    nom, ps = f"Fouine Modern {famille}", f"FouineModern{famille}-{style.replace(' ', '')}"
    droits = next((str(n) for n in f["name"].names if n.nameID == 0), "")
    f["name"].names = []
    for i, x in {0: droits, 1: nom, 2: style, 3: f"{VERSION};{ps}", 4: f"{nom} {style}", 5: f"Version {VERSION}", 6: ps,
                 10: f"Subset of {source} (New Computer Modern {VERSION}, CTAN fonts/newcomputermodern), modified and renamed for Fouine.",
                 13: "GUST Font License (LPPL 1.3c or later)", 14: "https://www.gust.org.pl/fonts/licenses/GUST-FONT-LICENSE.txt"}.items():
        f["name"].setName(x, i, 3, 1, 0x409)
    gras, penche = "Bold" in style, "Italic" in style
    f["OS/2"].usWeightClass = 700 if gras else 400
    f["OS/2"].fsSelection = (0x20 if gras else 0) | (0x01 if penche else 0) or 0x40
    f["head"].macStyle = (1 if gras else 0) | (2 if penche else 0)
    cff = f["CFF "].cff
    cff.fontNames, haut = [ps], cff.topDictIndex[0]
    haut.FamilyName, haut.FullName, haut.Weight = nom, f"{nom} {style}", "Bold" if gras else "Regular"


def ecrit(f, source, famille, style, sortie):
    nomme(f, source, famille, style)
    chemin = sortie / f"fouine-modern-{famille.lower()}-{style.lower().replace(' ', '')}.otf"
    f["head"].created = f["head"].modified = 0
    f.recalcTimestamp = False
    f.save(chemin)
    print(f"{chemin.name:42} {len(f.getBestCmap()):5} caractères {chemin.stat().st_size // 1024:5} Ko")


def verifie(sortie):
    """Ce que l'application et les documents écrivent couramment a son glyphe, dans la police ou celle de secours."""
    voulus = "\"'<>«»’“”…–—\u00a0\u202f\u0301\u0327éèçœŒß αωΩ Жд ≈≤≥≠±×÷∂∑∫√∞∈∀∃∇→←↔⇌⇒↑↓⟶°′µΩÅ½⁰⁴⁻⁺ⁿ₀₂₉₊ₓℝℏ✓▶●■□★𝑥"
    for style in ("regular", "italic", "bold"):
        secours = TTFont(sortie / f"fouine-modern-symbols-{'bold' if style == 'bold' else 'regular'}.otf").getBestCmap()
        for famille in ("sans", "roman", "mono"):
            c = TTFont(sortie / f"fouine-modern-{famille}-{style}.otf").getBestCmap()
            manque = [x for x in voulus if ord(x) not in c and ord(x) not in secours and (x != "𝑥" or style != "bold")]
            assert not manque, (famille, style, manque)


def texte(entree, sortie):
    for source, famille, style in TEXTE:
        f = TTFont(entree / f"{source}.otf")
        if 0x22 not in f.getBestCmap():
            def droits(p):
                for x in (85, 300):
                    p.moveTo((x, 430)); p.lineTo((x + 110, 430)); p.lineTo((x + 110, 716)); p.lineTo((x, 716)); p.closePath()
            ajoute(f, 0x22, "quotedbl.fouine", droits, 495)
        # Tous les indices viennent de la police de secours : « H₁₀ » d'un seul dessin.
        reduit(f, (LETTRES - {0x2080}) & set(f.getBestCmap()), ["kern", "liga", "mark", "mkmk", "locl"])
        ecrit(f, source, famille, style, sortie)


def symboles(entree, sortie):
    for source, chiffres, style in SYMBOLES:
        f, c = TTFont(entree / f"{source}.otf"), TTFont(entree / f"{chiffres}.otf")
        reduit(f, (MATHS if style == "Regular" else {x for x in MATHS if x < 0x1D400}) & set(f.getBestCmap()))
        g, cc = c.getGlyphSet(), c.getBestCmap()
        for table, bas in [(EXPOSANTS, 340), (INDICES, -150)]:
            for signe, base in table.items():
                nom, e = cc[ord(base)], 0.66
                ajoute(f, ord(signe), f"u{ord(signe):04X}", lambda p, n=nom: g[n].draw(TransformPen(p, Transform(e, 0, 0, e, 0, bas))), c["hmtx"][nom][0] * e)
        # Les hauteurs du romain : un symbole n'écarte pas les lignes.
        h = TTFont(entree / "NewCM10-Book.otf")
        for t, champs in [("hhea", ("ascent", "descent", "lineGap")), ("OS/2", ("sTypoAscender", "sTypoDescender", "sTypoLineGap", "usWinAscent", "usWinDescent"))]:
            for k in champs: setattr(f[t], k, getattr(h[t], k))
        ecrit(f, f"{source} and {chiffres}", "Symbols", style, sortie)


if __name__ == "__main__":
    entree, sortie = Path(sys.argv[1]), Path(sys.argv[2])
    texte(entree, sortie)
    symboles(entree, sortie)
    verifie(sortie)
