#!/bin/sh
# Fouine.app, depuis les programmes construits, signée de l'intérieur vers l'extérieur.
#
#   Packaging/macos/bundle.sh <dossier des programmes> <sortie.app>
#
# Les programmes : MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --release -p fouine-app -p fouine-cli -p fouine-daemon \
# -p fouine-ocr -p fouine-speech (sans la variable, ils ne s'ouvriraient que sur la version de macOS qui construit).
#
#   Contents/MacOS/Fouine                                     l'application (fouine-app)
#   Contents/Helpers/{fouine,fouined,fouine-ocr,fouine-speech}
#   Contents/Frameworks/libpdfium.dylib
#   Contents/Library/LaunchAgents/fouine.ouverture.plist      l'ouverture avec la session
#   Contents/Resources                                        icône, langues, licences, guides
#
# Jamais `fouine` à côté de `Fouine` : le disque d'un Mac ignore la casse, l'un écraserait l'autre. Et un programme
# posé dans Contents/MacOS prendrait l'identité de l'application, donc une seconde tuile dans le Dock.
#
#   FOUINE_ID        l'identifiant ; un autre que celui de Fouine fait un paquet d'ESSAI, qui ne déclare pas fouine://
#   FOUINE_LIEN=1    un paquet d'essai qui déclare quand même fouine://
#   FOUINE_SIGNE     l'identité de signature ; par défaut le « Developer ID Application » du trousseau, sinon « - »
#   FOUINE_PDFIUM    la bibliothèque PDFium ; par défaut à côté des programmes
#   HORODATAGE       --timestamp (exigé pour notariser) ou --timestamp=none (hors ligne, essais)
set -eu
usage="usage: bundle.sh <programmes> <sortie.app>"
bin=${1:?$usage}
app=${2:?$usage}
ici=$(cd "$(dirname "$0")" && pwd)
depot=$(cd "$ici/../.." && pwd)
officiel=io.github.basedpolymer.fouine
id=${FOUINE_ID:-$officiel}
pdfium=${FOUINE_PDFIUM:-$bin/libpdfium.dylib}
horodatage=${HORODATAGE:---timestamp}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$depot/Cargo.toml" | head -1)
construction=$(git -C "$depot" rev-list --count HEAD)

case $app in *.app) ;; *) echo "bundle.sh : la sortie doit finir par .app" >&2; exit 1 ;; esac
for p in fouine-app fouine fouined fouine-ocr fouine-speech; do
    [ -x "$bin/$p" ] || { echo "bundle.sh : $bin/$p manque (cargo build --release -p $p)" >&2; exit 1; }
done
[ -f "$pdfium" ] || { echo "bundle.sh : PDFium manque : $pdfium (FOUINE_PDFIUM)" >&2; exit 1; }

rm -rf "$app"
c=$app/Contents
mkdir -p "$c/MacOS" "$c/Helpers" "$c/Frameworks" "$c/Library/LaunchAgents" "$c/Resources/licenses" "$c/Resources/guides/fr"
install -m 755 "$bin/fouine-app" "$c/MacOS/Fouine"
for p in fouine fouined fouine-ocr fouine-speech; do install -m 755 "$bin/$p" "$c/Helpers/$p"; done
install -m 644 "$pdfium" "$c/Frameworks/libpdfium.dylib"
sed "s/@ID@/$id/" "$ici/ouverture.plist" > "$c/Library/LaunchAgents/fouine.ouverture.plist"
cp "$ici/Fouine.icns" "$c/Resources/"
cp -R "$ici/en.lproj" "$ici/fr.lproj" "$c/Resources/"
cp "$depot/LICENSE" "$depot/Packaging/linux/THIRD_PARTY_LICENSES.md" "$c/Resources/licenses/"
[ -f "$(dirname "$pdfium")/../LICENSE" ] && cp "$(dirname "$pdfium")/../LICENSE" "$c/Resources/licenses/pdfium.txt"
cp "$depot/docs/guide.md" "$depot/docs/guide-mac.md" "$c/Resources/guides/"
cp "$depot/docs/fr/guide.md" "$depot/docs/fr/guide-mac.md" "$c/Resources/guides/fr/"
printf 'APPL????' > "$c/PkgInfo"

cp "$ici/Info.plist" "$c/Info.plist"
plutil -replace CFBundleIdentifier -string "$id" "$c/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$c/Info.plist"
plutil -replace CFBundleVersion -string "$construction" "$c/Info.plist"
if [ "$id" != "$officiel" ]; then
    plutil -replace CFBundleDisplayName -string "Fouine (essai)" "$c/Info.plist"
    plutil -replace CFBundleURLTypes.0.CFBundleURLName -string "$id" "$c/Info.plist"
    [ "${FOUINE_LIEN:-}" = 1 ] || plutil -remove CFBundleURLTypes "$c/Info.plist"
fi
plutil -lint -s "$c/Info.plist" "$c/Library/LaunchAgents/fouine.ouverture.plist"

# Une bibliothèque de la machine qui construit manquerait partout ailleurs.
for f in "$c/MacOS/Fouine" "$c"/Helpers/*; do
    dehors=$(otool -L "$f" | tail -n +2 | awk '{print $1}' | grep -vE '^(/usr/lib/|/System/)' || true)
    [ -z "$dehors" ] || { echo "bundle.sh : ${f##*/} dépend de : $dehors" >&2; exit 1; }
done

if [ -z "${FOUINE_SIGNE:-}" ]; then
    FOUINE_SIGNE=$(security find-identity -v -p codesigning | sed -n 's/.*) \([0-9A-F]\{40\}\) "Developer ID Application.*/\1/p' | head -1)
    [ -n "$FOUINE_SIGNE" ] || FOUINE_SIGNE=-
fi
# Signées par la même équipe, l'application et PDFium s'acceptent : aucun droit à demander. Sans équipe (signature
# locale), le runtime durci refuserait la bibliothèque.
droits=$depot/Packaging/Fouine.entitlements
[ "$FOUINE_SIGNE" != - ] || { droits=$depot/Packaging/Fouine-adhoc.entitlements; horodatage=--timestamp=none; echo "bundle.sh : signature locale, ce paquet ne marche que sur ce Mac" >&2; }
signe() { codesign --force --options runtime "$horodatage" --sign "$FOUINE_SIGNE" "$@"; }
signe "$c/Frameworks/libpdfium.dylib"
for p in fouine fouined fouine-ocr fouine-speech; do signe --entitlements "$droits" -i "$id.$p" "$c/Helpers/$p"; done
signe --entitlements "$droits" "$app"
codesign --verify --strict --deep "$app"
echo "$app  $version ($construction)  $id"
