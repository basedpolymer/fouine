# L'application (`crates/fouine-app`)

Rune, figé à un commit ; tout ce qui en dépend reste dans cette caisse.

| Fichier | Rôle |
|---|---|
| `moteur.rs` | les fils qui lisent l'index ; seule la dernière demande compte |
| `dossiers.rs` | le seul fil qui écrit : dossiers, exclusions, passe |
| `pdf.rs` | le dessin, dans un processus à part, et le calque des scans |
| `recherche.rs`, `resultats.rs`, `liste.rs` | le champ et ses filtres, les résultats par tranches, la colonne de gauche |
| `menu.rs` | le clic droit sur un document : l'ouvrir, le montrer, chercher dedans, copier son lien ; le glisser ailleurs |
| `lecture.rs`, `page.rs`, `occurrences.rs` | la grande page, le plan, d'un mot trouvé au suivant |
| `markdown.rs`, `code.rs`, `transcription.rs` | Markdown mis en forme, code en nuances d'encre, moments des enregistrements |
| `tableau.rs` | une feuille de calcul ou un csv, en colonnes |
| `toile.rs`, `tex.rs`, `formule.rs`, `figure.rs` | une page web mise en forme ; ses formules trouvées, composées ; ses dessins |
| `aide.rs`, `export.rs`, `memoire.rs` | l'aide à la requête et ce qui se dit à voix haute, l'export, ce qui est retenu |
| `ouverture.rs`, `illisibles.rs` | l'index qui ne s'ouvre pas ; pourquoi un document n'a pas pu être lu |
| `enregistrement.rs` | un enregistrement ou une vidéo lus dans la page |
| `fenetre.rs` | un document dans sa propre fenêtre, à côté |
| `etat.rs` | ce que l'application sait, et les gestes |
| `vue.rs`, `reglages.rs` | l'écran ; l'accueil et les réglages |
| `scan.rs` | la place des mots d'une page lue par Fouine, même scannée de travers |
| `surligne.rs` | retrouver sur la page les mots que le moteur a marqués, et le terme tapé dont chacun vient (sa couleur) |
| `theme.rs`, `planche.rs` | couleurs et caractères, couleurs de Noctalia ; l'identité « Planche » : dessins en caractères, signe selon l'état, jauge, filets |
| `textes.rs` | les textes de l'interface, traduits selon la langue du système |
| `sante.rs`, `carte.rs` | l'état de l'index (marche, pause, pannes) en données, puis à l'écran : ligne du bas, onglet Index |
| `racines.rs` | l'accueil, les dossiers, le dépôt d'un dossier, ce qui est sauté |
| `contenus.rs` | l'onglet Lecture : images, sons, langues, modèles, lecteurs à la fois |
| `systeme.rs` | liens `fouine://`, une seule instance, zone de notification, recherche rapide, notifications |
| `service.rs` | la mise à jour automatique : le service `fouined` de systemd ou de launchd ; où sont les programmes de Fouine |
| `touches.rs`, `macos.rs` | les raccourcis écrits comme la machine les écrit ; ce qui n'existe que sur un Mac |
| `apropos.rs` | l'assistant (MCP), À propos, `--self-test` |
| `guide.rs` | le guide (`docs/guide.md`, `docs/fr/guide.md`) dans sa fenêtre : F1 |

- **Mise à jour de l'index** : avec `fouined`, l'application ne lit rien elle-même. Dossiers, exclusions,
  passe et arrêt lui sont confiés, et `dossiers::suit` traduit l'état qu'il publie. Sans lui, elle fait
  une passe au lancement et après chaque changement (`dossiers::met_a_jour`). S'il arrive pendant cette
  passe, elle s'arrête et il prend la suite ; s'il disparaît, elle attend que systemd ait pu le
  relancer (40 s, 10 en mise au point), puis reprend.
