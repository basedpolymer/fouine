#!/bin/sh
# L'archive de Fouine pour Linux, `dist/fouine-<version>-linux-<arch>.tar.zst` : l'arbre `usr/` d'un
# paquet, à décompresser sous `/` ou sous un autre préfixe.
#
#   Packaging/linux/dist.sh [dossier des programmes construits]
#
# Sans argument, construit d'abord tout en release (plus de cinq minutes la première fois).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
built=${1:-}
if [ -z "$built" ]; then
    (cd "$repo" && cargo build --release --locked -p fouine-cli -p fouine-daemon -p fouine-app -p fouine-ocr -p fouine-speech)
    built=$repo/target/release
fi
version=$("$built/fouine" --version)
name=fouine-$version-linux-$(uname -m)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
"$here/install.sh" "$built" "$stage/$name" /usr >/dev/null
mkdir -p "$repo/dist"
tar --sort=name --owner=0 --group=0 --numeric-owner --zstd -C "$stage/$name" -cf "$repo/dist/$name.tar.zst" usr
echo "$repo/dist/$name.tar.zst"
