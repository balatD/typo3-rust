#!/usr/bin/env bash

# Regenerates the oracle fixture of a Rust crate by running the crate's
# oracle/generate.php against the upstream PHP code in a php-cli container.
#
# Usage: Build/Scripts/rustOracle.sh <crate> [<name>]
#
# With a name, oracle/<name>.php writes tests/fixtures/<name>.json. PHP_IMAGE chooses another image,
# such as one with the extension intl.

set -euo pipefail

crate="${1:?usage: $0 <crate> [<name>]}"
script="${2:-generate}"
fixture="${2:-oracle}"
root="$(cd "$(dirname "$0")/../.." && pwd)"

docker run --rm -v "$root":/app -w /app "${PHP_IMAGE:-php:8.3-cli}" \
    php "crates/$crate/oracle/$script.php" "crates/$crate/tests/fixtures/$fixture.json"
