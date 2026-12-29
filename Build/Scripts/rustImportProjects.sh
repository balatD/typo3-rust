#!/usr/bin/env bash

# Projects of TYPO3 (PHP) for the tests of `typo3-rust import`, made with Composer and with the
# archive of a release, in Docker and reachable only from this machine.
#
# Usage: Build/Scripts/rustImportProjects.sh build|up|down|remove|record [mariadb|sqlite|classic ...]
#
#   build   creates the projects in var/import-projects/<name> with content, and serves them
#   up      serves projects that were built
#   down    stops the servers; only containers named typo3-rust-import-* are touched
#   remove  down, and deletes the projects with their database
#   record  writes the files, the database and the pages of the project "classic" into
#           crates/project/tests/fixtures/import/, for the tests without Docker
#
#   mariadb  Composer, MariaDB      http://127.0.0.1:13421
#   sqlite   Composer, SQLite       http://127.0.0.1:13422
#   classic  release archive, MariaDB  http://127.0.0.1:13423
#   v13      Composer, TYPO3 13.4, SQLite, only when it is named; for the refusal of older versions
#
# TYPO3_IMPORT_VERSION is the version of TYPO3, 14.3.13 without it.

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PROJECTS="$ROOT/var/import-projects"
SEED="$ROOT/Build/Scripts/import"
VERSION="${TYPO3_IMPORT_VERSION:-14.3.13}"
PREFIX="typo3-rust-import-"
IMAGE="ghcr.io/typo3/core-testing-php82:1.15"
DATABASE="${PREFIX}db"
# Only for these containers
PASSWORD="typo3rust-import"

command="${1:?usage: $0 build|up|down|remove|record [mariadb|sqlite|classic ...]}"
shift
names="${*:-mariadb sqlite classic}"

port() {
    case "$1" in
        mariadb) echo 13421 ;;
        sqlite) echo 13422 ;;
        classic) echo 13423 ;;
        v13) echo 13425 ;;
        *)
            echo "unknown project $1" >&2
            exit 2
            ;;
    esac
}

web() {
    [ "$1" = classic ] && echo /app || echo /app/public
}

typo3() {
    [ "$1" = classic ] && echo typo3/sysext/core/bin/typo3 || echo vendor/bin/typo3
}

php() {
    local name="$1"
    shift
    docker run --rm --name "${PREFIX}run-$name" --network "${PREFIX}net" --user "$(id -u):$(id -g)" \
        -e HOME=/tmp -e XDEBUG_MODE=off -e IMPORT_DB_PASSWORD="$PASSWORD" \
        -v "$PROJECTS/$name":/app -v "$SEED":/seed:ro -w /app "$IMAGE" "$@"
}

database() {
    docker network inspect "${PREFIX}net" >/dev/null 2>&1 || docker network create "${PREFIX}net" >/dev/null
    case " $names " in *" mariadb "* | *" classic "*) ;; *) return ;; esac
    if [ "$(docker inspect -f '{{.State.Running}}' "$DATABASE" 2>/dev/null)" != "true" ]; then
        docker rm -f "$DATABASE" >/dev/null 2>&1 || true
        docker run -d --name "$DATABASE" --network "${PREFIX}net" -p 127.0.0.1:13420:3306 \
            -e MARIADB_ROOT_PASSWORD="$PASSWORD" -v "${PREFIX}db":/var/lib/mysql mariadb:11.8 >/dev/null
    fi
    for _ in $(seq 1 60); do
        sql "SELECT 1" >/dev/null 2>&1 && return
        sleep 1
    done
    echo "$DATABASE did not start" >&2
    exit 1
}

sql() {
    docker exec -e MYSQL_PWD="$PASSWORD" "$DATABASE" mariadb -uroot -h127.0.0.1 -Nse "$1"
}

serve() {
    local name="$1" port
    port="$(port "$name")"
    docker rm -f "$PREFIX$name" >/dev/null 2>&1 || true
    docker run -d --name "$PREFIX$name" --network "${PREFIX}net" --user "$(id -u):$(id -g)" \
        -p "127.0.0.1:$port:8080" -e XDEBUG_MODE=off -e IMPORT_DB_PASSWORD="$PASSWORD" -e PHP_CLI_SERVER_WORKERS=4 \
        -v "$PROJECTS/$name":/app -v "$SEED":/seed:ro -w "$(web "$name")" "$IMAGE" \
        php -S 0.0.0.0:8080 -t "$(web "$name")" /seed/router.php >/dev/null
    echo "$name http://127.0.0.1:$port"
}

