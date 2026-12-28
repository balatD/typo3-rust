#!/usr/bin/env bash

# Builds and runs all Rust tests, several test binaries at a time, then clippy; and checks
# that the tests left the checkout as it was.
#
# Usage: Build/Scripts/rustTest.sh [-d <systems>] [-j <jobs>] [-m <file>] [-C] [-- <cargo test selection>...]
#
#   -d  database systems besides SQLite, a list of mariadb,mysql,postgres; their servers are
#       started with Build/Scripts/rustDatabases.sh up
#   -j  test binaries at the same time (default: half of the processors)
#   -m  afterwards apply the mutations of this file one at a time and expect a test to fail;
#       a line is: <source file> <perl substitution> <package> <test binary>, separated by tabs
#   -C  without clippy
#
# The selection is given to cargo, for example: -- -p typo3-backend -p typo3-frontend.
# Without one the whole workspace is tested. Output of the test binaries: target/rust-test/.

set -uo pipefail

systems=""
jobs=$(( ($(getconf _NPROCESSORS_ONLN) + 1) / 2 ))
mutations=""
clippy=1
while getopts "d:j:m:C" option; do
    case "$option" in
        d) systems="$OPTARG" ;;
        j) jobs="$OPTARG" ;;
        m) mutations="$OPTARG" ;;
        C) clippy="" ;;
        *) exit 2 ;;
    esac
done
shift $((OPTIND - 1))
selection=("$@")
[ ${#selection[@]} -gt 0 ] || selection=(--workspace)

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root" || exit 1
logs="$root/target/rust-test"
rm -rf "$logs"
# var/ is missing in a fresh checkout, and a test creates it
mkdir -p "$logs" var
failed=0

if [ -n "$systems" ]; then
    # shellcheck disable=SC2086
    Build/Scripts/rustDatabases.sh up ${systems//,/ } || exit 1
    export TYPO3_RUST_TEST_DATABASES="$systems"
fi

# Prints "<package directory> <executable>" for every test binary of the arguments.
binaries() {
    cargo test "$@" --no-run --message-format=json 2>"$logs/build.log" | python3 -c '
import json, os, sys
for line in sys.stdin:
    message = json.loads(line) if line.startswith("{") else {}
    if message.get("executable") and message.get("profile", {}).get("test"):
        print(os.path.dirname(message["manifest_path"]), message["executable"])
'
    if [ "${PIPESTATUS[0]}" -ne 0 ]; then
        grep -aE -A12 '^(error|warning: unused)' "$logs/build.log" >&2
        return 1
    fi
}

# Runs one test binary in the directory of its package, as cargo does.
run_binary() {
    local directory="$1" executable="$2" log
    log="$logs/$(basename "$directory").$(basename "$executable").log"
    if ! (cd "$directory" && "$executable") >"$log" 2>&1; then
        echo "FAILED $log"
    fi
}
export -f run_binary
export logs

run_tests() {
    local list="$logs/binaries.txt"
    binaries "$@" >"$list" || return 1
    xargs -P "$jobs" -L 1 bash -c 'run_binary "$0" "$1"' <"$list" >"$logs/failed.txt"
    cargo test "$@" --doc >"$logs/doc.log" 2>&1 || echo "FAILED $logs/doc.log" >>"$logs/failed.txt"
    cat "$logs"/*.log | awk '/^test result/ { passed += $4; failures += $6; ignored += $8 }
        END { print "passed", passed + 0, "failed", failures + 0, "ignored", ignored + 0 }'
    if [ -n "$systems" ]; then
        # not run there, which is no pass
        echo "replays without a recording on a server: $(cat "$logs"/*.log | grep -ac 'not recorded on')"
        cat "$logs"/*.log | grep -a 'not recorded on' | sed -E 's/: not recorded on (.*)/ \1/' |
            awk '{ servers[$1] = servers[$1] " " $2 } END { for (name in servers) print "  " name ":" servers[name] }' | sort
    fi
    if [ -s "$logs/failed.txt" ]; then
        while read -r _ log; do
            echo "== $log"
            grep -aE -A30 '^(failures:|error)' "$log" | head -80
        done <"$logs/failed.txt"
        return 1
    fi
}

status_before="$(git status --porcelain)"
marker="$logs/.start"
touch "$marker"
sleep 1

start=$(date +%s)
run_tests "${selection[@]}" || failed=1
echo "tests: $(( $(date +%s) - start )) s"

# No test may write into the checkout: neither content nor times of files.
changed="$(find . \( -path ./target -o -path ./.git -o -path ./var -o -path ./typo3temp -o -path ./vendor -o -path ./.cache \) -prune -o -cnewer "$marker" -print)"
if [ -n "$changed" ] || [ "$status_before" != "$(git status --porcelain)" ]; then
    echo "the tests changed the checkout:"
    echo "$changed" | head -20
    git status --porcelain | head -20
    failed=1
fi

if [ -n "$clippy" ]; then
    cargo clippy "${selection[@]}" --all-targets 2>&1 | grep -aE '^(warning|error)' | sort | uniq -c | tee "$logs/clippy.txt"
    [ -s "$logs/clippy.txt" ] && failed=1
fi

if [ -n "$mutations" ]; then
    while IFS=$'\t' read -r file substitution package binary; do
        [ -n "$file" ] || continue
        echo "== $file: $substitution"
        perl -0pi -e "$substitution" "$file"
        if git diff --quiet -- "$file"; then
            echo "NOT APPLIED"
            failed=1
            continue
        fi
        # the output first: with pipefail a failing cargo would hide what grep found
        cargo test -p "$package" --test "$binary" >"$logs/mutation.log" 2>&1
        if ! grep -aE 'FAILED$|^error(\[|:)' "$logs/mutation.log"; then
            echo "SURVIVED"
            failed=1
        fi
        git checkout -q -- "$file"
    done <"$mutations"
fi

exit "$failed"
