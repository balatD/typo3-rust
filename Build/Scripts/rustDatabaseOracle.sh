#!/usr/bin/env bash

# Records what TYPO3's database classes answer on every database system: runs
# crates/database/oracle/systems.php with the scenarios in crates/database/oracle/scenarios/
# against the services of Build/Scripts/rustDatabases.sh, which have to be up, and writes
# crates/database/tests/fixtures/systems/.
#
# Usage: Build/Scripts/rustDatabaseOracle.sh [<scenario> ...]

set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"

docker run --rm --add-host=host.docker.internal:host-gateway -v "$root":/app -w /app \
    -e ORACLE_DEBUG="${ORACLE_DEBUG:-}" ghcr.io/typo3/core-testing-php82:1.15 php crates/database/oracle/systems.php "$@"
