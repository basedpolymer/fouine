# La refonte Rust (branche `rust`)

Le code Swift (`Sources/`) est la référence de COMPORTEMENT, pas de forme. On garde ce qui a été
mesuré et réglé (classement, seuils, refus, messages de la commande) ; on ne garde ni la
compatibilité, ni l'architecture, ni les contournements propres à macOS.

| Caisse | Rôle |
|---|---|
| `fouine-core` | contrats, index SQLite (schéma v11), requêtes, classement, réglages, volumes |
| `fouine-extract` | documents → pages de texte, dans des processus lecteurs |
| `fouine-crawl` | parcours, exclusions, secrets, déplacements, surveillance |
| `fouine-index` | la passe |
| `fouine-engine` | modèles installés, dialogue avec les deux moteurs, texte et instants |
| `fouine-ocr`, `fouine-speech` | deux programmes à part : lire une image, écouter du son |
| `fouine-names` | les noms de tous les fichiers de la machine |
| `fouine-daemon` | le démon `fouined` et sa prise (`docs/demon.md`) |
| `fouine-mcp` | le serveur d'un assistant, `fouine mcp` (`docs/mcp.md`), et la configuration de ses clients |
| `fouine-cli` | la commande `fouine` (`docs/cli.md` fait foi) |

## Décisions