build() {
    local name="$1" options
    if [ -e "$PROJECTS/$name" ]; then
        echo "$PROJECTS/$name exists, 'remove $name' deletes it" >&2
        exit 1
    fi
    mkdir -p "$PROJECTS/$name"
    if [ "$name" = classic ]; then
        php "$name" sh -c "curl -fsSL https://get.typo3.org/$VERSION -o /tmp/typo3.tar.gz && tar xzf /tmp/typo3.tar.gz --strip-components=1 -C /app"
    else
        [ "$name" = v13 ] && VERSION=13.4
        php "$name" sh /seed/composer.sh "$VERSION"
    fi
    options="--driver=sqlite"
    if [ "$name" != sqlite ] && [ "$name" != v13 ]; then
        sql "CREATE DATABASE import_$name CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
        options="--driver=mysqli --host=$DATABASE --port=3306 --dbname=import_$name --username=root --password=$PASSWORD"
    fi
    # shellcheck disable=SC2086
    php "$name" php "$(typo3 "$name")" setup --no-interaction --force $options --server-type=other \
        --admin-username=admin --admin-user-password=Import.2026x --admin-email=admin@example.com \
        --project-name="Import $name" --create-site="http://127.0.0.1:$(port "$name")/"
    php "$name" sh /seed/seed.sh "$name" "$(typo3 "$name")"
}

record() {
    local from="$PROJECTS/classic" to="$ROOT/crates/project/tests/fixtures/import" version file path
    rm -rf "$to"
    mkdir -p "$to/classic/typo3conf" "$to/pages"
    version=typo3/sysext/core/Classes/Information/Typo3Version.php
    mkdir -p "$to/classic/$(dirname "$version")"
    cp "$from/$version" "$to/classic/$version"
    cp "$from/typo3conf/PackageStates.php" "$to/classic/typo3conf/"
    cp -R "$from/typo3conf/system" "$from/typo3conf/sites" "$to/classic/typo3conf/"
    cp -Rp "$from/fileadmin" "$from/media" "$from/private-files" "$to/classic/"
    find "$to/classic" -type d \( -name _processed_ -o -name _temp_ \) -prune -exec rm -rf {} +
    docker exec -e MYSQL_PWD="$PASSWORD" "$DATABASE" mariadb-dump -uroot import_classic | gzip -9n >"$to/classic.sql.gz"
    while read -r file path; do
        curl -sS --max-redirs 0 -D "$to/pages/$file.head" -o "$to/pages/$file.html" "http://127.0.0.1:$(port classic)$path"
    done <"$SEED/pages.txt"
    # Only what the answers have in common on every machine
    for file in "$to"/pages/*.head; do
        grep -iE '^(HTTP|location|content-type)' "$file" | tr -d '\r' >"$file.new"
        mv "$file.new" "$file"
    done
}

case "$command" in
    record)
        record
        ;;
    build)
        database
        for name in $names; do
            build "$name"
            serve "$name"
        done
        ;;
    up)
        database
        for name in $names; do serve "$name"; done
        ;;
    down | remove)
        for name in $names; do
            port "$name" >/dev/null
            docker rm -f "$PREFIX$name" >/dev/null 2>&1 || true
            if [ "$command" = remove ]; then
                if [ "$name" != sqlite ] && [ "$name" != v13 ]; then sql "DROP DATABASE IF EXISTS import_$name" >/dev/null 2>&1 || true; fi
                rm -rf "${PROJECTS:?}/$name"
            fi
        done
        # The database serves two projects
        if [ -z "$(docker ps -q --filter "name=^${PREFIX}(mariadb|classic)\$")" ]; then
            docker rm -f "$DATABASE" >/dev/null 2>&1 || true
        fi
        ;;
    *)
        echo "unknown command $command" >&2
        exit 2
        ;;
esac
