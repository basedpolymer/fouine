# Le guide de Fouine

Fouine lit les documents des dossiers que tu choisis, puis y retrouve n’importe quel mot, à la page.
Tout reste sur cet ordinateur, et aucun de tes fichiers n’est modifié.

## Premier lancement

Ton dossier personnel est coché d’office ; décoche-le pour ne lire que tes documents, choisis un autre
dossier, ou dépose des dossiers sur la fenêtre. Ce qui est caché, les caches, les dépendances de
projets, les clés et les mots de passe ne sont jamais lus, même dans un dossier choisi.

## Chercher

Tape quelques mots dans le champ du haut. La liste de gauche donne les documents et la page de chaque
passage ; la page elle-même s’ouvre à droite, les mots surlignés, chacun
de sa couleur. Au-dessus de la page, chaque mot dit combien de fois il y est ; un clic mène au prochain.

| Touche | Ce qu’elle fait |
|---|---|
| ↑ ↓ | document précédent ou suivant |
| Tab | contrôle suivant ; la liste des documents n’est qu’un arrêt, celui du document ouvert |
| Entrée | passage suivant (Maj Entrée : le précédent) |
| Page préc., Page suiv. | page précédente ou suivante |
| Alt ←, Alt → | revenir à ce que tu lisais avant un saut (un résultat, un chapitre, la carte, un lien), puis y retourner ; les boutons de côté de la souris font de même |
| Ctrl G | mot surligné suivant dans la page (Maj Ctrl G : le précédent) |
| Ctrl D | garder la phrase choisie, ou le passage, dans le carnet |
| Ctrl B | montrer le carnet |
| Ctrl I | la référence de la page, pour citer |
| Maj Ctrl C | copier le nom, la page et un lien qui ouvre Fouine à cette page |
| Ctrl O | ouvrir le document à cette page dans son application |
| Ctrl Entrée | montrer le document dans sa propre fenêtre, pour en lire un autre à côté |
| Ctrl E | exporter les résultats |
| Ctrl F | revenir au champ de recherche |
| Maj Ctrl F | chercher dans le document ouvert seulement ; encore, chercher partout |
| Ctrl + , Ctrl - , Ctrl 0 | agrandir, réduire, revenir à la taille normale |
| Échap | effacer la recherche ; sur un champ vide, retirer les filtres |
| Ctrl , | réglages |
| Ctrl W | fermer la fenêtre |
| Ctrl Q | quitter Fouine |
| F1 | ce guide |

Fouine cherche pendant que tu tapes ; dans Général, il peut attendre Entrée.

Choisis un document dans la liste : les pages qui répondent se déplient dessous. Un clic en ouvre une, et
**Les … pages** montre les autres. **Chercher dedans** limite la recherche à ce document, jusqu’à ce que
tu fermes l’étiquette posée dans le champ. Chaque mot cherché a sa couleur, dans la liste et sur la page.

Clic droit sur un résultat ou sur la page, ou touche Menu quand un résultat a le focus : l’ouvrir dans
son application, le montrer dans son dossier, chercher dedans, copier son lien ou son chemin. Un
résultat se glisse aussi vers une autre application.

Sous le champ, chaque dossier dit ce qu’il donne pour cette recherche : un clic ne garde que lui, un
second ramène les autres.

Quand Fouine connaît un terme dans l’autre langue, français ou anglais, il le cherche aussi et le dit
sous le champ. Un clic sur cette ligne ne cherche que tes mots ; Général l’éteint pour de bon.

Un document ouvert sans recherche s’ouvre à la dernière page que tu as lue.

Pour lire deux documents côte à côte, double-clique sur un résultat : il s’ouvre dans sa propre fenêtre,
à la même page et avec les mêmes mots surlignés, sans la liste. **Ctrl Entrée**, ou les deux feuilles en
haut de la page, le fait pour le document que tu lis. Les flèches et Espace la font défiler, Échap la
ferme ; fermer la fenêtre principale les ferme toutes.