- **Contenu lu** : le dossier personnel et les disques ajoutés. Le dossier personnel entier EST une
  racine permise (il ne l'était pas sous macOS).
- **Jamais lus, sans réglage à trouver** : dossiers et fichiers cachés (sauf racine désignée
  exprès), caches, corbeilles, dépendances de projets, secrets (clés, trousseaux, `.env`, profils de
  navigateurs). Un secret reste exclu même sous une racine désignée exprès.
- **Sur un Mac, la même chose** : voir « Sur macOS » plus bas.
- **Aucun accès réseau** pendant la lecture d'un document. Aucune écriture chez l'utilisateur.
- Le verrou d'écriture ne bloque jamais une lecture ; une lecture ne crée jamais d'index.
- Licences : pas de GPL ni d'AGPL liée au binaire (`mupdf`, caisse `pdfium`). PDFium passe par
  `pdfium-render`, sa bibliothèque est chargée à l'exécution.
- Scans (PP-OCRv6 small, exemple `lis` de `fouine-ocr`), 32 pages inventées scannées (rotation,
  bruit, JPEG), sans compter les blancs : 0,13 % d'erreurs sur les lettres à 150 points par pouce et
  réduction à 960 pour la détection, 0,9 à 1 s la page sur la carte, 7 s sur le processeur. 200 et
  300 points font pire (0,17 et 0,28 %) ; 1 280 à 2 048 pour la détection, 0,11 % pour un quart de
  temps en plus ; le modèle medium 0,10 % pour 2,4 fois le temps ; des lots de 16 ne vont pas plus
  vite, de 32 échouent sur la carte.
- Détection à **1 600** depuis le 19/12 (une page plus petite n'est pas agrandie) : 960 perdait des
  bulles entières sur les doubles pages de BD (1 700 px). Mesuré sur de vrais fichiers : 12 pages de
  BD, +12 % de mots (+40 % sur une double page) ; 32 pages de livres nés numériques rendues à 150 ppp,
  mots retrouvés 94,95 → 95,38 % ; 24 pages scannées, autant de mots ; 6 à 13 % de temps en plus.
  Révision du moteur `ppocrv6-small-2`.
- Dessin des pages pour les scans : en couleurs (RVB), pas en gris ; une image se réduit à 4 096
  pixels de côté (une page de PDF ou de DjVu à 150 points par pouce et 4 mégapixels, comme le Swift).
- MacRoman se reconnaît au texte, sans l'attribut étendu du Mac ; titre et auteur d'une vidéo
  enregistrée par un iPhone se lisent dans ses boîtes 3GPP, que ffprobe rend vides.
- PDFium se lit CARACTÈRE PAR CARACTÈRE : `text().all()` coupe des fins de ligne. Il suit l'ordre
  du document : une page en colonnes dessinée ligne à ligne en travers se relit colonne par colonne
  d'après la place des lettres (les « segments » de PDFium ne la donnent pas). Des colonnes étroites
  ou à moitié vides restent lues ligne à ligne : c'est un tableau.
- Articles LaTeX (tectonic, 24 articles inventés à une et deux colonnes, notes, tableaux, formules) :
  un appel de note collé à son mot s'en détache (« rule³ » → « rule 3 », le mot se trouve) ; une
  ligne coupée par PDFium à chaque exposant garde son ordre ; dans une page à colonnes, les notes du
  bas et le numéro de page passent après les colonnes, et le mot coupé d'une colonne à l'autre se
  rejoint. Paires de mots voisins retrouvées : 99,06 → 99,67 % (deux colonnes 98,40 → 99,68 %,
  notes 97,13 → 100 %), formules 94 → 100 %, mots coupés non rejoints 21 → 4 sur 314 (les 4 : fin de
  page). Livre LaTeX de 462 pages : 46 appels de note détachés, rien d'autre ne change ; débit égal.

- **Interface : la page d'abord.** Liste étroite à gauche, page en grand à droite, filtres en
  étiquettes dans le champ de recherche. Nouveautés retenues : chapitres et carte du livre, carnet
  de passages (avec note et sujet), citations BibTeX (DOI, ISBN), doublons regroupés, dossiers en un clic
  sous le champ, retour au lieu d'avant (Alt ←), reprise à la dernière page lue.
- Ligatures (ﬁ) et chiffres en indice (H₂SO₄) s'écrivent en caractères simples, dans l'index comme
  dans la requête ; les lettres de formule de Word et de PowerPoint (𝛼, 𝑘, hors du plan de base,
  que PDFium rend en deux moitiés UTF-16) aussi.
- Premier essai sur de vrais dossiers (19/12/2026 : 37 Go, 9 400 fichiers, 3 500 PDF) :
  - PDFium garde jusqu'à la fermeture la table de caractères de chaque fonte lue. Un livre scanné
    dont chaque page a sa fonte de texte caché prenait 3 Go : le lecteur atteignait son plafond de
    2 Go, l'exception C++ de PDFium traversait le Rust en laissant le verrou de `pdfium-render`
    pris, et le lecteur restait bloqué jusqu'à l'échéance (15 livres sur 784). Le document est
    maintenant fermé et rouvert tous les 256 Mo de mémoire prise (`malloc_trim` entre les deux) :
    11 s et 295 Mo pour un livre de 571 pages. Non corrigé : PDFium développe chaque plage
    `ToUnicode` code par code, ces livres se lisent à 50 pages par seconde (poppler : 400).
  - Un vieux LaTeX (OT1) dessine l'accent puis la lettre : « F´econdit´e ». Un accent dont la
    boîte recouvre la lettre voisine s'y combine (3 PDF sur 40 tirés au hasard). Sur 98 pages
    comparées à `pdftotext` : mots retrouvés 98,66 → 99,42 %, paires de voisins 93,66 → 94,88 %
    (le reste : tableaux et schémas, où aucun ordre n'est le bon).
  - Scans : le moteur rend les lignes de haut en bas à travers la page. `column_order`, l'ordre
    des colonnes des PDF, sert aussi aux lignes lues (`assemble`), avec 15 % de lignes pleines
    au lieu de la moitié : 137 pages sur 817 changent d'ordre (deux pages scannées côte à côte,
    légende à côté d'une figure).
  - Le témoin d'Office (`~$nom.docx`) est écarté par le parcours.

## Lecture et passe

- **Un lecteur amélioré relit ce qu'il a déjà lu** (`fouine_extract::READER_MARKS`, gardés dans
  `meta.reader_marks`) : on augmente le numéro d'une extension quand son lecteur rend du texte en
  plus, plus juste ou autrement paginé, et la passe suivante remet ces documents à lire. Leur texte
  reste cherchable en attendant, et un fichier inchangé garde ses pages reconnues (des heures de
  carte graphique) tant que son nombre de pages ne bouge pas ; un fichier modifié les perd, comme
  avant. Un index neuf prend la table telle quelle. Essai sur une copie de l'index réel, pptx, ppt,
  docx et key à 1 : 227 documents relus, passe entière 10 s, 8 641 pages reconnues toutes gardées.

- Langue : cld2 (Compact Language Detector 2, compilé avec la caisse), whatlang quand cld2 ne dit
  rien, remplace `NLLanguageRecognizer`, avec les mêmes tranches (10, 50, 90 %, ou une par groupe de
  pages) et le même vote, dès 20 caractères (40 avant). Choisi sur 10 600 textes étiquetés en 30
  langues (traductions des programmes et pages de manuel du système) : juste à 99,5 % sur 400 à
  1 500 caractères (whatlang et sa règle 96,0 %, lingua 99,8 %), 90,0 % sur 40 à 150 (69,2 % ;
  lingua 94,3 %) ; 11 µs par texte, lingua 2,4 ms, 250 Mo de mémoire et 265 Mo de programme en
  plus. Sur l'index réel, 79,0 % des documents ont la langue du Swift (78,3 % avec whatlang) ; là
  où les mots-outils tranchent, le Swift n'a raison que 25 fois (50 avec whatlang) contre 467.
  Mesure : exemple `langues` de `fouine-index`.
- **Une page de PDF part aux scans** sous 100 caractères écrits, comme dans le Swift, et sous 200 quand une image en couvre
  la moitié : un livre scanné porte souvent en vrai texte son titre courant et la ligne de l'imprimeur, que PDFium rend
  un peu plus longs que PDFKit. Le peu qui est écrit reste cherchable jusqu'à la lecture, et après si elle rend moins.
  Sur un index réel, 209 pages sur 1 108 lues autrement que par le Swift ne donnaient plus que cela.
- `docs.err` porte les phrases du Swift : `extraction: …` pour un échec, le motif seul pour un refus,
  `file too large (N B)`, `unsupported format`.
- Écarts voulus : un plist ne montre plus `Optional(85)` ; OpenDocument ignore le texte supprimé du
  suivi des modifications et garde les espaces `text:s` ; DjVu se lit sans djvulibre, sauf ses pages
  sans texte, dessinées par `ddjvu` (lancé à part, jamais lié) pour les scans ; l'application les montre
  par le même outil, et prend la place des mots dans la couche texte, lue ici ;
  `--only` relit aussi un document en échec ; iWork sans aperçu PDF se lit dans ses `.iwa` (le Swift le
  refusait) ; une suite de 2 000 caractères sans espace est ôtée d'un texte au lieu de le faire
  refuser, sauf si elle en fait l'essentiel ; un fichier dont la lecture échoue et dont le début dit
  HTML ou XML est relu comme tel, avec une note (pas les formats Word, qui refusent le HTML exprès).
- Parité prouvée par les essais du Swift, portés fichier par fichier (`fouine-extract/src/parite`,
  avec les mêmes données et les mêmes attentes). Écarts qu'ils gardent, voulus :
  - l'UTF-16 sans BOM se lit, reconnu à ses zéros alternés ; le Swift le refusait faute de
    l'attribut macOS `com.apple.TextEncoding` qui le déclare ;
  - l'échéance d'une lecture tue tout le processus lecteur et ses outils ; elle croît avec la taille
    du fichier (deux minutes, plus deux secondes par Mio, trente minutes au plus) et non avec le
    nombre de pages, que le parent ne connaît pas avant la lecture. `FOUINE_PDF_TIMEOUT`,
    `FOUINE_RENDER_TIMEOUT` et `FOUINE_READ_TIMEOUT` la forcent ;
  - un outil qui ignore SIGTERM est tué par SIGKILL d'emblée, sans délai de grâce.
- Notes d'autres applications : copiées dans `sources/`, à côté de l'index. Anki se lit partout
  (`ANKI_BASE`, `~/.local/share/Anki2`, Flatpak ; sur le Mac `~/Library/Application Support/Anki2`) ; Apple Notes et Bear seulement sous macOS, leur code
  se compile et s'essaie partout.
- `Pods`, `Carthage`, `build`, `target`… ne sont écartés qu'à côté d'un projet (`package.json`, `Cargo.toml`…) :
  le Swift écartait `Pods` et `Carthage` partout, un cours sur Carthage compris.
- Les jeux installés sont écartés (le Swift ne les connaissait pas) : `steamapps`, préfixe Wine (`drive_c` et un
  `.reg`), `.egstore` de Heroic, `goggame-*.info`. Leurs sons partaient en transcription.
- Jamais ouvert, faute de contenu sur le disque : un fichier creux (une taille, aucun bloc, 64 Kio
  au moins) et tout fichier d'un nuage monté à la demande (rclone, onedriver…). Un partage réseau
  (NFS, SMB, SSH) se lit, comme un disque réseau sur le Mac.
- L'écrivain de la passe range en une transaction tout ce que les lecteurs ont fini pendant qu'il
  écrivait (256 documents ou 32 Mo de texte au plus) : un document seul quand il suit, des lots quand
  il est en retard. FTS5 fusionne par seize pendant la passe. Sur un dossier personnel (48 000
  documents), médiane de trois : passe de 151 s à 89 s, 38 % d'octets écrits en moins. Un document
  annoncé (`Event::Document`) est déjà cherchable.
- La fin de passe ne fusionne les segments FTS5 qu'après 500 documents lus depuis la dernière fusion
  (le Swift : après chaque passe) ; le vocabulaire de la recherche tolérante, lui, suit chaque passe.
  Un fichier modifié se range en 0,6 s au lieu de 4 s.
- Un fichier disparu pendant qu'on le lisait (dossier déplacé, partage perdu) n'est pas en échec : il
  reste à lire, et le parcours suivant le retrouve ailleurs ou l'enlève.
- Une règle d'exclusion changée fait reparcourir toutes les racines, pas seulement la sienne : la
  surveillance se repose, et ce qui bouge pendant ce temps ne doit pas se perdre. Un parcours sans
  changement d'un dossier personnel coûte 0,6 s.
- Un fichier seul enregistré se cherche en moins d'une seconde (le Swift attendait 3 s de calme, puis
  reparcourait la racine) : 0,15 s de silence, son dossier seul reparcouru, même pendant le repos.
- Une feuille de calcul se lit telle qu'elle s'affiche, chaque cellule à sa place (`sheet.rs`) : le Swift
  écrivait la valeur affichée puis la valeur rangée, avec son bruit (« 3.5000000000000001E-3 »). La valeur
  ne suit que si le format la cache ; la requête ramène un nombre tapé en entier à ce qu'une cellule montre
  (`fouine-core/number.rs`). Sur 220 vraies feuilles : texte 169 → 105 Mo, 43 000 → 27 000 pages, un
  dixième de temps en moins, et les 6 millions de nombres qui se trouvaient se trouvent encore.
- `extract.jobs` va jusqu'à 8 (le Swift : 4), toujours 4 d'office (décision 1) : au-delà de 4, seuls
  les dossiers pleins de sons et de vidéos vont plus vite.
- Transcription (décision 6) : jamais la musique, c'est-à-dire le dossier Musique (`XDG_MUSIC_DIR`) et
  les pistes qui disent leur album ou leur artiste, sauf genre podcast, livre audio ou parole, et `.m4b`.
  Ni un son de moins de 3 s, bruit de jeu, effet ou bip : « no speech » dit à la lecture, le Swift écoutait d'abord.

## Sur macOS

Le système est appelé depuis deux fichiers du cœur, `macos.rs` et `local.rs` ; le reste ne connaît que leurs fonctions.

- **Volumes** (`volumes.rs`) : « / » (scellé) et `/System/Volumes/Data` n'en font qu'un, monté sur « / » avec
  l'UUID du second : `/Users/a/Livres` s'écrit `Users/a/Livres`, avec l'UUID que le Swift rangeait déjà. L'UUID vient de
  `getattrlist` (le même que `diskutil info`, exFAT et FAT compris) ; un partage de réseau se reconnaît à
  `smbfs://serveur/partage`, sans le nom de qui s'y connecte, pour ne jamais attendre un serveur muet.
- **Noms** : le disque ouvre « études » pour « Études », et des accents en deux signes pour des accents en un.
  L'index garde le nom du disque en NFC ; un chemin comparé à ceux du parcours ou de FSEvents passe par `volumes::real`.
- **Surveillance** : FSEvents suit chaque racine, et le dossier personnel pour les noms, d'une seule demande, sans
  rien lister. Il parle donc aussi de `~/Library`, de `target/`, de `node_modules/` : ce que le parcours ne visiterait pas
  s'écarte après coup (`Walked`). Le noyau ne dit un contenu changé qu'à la fermeture du fichier : cela vaut l'« écrit
  puis fermé » d'inotify, et un fichier seul part après 0,15 s. Un regroupement (`MustScanSubDirs`) ne fait revoir que les
  racines qu'il touche, une vraie perte (`dropped`) fait tout revoir. Pas de curseur gardé d'un lancement à l'autre
  (le Swift en avait un) : au démarrage, tout se reparcourt.
- **Fichiers restés dans un nuage** (iCloud, Dropbox, OneDrive…) : `SF_DATALESS` les désigne. Jamais ouverts, notés « not
  downloaded », relus une fois là ; un dossier dans le même état ne se liste pas, et ses documents restent dans
  l'index. `setiopolicy_np` l'interdit en plus au noyau, pour les fils du parcours et tout le lecteur, outils compris : un
  oubli échoue au lieu de télécharger.
- **Refus de macOS** (TCC) : une racine illisible garde ses documents. Un fichier refusé est sauté, pas en échec
  (`NOT_ALLOWED`), et se relit dès qu'il s'ouvre : rien d'autre ne dirait que le réglage a changé.
- **Noms de tout le disque** : un parcours que personne n'a demandé ne fait paraître aucune demande d'autorisation.
  - Ouverts : le dossier personnel, `/Applications`, `/System/Applications`, `/Users/Shared`.
  - Seulement s'ils ont été ajoutés comme dossiers, ou si Fouine a l'accès complet au disque : Bureau, Documents,
    Téléchargements, Musique, `~/Movies/TV`, corbeille, disques branchés. Leur nom se trouve, pas leur contenu.
  - Jamais : `~/Library` (données des autres applications, nuages), le système (`/System`, `/Library`, `/usr`, `/opt`,
    `/private`), les partages de réseau, et l'intérieur d'un paquet (`.app`, `.photoslibrary`).
  - Mesuré sur un i5 à 4 cœurs, machine chargée : 339 000 entrées en 16 s sur un fil, 5 s sur quatre, 44 Mo au plus haut,
    17 Mo sur le disque, 1 à 5 ms par recherche.
- **Mémoire d'un lecteur** : macOS accepte `RLIMIT_DATA` sans l'appliquer. Un fil relève l'empreinte (`phys_footprint`)
  toutes les 20 ms pendant une demande et arrête le lecteur au plafond (« out of memory ») ; un outil a le même.
- **Pièces jointes et images d'archives** : pas de `memfd`, donc un fichier privé (0600) du dossier temporaire, effacé dès
  qu'il a servi, par le parent si le lecteur est tué.
- **Ouvrir à la page** : Chrome et ses cousins, Firefox (`#page=`), Skim (`skim://`) ; à l'instant : IINA, VLC, mpv.
  Aperçu et Safari ne savent pas : le document s'ouvre à son début. Pas d'événements Apple, qui demandent un droit.
- PDFium : `FOUINE_PDFIUM`, `../Frameworks`, `../lib/fouine`, puis à côté du programme.

## Scans et enregistrements

- Un livre sans table des matières (PDF, DjVu, 40 pages et plus) la retrouve dans son sommaire imprimé
  (`fouine-index/contents.rs`), depuis le texte de l'index, une fois par document : la marque
  `contents.<id>` de `meta` porte la version de la méthode. Le Swift n'en avait pas.
- La file est `ocr_queue`. Une « page » d'enregistrement est un morceau de dix minutes, coupé dans un
  silence ; elle suit les pages de balises. La passe est dans `fouine-index` (`Recognition`).
- `fouine-ocr` et `fouine-speech` tiennent seuls les bibliothèques de la carte graphique et ne reçoivent
  que des pixels ou des échantillons. Un seul tourne à la fois ; le quitter rend la mémoire de la carte.
  Carte absente, pleine ou en panne : le processeur prend le relais, et c'est dit.
- Les deux programmes, et `libwebgpu_dawn.so`, se rangent à côté de `fouine` ou dans `../lib/fouine` (`../Helpers`
  dans une application du Mac, sans Dawn).
- Sur le Mac, deux `fouine-ocr` lisent à la fois (`Ocr::AT_ONCE`) : Vision n'occupe qu'un cœur par page. Le fil qui a
  dessiné une page la fait lire par un moteur libre ; celui de la passe ne fait que ranger.
- Sur un passage sans parole, le modèle peut écrire sans fin jusqu'à sa limite : le morceau se recoupe au plus calme et
  chaque moitié se réécoute, jusqu'à quinze secondes, au lieu d'être perdu en entier.
- `ffmpeg` et `ffprobe`, programmes de l'utilisateur, décodent les médias : rien n'est lié. Les balises
  et la durée des WAV, FLAC, Ogg (Vorbis, Opus), MP3 et MP4 se lisent sans eux (`probe.rs`, même JSON
  que ffprobe 9) : 60 ms par fichier avant, moins d'une milliseconde après ; 600 sons inventés en 41 s
  puis 0,9 s avec un lecteur, mêmes réponses de bout en bout (balises, musique, morceaux à écouter).
  Chapitres, débit variable sans en-tête Xing, MP4 fragmenté, flux chaînés, autres codecs : ffprobe.
- Écarts voulus avec ffprobe : les chaînes RIFF (`INFO`, `bext`) qui ne sont pas de l'UTF-8 se lisent en
  Windows-1252 (« Café », pas « Caf� ») ; la pochette n'ajoute plus « Comment: Cover (front) » ni son
  titre ; un commentaire ID3 marqué d'une langue (`comment-fra`, ffmpeg 9) se lit comme `comment`.
- La durée d'une piste MP4 vient de sa liste d'éditions et de son `mdhd`, à la microseconde comme
  ffprobe ; un décalage d'édition (piste qui commence plus tard) renvoie à ffprobe.
- Modèles : `fouine models install <ocr|speech|speech-small>`, seule commande qui va sur le réseau (par
  `curl`). L'empreinte est vérifiée à l'arrivée, puis avant chaque chargement.
- Langues : le lecteur de scans les connaît toutes à la fois ; `ocr.languages` ne sert qu'à la parole.
- **Sous macOS, les scans se lisent par Vision** (`fouine-ocr/src/vision.rs`), avec le même protocole : ONNX Runtime
  n'a pas de binaire pour un Mac Intel, et Vision `.accurate` y gagnait le banc d'août. Révision 3, correction de
  langue, jamais de détection automatique ; `ocr.languages` y est filtré sur ce que la machine lit. Aucun modèle :
  `Ocr::missing()` dit s'il en manque un. Mesuré sur un i5 4 cœurs de 2019 (13 pages inventées à 150 points par
  pouce : bruit, JPEG, rotations, deux colonnes, page couchée ou renversée) : 0,09 % d'erreurs sur les lettres, bord
  d'un mot à 2 ou 3 pixels, 3 à 4 s la page, mémoire étale à 270 Mo sur 100 pages. Une page n'occupe qu'un cœur :
  deux processus en liraient 1,7 fois plus, quatre 1,9 fois.
