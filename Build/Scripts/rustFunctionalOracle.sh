#!/usr/bin/env bash

# Runs functional oracle tests (FunctionalTestCase below crates/*/oracle/) on a real TYPO3
# instance; each test writes the fixture its Rust counterpart reads.
#
# Usage: Build/Scripts/rustFunctionalOracle.sh [-d <systems>] [-i <version>] [-j <jobs>] <test file>...
#
#   -d  sqlite (default) or a list of mariadb,mysql,postgres
#   -i  one version of the system; without it the oldest and the newest supported one
#   -j  recordings at the same time (default 1)
#   -k  keep the fixtures: the SQLite recording goes to var/recordings/sqlite/, too
#
# On SQLite the fixtures in crates/<crate>/tests/fixtures/ are overwritten. On the other
# systems they stay as they are: the recording goes to var/recordings/<system>-<version>/,
# and Build/Scripts/rustRecordingDifferences.py stores what differs from the SQLite recording.

set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

# One recording: its directory below var/recordings ("-": the fixtures themselves) and the test file.
record() {
    local directory="$1" system="${1%%-*}" test_file="$2" crate target instances log status=0
    local server=(-d "$system")
    if [ "$directory" = "-" ]; then
        CI=true Build/Scripts/runTests.sh -b docker -s functional -d sqlite "$test_file"
        return
    fi
    [ "$system" = "sqlite" ] || server+=(-i "${directory#*-}")
    crate="$(echo "$test_file" | sed -E 's|^crates/([^/]+)/.*|\1|')"
    target="$root/var/recordings/$directory/crates/$crate/tests/fixtures"
    instances="$(mktemp -d "$root/var/recordings/instances.XXXXXX")"
    log="$root/var/recordings/$directory/$(basename "$test_file" .php).log"
    # runTests.sh may find a MySQL server that still restarts after its setup: one more attempt
    for _ in 1 2; do
        status=0
        CI=true CONTAINER_COMMON_PARAMS_CI="-v $target:$root/crates/$crate/tests/fixtures -v $instances:$root/typo3temp/var/tests" \
            Build/Scripts/runTests.sh -b docker -s functional "${server[@]}" "$test_file" >"$log" 2>&1 && break || status=$?
        # a deprecation that only this system reports is no failed recording
        if grep -aqE '^OK( \(|, but there were issues)' "$log"; then
            status=0
            break
        fi
        grep -aqE 'Connection refused|Can not connect' "$log" || break
    done
    rm -rf "$instances"
    if [ "$status" -eq 0 ]; then
        echo "recorded $directory $test_file"
    else
        echo "FAILED   $directory $test_file: $log"
    fi
    return "$status"
}

if [ "${1:-}" = "--one" ]; then
    record "$2" "$3"
    exit
fi

systems="sqlite"
version=""
jobs=1
keep=""
while getopts "d:i:j:k" option; do
    case "$option" in
        d) systems="${OPTARG//,/ }" ;;
        i) version="$OPTARG" ;;
        j) jobs="$OPTARG" ;;
        k) keep=1 ;;
        *) exit 2 ;;
    esac
done
shift $((OPTIND - 1))
[ $# -gt 0 ] || { sed -n '3,16p' "$0" >&2; exit 2; }

# The directories below var/recordings of a system.
directories() {
    case "$1" in
        sqlite) [ -n "$keep" ] && echo "sqlite" || echo "-" ;;
        mariadb) for one in ${version:-10.4 11.8}; do echo "mariadb-$one"; done ;;
        mysql) for one in ${version:-8.0 8.4}; do echo "mysql-$one"; done ;;
        postgres) for one in ${version:-10 18}; do echo "postgres-$one"; done ;;
        *) echo "unknown system $1" >&2; exit 2 ;;
    esac
}

mkdir -p "$root/var/recordings"
for test_file in "$@"; do
    for system in $systems; do
        for directory in $(directories "$system"); do
            # Oracles read fixtures of other oracles, so a recording starts with a copy.
            crate="$(echo "$test_file" | sed -E 's|^crates/([^/]+)/.*|\1|')"
            target="var/recordings/$directory/crates/$crate/tests/fixtures"
            if [ "$directory" != "-" ] && [ ! -d "$target" ]; then
                mkdir -p "$(dirname "$target")"
                cp -R "crates/$crate/tests/fixtures" "$target"
                touch "$target/.copied"
            fi
            echo "$directory $test_file"
        done
    done
done | xargs -P "$jobs" -L 1 "$0" --one