Un enregistrement ou une vidéo se lit au-dessus de sa transcription : ▶ le lance, la barre s’y déplace,
et un clic sur un moment lit à partir de là. Le paragraphe que tu entends est marqué. Ce que Fouine ne
sait pas lire s’ouvre dans ton lecteur, au même moment.

Une page web (HTML) s’affiche mise en forme : titres, listes, tableaux, dessins, et ses formules comme dans
un livre. Ses images aussi, si elles sont dans la page ou rangées à côté d’elle : Fouine ne va rien
chercher sur le web. **Ouvrir** la montre dans ton navigateur.

Dépose sur la fenêtre un dossier que Fouine lit déjà : la recherche s’y restreint. Un dossier qu’il ne
lit pas : Fouine demande avant de le lire.

## Le carnet

Chaque passage gardé peut porter une note et un sujet : clique sur **Noter** ou **Donner un sujet** en
dessous. Entrée enregistre, Maj Entrée va à la ligne dans une note, Échap annule. Dès qu’un sujet
existe, les sujets paraissent en haut : un clic ne montre que ses passages, et ce que tu copies (Markdown
ou bibliographie) est ce qui est montré.

## L’index

La ligne du bas ne parle que s’il y a quelque chose à dire : l’index se met à jour (avec une barre et
Arrêter), ou quelque chose t’attend, comme un dossier sur un disque débranché. Un clic ouvre l’onglet
Index des réglages, qui dit ce que fait Fouine et ce que contient l’index.

**Mise à jour automatique.** Cochée, un petit service (`fouined`, lancé avec ta session) suit tes
dossiers même quand Fouine est fermé, en dernière priorité. Décochée, l’index se met à jour quand tu le
demandes et à chaque ouverture de Fouine (Général permet de l’éviter).

**Pages scannées.** Le service les lit quand l’ordinateur est au repos. **Lire les scans maintenant**,
dans l’onglet Index, n’attend pas ; on y voit les pages lues et le temps qui reste, et Arrêter remet le
reste à plus tard.

## Dossiers

L’onglet Dossiers liste ce que Fouine lit. Pour chaque dossier : le renommer (c’est le nom que donnent
les résultats et le filtre `dossier:`), le montrer dans le gestionnaire de fichiers, le retirer (tes
fichiers restent où ils sont), lire d’abord ses pages scannées, et dire quoi sauter : un nom de
fichier, un genre de fichier (`*.log`) ou un dossier (`Archives/`). Un fichier `.fouineignore` posé
dans un dossier est suivi lui aussi.

## Lecture

Les images, les fichiers son et vidéo, et ce qui s’y dit, se lisent si tu le veux. Les pages scannées et
la parole demandent un modèle de reconnaissance : installe-le depuis l’onglet Lecture, une fois ; il se
télécharge chez son éditeur et son empreinte est vérifiée. Rien d’autre ne passe jamais par le réseau.

## Zone de notification et recherche rapide

Avec **Garder Fouine dans la zone de notification**, une petite icône dit ce que fait l’index et permet
de chercher ou d’ouvrir Fouine ; fermer la fenêtre ne fait alors que la cacher. Pour chercher de
n’importe où, lie une touche de ton bureau à la commande `fouine-app --quick` : une petite fenêtre
s’ouvre, et Entrée ouvre Fouine sur tous les résultats.

## Liens et commande

Un lien `fouine://open?path=/a/b.pdf&page=3` ouvre un document à sa page ; `fouine://search?q=mots`
lance une recherche. La commande `fouine` fait tout depuis un terminal : `fouine search`,
`fouine status`, `fouine doctor`, `fouine help`.

## Ton assistant d’IA

L’onglet Assistant donne une demande à coller à ton assistant (Claude, Codex…) : elle installe le
serveur MCP de Fouine, qui ne fait que lire. Il ne modifie jamais l’index et ne livre jamais tes
fichiers.

## Quand quelque chose cloche

`fouine-app --self-test` vérifie, dans un terminal, que l’index s’ouvre, qu’une recherche répond et que
chaque programme dont Fouine a besoin est là. `fouine doctor` en dit plus sur les dossiers et l’index.