- La parole sous macOS : Metal avec une puce d'Apple (jamais essayé), le processeur et Accelerate sur Intel, où
  `speech-small` va 10 fois plus vite que la parole à 4 fils quand la machine est libre, 3 fois ou moins quand
  elle compile à côté ; 8 fils vont moins vite. 900 Mo pour un morceau de dix minutes, dont 530 du fichier du modèle, que le système peut reprendre.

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
- `config set ocr.languages` refuse une langue que Cohere Transcribe 2 n'entend pas : ar, de, el,
  en, es, fr, it, ja, ko, nl, pl, pt, vi, zh (`stt.cohere_v2.prompt.languages` de ses fichiers ; le
  Swift demandait à Vision ce que la machine lit). Le modèle reconnaît lui-même la langue de chaque
  enregistrement : la lui imposer (la première de la liste) n'a rien gagné en français, anglais ou
  allemand, et a fait passer de 0 à 17,9 % d'erreurs sur des phrases courtes en espagnol (voix de
  synthèse, exemple `ecoute` de `fouine-speech`).
- Recherche : une élision (`l'eau`), un possessif (`Young's`), un pronom inversé (`produit-elle`) et la
  ponctuation collée laissent un mot ; le Swift en faisait une phrase exacte (« l eau »), qui éteignait
  aussi le quorum. Un mot à trait d'union reste une phrase, sans plus éteindre le quorum.
