#!/bin/sh
# Range Fouine pour Linux sous $DESTDIR$PREFIX, comme un paquet le ferait.
#
#   Packaging/linux/install.sh <dossier des programmes construits> [DESTDIR] [PREFIX]
#
# Le dossier des programmes est `target/release` d'un `cargo build --release -p fouine-cli
# -p fouine-daemon -p fouine-app -p fouine-ocr -p fouine-speech`. PDFium se prend dans
# FOUINE_PDFIUM, sinon dans ce dossier. Rien n'est écrit hors de DESTDIR.
set -eu

built=${1:?usage: install.sh <built programs folder> [DESTDIR] [PREFIX]}
destdir=${2:-${DESTDIR:-}}
prefix=${3:-/usr}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
id=io.github.basedpolymer.fouine
root=$destdir$prefix

pdfium=${FOUINE_PDFIUM:-$built/libpdfium.so}
for f in fouine fouined fouine-app fouine-ocr fouine-speech libwebgpu_dawn.so; do
    [ -e "$built/$f" ] || { echo "install.sh: $built/$f is missing" >&2; exit 1; }
done
[ -f "$pdfium" ] || { echo "install.sh: libpdfium.so is missing (set FOUINE_PDFIUM)" >&2; exit 1; }

# Les programmes, et à part ce qu'ils chargent : `fouine` cherche ses moteurs et PDFium dans ../lib/fouine.
install -Dm755 "$built/fouine" "$root/bin/fouine"
install -Dm755 "$built/fouined" "$root/bin/fouined"
install -Dm755 "$built/fouine-app" "$root/bin/fouine-app"
install -Dm755 "$built/fouine-ocr" "$root/lib/fouine/fouine-ocr"
install -Dm755 "$built/fouine-speech" "$root/lib/fouine/fouine-speech"
# `-L` : dans target/, Dawn est un lien vers le cache du téléchargement.
cp -L "$built/libwebgpu_dawn.so" "$root/lib/fouine/libwebgpu_dawn.so" && chmod 755 "$root/lib/fouine/libwebgpu_dawn.so"
install -Dm755 "$pdfium" "$root/lib/fouine/libpdfium.so"

# Le service de l'utilisateur : `systemctl --user enable --now fouined` (ou `fouine daemon install`).
install -d "$root/lib/systemd/user"
sed "s|@FOUINED@|$prefix/bin/fouined|" "$here/fouined.service" > "$root/lib/systemd/user/fouined.service"
chmod 644 "$root/lib/systemd/user/fouined.service"

install -Dm644 "$here/$id.desktop" "$root/share/applications/$id.desktop"
install -Dm644 "$here/$id.links.desktop" "$root/share/applications/$id.links.desktop"
version=$("$built/fouine" --version)
install -d "$root/share/metainfo"
sed "s|@VERSION@|$version|; s|@DATE@|$(date -u +%Y-%m-%d)|" "$here/$id.metainfo.xml" > "$root/share/metainfo/$id.metainfo.xml"
chmod 644 "$root/share/metainfo/$id.metainfo.xml"
# L'icône : la fouine en loupe, tirée de icons/fouine.svg (rsvg-convert -w <N>).
for n in 16 32 48 64 128 256 512; do
  install -Dm644 "$here/icons/$n.png" "$root/share/icons/hicolor/${n}x${n}/apps/$id.png"
done
install -Dm644 "$here/icons/fouine.svg" "$root/share/icons/hicolor/scalable/apps/$id.svg"

install -d "$root/share/bash-completion/completions" "$root/share/zsh/site-functions" "$root/share/fish/vendor_completions.d"
"$built/fouine" completions bash > "$root/share/bash-completion/completions/fouine"
"$built/fouine" completions zsh > "$root/share/zsh/site-functions/_fouine"
"$built/fouine" completions fish > "$root/share/fish/vendor_completions.d/fouine.fish"

install -Dm644 "$repo/LICENSE" "$root/share/licenses/fouine/LICENSE"
# Les notices des caisses liées sous Linux ; celles du dépôt sont celles du Mac.
install -Dm644 "$here/THIRD_PARTY_LICENSES.md" "$root/share/licenses/fouine/THIRD_PARTY_LICENSES.md"
# New Computer Modern, embarquée dans fouine-app : sa licence et sa notice suivent chaque copie.
install -Dm644 "$repo/crates/fouine-app/polices/GUST-FONT-LICENSE.txt" "$root/share/licenses/fouine/GUST-FONT-LICENSE.txt"
install -Dm644 "$repo/crates/fouine-app/polices/NOTICE-new-computer-modern.txt" "$root/share/licenses/fouine/NOTICE-new-computer-modern.txt"
[ -f "$(dirname "$pdfium")/../LICENSE" ] && install -Dm644 "$(dirname "$pdfium")/../LICENSE" "$root/share/licenses/fouine/PDFium-binaries.LICENSE"
echo "installed under $root"
