# L'application (`crates/fouine-app`)

Rune, figé à un commit ; tout ce qui en dépend reste dans cette caisse.

| Fichier | Rôle |
|---|---|
| `moteur.rs` | les fils qui lisent l'index ; seule la dernière demande compte |
| `dossiers.rs` | le seul fil qui écrit : dossiers, exclusions, passe |
| `pdf.rs` | le dessin, dans un processus à part, et le calque des scans |
| `recherche.rs`, `resultats.rs`, `liste.rs` | le champ et ses filtres, les résultats par tranches, la colonne de gauche |
| `lecture.rs`, `page.rs`, `occurrences.rs` | la grande page, le plan, d'un mot trouvé au suivant |
| `markdown.rs`, `code.rs`, `transcription.rs` | Markdown mis en forme, code en nuances d'encre, moments des enregistrements |
| `aide.rs`, `export.rs`, `memoire.rs` | l'aide à la requête et ce qui se dit à voix haute, l'export, ce qui est retenu |
| `ouverture.rs`, `illisibles.rs` | l'index qui ne s'ouvre pas ; pourquoi un document n'a pas pu être lu |
| `etat.rs` | ce que l'application sait, et les gestes |
| `vue.rs`, `reglages.rs` | l'écran ; l'accueil et les réglages |
| `surligne.rs` | retrouver sur la page les mots que le moteur a marqués |
| `theme.rs` | couleurs et caractères ; couleurs de Noctalia |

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
  moment, qu'un clic fait écouter.
- **Clavier** : Ctrl F (ou L, K) le champ ; ↑ ↓ un document ; Entrée le passage suivant ; Ctrl G, Maj
  Ctrl G le mot suivant ou précédent dans la page ; Ctrl D garder ; Ctrl B le carnet ; Ctrl I citer ;
  Ctrl O ouvrir ; Ctrl E exporter ; Ctrl + − 0 la taille du texte ; Échap efface.
- **Requête vide** : la liste de tous les documents (récents, par nom, par nombre de pages) ; un lien
  montre ceux que Fouine n'a pas pu lire, chacun avec sa raison dite en français.
- **Index qui ne s'ouvre pas** : un écran dit pourquoi (abîmé, occupé et par qui, trop récent, trop
  ancien, disque plein, illisible) et propose réessayer, refaire l'index, restaurer une sauvegarde
  voisine (l'ancien est mis de côté en `.corrupt-<date>`), montrer le fichier ou lancer `fouine doctor`.
- **Un programme, trois rôles** : `fouine-app __read` lit un document, `fouine-app __dessin` dessine
  un PDF, sinon c'est la fenêtre. Un dessinateur qui tombe est relancé ; une page qui le fait tomber
  deux fois reste blanche ; un PDF qui ne s'ouvre pas montre le texte de l'index.
- **Scans** : sous 100 caractères écrits, une page se surligne d'après `ocr_layout`. La base ne donne
  que la boîte des lignes ; la place des mots y est estimée, à quelques lettres près.
- **Réglages de la fenêtre** : `<base>.app.json`, à côté de l'index (`fouine.app.json`).
- **Noctalia** : la palette communautaire si c'est elle qui sert, sinon les couleurs que Noctalia
  écrit pour GTK 4, relues à l'ouverture des réglages.

## Voir sans écran

`fouine-app mots cherchés --realtime --snap a.png --at 3 --size 1600x900 --theme dark`, avec
`--script gestes.json` pour cliquer et taper :

    [{"t": 1, "type": "tap", "key": "citer"}, {"t": 2, "type": "key", "name": "d", "cmd": true}]

`key` est la clé donnée dans la vue (`.key("citer")`). `--tree arbre.json` écrit ce qui est affiché,
avec le nom que lira un lecteur d'écran (`label`). Le
presse-papiers est alors en mémoire, « Ouvrir » écrit la commande au lieu de la lancer, et un sélecteur de dossiers se répond par
`{"type": "file-dialog", "paths": ["/…"]}`. Toujours avec `FOUINE_DB` : la passe du lancement écrit.

Polices sous licence OFL, dans `polices/`.