- Recherche en français et en anglais à la fois (`SearchQuery::bilingual`, `query/bilingual.rs`) : le Swift
  n'en a pas. Lexique `crates/fouine-core/lexique/fr-en.tsv`, tiré de Wikidata (CC0) par `Tools/lexique/`.
- `extract.jobs` plafonne à 4 comme `JobsCap`, avec des processus lecteurs (2 Go chacun au plus).
- Les scans s'appellent `ocr` partout : facette `source`, clé `pages_ocr` de `status --json`, ligne
  `pages` de `status` (le Swift disait `ocr_accurate`).
- Ajouts : `--names`, `page_label`, `chapter` et `copies` dans `search --json`, ligne `names` de
  `status`, compte `waiting` et `transcript`. Les clés `spotlight.*` n'existent pas (macOS).
- Une racine se juge à ce qu'elle se laisse lister ; aucun fichier n'est ouvert (le premier venu
  peut être un secret). Le Swift lisait un octet du premier fichier parce que TCC laisse lister
  `~/Documents` et en refuse les fichiers ; sous Linux, un fichier refusé se signale à son tour
  pendant le parcours. Le motif est la phrase anglaise (`READ_DENIED`, `ROOT_MISSING`), pas un
  jeton à relire ; le conseil TCC qui suivait un refus est sans objet.