- **Noms d'ailleurs** : six au plus, sous la liste, repliés ; dépliés d'eux-mêmes quand aucune page ne
  répond, et Entrée ouvre alors le premier. Ils viennent du démon, sinon du fichier de noms qu'il a
  laissé, sinon rien. Un filtre posé les cache.
- **Ouvrir** : `fouine_core::open`, partagé avec `fouine open`. Un enregistrement s'ouvre au moment du
  paragraphe où est le mot trouvé (mpv, VLC, Celluloid) ; chaque paragraphe transcrit commence par son
  moment, qu'un clic fait écouter ici.
- **Écouter** (`enregistrement.rs`) : le `Player` de Rune, donc GStreamer, créé au premier ▶ seulement.
  Il lui faut `gst-plugins-good` (mp3, m4a, mp4, mkv, avec `gst-libav`) et `gst-plugins-base` (ogg, opus),
  que le paquet installe ; sans eux (l'archive `dist.sh` sur une autre distribution) il échoue, ou se tait sans erreur (mp3) : après 8 s l'enregistrement s'ouvre dehors, et ce format y va
  d'office jusqu'à la fermeture de Fouine.
  Le paragraphe entendu est marqué et la page le suit ; défiler soi-même arrête le suivi. Un autre
  document, ou la fenêtre fermée ou cachée, arrête le son.
- **À côté** (`fenetre.rs`) : `Etat::ouvre_fenetre` montre un document dans une seconde fenêtre, qui a son
  `Etat`, ses fils de lecture et son dessinateur, rendus à la fermeture ; rien n'y cherche ni n'y écrit
  l'index. Elle partage la dernière page lue et les réglages, et envoie au carnet de la principale. Une
  fenêtre par document. Un rappel de la page passe par `fen.moi`, jamais par `poignee()`, qui est la
  principale.
- **Clavier** : Ctrl F (ou L, K) le champ ; Maj Ctrl F dans le seul document ouvert ; ↑ ↓ un document ; Entrée le passage suivant ; Alt ← et Alt → (ou les
  boutons de côté de la souris) le lieu d'avant et d'après ; Ctrl G, Maj
  Ctrl G le mot suivant ou précédent dans la page ; Ctrl D garder ; Ctrl B le carnet ; Ctrl I citer ;
  Maj Ctrl C copier le nom, la page et le lien `fouine://` ; Ctrl O ouvrir ; Ctrl Entrée le document à côté ; Ctrl E exporter ; Ctrl + − 0 la taille du texte ; Échap efface. La liste des
  documents est un seul arrêt de Tab (le document choisi) ; les flèches y emportent le focus. Chaque
  bouton dit sa touche au survol et au lecteur d'écran (`shortcut_hint`).
- **Pages dépliées** : le document choisi (clic, flèches, Entrée ; pas la frappe) montre sous lui les pages
  qui répondent, six autour de celle qu'on lit, puis toutes (`Moteur::pages`, un fil à part : 40 à 350 ms sur
  le grand index). Une réponse à une recherche dépassée est jetée. Les lignes de la liste se comptent donc par
  `Etat::a_la_ligne`, qui dit si c'est un document, une page ou la suite.
- **Un seul document** : Maj Ctrl F (`Etat::bascule_portee`), « Chercher dedans » ou le clic droit posent
  `Portee::Document` ; rien trouvé, la liste propose de chercher partout.
- **Où est le fichier** : le dossier qui le contient, ou le premier qui le distingue de ses homonymes de la
  liste (`resultats::ou`) ; le chemin entier au survol.
- **Une couleur par mot** : `surligne::Termes` dit de quel mot tapé vient un passage, traduction et faute
  comprises ; `Theme::surligneur_de` en donne la couleur. Le premier garde l'or. Le calcul se fait sur le
  fil du moteur, jamais au dessin.
- **Dossiers sous le champ** : `Reponse::dossiers`, tous les dossiers lus dans l'ordre où ils ont été
  choisis, avec leurs pages (sans mots, leurs documents) comptées sans le filtre de dossier. Huit au plus.
  Les comptes arrivent après les pages ; d'ici là, les précédents restent. Un clic n'en garde qu'un ; le
  panneau des filtres, lui, en cumule. Un seul dossier lu : pas de rangée.
