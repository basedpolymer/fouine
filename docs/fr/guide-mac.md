## Dossiers

L’onglet Dossiers liste ce que Fouine lit. Pour chaque dossier : le renommer (c’est le nom que donnent
les résultats et le filtre `dossier:`), l’afficher dans le Finder, le retirer (tes fichiers restent où
ils sont), lire d’abord ses pages scannées, et dire quoi sauter : un nom de fichier, un genre de fichier
(`*.log`) ou un dossier (`Archives/`). Un fichier `.fouineignore` posé dans un dossier est suivi lui aussi.

macOS demande avant que Fouine lise Documents, Bureau, Téléchargements ou un disque externe. Refusé par
erreur ? Autorise-le dans Réglages Système › Confidentialité et sécurité › Fichiers et dossiers › Fouine.

## Lecture

Les images, les fichiers son et vidéo, et ce qui s’y dit, se lisent si tu le veux. macOS lit les pages
scannées de lui-même. La parole demande un modèle de reconnaissance : installe-le depuis l’onglet
Lecture, une fois ; il se télécharge chez son éditeur et son empreinte est vérifiée. Rien d’autre ne
passe jamais par le réseau.

## Barre des menus et recherche rapide

Avec **Garder Fouine dans la barre des menus**, une petite icône dit ce que fait l’index et permet de
chercher ou d’ouvrir Fouine ; fermer la fenêtre ne fait alors que la cacher. **⌥⌘F** ouvre une petite
fenêtre de recherche depuis n’importe quelle application, et Entrée ouvre Fouine sur tous les résultats.
Général éteint l’une ou l’autre.

## Liens et commande

Un lien `fouine://open?path=/a/b.pdf&page=3` ouvre un document à sa page ; `fouine://search?q=mots`
lance une recherche. La commande `fouine` fait tout depuis le Terminal : `fouine search`,
`fouine status`, `fouine doctor`, `fouine help`. Elle est dans l’application ; ceci la rend disponible
partout : `sudo ln -s /Applications/Fouine.app/Contents/Helpers/fouine /usr/local/bin/fouine`

## Quand quelque chose cloche

`/Applications/Fouine.app/Contents/MacOS/Fouine --self-test` vérifie, dans le Terminal, que l’index
s’ouvre, qu’une recherche répond et que chaque programme dont Fouine a besoin est là. `fouine doctor` en
dit plus sur les dossiers et l’index.
