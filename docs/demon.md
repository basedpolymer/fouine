# Le démon `fouined`

Il surveille les dossiers, tient à jour le contenu et les noms, et répond sur une prise. Tant qu'il
tourne, lui seul indexe. Arrêté, rien ne se perd : `fouine` lit l'index directement et sait toujours
indexer ; au démarrage suivant, le démon revoit tout ce qui a pu bouger.

```sh
fouine daemon install          # écrit l'unité systemd de l'utilisateur et la démarre
fouine daemon install --print  # la montre, sans rien écrire
fouine daemon status
fouine daemon uninstall
```

Une autre base se désigne par `FOUINE_DB`, pour le démon comme pour la commande : chaque base a sa
prise, une copie ne parle jamais au démon de l'index réel. Le journal est celui de systemd
(`journalctl --user -u fouined`) ; il ne porte aucun nom de document.

## Ce qu'il fait, et quand

- **Surveillance** (inotify, un dossier à la fois) des racines, du dossier personnel et des disques
  branchés, sans les dossiers cachés, caches et dépendances. Elle se pose AVANT le premier parcours ;
  si le noyau perd des événements, tout est reparcouru. Si le noyau refuse de tout surveiller, une
  passe toutes les 30 minutes compense.
- **Contenu** : 3 secondes de calme après un changement, puis une passe sur les racines concernées.
  Les passes automatiques prennent au plus un dixième du temps. Revue complète toutes les 6 heures.
  Une longue passe rend la main toutes les 10 minutes à ce qui vient de changer. La fusion de
  l'index attend 500 documents lus, ou une fois par jour.
- **Noms** : l'index de la veille répond tout de suite, un parcours le remplace. Ensuite, ce qui
  apparaît dans un dossier surveillé est cherchable après 3 secondes. Le système et les caches ne sont
  pas surveillés : reparcours quand un logiciel s'installe (au plus toutes les 10 minutes), quand un
  disque se branche, et toutes les 6 heures.
- **Priorité** : les deux fils de fond et leurs lecteurs sont à `nice 19`, disque en classe « idle ».
  Les réponses, elles, gardent la priorité normale. Au repos, un tour par minute
  (`agent.pollSeconds`) relit les réglages, les racines et les montages.
- **Scans et parole** : pas encore. L'endroit où les brancher, et son contrat : `crates/fouine-daemon/src/idle.rs`.

`maintain`, `doctor --deep` et `config set` écrivent toujours eux-mêmes ; le verrou de l'index les
sépare du démon, qui attend son tour (phase `waiting`).

## La prise

`$XDG_RUNTIME_DIR/fouine/fouined.sock`, dossier en 0700, prise en 0600, et l'identité de l'autre bout est
vérifiée. Une demande JSON par ligne, une réponse JSON par ligne, dans l'ordre ; la connexion peut
resservir. En Rust : `fouine_daemon::Client` et `fouine_daemon::protocol`.

```
→ {"do":"names","query":"facture 2025","limit":5}
← {"ok":{"files":[…],"entries":705000,"age_seconds":120,"elapsed_ms":2.4}}
→ {"do":"add_root","path":"/usr"}
← {"error":{"message":"“/usr” is a system folder: it holds no documents to index.","code":64}}
```

`code` est le code de sortie que la commande aurait (docs/cli.md).

| `do` | Champs (défaut) | `ok` |
|---|---|---|
| `status` | | l'état, ci-dessous |
| `follow` | | l'état tout de suite, puis à chaque changement, une ligne à chaque fois, jusqu'à ce que le client raccroche |
| `search` | `query`, `limit` (10), `offset` (0), `names` (0) | comme `fouine search --json` ; `names` > 0 ajoute `files` |
| `names` | `query`, `limit` (10) | comme `fouine names --json` |
| `add_root` | `path`, `label` | `{"id","label","pass"}` ; la passe part aussitôt |
| `remove_root` | `id`, `purge` (faux) | `{}` ; `purge` efface ses documents de l'index, sinon la racine est seulement désactivée |
| `set_rules` | `id`, `rules` | `{}` ; `rules` : le texte JSON d'une liste, `"[\"*.log\"]"`, ou `null` |
| `index` | `roots` (toutes), `crawl` (vrai), `extract` (vrai), `only` | `{"pass"}` ; toutes les racines : les noms de la machine aussi |
| `stop` | | `{}` ; arrête la passe et vide la file, ce qui n'est pas lu le sera à la prochaine |
| `reload` | | `{}` ; après avoir écrit un réglage, pour ne pas attendre le prochain tour |

Les réglages s'écrivent dans la base (`Store::set_setting`), puis `reload`. Le carnet a son propre fichier
et ne passe pas par le démon. Pour chercher dans les pages, l'application peut aussi lire la base
elle-même : c'est la même réponse, sans la mise en forme.

### L'état

```json
{"version":"2.0.0-dev","pid":4242,"database":"/…/fouine.db",
 "phase":"extract","detail":"Cours.pdf","done":12,"total":340,
 "pass":3,"queued":[4],
 "reports":[{"pass":2,"finished_at":1797000000,"stopped":false,"error":null,
             "roots":[{"label":"Documents","seen":900,"added":2,"updated":0,"removed":0,"skipped":4,"moved":0,"error":null}],
             "documents":{"total":2,"done":2,"extracted":2,"failed":0,"skipped":0,"pages":31,"queued":0}}],
 "watch":{"folders":8200,"complete":true},
 "names":{"entries":705000,"recent":12,"built_at":1797000000,"walking":false},
 "ocr_queue":0}
```

- `phase` : `starting`, `idle`, `crawl`, `extract`, `optimize`, `waiting` (un autre programme écrit), `stopped`.
  D'autres viendront avec les scans : un client affiche une phase inconnue telle quelle.
- `detail` : le document en cours. `done` et `total` comptent les documents de la passe.
- `pass` : le numéro de la passe demandée en cours ; `null` pendant une passe automatique.
- `reports` : les huit derniers bilans. Pour attendre une passe : `follow`, jusqu'à ce que son numéro y
  paraisse. Le numéro 0 est celui des passes automatiques. `queued`, dans `documents` : des pages mises
  en file de reconnaissance.
