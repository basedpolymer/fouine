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
prise, une copie ne parle jamais au démon de l'index réel. Le journal est `~/.local/state/fouine/fouine.log`
(`$XDG_STATE_HOME`, ou `FOUINE_AGENT_LOG`), en 0600, remplacé par `fouine.log.1` à 10 Mio ; ses lignes
passent aussi dans celui de systemd (`journalctl --user -u fouined`). Il ne porte aucun nom de document.
Au démarrage, il dit les réglages, ceux qu'impose l'environnement, et l'état des conditions ci-dessous.

Un seul démon par base. Au signal d'arrêt, l'état « arrêté » s'écrit tout de suite, la page en cours a
15 s pour finir (`FOUINE_AGENT_GRACE_SECONDS`), puis il s'en va : une page est une transaction, celle
qui est coupée sera reprise. Tué, il ne laisse rien d'incohérent, et systemd le relance.

## Ce qu'il fait, et quand

- **Surveillance** (inotify, un dossier à la fois) des racines, du dossier personnel et des disques
  branchés, sans les dossiers cachés, caches et dépendances. Elle se pose sur les racines AVANT le
  premier parcours, sur le reste (pour les noms seulement) pendant : un disque externe lent ne
  retarde pas la passe. Si le noyau perd des événements, tout est reparcouru. Si le noyau refuse de tout surveiller, une
  passe toutes les 30 minutes compense.
- **Contenu** : 3 secondes de calme après un changement, puis une passe sur les racines concernées.
  Un fichier seul, écrit puis fermé (ou renommé par-dessus l'ancien, comme le font les éditeurs),
  n'attend pas : 0,15 s sans autre événement dans sa racine, et seul son dossier est reparcouru, même
  pendant le repos ; il est cherchable en moins d'une seconde. Pas deux fois de suite à moins de
  3 s : une suite d'enregistrements attend le calme, comme une rafale. Les passes automatiques
  prennent au plus un dixième du temps. Revue complète toutes les 6 heures.
  Une longue passe rend la main toutes les 10 minutes à ce qui vient de changer. La fusion de
  l'index attend 500 documents lus, ou une fois par jour, et toujours une minute sans document lu :
  elle bloque l'écriture une vingtaine de secondes sur un index de 2 Go.
- **Noms** : l'index de la veille répond tout de suite, un parcours le remplace. Ce parcours tourne
  dans un processus à part (`fouined --walk-names`) : la mémoire qu'il prend s'en va avec lui.
  Ensuite, ce qui apparaît dans un dossier surveillé est cherchable après 3 secondes. Le système et
  les caches ne sont pas surveillés : reparcours quand un logiciel s'installe (au plus toutes les
  10 minutes), quand un disque se branche, et toutes les 6 heures.
- **Priorité** : les deux fils de fond et leurs lecteurs sont à `nice 19`, disque en classe « idle ».
  Les réponses, elles, gardent la priorité normale. Au repos, un tour par minute
  (`agent.pollSeconds`) relit les réglages, les racines et les montages.
- **Scans et parole**, au repos seulement (`idle.rs`) : quand il n'y a plus rien à indexer, un lot
  d'`agent.ocrBudgetMinutes` (10 min) lit les scans en file. Un fichier qui change, une demande, ou
  quelqu'un qui revient au clavier l'arrête à la page près. Les enregistrements aussi, sauf la musique
  (dossier Musique, pistes qui disent leur album ou leur artiste) ; `agent.transcribe` à faux les
  laisse à `fouine ocr`. Avant chaque lot, et à chaque tour, toutes ces conditions doivent tenir, sinon
  l'état est `waiting` et dit pourquoi, une fois dans le journal :

  | Condition | Lue dans | Réglage qui la désarme |
  |---|---|---|
  | sur secteur (aucune batterie de la machine qui se vide) | `/sys/class/power_supply` | `agent.requireAC` |
  | pas en économie d'énergie | power-profiles-daemon (D-Bus), sinon `platform_profile` | `agent.pauseOnLowPower` |
  | vitesse permise au processeur ≥ 70 % | `scaling_max_freq` / `cpuinfo_max_freq`, refroidissement `Processor` | `agent.pauseOnThermal` |
  | aucune puce « serious » ni « critical » (à sa limite, ou à 10 °C de la critique) | `/sys/class/thermal`, hwmon du processeur et de la carte | `agent.pauseOnThermal` |
  | verrou d'écriture libre | `fouine.lock` | aucun |
  | chaque racine branchée lisible (un disque débranché ne bloque pas) | | aucun |
  | personne au clavier depuis 2 min, pas de vidéo | compositeur (`ext-idle-notify-v1`), sinon `IdleHint` de logind | `agent.pauseWhileInUse` |
  | charge de la minute sous un par processeur | `/proc/loadavg` | `agent.pauseWhileInUse` |

  Une sonde illisible ne bloque rien. Sans le modèle de ce qui attend, aucun lot ne part : l'état dit
  quelle commande `fouine models install` lancer. Pendant le lot, le garde-fou thermique relève toutes les 30 s :
  sous 70 % ou « serious », deux pages préparées à la fois ; sous 50 % ou « critical » deux fois de
  suite, pause jusqu'au retour. Le verrou d'écriture n'est pris que le temps de ranger chaque page :
  la commande et l'application écrivent pendant ce temps. Une seule passe de reconnaissance par
  index (`fouine.ocr.lock`). File vidée et `notifications.onQueueDrained` vrai : une notification du
  bureau.

