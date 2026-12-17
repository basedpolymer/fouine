# Fouine dans les lanceurs

Les deux n'appellent que la commande `fouine`, cherchée dans le PATH puis dans `~/.local/bin`, sinon à
l'endroit donné dans leurs réglages. Ils marchent sans le démon ; avec lui, les fichiers récents sortent aussi.

## Vicinae (`integrations/vicinae`)

Écrite pour Vicinae 0.31.2. Deux commandes : « Chercher dans mes documents » (passages à gauche, page à droite,
Entrée ouvre à la bonne page) et « Chercher un fichier de l'ordinateur ».

```sh
cd integrations/vicinae
bun install
bun run check    # compile dans build/, n'installe rien
bun test
bun run build    # INSTALLE dans ~/.local/share/vicinae/extensions/fouine
```

Commande de repli : dans Vicinae, « Manage fallback commands », cocher « Chercher dans mes documents ». Ce qui
était tapé y arrive tel quel. Pour l'enlever : supprimer le dossier `fouine` installé.

`"license": "MIT"` dans `package.json` est la seule valeur que `vici build` accepte.

## Noctalia (`integrations/noctalia/fouine`)

Écrit pour Noctalia 5.8.0 (greffons, niveau 24). Dans le lanceur : `/f énergie de Gibbs`. Les pages d'abord, puis
les fichiers trouvés par leur nom ; Entrée ouvre à la bonne page.

```sh
noctalia plugins lint integrations/noctalia/fouine    # vérifie, n'installe rien
mkdir -p ~/.local/share/noctalia/plugins
cp -r integrations/noctalia/fouine ~/.local/share/noctalia/plugins/    # INSTALLE
noctalia msg plugins enable basedpolymer/fouine
```
