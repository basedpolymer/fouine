#!/usr/bin/env python3
"""Compare des classements en aveugle : lots de pages à noter sans savoir d'où elles viennent, puis les chiffres.

  aveugle.py lots  <index.db> <dossier> avant.jsonl apres.jsonl   écrit lot1.txt… (seulement ce qui n'a pas de note)
  aveugle.py notes <dossier> avant.jsonl apres.jsonl              nDCG@10, P@10 et l'écart question par question

Les .jsonl viennent de `examples/banc.rs`. Une note par ligne dans <dossier>/notes*.tsv : « identifiant<TAB>0 à 3 »,
sous une ligne « # question ». Deux pages presque identiques se notent une fois ; la seconde vaut 0 dans un classement."""
import collections, glob, json, math, os, random, re, sqlite3, statistics as st, sys, unicodedata

PAGE, LOTS, LONG = 100_000, 6, 1700
fold = lambda s: "".join(c for c in unicodedata.normalize("NFD", s.lower()) if not unicodedata.combining(c))
def ranking(path): return {(j := json.loads(l))["q"]: j for l in open(path)}
def top(r): return [d * PAGE + p for d, p, _ in r["hits"][:10]]
def shingles(body):
    t = re.findall(r"\w+", fold(body)); return {tuple(t[i:i + 4]) for i in range(max(1, len(t) - 3))}
def same(a, b): return len(a & b) > .85 * min(len(a), len(b)) and min(len(a), len(b)) > .6 * max(len(a), len(b))

def notes(folder):
    out = {}
    for f in glob.glob(f"{folder}/notes*.tsv"):
        q = None
        for l in open(f):
            if l.startswith("#"): q = l[1:].strip()
            elif m := re.match(r"\[?(\d+)\]?\s+([0-3])\b", l): out[q, int(m[1])] = int(m[2])
    return out

def extract(body, q):
    """Le début de la page, et le passage le plus dense en mots de la question."""
    b = re.sub(r"\s*\n\s*", "\n", re.sub(r"[ \t]+", " ", body))
    if len(b) <= LONG: return b
    at = [m.start() for w in re.findall(r"\w{4,}", fold(q)) for m in re.finditer(re.escape(w), fold(b))]
    size = LONG - 500; best = max(range(0, len(b) - size, 200), key=lambda s: sum(s <= x < s + size for x in at))
    return b[:LONG] + " […]" if best < 600 else f"{b[:480]} […] {b[best:best + size]} […]"

def lots(db, folder, files):
    c = sqlite3.connect(f"file:{db}?mode=ro", uri=True); os.makedirs(folder, exist_ok=True)
    known, runs, copies = notes(folder), [ranking(f) for f in files], {}
    parts, sizes = [""] * LOTS, collections.Counter()
    for q in runs[0]:
        pages = sorted({p for r in runs for p in top(r[q])}, key=lambda p: ((q, p) not in known, p))
        body = {p: c.execute("SELECT body FROM page_fts WHERE rowid = ?", (p,)).fetchone()[0] for p in pages}
        sig, kept, of = {p: shingles(body[p]) for p in pages}, [], {}
        for p in pages:
            of[p] = next((k for k in kept if same(sig[p], sig[k])), p)
            if of[p] == p: kept.append(p)
        copies[q] = {str(p): k for p, k in of.items() if p != k}
        new = [p for p in kept if (q, p) not in known]; random.Random(q).shuffle(new)
        name = lambda p: c.execute("SELECT rel_path FROM docs WHERE id = ?", (p // PAGE,)).fetchone()[0].rsplit("/", 1)[-1]
        if new:
            i = min(range(LOTS), key=lambda i: len(parts[i])); sizes[i] += len(new)
            parts[i] += f"\n=== REQUÊTE : {q}\n" + "".join(f"\n--- [{p}] {name(p)}\n{extract(body[p], q)}\n" for p in new)
    json.dump(copies, open(f"{folder}/copies.json", "w"))
    for i, t in enumerate(parts): open(f"{folder}/lot{i + 1}.txt", "w").write(t)
    print(sum(sizes.values()), "pages à noter,", dict(sizes))

def figures(folder, files):
    known, copies, scores = notes(folder), json.load(open(f"{folder}/copies.json")), []
    gain = lambda g: sum((2 ** x - 1) / math.log2(i + 2) for i, x in enumerate(g))
    for f in files:
        v, cats, unread = {}, collections.defaultdict(list), 0
        for q, r in ranking(f).items():
            ideal = gain(sorted((n for (k, _), n in known.items() if k == q), reverse=True)[:10])
            if not ideal: continue
            seen, g = set(), []
            for p in top(r):
                p = copies[q].get(str(p), p); unread += (q, p) not in known
                g.append(0 if p in seen else known.get((q, p), 0)); seen.add(p)
            v[q] = (gain(g) / ideal, sum(x >= 2 for x in g) / 10); cats[r["cat"]].append(v[q][0])
        scores.append(v)
        print(f"{os.path.basename(f):24} {len(v)} questions  nDCG@10 {st.mean(x[0] for x in v.values()):.3f}  P@10 {st.mean(x[1] for x in v.values()):.3f}"
              f"  sans note {unread} | " + " ".join(f"{k} {st.mean(x):.2f}" for k, x in cats.items()))
    if len(scores) == 2:
        d = sorted((scores[1][q][0] - scores[0][q][0], q) for q in scores[0])
        print(f"mieux {sum(x > .02 for x, _ in d)}, pareil {sum(abs(x) <= .02 for x, _ in d)}, moins bien {sum(x < -.02 for x, _ in d)}")
        for x, q in d[:10]: print(f"  {x:+.2f} {q}")

if __name__ == "__main__":
    match sys.argv[1:]:
        case ["lots", db, folder, *files] if files: lots(db, folder, files)
        case ["notes", folder, *files] if files: figures(folder, files)
        case _: sys.exit(__doc__)
