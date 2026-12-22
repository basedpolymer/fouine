#!/usr/bin/env -S uv run --with resvg-py --script
"""L'icône du Mac et celles de la barre des menus, depuis la fouine en loupe de Packaging/linux/icons/fouine.svg.

    uv run --with resvg-py Packaging/macos/icones.py

Écrit Packaging/macos/Fouine.icns (par iconutil) et crates/fouine-app/icones/barre-*.png. Leurs sorties sont
dans le dépôt : à relancer seulement si le dessin change."""
import pathlib, re, subprocess, tempfile
import resvg_py

ICI = pathlib.Path(__file__).resolve().parent
DEPOT = ICI.parents[1]
SVG = (DEPOT / "Packaging/linux/icons/fouine.svg").read_text()

def tire(svg, cote): return bytes(resvg_py.svg_to_bytes(svg_string=svg, width=cote, height=cote))

# La grille d'Apple laisse un dixième de marge autour du corps de l'icône.
large = SVG.replace('viewBox="0 0 512 512"', 'viewBox="-44 -44 600 600"')
with tempfile.TemporaryDirectory() as d:
    jeu = pathlib.Path(d) / "Fouine.iconset"
    jeu.mkdir()
    for n in (16, 32, 128, 256, 512):
        (jeu / f"icon_{n}x{n}.png").write_bytes(tire(large, n))
        (jeu / f"icon_{n}x{n}@2x.png").write_bytes(tire(large, 2 * n))
    subprocess.run(["iconutil", "-c", "icns", jeu, "-o", ICI / "Fouine.icns"], check=True)

# Une image modèle : macOS n'en garde que l'opacité. Les blancs du dessin deviennent des trous, et le verre
# de la loupe porte l'état : vide, trois points (elle travaille), un point d'exclamation.
corps = """<mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="512" height="512"><rect width="512" height="512" fill="#fff"/>
<g transform="translate(254,118) rotate(14)"><path d="M-50,-24 C-30,-46 20,-46 50,-24 C74,-8 98,6 104,16 C110,30 98,36 84,36 C40,44 -20,40 -50,20Z" fill="none" stroke="#000" stroke-width="22"/></g></mask>
<g mask="url(#m)"><path d="M290,298 C330,316 352,340 372,376 C390,410 436,404 432,366 C426,316 372,272 316,262Z"/><circle cx="202" cy="216" r="112" fill="none" stroke="#000" stroke-width="44"/></g>
<path fill-rule="evenodd" transform="translate(254,118) rotate(14)" d="M-50,-24 C-30,-46 20,-46 50,-24 C74,-8 98,6 104,16 C110,30 98,36 84,36 C40,44 -20,40 -50,20Z M52,-6 A13,13 0 1 0 26,-6 A13,13 0 1 0 52,-6Z"/>
<ellipse transform="translate(254,118) rotate(14)" cx="-14" cy="-40" rx="20" ry="23"/>"""
etats = {
    "calme": "",
    "travail": "".join(f'<circle cx="{x}" cy="222" r="15"/>' for x in (156, 202, 248)),
    "attention": '<rect x="188" y="156" width="28" height="78" rx="14"/><circle cx="202" cy="264" r="17"/>',
}
for nom, signe in etats.items():
    svg = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="52 34 396 396">{corps}{signe}</svg>'
    for cote, suffixe in ((18, ""), (36, "@2x")):
        (DEPOT / f"crates/fouine-app/icones/barre-{nom}{suffixe}.png").write_bytes(tire(svg, cote))
