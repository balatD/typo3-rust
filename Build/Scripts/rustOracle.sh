#!/usr/bin/env bash

# Regenerates the oracle fixture of a Rust crate by running the crate's
# oracle/generate.php against the upstream PHP code in a php-cli container.
#
# Usage: Build/Scripts/rustOracle.sh <crate>

set -euo pipefail

crate="${1:?usage: $0 <crate>}"
root="$(cd "$(dirname "$0")/../.." && pwd)"

docker run --rm -v "$root":/app -w /app php:8.3-cli \
    php "crates/$crate/oracle/generate.php" "crates/$crate/tests/fixtures/oracle.json"