- Les phrases d'erreur sont celles d'`IndexText` (verrou occupé, volume absent, budget, format,
  taille, extraction), sauf `Ocr`, sans le préfixe « OCR: » : la variante porte aussi les modèles
  et les moteurs. Le verrou occupé est déjà la phrase, sans jeton `fouine-lock-busy` : le
  détenteur se relit par la sonde du verrou.
- Schéma v11 : le rowid du vocabulaire trigramme porte la longueur du mot (`rang × 64 +
  longueur`), si bien que la recherche tolérante écarte un voisin sans lire son texte ; les tables
  du titre, des chapitres et des numéros imprimés et `roots.ignore_rules` sont toujours là, la
  colonne FSEvents de `volumes` n'y est plus.
- Aucune rétro-compatibilité, ni avec le Swift ni avec une version antérieure de celle-ci. Un index
  d'un autre schéma n'est jamais mis à jour sur place : un lecteur le refuse en le disant (« this
  Fouine index is too old… »), le premier programme qui écrit (`fouine index`, `fouined`, `config
  set`…) le vide, garde les dossiers, les volumes et les réglages, et le dit ; la passe relit tout
  (les scans aussi). Un index plus récent que le programme est refusé par tous et laissé tel quel.
  Retirés au même titre : `--facet year`, `crawl --full` et `--delta`, les booléens `oui`, `non`,
  `vrai`, `faux`, le moteur `vision` de `OcrEngineId`, la relecture d'un PDF par `fouine read` pour
  le numéro imprimé d'un index du Mac. Les filtres gardent leurs deux noms (`dossier:`/`folder:`…) :
  c'est la langue de la requête, pas un héritage. L'oracle (159 réponses du Swift) reste l'outil de
  mesure du classement : `oracle --convert` amène une COPIE de l'index de référence au schéma courant.
