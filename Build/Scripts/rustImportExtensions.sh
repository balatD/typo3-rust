#!/usr/bin/env bash

# A project with extensions for `typo3-rust import`: the project "mariadb" of rustImportProjects.sh with a
# sitepackage, georgringer/news and b13/container, and content that uses them.
#
# Usage: Build/Scripts/rustImportExtensions.sh build|remove
#
#   build   creates var/import-projects/extensions and serves it on http://127.0.0.1:13425.
#           Needs `rustImportProjects.sh build mariadb`; TYPO3_IMPORT_PROJECTS is its directory.
#   remove  deletes the project, its container and its database
#
# Then: IMPORT_PW=typo3rust-import typo3-rust import var/import-projects/extensions <new directory> \
#     --source-host 127.0.0.1 --source-port 13420 --source-user root --source-password-env IMPORT_PW

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
SOURCE="${TYPO3_IMPORT_PROJECTS:-$ROOT/var/import-projects}/mariadb"
PROJECT="$ROOT/var/import-projects/extensions"
SEED="$ROOT/Build/Scripts/import"
IMAGE="ghcr.io/typo3/core-testing-php82:1.15"
PREFIX="typo3-rust-import-"
# Only for these containers
PASSWORD="typo3rust-import"

sql() {
    docker exec -i -e MYSQL_PWD="$PASSWORD" "${PREFIX}db" "$@"
}

remove() {
    docker rm -f "${PREFIX}extensions" >/dev/null 2>&1 || true
    sql mariadb -uroot -e "DROP DATABASE IF EXISTS import_extensions"
    rm -rf "$PROJECT"
}

options=(--network "${PREFIX}net" --user "$(id -u):$(id -g)" -e XDEBUG_MODE=off
    -e IMPORT_DB_PASSWORD="$PASSWORD" -v "$PROJECT":/app -v "$SEED":/seed:ro)

case "${1:-}" in
    build)
        remove
        mkdir -p "$(dirname "$PROJECT")"
        cp -R "$SOURCE" "$PROJECT"
        sql mariadb -uroot -e "CREATE DATABASE import_extensions CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
        sql sh -c "mariadb-dump -uroot import_mariadb | mariadb -uroot import_extensions"
        for change in "import_mariadb/import_extensions config/system/settings.php" "13421/13425 config/sites/main/config.yaml"; do
            sed -i.bak "s/${change% *}/" "$PROJECT/${change#* }"
            rm "$PROJECT/${change#* }.bak"
        done
        docker run --rm --name "${PREFIX}run-extensions" "${options[@]}" -e HOME=/tmp -w /app "$IMAGE" sh /seed/extensions.sh
        docker run -d --name "${PREFIX}extensions" "${options[@]}" -p 127.0.0.1:13425:8080 -e PHP_CLI_SERVER_WORKERS=4 \
            -w /app/public "$IMAGE" php -S 0.0.0.0:8080 -t /app/public /seed/router.php >/dev/null
        echo "extensions http://127.0.0.1:13425"
        ;;
    remove) remove ;;
    *)
        echo "usage: $0 build|remove" >&2
        exit 2
        ;;
esac
