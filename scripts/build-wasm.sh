#!/bin/sh
# Builds the browser side of Facile (the Rythme interpreter and the
# components' runtime) into crates/facile/assets/facile.wasm, which the
# `facile` binary serves at /_facile/facile.wasm.
# Needs: rustup target add wasm32-unknown-unknown
set -e
cd "$(dirname "$0")/.."
cargo build -p facile-client --target wasm32-unknown-unknown --profile wasm
target="${CARGO_TARGET_DIR:-target}"
cp "$target/wasm32-unknown-unknown/wasm/facile_client.wasm" crates/facile/assets/facile.wasm
# wasm-opt (binaryen), when installed, makes it smaller still.
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt -Os --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals \
    crates/facile/assets/facile.wasm -o crates/facile/assets/facile.wasm
fi
ls -l crates/facile/assets/facile.wasm

# The 3D module (crates/facile-scene: the scene, the renderer and the physics
# of Active), loaded only by the pages that have a `scene3d`: served at
# /_facile/scene.js and /_facile/scene.<hash>.wasm.
# Needs: cargo install wasm-bindgen-cli --version 0.2.130 --locked
# (the version of `wasm-bindgen` in Cargo.lock).
if ! command -v wasm-bindgen >/dev/null 2>&1; then
  echo "wasm-bindgen is not installed: the 3D module (scene.js, scene.wasm) is left as it is" >&2
  exit 0
fi
# A workspace of its own: Facile's does not carry its dependencies.
scene="${CARGO_TARGET_DIR:-crates/facile-scene/target}"
cargo build --manifest-path crates/facile-scene/Cargo.toml --target wasm32-unknown-unknown --profile wasm
out="$(mktemp -d)"
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section \
  --out-dir "$out" --out-name scene "$scene/wasm32-unknown-unknown/wasm/facile_scene.wasm"
cp "$out/scene.js" crates/facile/assets/scene.js
cp "$out/scene_bg.wasm" crates/facile/assets/scene.wasm
rm -rf "$out"
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt -Os --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals \
    --enable-reference-types crates/facile/assets/scene.wasm -o crates/facile/assets/scene.wasm
fi
ls -l crates/facile/assets/scene.js crates/facile/assets/scene.wasm