`maintain`, `doctor --deep` et `config set` écrivent toujours eux-mêmes ; le verrou de l'index les
sépare du démon, qui attend son tour (phase `waiting`).

## Sur macOS

Même démon, mêmes règles. Ce qui change :

- **Service** : un LaunchAgent (`~/Library/LaunchAgents/io.github.basedpolymer.fouined.plist`, modèle dans
  `Packaging/macos`). Relancé seulement s'il sort en erreur, pas plus d'une fois par minute. `HOME`,
  `XDG_RUNTIME_DIR`, `FOUINE_DB` et `FOUINE_PDFIUM` y sont écrits quand ils sont posés.
- **Journal** : `~/Library/Logs/io.github.basedpolymer.fouine/fouine.log` ; launchd ne garde pas la sortie d'erreur.
  **Prise** : `~/Library/Caches/io.github.basedpolymer.fouine/` (`$XDG_RUNTIME_DIR/fouine` s'il est posé).
- **Conditions** : secteur et `CPU_Speed_Limit` par IOKit, économie d'énergie et état thermique par
  `NSProcessInfo` (un état, pas de degrés), charge par `getloadavg`. Un Mac à puce Apple n'a pas de
  `CPU_Speed_Limit` : l'état thermique décide seul. Présence : `HIDIdleTime`, et ce qui retient l'écran allumé.
- **Priorité** : `nice` n'y change rien, c'est la classe de service du fil qui compte. Les deux fils de fond sont
  en `UTILITY`, disque en `IOPOL_THROTTLE` ; ceux qui répondent en `USER_INITIATED`. Rien de cela ne s'hérite :
  lecteurs, moteurs et parcours des noms se lancent par `taskpolicy -c utility -d throttle`. L'agent est
  `ProcessType Interactive` exprès : `Background` plafonne tout le processus au rang 4 (mesuré), et sur un Mac
  chargé une recherche n'aboutirait plus.
- **Droits** : l'accès à Documents, Bureau, Téléchargements et aux disques externes se donne au démon, pas au
  terminal. `unreadable` dans l'état nomme les racines refusées, et `fouine doctor` dit quoi faire.
- **Noms** : `/Applications`, `/usr/local/bin` et les `Cellar` d'Homebrew disent qu'un logiciel s'installe.
- **Notification** de fin par `osascript`, donc au nom de l'Éditeur de script : `UNUserNotificationCenter` abat un
  programme qui n'est pas l'exécutable principal d'un paquet.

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
| `read_scans` | `now` (vrai) | `{}` ; lit les scans et les enregistrements sans attendre que l'ordinateur soit libre (ni la batterie ; la chaleur compte toujours), jusqu'à la fin de la file, à `stop` ou à `now: false` |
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
 "ocr_queue":0,"unreadable":[],"reading_now":false}
```

- `phase` : `starting`, `idle`, `crawl`, `extract`, `optimize`, `ocr` (`done` et `total` comptent des
  pages), `waiting` (un autre programme écrit, ou une condition de la reconnaissance manque : `detail`
  dit laquelle), `stopped`. Un client affiche une phase inconnue telle quelle.
- `unreadable` : les racines montées que le démon n'a pas le droit de lire, par étiquette.
- `detail` : le document en cours. `done` et `total` comptent les documents de la passe.
- `pass` : le numéro de la passe demandée en cours ; `null` pendant une passe automatique.
- `reports` : les huit derniers bilans. Pour attendre une passe : `follow`, jusqu'à ce que son numéro y
  paraisse. Le numéro 0 est celui des passes automatiques. `queued`, dans `documents` : des pages mises
  en file de reconnaissance.

## Installation

Le paquet (`Packaging/linux/PKGBUILD`, Arch et CachyOS) range `fouine`, `fouined` et `fouine-app` dans
`/usr/bin`, les moteurs, Dawn et PDFium dans `/usr/lib/fouine`, l'unité dans `/usr/lib/systemd/user`,
et de quoi apparaître dans le menu (`.desktop`, icônes, AppStream). `fouine open` y reçoit les liens
`fouine://`. Rien ne démarre seul : `fouine daemon install` (ou `systemctl --user enable --now fouined`).
Sans paquet : `make linux-install DESTDIR=…` range le même arbre, `make linux-dist` en fait une archive.
Les mises à jour sont celles du paquet : Fouine ne cherche jamais lui-même une version plus récente.
