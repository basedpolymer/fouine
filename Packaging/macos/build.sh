#!/bin/sh
# Construit les programmes de Fouine pour ce Mac, puis Fouine.app.
#
#   Packaging/macos/build.sh <sortie.app>
#
# FOUINE_PDFIUM : libpdfium.dylib (bblanchon/pdfium-binaries, la version de Packaging/linux/PKGBUILD). Demande cmake.
# Les variables de bundle.sh (FOUINE_ID, FOUINE_SIGNE…) passent telles quelles.
set -eu
app=${1:?usage: build.sh <sortie.app>}
: "${FOUINE_PDFIUM:?FOUINE_PDFIUM doit désigner libpdfium.dylib}"
depot=$(cd "$(dirname "$0")/../.." && pwd)
cd "$depot"
export MACOSX_DEPLOYMENT_TARGET=13.0
# transcribe-cpp vise sinon un Mac de 2012 (AVX seul). Tous ceux que macOS 13 accepte ont AVX2 et FMA : un tiers de
# cycles en moins par seconde de son.
[ "$(uname -m)" != x86_64 ] || export TRANSCRIBE_CMAKE_ARGS="-DGGML_AVX2=ON -DGGML_FMA=ON -DGGML_BMI2=ON"
# Les chemins de la machine qui construit, dont le nom de son compte, restent hors des programmes.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=/build" CXXFLAGS="${CXXFLAGS:-} -ffile-prefix-map=$HOME=/build"
# Le `rust-objcopy` de Rust 1.100 ne démarre pas sur un Mac Intel (libLLVM introuvable) : c'est `strip` qui allège.
export CARGO_PROFILE_RELEASE_STRIP=none
cargo build --release --locked -p fouine-app -p fouine-cli -p fouine-daemon -p fouine-ocr -p fouine-speech
bin=${CARGO_TARGET_DIR:-$depot/target}/release
leger=$(mktemp -d)
trap 'rm -rf "$leger"' EXIT
for p in fouine-app fouine fouined fouine-ocr fouine-speech; do cp "$bin/$p" "$leger/$p"; strip -S -x "$leger/$p" 2>/dev/null; done
"$depot/Packaging/macos/bundle.sh" "$leger" "$app"
