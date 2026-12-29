#!/usr/bin/env bash
# Imports the recorded project with an installation from an archive, where neither the checkout nor PHP,
# Rust or a compiler is there, and looks at two pages. Nothing is read from the network.
#   Build/Scripts/import/archive.sh <archive of a release>
# In a container:
#   docker run --rm --network none -v "$PWD:/checkout:ro" debian:12 bash /checkout/Build/Scripts/import/archive.sh /checkout/dist/<archive>

set -euo pipefail
here=$(cd "$(dirname "$0")/../../.." && pwd -P)
archive=$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
program=''

finish() {
    status=$?
    [ -z "$program" ] || "$program" stop --all >/dev/null 2>&1 || true
    chmod -R u+w "$work/tool" 2>/dev/null || true
    rm -rf "${work:?}"
    exit $status
}
trap finish EXIT
trap 'exit 130' INT TERM

mkdir -p "$work/tool" "$work/user"
tar -xzf "$archive" -C "$work/tool"
cp -R "$here/crates/project/tests/fixtures/import" "$work/recorded"
cd "$work/user"
export HOME="$work/user" TYPO3_RUST_HOME="$work/home" NO_COLOR=1 CARGO=/nowhere/cargo
program=$(echo "$work"/tool/*/typo3-rust)
# An installation may belong to somebody else
chmod -R a-w "$work/tool"

"$program" --version
"$program" import "$work/recorded/classic" "$work/shop" --check --dump "$work/recorded/classic.sql.gz" >/dev/null
[ ! -e "$work/shop" ] || { echo "the check has written" >&2; exit 1; }
(cd "$work/recorded" && find . -type f -exec cksum {} + | sort) >"$work/before"
"$program" import "$work/recorded/classic" "$work/shop" --dump "$work/recorded/classic.sql.gz" --port 18099 --yes >"$work/output" 2>&1 || {
    cat "$work/output" >&2
    exit 1
}
(cd "$work/recorded" && find . -type f -exec cksum {} + | sort) >"$work/after"
cmp "$work/before" "$work/after"
echo "ok: imported, the original is unchanged"

# Bash asks for the pages, as such a container has no curl
page() {
    exec 3<>/dev/tcp/127.0.0.1/18099
    printf 'GET %s HTTP/1.1\r\nHost: 127.0.0.1:13423\r\nConnection: close\r\n\r\n' "$1" >&3
    cat <&3
}
for wanted in '/texts|5 €' '/files|_processed_\|Bild_mit' '/fileadmin/notes.txt|Notes'; do
    page "${wanted%%|*}" >"$work/page"
    grep -q "${wanted#*|}" "$work/page" || {
        echo "${wanted%%|*} is not right:" >&2
        head -c 600 "$work/page" >&2
        exit 1
    }
    echo "ok: ${wanted%%|*}"
done