- **Revenir** : `Etat::quitte` avant chaque saut, `Etat::revient` ensuite ; cinquante lieux, en mémoire
  seulement. Une page que la frappe ou les flèches n'ont fait que montrer n'y entre pas, tant qu'on ne l'a
  pas fait défiler.
- **Reprise** : `<base>.pages.json`, la dernière page lue des 500 derniers documents, par volume et
  chemin. Elle ne sert que sans page demandée ni trouvée. Écrite trois secondes après, et en quittant.
- **Carnet** : une note et un sujet par passage (`carnet.db`). Les copies suivent le sujet montré.
- **Lire les scans maintenant** : `Request::ReadScans`, offert quand le service répond, que le modèle est
  là et que les documents sont lus. Demandée, la lecture se montre et s'arrête ; d'elle-même, elle se tait.
- **Autre langue** : `SearchQuery::bilingual`, allumé d'office ; la ligne « Aussi cherché » l'éteint pour les
  mots tapés, Général pour de bon (`deux_langues` dans `<base>.app.json`).
- **Requête vide** : la liste de tous les documents (récents, par nom, par nombre de pages) ; un lien
  montre ceux que Fouine n'a pas pu lire, chacun avec sa raison dite en français.
- **Index qui ne s'ouvre pas** : un écran dit pourquoi (abîmé, occupé et par qui, trop récent, trop
  ancien, disque plein, illisible) et propose réessayer, refaire l'index, restaurer une sauvegarde
  voisine (l'ancien est mis de côté en `.corrupt-<date>`), montrer le fichier ou lancer `fouine doctor`.
- **Un programme, trois rôles** : `fouine-app __read` lit un document, `fouine-app __dessin` dessine
  un PDF, sinon c'est la fenêtre. Un dessinateur qui tombe est relancé ; une page qui le fait tomber
  deux fois reste blanche ; un PDF qui ne s'ouvre pas montre le texte de l'index.
- **Une couleur par mot** : `Theme::surligneur_de(rang du terme)`, l'or (ou l'accent) d'abord, puis quatre encres
  de même clarté, distinctes aussi pour un daltonien ; au-delà, elles se répètent. `Termes` rattache au
  terme tapé une phrase, un préfixe, une forme déclinée, une faute, une traduction. La page, l'en-tête
  (trois mots, puis le total) et la carte du livre (chaque trait partagé selon les comptes) s'en servent.
- **Tableaux** (`xlsx`, `xls`, `ods`, `csv`, `tsv`) : dessinés depuis le texte de l'index, une feuille par
  chapitre. Les colonnes sont mesurées sur toute la feuille, donc les mêmes à chaque page ; les nombres à
  droite. La première rangée de titres, s'il y en a une, est rappelée en haut de chaque page ; les numéros
  de rangée viennent au-delà de 40 rangées, les lettres quand il n'y a pas de titres. La valeur entière d'un
  nombre arrondi ne se montre que si c'est elle qu'on a cherchée. Une rangée est un seul texte, ses
  tabulations étirées : cellule par cellule, le défilement saccadait, et la copie rend la rangée telle quelle.
- **Pages web** (`html`, `htm`) : `fouine_extract::layout_of` relit le fichier et rend, page par page, le texte de
  l'index découpé en blocs (titres, listes, encadrés, tableaux, figures, images). Une page dont le texte n'est
  plus celui de l'index (fichier changé, pas encore relu) redevient une suite de paragraphes. La comparaison passe
  par `plain_letters`, comme l'index. L'index garde le TeX tel quel : la copie, le carnet et le serveur MCP le rendent
  exact ; la liste et le plan en montrent une version lisible (`tex::sans_tex`).
