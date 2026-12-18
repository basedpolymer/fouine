# La refonte Rust (branche `rust`)

Le code Swift (`Sources/`) est la référence de COMPORTEMENT, pas de forme. On garde ce qui a été
mesuré et réglé (classement, seuils, refus, messages de la commande) ; on ne garde ni la
compatibilité, ni l'architecture, ni les contournements propres à macOS.

| Caisse | Rôle |
|---|---|
| `fouine-core` | contrats, index SQLite (schéma v10), requêtes, classement, réglages, volumes |
| `fouine-extract` | documents → pages de texte, dans des processus lecteurs |
| `fouine-crawl` | parcours, exclusions, secrets, déplacements, surveillance |
| `fouine-index` | la passe |
| `fouine-engine` | modèles installés, dialogue avec les deux moteurs, texte et instants |
| `fouine-ocr`, `fouine-speech` | deux programmes à part : lire une image, écouter du son |
| `fouine-names` | les noms de tous les fichiers de la machine |
| `fouine-daemon` | le démon `fouined` et sa prise (`docs/demon.md`) |
| `fouine-cli` | la commande `fouine` (`docs/cli.md` fait foi) |

## Décisions

- **Contenu lu** : le dossier personnel et les disques ajoutés. Le dossier personnel entier EST une
  racine permise (il ne l'était pas sous macOS).
- **Jamais lus, sans réglage à trouver** : dossiers et fichiers cachés (sauf racine désignée
  exprès), caches, corbeilles, dépendances de projets, secrets (clés, trousseaux, `.env`, profils de
  navigateurs). Un secret reste exclu même sous une racine désignée exprès.
- **Aucun accès réseau** pendant la lecture d'un document. Aucune écriture chez l'utilisateur.
- Le verrou d'écriture ne bloque jamais une lecture ; une lecture ne crée jamais d'index.
- Licences : pas de GPL ni d'AGPL liée au binaire (`mupdf`, caisse `pdfium`). PDFium passe par
  `pdfium-render`, sa bibliothèque est chargée à l'exécution.
- PDFium se lit CARACTÈRE PAR CARACTÈRE : `text().all()` coupe des fins de ligne.

- **Interface : la page d'abord.** Liste étroite à gauche, page en grand à droite, filtres en
  étiquettes dans le champ de recherche. Nouveautés retenues : chapitres et carte du livre, carnet
  de passages, citations BibTeX (DOI, ISBN), doublons regroupés.
- Ces nouveautés vivent dans des tables AJOUTÉES au schéma 10, sans changer les siennes. Un index
  venu du Mac ne les a pas : il se lit quand même.
- Ligatures (ﬁ) et chiffres en indice (H₂SO₄) s'écrivent en caractères simples, dans l'index comme
  dans la requête.

## Scans et enregistrements

- La file est `ocr_queue`. Une « page » d'enregistrement est un morceau de dix minutes, coupé dans un
  silence ; elle suit les pages de balises. La passe est dans `fouine-index` (`Recognition`).
- `fouine-ocr` et `fouine-speech` tiennent seuls les bibliothèques de la carte graphique et ne reçoivent
  que des pixels ou des échantillons. Un seul tourne à la fois ; le quitter rend la mémoire de la carte.
  Carte absente, pleine ou en panne : le processeur prend le relais, et c'est dit.
- Les deux programmes, et `libwebgpu_dawn.so`, se rangent à côté de `fouine` ou dans `../lib/fouine`.
- `ffmpeg` et `ffprobe`, programmes de l'utilisateur, décodent les médias : rien n'est lié.
- Modèles : `fouine models install <ocr|speech|speech-small>`, seule commande qui va sur le réseau (par
  `curl`). L'empreinte est vérifiée à l'arrivée, puis avant chaque chargement.
- Langues : le lecteur de scans les connaît toutes à la fois ; `ocr.languages` ne sert qu'à la parole.

`ocr_layout.blob` est du JSON en DEFLATE brut. Pour un scan, une liste de lignes `{t, x, y, w, h, c, m}` :
repère 0..1 depuis le BAS à gauche, `c` la confiance. `m`, la place des mots, est absent des index venus du
Mac ; en dix-millièmes, deux nombres par mot (abscisse, largeur) quand ils ont la hauteur de leur ligne,
quatre sinon (x, y, largeur, hauteur). Les mots sont ceux de `t`, séparés par des blancs.
`Store::ocr_layout` les rend dans `OcrLine::words`, vide si la place n'est pas connue. Pour un
enregistrement, une liste d'entiers : l'instant de chaque mot en centièmes de seconde, compté depuis le mot
précédent (`Store::word_times` rend des secondes).

| Variable | Effet |
|---|---|
| `FOUINE_MODELS` | dossier des modèles (sinon `models` à côté de l'index) |
| `FOUINE_ENGINES` | dossier de `fouine-ocr` et `fouine-speech` |
| `FOUINE_GPU=0` | ne pas se servir de la carte graphique |
| `FOUINE_OCR_TIMEOUT`, `FOUINE_SPEECH_TIMEOUT` | secondes accordées à une page, à un morceau |
| `FOUINE_ENGINE_LOG` | laisse passer ce que les moteurs écrivent |

Mesurer : `cargo build --release -p fouine-ocr -p fouine-speech`, puis l'exemple `banc` de `fouine-engine`.
L'essai complet : `cargo test --release -p fouine-cli --test commande -- --ignored`.

## La commande : écarts voulus avec le Swift

- `status --unreadable --json` rend tous les documents non lus (le Swift s'arrêtait à 500, alors
  que son texte promettait la liste entière).
- `doctor` : une racine désactivée n'est pas une panne (sortie 0) ; l'agent est `fouined` sous
  systemd, et son journal celui de `journalctl --user -u fouined`.
- `config set ocr.languages` refuse un code dont la langue n'est pas ISO 639-1 (le Swift
  demandait à Vision ce que la machine lit).
- `extract.jobs` plafonne à 4 comme `JobsCap`, avec des processus lecteurs (2 Go chacun au plus).
- Ajouts : `--names`, `page_label`, `chapter` et `copies` dans `search --json`, ligne `names` de
  `status`, compte `waiting` et `transcript`. Les clés `spotlight.*` et `sources.*` n'existent
  pas (macOS).
- Une racine se juge à ce qu'elle se laisse lister ; aucun fichier n'est ouvert (le premier venu
  peut être un secret). Le Swift lisait un octet du premier fichier parce que TCC laisse lister
  `~/Documents` et en refuse les fichiers ; sous Linux, un fichier refusé se signale à son tour
  pendant le parcours. Le motif est la phrase anglaise (`READ_DENIED`, `ROOT_MISSING`), pas un
  jeton à relire ; le conseil TCC qui suivait un refus est sans objet.
- Les phrases d'erreur sont celles d'`IndexText` (verrou occupé, volume absent, budget, format,
  taille, extraction), sauf `Ocr`, sans le préfixe « OCR: » : la variante porte aussi les modèles
  et les moteurs. Le verrou occupé est déjà la phrase, sans jeton `fouine-lock-busy` : le
  détenteur se relit par la sonde du verrou.
- Un `.db` recopié seul, sans `-wal` ni `-shm`, s'ouvre en lecture sous Linux (le Swift le
  refusait avec le code 3, faute de pouvoir l'ouvrir) : SQLite crée alors `-shm` à côté de la
  copie. La phrase « made without its -wal and -shm » reste pour une copie que SQLite refuse.
- Les essais Swift de `Tests/FouineCoreTests` sont portés dans `fouine-core/src/essais`, un module
  par fichier, mêmes données et mêmes attentes ; un écart voulu y est dit en tête de l'essai.

## Style

Commentaires en français, courts : le pourquoi, jamais l'historique ni le numéro de lot. Sortie de
la commande et messages d'erreur en anglais. Pas d'abstraction pour un seul usage, pas de trait
« pour les tests ». `cargo clippy --workspace --all-targets` sans avertissement.
Un test par comportement qui peut casser ; les tests n'écrivent jamais dans l'index réel
(`FOUINE_DB` ou un dossier temporaire).
