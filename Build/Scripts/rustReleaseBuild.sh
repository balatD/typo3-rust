#!/bin/sh
# Builds the program of a release: optimized, without symbols and without paths of this machine.
#   Build/Scripts/rustReleaseBuild.sh <target>
# The result is <target directory>/<target>/release/typo3-rust.

set -eu
cd "$(dirname "$0")/../.."
target=$1
root=$(pwd -P)
cargo=${CARGO_HOME:-$HOME/.cargo}
separator=$(printf '\037')

export TYPO3_RUST_RELEASE=1
export CARGO_PROFILE_RELEASE_STRIP=symbols
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$root=typo3-rust${separator}--remap-path-prefix=$cargo=cargo"
export CFLAGS="-ffile-prefix-map=$root=typo3-rust -ffile-prefix-map=$cargo=cargo"
export MACOSX_DEPLOYMENT_TARGET=11.0
exec cargo build --release --locked -p typo3-cli --target "$target"
