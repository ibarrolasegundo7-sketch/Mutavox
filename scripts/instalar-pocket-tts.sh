#!/bin/sh
# Compila Pocket TTS (Kyutai, licencia MIT), el programa que genera las voces
# clonadas, y lo deja donde Mutavox lo busca. Hace falta git, cargo, cmake y un
# compilador de C++. En una computadora modesta tarda media hora.
set -eu

version=796abfa0037a4172e9334566b3cfbf6df8eec240
destino="${XDG_DATA_HOME:-$HOME/.local/share}/mutavox"
trabajo="${XDG_CACHE_HOME:-$HOME/.cache}/mutavox/pocket-tts"

mkdir -p "$trabajo" "$destino"
cd "$trabajo"
[ -d .git ] || git init -q
git fetch -q --depth 1 https://github.com/kyutai-labs/pocket-tts.git "$version"
git checkout -q FETCH_HEAD

# Sin AVX2 el programa normal ni siquiera arranca.
if grep -qw avx2 /proc/cpuinfo; then cpu=x86-64-v3; else cpu=x86-64-v2; fi
[ "$(uname -m)" = x86_64 ] && export RUSTFLAGS="-C target-cpu=$cpu"

cd rust
CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
    cargo build --release --locked --target-dir "$trabajo/target"
install -m 755 "$trabajo/target/release/pocket-tts" "$destino/pocket-tts"
echo "Listo: $destino/pocket-tts"
echo "Podés borrar $trabajo si necesitás el espacio."
