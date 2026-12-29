#!/bin/sh
# Installs a release from a directory with the archives and SHA256SUMS, in a home directory of its
# own and without the checkout, and uses it: demo, pages, reload, search, snapshot, package.
#   Build/Scripts/rustReleaseSmoke.sh <directory of the archives>
# Needs curl, and python3 as a server unless TYPO3_RUST_RELEASES names one.

set -eu
here=$(cd "$(dirname "$0")/../.." && pwd -P)
archives=$1
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
server='' shown=''

finish() {
    status=$?
    [ ! -x "$work/bin/typo3-rust" ] || "$work/bin/typo3-rust" stop --all >/dev/null 2>&1 || true
    [ -z "$server" ] || kill "$server" 2>/dev/null || true
    [ -z "$shown" ] || kill "$shown" 2>/dev/null || true
    rm -rf "${work:?}"
    exit $status
}
trap finish EXIT
trap 'exit 130' INT TERM

if [ -z "${TYPO3_RUST_RELEASES:-}" ]; then
    version=$(sed -nE '1s/.*typo3-rust-(v[0-9.]+)-.*/\1/p' "$archives/SHA256SUMS")
    mkdir -p "$work/releases/latest/download" "$work/releases/download/$version"
    cp "$archives/SHA256SUMS" "$work/releases/latest/download/"
    cp "$archives"/*.tar.gz "$work/releases/download/$version/"
    python3 -m http.server 8790 --bind 127.0.0.1 --directory "$work/releases" >/dev/null 2>&1 &
    server=$!
    export TYPO3_RUST_RELEASES=http://127.0.0.1:8790
    curl -s -o /dev/null --retry 20 --retry-delay 1 --retry-connrefused $TYPO3_RUST_RELEASES/
fi

mkdir "$work/user"
cp "$here/install.sh" "$work/"
cd "$work/user"
export HOME="$work/user" TYPO3_RUST_HOME="$work/tool" TYPO3_RUST_BIN="$work/bin" NO_COLOR=1
# None of this may be needed
export CARGO=/nowhere/cargo CC=/nowhere/cc
unset CARGO_HOME RUSTUP_HOME || true
sh "$work/install.sh" --no-build
PATH=$work/bin:$PATH

ok() { echo "ok: $1"; }
# The page answers with 200 and has a text, within 30 seconds
page() {
    for _ in $(seq 30); do
        status=$(curl -s -o "$work/page" -w '%{http_code}' "$2") || true
        if [ "$status" = 200 ] && grep -q "$3" "$work/page"; then
            ok "$1"
            return
        fi
        sleep 1
    done
    echo "$1: status $status, or \"$3\" is missing" >&2
    exit 1
}

typo3-rust doctor --json >"$work/doctor"
grep -q "$work/tool/versions/v" "$work/doctor"
ok "doctor finds the installation"
typo3-rust new shop --content demo --port 8791 --yes >/dev/null 2>&1
page "start page" http://127.0.0.1:8791/ '<title>'
page "login page" http://127.0.0.1:8791/typo3/login 'typo3-login'
cd shop
typo3-rust snapshot --yes >/dev/null 2>&1
typo3-rust snapshot list --json >"$work/snapshots"
grep -q '"name"' "$work/snapshots"
ok "snapshot"

(
    cd ..
    typo3-rust new theme --extension sitepackage --port 8793 --yes >/dev/null 2>&1
    cd theme
    page "page of a sitepackage" http://127.0.0.1:8793/ '<title>'
    for template in $(find packages -name '*.html' -path '*/Pages/*'); do
        sed 's|<f:section name="Main">|&<p>changed on the fly</p>|' "$template" >"$work/template"
        cat "$work/template" >"$template"
    done
    page "page after a changed template" http://127.0.0.1:8793/ 'changed on the fly'
    typo3-rust stop theme >/dev/null 2>&1
)

{
    echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"smoke","version":"1"}}}'
    echo '{"jsonrpc":"2.0","method":"notifications/initialized"}'
    echo '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"docs_search","arguments":{"query":"scheduler garbage collection task"}}}'
    sleep 5
} | typo3-rust mcp >"$work/mcp"
grep -q 'typo3/sysext/scheduler/Documentation' "$work/mcp"
ok "MCP server searches the documentation"

typo3-rust stop shop >/dev/null 2>&1
if curl -s -o /dev/null http://127.0.0.1:8791/; then echo "the server still runs" >&2; exit 1; fi
ok "stop"
typo3-rust package --output "$work/package" >/dev/null 2>&1
"$work/package/typo3-rust" --listen 127.0.0.1:8792 >/dev/null 2>&1 &
shown=$!
page "page of the final package" http://127.0.0.1:8792/ '<title>'
