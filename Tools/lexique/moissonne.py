#!/usr/bin/env python3
"""Moissonne dans Wikidata (CC0) les notions de science qui ont un nom français et un nom anglais.

    python3 Tools/lexique/moissonne.py <dossier de travail>

Seuls des identifiants de Wikidata partent sur le réseau, jamais un mot de l'index. Le dossier de travail garde
ce qui est déjà lu : une moisson interrompue reprend. `construit.py` en tire ensuite le lexique versé.
"""
import csv, http.client, io, json, sys, time, urllib.parse, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

AGENT = "fouine-lexicon-builder/1.0 (offline French-English term list; generic client)"
SPARQL = "https://query.wikidata.org/sparql"
# Une notion que moins de Wikipédia que cela décrivent n'apporte que des raretés.
CONNUES = 4

# Ce qui fait d'une notion un terme de science : un vocabulaire savant la connaît.
VOCABULAIRES = {
    "P10376": "ScienceDirect Topics", "P4732": "IUPAC Gold Book", "P2812": "MathWorld",
    "P7554": "Encyclopedia of Mathematics", "P486": "MeSH (médecine, biologie, chimie)",
}
# Les notions d'OpenAlex (identifiants en C) : larges, donc seulement les plus connues.
OPENALEX = '?i wdt:P10283 ?v . FILTER(STRSTARTS(?v, "C")) ?i wikibase:sitelinks ?n . FILTER(?n >= 10)'
# Sous-classes directes : aliment, matériau, plastique, polymère, métal, alliage, outil, machine, procédé…
CLASSES = "Q2095 Q25403900 Q34956 Q81163 Q11474 Q37756 Q214609 Q12140 Q39546 Q11016 Q2996394 Q3249551 Q205663 Q17517379"
LOT, PAUSE = 300, 2


def interroge(requete):
    """Une question à Wikidata, en lignes. Un refus ou une coupure se retente, de plus en plus tard."""
    demande = urllib.request.Request(SPARQL, data=urllib.parse.urlencode({"query": requete}).encode(),
                                     headers={"User-Agent": AGENT, "Accept": "text/csv"})
    for essai in range(7):
        try:
            with urllib.request.urlopen(demande, timeout=95) as r:
                texte = r.read().decode()
            # Passé une minute, Wikidata coupe sa réponse et y écrit son erreur.
            if "TimeoutException" in texte:
                raise OSError("réponse coupée")
            return list(csv.reader(io.StringIO(texte)))[1:]
        except (OSError, http.client.HTTPException) as e:
            attente = 5 * 2 ** essai
            print(f"  {type(e).__name__} {e} : nouvel essai dans {attente} s", flush=True)
            time.sleep(attente)
    sys.exit("Wikidata ne répond pas")


def identifiants(travail):
    """Les notions, et combien de Wikipédia en parlent : les plus connues d'abord."""
    demandes = {p: f"?i wdt:{p} []" for p in VOCABULAIRES}
    demandes["openalex"] = OPENALEX
    demandes["classes"] = f"VALUES ?c {{ {' '.join('wd:' + c for c in CLASSES.split())} }} ?i wdt:P279 ?c"
    tous = {}
    for nom, motif in demandes.items():
        garde = travail / f"ids-{nom}.tsv"
        if not garde.exists():
            lignes = interroge(f"SELECT DISTINCT ?i ?n WHERE {{ {motif} . ?i wikibase:sitelinks ?n }}")
            garde.write_text("".join(f"{i.rsplit('/', 1)[-1]}\t{n}\n" for i, n in lignes))
            time.sleep(PAUSE)
        ids = [l.split("\t") for l in garde.read_text().splitlines()]
        print(f"{nom} : {len(ids)} notions", flush=True)
        for i, n in ids:
            if i.startswith("Q"):
                tous.setdefault(i, int(n))
    return sorted((i for i in tous if tous[i] >= CONNUES), key=lambda i: (-tous[i], int(i[1:]))), tous


def noms(ids, liens):
    lot = {i: {"id": i, "n": liens[i], "fr": None, "en": None, "afr": [], "aen": []} for i in ids}
    for i, genre, texte in interroge(f"""SELECT ?i ?k ?t WHERE {{ VALUES ?i {{ {' '.join('wd:' + i for i in lot)} }}
            {{ ?i rdfs:label ?t . BIND(LANG(?t) AS ?k) FILTER(?k IN ("fr", "en")) }} UNION
            {{ ?i skos:altLabel ?t . BIND(CONCAT("a", LANG(?t)) AS ?k) FILTER(?k IN ("afr", "aen")) }} }}"""):
        e = lot[i.rsplit("/", 1)[-1]]
        if genre in ("fr", "en"):
            e[genre] = texte
        else:
            e[genre].append(texte)
    time.sleep(PAUSE)
    return "".join(json.dumps(e, ensure_ascii=False) + "\n" for e in lot.values())


def notions(travail, ids, liens):
    garde = travail / "notions.jsonl"
    vus = {json.loads(l)["id"] for l in garde.open()} if garde.exists() else set()
    reste = [i for i in ids if i not in vus]
    print(f"{len(ids)} notions, {len(reste)} à lire", flush=True)
    lots = [reste[k:k + LOT] for k in range(0, len(reste), LOT)]
    with garde.open("a") as sortie, ThreadPoolExecutor(3) as fils:
        for k, lignes in enumerate(fils.map(lambda lot: noms(lot, liens), lots)):
            sortie.write(lignes)
            sortie.flush()
            if k % 10 == 0:
                print(f"  {k}/{len(lots)}", flush=True)


if __name__ == "__main__":
    travail = Path(sys.argv[1])
    travail.mkdir(parents=True, exist_ok=True)
    notions(travail, *identifiants(travail))