- **Formules** : composées par RaTeX avec les polices de KaTeX, remplies ici en image à l'encre du thème, gardées
  (3 000). Une formule refusée (macro, plus de 4 096 octets, 48 niveaux) reste en source. Un mot trouvé dedans la
  colore d'un bloc ; le nom d'une commande (`\sum`) n'est pas un mot. La ponctuation qui suit entre dans l'image.
- **Dessins et images** : remplis sur un fil à part, 24 gardés, toujours sur fond blanc. Le moteur SVG n'a qu'une police
  par texte : `figure::signes` change de police pour les indices et les flèches. Une image `data:` ou posée à
  côté du fichier s'affiche ; une image du web ne se demande jamais, et une image absente ne laisse rien.
- **Scans** : sous 100 caractères écrits, une page se surligne d'après `ocr_layout`, qui a la place de chaque
  mot à un tiers de lettre près. `scan.rs` la remet sur l'encre à l'affichage : sans la marge du détecteur, et
  suivant la pente d'une page scannée de travers, dont chaque ligne n'a qu'un rectangle droit. Les 3 % de
  lignes sans boîtes de mots (debout, surtout) n'ont que la leur. Un scan venu avec son propre texte se surligne
  là où son fichier le dit, fût-ce une demi-lettre à côté.
- **Réglages de la fenêtre** : `<base>.app.json`, à côté de l'index (`fouine.app.json`) : apparence,
  zone de notification, mise à jour à l'ouverture (allumée d'office, sans effet quand `fouined`
  tourne), surligneur et accent (or d'office, l'accent de Noctalia sur demande, quelles que soient les
  couleurs), recherche pendant la frappe (allumée d'office ; éteinte, Entrée cherche). Les réglages de lecture vont dans l'index (`fouine config`) ; une variable
  d'environnement qui en impose un le grise.
- **Mise à jour automatique** : la case de l'onglet Index lance `fouine daemon install` ou `uninstall`.
  Sans elle, l'index est mis à jour à l'ouverture de la fenêtre et à la demande.
- **Premier lancement** : le dossier personnel est coché d'office (caches, dépendances et secrets n'y
  sont jamais lus), puis Documents, Bureau, Téléchargements, décochés.
- **Identifiant** : `io.github.basedpolymer.fouine`, celui du paquet, pour la fenêtre (Wayland
  `app_id`), le lanceur et l'ouverture avec la session.
- **Une seule Fouine** par index : une seconde passe sa requête ou son lien à la première et s'en va.
  `fouine-app --quick` ouvre la petite fenêtre de recherche (à lier à une touche du bureau : le
  portail GlobalShortcuts existe, mais il demanderait à l'ouverture et laisserait une liaison derrière
  lui) ; `--background` démarre sans fenêtre, comme à la connexion ; `--self-test` vérifie
  l'installation dans un terminal. Les liens `fouine://` arrivent par `xdg-open` si le paquet déclare
  `MimeType=x-scheme-handler/fouine;` dans son `.desktop`.
- **Déposer un dossier** sur la fenêtre : sous un dossier lu, la recherche s'y restreint (filtre de son
  dossier lu, comme le Swift) ; ailleurs, l'onglet Dossiers demande avant de le lire ; sur cet onglet,
  il s'ajoute sans question.
- **Zone de notification** : une icône StatusNotifierItem (D-Bus) qui dit l'état de l'index ; tant
  qu'elle est là, fermer la fenêtre la cache. Les notifications passent par
  `org.freedesktop.Notifications` (`gdbus`).
