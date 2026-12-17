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

## Style

Commentaires en français, courts : le pourquoi, jamais l'historique ni le numéro de lot. Sortie de
la commande et messages d'erreur en anglais. Pas d'abstraction pour un seul usage, pas de trait
« pour les tests ». `cargo clippy --workspace --all-targets` sans avertissement.
Un test par comportement qui peut casser ; les tests n'écrivent jamais dans l'index réel
(`FOUINE_DB` ou un dossier temporaire).
