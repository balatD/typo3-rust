#!/usr/bin/env bash

# Database servers for the Rust tests: the oldest and the newest version of each system
# TYPO3 v14 supports, reachable only from this machine, data in memory.
#
# Usage: Build/Scripts/rustDatabases.sh up|down|status|clean [mariadb|mysql|postgres ...]
#
#   up      starts the servers and waits until they accept connections
#   down    removes them; only containers named typo3-rust-test-* are touched
#   status  lists them
#   clean   drops databases that tests left behind (named t3rt_*); not while tests run
#
# Without systems all three are meant. The tests reach them with
# TYPO3_RUST_TEST_DATABASES=mariadb,mysql,postgres; see docs/Building.md.

set -euo pipefail

PREFIX="typo3-rust-test-"
PASSWORD="typo3rust"
# system version port; the versions are the limits of Build/Scripts/runTests.sh
SERVERS="
mariadb 10.4 13310
mariadb 11.8 13311
mysql 8.0 13320
mysql 8.4 13321
postgres 10 13330
postgres 18 13331
"

command="${1:?usage: $0 up|down|status|clean [mariadb|mysql|postgres ...]}"
shift
systems="${*:-mariadb mysql postgres}"

selected() {
    echo "$SERVERS" | while read -r system version port; do
        [ -n "$system" ] || continue
        case " $systems " in *" $system "*) echo "$system $version $port" ;; esac
    done
}

running() {
    [ "$(docker inspect -f '{{.State.Running}}' "$1" 2>/dev/null)" = "true" ]
}

# Runs SQL in a server as its administrator and prints the bare result.
query() {
    local system="$1" name="$2" sql="$3" client
    case "$system" in
        postgres) docker exec -e PGPASSWORD="$PASSWORD" "$name" psql -h 127.0.0.1 -U typo3rust -d postgres -Atc "$sql" ;;
        *)
            client=mysql
            docker exec "$name" sh -c 'command -v mariadb' >/dev/null 2>&1 && client=mariadb
            docker exec -e MYSQL_PWD="$PASSWORD" "$name" "$client" -uroot -h127.0.0.1 -Nse "$sql"
            ;;
    esac
}

start() {
    local system="$1" version="$2" port="$3" name="${PREFIX}$1-$2" data
    if running "$name"; then
        return
    fi
    docker rm -f "$name" >/dev/null 2>&1 || true
    case "$system" in
        mariadb | mysql)
            docker run -d --name "$name" -p "127.0.0.1:${port}:3306" \
                -e MYSQL_ROOT_PASSWORD="$PASSWORD" -e MYSQL_ROOT_HOST=% \
                --tmpfs /var/lib/mysql/:rw,noexec,nosuid "docker.io/${system}:${version}" >/dev/null
            ;;
        postgres)
            # PostgreSQL 18 moved its data below /var/lib/postgresql/<major>
            data=/var/lib/postgresql/data
            [ "$version" -ge 18 ] && data=/var/lib/postgresql
            docker run -d --name "$name" -p "127.0.0.1:${port}:5432" \
                -e POSTGRES_USER=typo3rust -e POSTGRES_PASSWORD="$PASSWORD" \
                --tmpfs "${data}:rw,noexec,nosuid" "docker.io/postgres:${version}-alpine" \
                -c max_connections=300 >/dev/null
            ;;
    esac
}

wait_for() {
    local system="$1" name="${PREFIX}$1-$2"
    for _ in $(seq 1 120); do
        if query "$system" "$name" "SELECT 1" >/dev/null 2>&1; then
            return
        fi
        sleep 1
    done
    echo "$name did not start:" >&2
    docker logs --tail 20 "$name" >&2
    exit 1
}

case "$command" in
    up)
        selected | while read -r system version port; do start "$system" "$version" "$port"; done
        selected | while read -r system version port; do
            wait_for "$system" "$version"
            echo "${PREFIX}${system}-${version} 127.0.0.1:${port}"
        done
        ;;
    down)
        selected | while read -r system version port; do
            docker rm -f -v "${PREFIX}${system}-${version}" >/dev/null 2>&1 || true
        done
        ;;
    status)
        docker ps -a --filter "name=^${PREFIX}" --format '{{.Names}}\t{{.Status}}\t{{.Ports}}'
        ;;
    clean)
        selected | while read -r system version port; do
            name="${PREFIX}${system}-${version}"
            running "$name" || continue
            case "$system" in
                postgres) list="SELECT datname FROM pg_database WHERE datname LIKE 't3rt\\_%'" ;;
                *) list="SELECT schema_name FROM information_schema.schemata WHERE schema_name LIKE 't3rt\\_%'" ;;
            esac
            query "$system" "$name" "$list" | while read -r database; do
                query "$system" "$name" "DROP DATABASE $database" >/dev/null
                echo "$name: dropped $database"
            done
        done
        ;;
    *)
        echo "unknown command $command" >&2
        exit 2
        ;;
esac