- **Sans objet sous Linux** : mises à jour intégrées (le paquet s'en charge), installation de la
  commande et désinstallation (le paquet pose `fouine` et l'enlève ; l'index se supprime à la main,
  `fouine doctor` dit où il est), Raccourcis d'Apple (`fouine search --json` rend le même service).
- **Noctalia** : la palette communautaire si c'est elle qui sert, sinon les couleurs que Noctalia
  écrit pour GTK 4, relues à l'ouverture des réglages.

## Sur un Mac

- **Clavier** : Rune envoie ⌘ là où Linux envoie Ctrl (`Key::Command`), le code des gestes ne change donc pas. Le code et
  `fr.po` écrivent « Ctrl D », « Shift Ctrl F », « Return » ; `touches.rs` les récrit en ⌘D, ⇧⌘F, ↩ une fois, au
  chargement du catalogue (et `touches::indice` pour `shortcut_hint`). L'aide est ⌘?, F1 réglant la luminosité. Dans un
  champ, ⌥← va d'un mot à l'autre, comme partout ; ⌘[ et ⌘] reviennent et repartent de n'importe où.
- **Menus** (`macos::menus`) : chaque ligne rejoue la touche qu'elle montre, `keys_first` laisse la fenêtre devant la
  prendre d'abord. Édition, Fenêtre et le menu de l'application viennent de Rune, traduits par `set_labels`.
- **Langue** : celle des Réglages Système (ou celle choisie pour Fouine seule), jamais `LANG` ; `LANGUAGE=fr` force. Les
  séparateurs des nombres sont ceux que rend `NSLocale`, réglables à part de la langue.
- **Barre des menus** : une image modèle par famille d'état (`icones/barre-*.png`, tirées par `Packaging/macos/icones.py`),
  un clic déroule le menu. ⌥⌘F ouvre la recherche rapide de partout (`RegisterEventHotKey`, sans autorisation) ; une
  case de Général l'éteint.
- **Ouverture avec la session** : `SMAppService`, par un agent du paquet (`fouine.ouverture.plist`) qui lance
  `open --args --background` ; l'élément d'ouverture ordinaire ne porte pas d'argument et montrerait la fenêtre.
- **Dossiers protégés** (TCC) : Documents, Bureau, Téléchargements, disques externes font paraître la demande du système à
  leur première lecture, donc jamais dans le fil de la fenêtre. Un refus (EPERM, pas EACCES) se dit avec le chemin des
  Réglages Système et un bouton qui y mène.
- **Écouter** : AVFoundation. Ce qu'il ne lit pas (ogg, opus, mkv, webm, avi…) s'ouvre dehors d'emblée.
- **Guide** : `docs/guide-mac.md` et `docs/fr/guide-mac.md` remplacent les parties qui se disent autrement (`guide::mac`).
- **Paquet** : `Packaging/macos/bundle.sh <programmes> <sortie.app>`. Les programmes de Fouine y sont dans
  `Contents/Helpers`, jamais à côté de `Contents/MacOS/Fouine` : le disque ignore la casse. Un essai prend
  `FOUINE_ID=io.github.basedpolymer.fouine.essai`, qui ne déclare pas `fouine://`.
- **Fenêtre** : le champ de recherche est dans la barre de titre (`Titlebar`, `liste::haut`), les trois boutons à sa gauche ;
  les autres fenêtres gardent celle du système (`vue::TITREE`). Entièrement couverte, une fenêtre ne se redessine pas.
- **Mesures** (22/12/2026, i5 4 cœurs, Iris Plus, programme optimisé, machine chargée par des compilations) : fenêtre
  visible en 330 ms, 65 Mo à vide, 123 Mo après un PDF de 400 pages feuilleté, dessinateur 62 Mo ; 12 404 pages trouvées
  en 65 ms ; défilement d'un PDF à 3 ms de processeur par image au 95e centile.
- Noctalia, les greffons de GStreamer et la commande à lier à une touche ne se montrent pas.

## Langues

Le code écrit l'anglais ; `crates/fouine-app/textes/fr.po` (gettext) le traduit. La langue est celle du
système, lue comme gettext (`LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`) ; les nombres suivent la région
(`LC_NUMERIC`) : « 1 527 » en France même avec une interface anglaise. `LANGUAGE=fr fouine-app` force le
français. Dans le code : `t!("Settings")`, `t!("Remove {name}?", name = x)`, `tn!(n, "{n} page", "{n} pages")`,
`cle!("…")` pour une clé rangée dans une table. `cargo test -p fouine-app textes` refuse une clé non traduite,
une clé morte, un texte affiché sans `t!`, une lettre accentuée ou un guillemet hors d'une clé, une
apostrophe droite ou une espace ordinaire avant « : ; ? ! ».
Ajouter une langue : son `.po`, une ligne dans `textes.rs`.

## Voir sans écran

`fouine-app mots cherchés --realtime --snap a.png --at 3 --size 1600x900 --theme dark`, avec
`--script gestes.json` pour cliquer et taper :

    [{"t": 1, "type": "tap", "key": "citer"}, {"t": 2, "type": "key", "name": "d", "cmd": true}]

`key` est la clé donnée dans la vue (`.key("citer")`). `--tree arbre.json` écrit ce qui est affiché,
avec le nom que lira un lecteur d'écran (`label`). Le
presse-papiers est alors en mémoire, « Ouvrir » écrit la commande au lieu de la lancer, et un sélecteur de dossiers se répond par
`{"type": "file-dialog", "paths": ["/…"]}`. Toujours avec `FOUINE_DB` : la passe du lancement écrit.

## Identité « Planche »

Celle de `~/Projects/fouine-identite` (`INTEGRATION.md`) : gris neutres, noir, une seule encre (l'or), sauf les mots surlignés : une couleur chacun. `Theme::accent`
est l'encre en petit texte : le signe, les numéros `[1]` des résultats, la seconde couche des dessins.
- **Polices** : New Computer Modern 8.1.1 en graisse Book (GUST Font License), le dessin de Latin Modern au trait plus
  épais. `Tools/polices.py` en tire les OTF de `polices/`, réduits et renommés « Fouine Modern », avec licence et
  notice : sans pour l'interface, romain pour ce qui se lit, chasse fixe pour le code et les dessins ; une quatrième,
  de secours, porte les symboles (maths, flèches, ✓ ▶, indices et exposants). Deux graisses (400, 700). L'œil est
  petit : les corps sont d'un à deux points au-dessus de ceux d'une linéale d'écran.
- **Dessins** (`dessins/`, grille de 64 colonnes pour la chasse 0,525) : deux textes superposés, interligne égal au
  corps. En trame l'encre est posée sur le noir sans décalage ; en aplat (le colophon) elle passe dessous, décalée
  de 0,5 % : posée dessus, elle noyait le dessin. « Elle épie » : rien trouvé (« Fig. 0 »). « Elle bondit » : la
  passe (avec la jauge), l'index vide (« Fig. 1 »), le bandeau de l'accueil, « À propos ».
- **Signe** (`planche::Signe`) : dans le champ (`~~(__°>`, `?` rien trouvé, `x` erreur, `/\` la suite se charge),
  en bas à gauche et dans l'onglet Index (elle bondit pendant une passe, `^` deux minutes après, `z z` au repos, `x`
  quand un dossier réclame un geste), `[=]<°__)~~` dans le message d'une copie ou d'un export.
- **Icône** : la fouine en loupe, `Packaging/linux/icons/fouine.svg` et ses tirages `<N>.png`, posés par `install.sh` ; la fenêtre porte celle de 256 px.

## Mesurer

`cargo build --release -p fouine-app --features fouine-app/mesure`, puis `FOUINE_IMAGES=images.txt` :
une ligne par image dessinée (heure en ms, construction et envoi en ms) ; `RUNE_FRAME_LOG=détail.jsonl`
ajoute le détail de Rune (mise en page, formes des textes, envoi à la carte graphique) ;
`FOUINE_MARQUES=marques.txt` écrit les étapes du lancement, celles de Rune et celles de Fouine
(`fouine.*`), en ms depuis le début du processus. Ce qui doit rester vrai : l'index s'ouvre et la
première recherche part avant la boucle de Rune, la liste ne construit que ses lignes à l'écran, les pages d'un PDF se dessinent hors du
fil de la fenêtre (un processus à part) et reprennent l'image d'une page partie, une recherche dépassée
par la frappe n'est pas montrée.