- Dans un terminal, la commande signe ce qu'elle dit (`signe.rs`, `out.rs` de `fouine-cli`) : le
  signe selon l'état en tête de la ligne de bilan, la jauge en caractères, les numéros entre
  crochets à l'accent (or de la planche de l'application : `#926c33` sur clair, `#cfae7a` sur
  sombre, 24 bits, sinon 256 couleurs, sinon jaune), le cartouche pour `--version`. Le fond se lit
  dans `COLORFGBG`, sinon se demande au terminal (OSC 11, 100 ms au plus). Rien de cela hors d'un
  terminal, ni avec `--json`, `NO_COLOR` ou `TERM=dumb` ; `-V` rend toujours le numéro nu.
- Le classement d'une requête se garde (`Rankings`, `query/search.rs`) : les quatre derniers, tant
  que personne n'écrit dans l'index (`PRAGMA data_version` d'une connexion qui veille ; un index
  ouvert immuable : sa taille et sa date). La tranche suivante, `Store::counts` et `Store::facets`
  le reprennent sans rien appeler ; `Store::one_shot` en dispense une commande d'un coup,
  `Store::forget_rankings` les oublie (mesures).
- Le classement se fait en deux temps, sans rapport avec les bonus du Swift : bm25 sur toutes les pages
  trouvées, puis la relecture des 200 meilleures de chaque langue (`query/rerank.rs`), réglée sur 2 296
  jugements. `SearchQuery::rerank` l'éteint (`--no-rerank`). Un mot que porte le nom du fichier compte pour
  toutes ses pages (`named_branches`), les mots de liaison ne sont plus exigés (`parser::required`), et le
  quorum joue sous 50 pages au lieu de 10. La méthode et les chiffres : `search.md`, `Tools/ranking/`.
