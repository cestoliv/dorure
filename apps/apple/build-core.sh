#!/bin/bash
# Builds the Rust core for the Apple apps: DorureKit/DorureCoreFFI.xcframework and
# DorureKit/Sources/DorureCore. With --debug, the build is faster and the code slower.
set -euo pipefail

case "${1-}" in
  "") profile=release flags=(--release) ;;
  --debug) profile=debug flags=(--profile dev) ;;
  *) echo "usage: $0 [--debug]" >&2; exit 2 ;;
esac

# The generator finds uniffi.toml through the cargo workspace.
cd "$(dirname "$0")/../.."
kit=apps/apple/DorureKit
targets=(aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-darwin)
out=$(cargo metadata --locked --no-deps --format-version 1 | plutil -extract target_directory raw -)
work=$out/apple

rustup target add "${targets[@]}"

libraries=()
for target in "${targets[@]}"; do
  # Only here, because other builds would recompile the C code when these change.
  # Keep them equal to Package.swift and project.yml.
  IPHONEOS_DEPLOYMENT_TARGET=18.0 MACOSX_DEPLOYMENT_TARGET=15.0 \
    cargo rustc --locked -p dorure-core --lib --crate-type staticlib --features uniffi \
    "${flags[@]}" --target "$target"
  libraries+=(-library "$out/$target/$profile/libdorure_core.a" -headers "$work/headers")
done

rm -rf "$work"
mkdir -p "$work/headers" "$work/swift"
cargo run --locked -p dorure-core --features bindgen --bin uniffi-bindgen-swift -- \
  --swift-sources --headers --modulemap --module-name DorureCoreFFI \
  --modulemap-filename module.modulemap \
  "$out/aarch64-apple-darwin/$profile/libdorure_core.a" "$work/headers"
mv "$work"/headers/*.swift "$work/swift/"
xcodebuild -create-xcframework "${libraries[@]}" -output "$work/DorureCoreFFI.xcframework"

# Replaced only at the end, so a failed build leaves the last good one.
rm -rf "$kit/DorureCoreFFI.xcframework" "$kit/Sources/DorureCore"
mv "$work/DorureCoreFFI.xcframework" "$kit/"
mv "$work/swift" "$kit/Sources/DorureCore"
rm -rf "$work"