- Le score du premier temps est `fouine_bm25`, une fonction FTS5 écrite en Rust (`store/bm25.rs`, le seul `unsafe`
  du cœur) : la formule de bm25 au bit près, sans la requête SQL par page qui lisait sa longueur.
  Les facettes se comptent en Rust ; `Store::counts` en sert plusieurs d'une seule lecture.
- Un `.db` recopié seul, sans `-wal` ni `-shm`, se lit sans rien créer à côté (le Swift le
  refusait avec le code 3) : il est ouvert immuable tant qu'aucun `-wal` n'apparaît, puis relu
  normalement dès qu'un programme y écrit. La phrase « made without its -wal and -shm » reste pour
  une copie que SQLite refuse.
- Les essais Swift de `Tests/FouineCoreTests` sont portés dans `fouine-core/src/essais`, un module
  par fichier, mêmes données et mêmes attentes ; un écart voulu y est dit en tête de l'essai.

## Assistant (`fouine mcp`)

- Une seule caisse : la partie protocole (`protocol`, `wire`) ne connaît pas Fouine, mais une
  seconde caisse n'aurait servi qu'à elle. Mêmes outils, schémas d'entrée, messages, curseurs
  (les jetons sont ceux du Swift), plafond de 60 000 caractères, deux révisions du protocole.
- Ajouts du Rust : un hit porte aussi `page_label` et `chapter` (lus dans l'index, plus dans le
  PDF), un document `copies` ; une page lue porte `chapters`. `fouine_list_documents` refuse un
  `folder` inconnu en nommant les vrais, comme `fouine_search` (le Swift rendait une liste vide).
- Un `ext:` qu'aucun document ne porte est refusé en nommant les types présents, dans l'assistant, la
  commande et le démon : zéro résultat se lisait « rien sur le sujet » (le Swift le rendait).
- Outils en plus : `fouine_table_of_contents`, `fouine_read_pages` (un chapitre ou une suite de pages) et,
  avec `--page-images` seulement, `fouine_page_image`.
- Tout argument refusé est une erreur d'outil (`isError`), comme MCP le demande depuis 2025-11-25 ; le
  Swift répondait `-32602`, que plusieurs clients ne montrent pas au modèle.
- Le serveur rouvre l'index quand son fichier a été remplacé (« Refaire l'index », sauvegarde remise) :
  il servait l'ancien, effacé, jusqu'à sa fermeture. Le périmètre `--folders` se relit à chaque appel :
  un dossier renommé se dit, au lieu de rendre zéro.
- Clients sous Linux : Claude Code (`claude mcp`, une entrée périmée est remplacée, le Swift la
  gardait), Cursor (`~/.cursor/mcp.json`), Codex (`$CODEX_HOME`, sinon `~/.codex`), Antigravity
  (`~/.gemini/config`). Claude Desktop n'a pas de version Linux
  officielle : `~/.config/Claude` absent, il est sauté. Un fichier de configuration qui est un lien
  symbolique est suivi ; ses droits sont gardés.
- Le programme inscrit : le `fouine` du `PATH` quand c'est celui-ci (il survit aux mises à jour),
  sinon le programme lui-même. L'agent de `fouine_status` est `fouined` : sa prise, son service
  systemd, son dernier rapport en base.

## Application : écarts voulus avec le Swift

- Sans `fouined`, la fenêtre met l'index à jour à son ouverture, d'office (le Swift attendait qu'on le
  demande) ; avec lui, jamais : il le tient déjà à jour.
- Premier lancement : le dossier personnel est coché d'office (le Swift ne cochait rien).
- Le surligneur et l'accent sont l'or de la Planche sous toutes les couleurs ; l'accent de Noctalia sur demande.
  Toute l'application est en New Computer Modern (le Swift : polices du système).
- Cinq couleurs de mots, mesurées pour rester distinctes à un daltonien, et la carte du livre les montre ;
  le Swift en avait d'autres.
- Un document à côté, dans sa fenêtre : autant qu'on veut, 35 à 50 Mo chacun, dessinateur compris (le
  Swift réemployait la plus ancienne au-delà de trois : 740 Mo pour trois).
- Textes : anglais dans le code, français par `fr.po` (gettext) ; la voix française tutoie.
- Un lien `fouine://open?path=…` hors de l'index n'ouvre qu'un fichier ordinaire sous un dossier lu,
  sa cible réelle comprise : ni exécutable ni lanceur `.desktop` (le Swift refusait les `.app`).
- La liste demande d'abord 40 pages, puis le reste aussitôt ; une recherche que la frappe dépasse
  s'interrompt dans SQLite.
- Le Markdown est mis en page par Rune, sans HTML : une formule se lit dans sa source LaTeX, en
  chasse fixe (pas de KaTeX) ; une carte d'Anki se lit recto puis verso, la réponse à trou en place.
- Notes d'autres applications : « Ouvrir dans Anki » lance Anki installé (Anki n'a pas de lien vers
  un paquet) ; pas d'« Ouvrir dans Notion » (pas d'application sous Linux), ni Notes ni Bear. Un
  paquet se compte en pages, pas en cartes.
- Une règle d'exclusion s'applique aussitôt, dite avec ce qu'elle retire : pas de brouillon à
  enregistrer. Pas de feuille d'indexation : la passe tourne derrière la fenêtre, la carte de
  l'onglet Index et la ligne du bas la montrent.
- Rune, au lancement : la pose de l'accessibilité suit la première image et tient le fil de la
  fenêtre 8 à 11 ms ; les premiers résultats, prêts avant, l'attendent (51 ms au lieu d'environ 42).
  La poser au premier repos, ou hors du fil, les montrerait une image plus tôt.

## Style

Commentaires en français, courts : le pourquoi, jamais l'historique ni le numéro de lot. Sortie de
la commande et messages d'erreur en anglais. Pas d'abstraction pour un seul usage, pas de trait
« pour les tests ». `cargo clippy --workspace --all-targets` sans avertissement.
Un test par comportement qui peut casser ; les tests n'écrivent jamais dans l'index réel
(`FOUINE_DB` ou un dossier temporaire).
