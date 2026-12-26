#!/usr/bin/env bash

# A PostgreSQL server with TLS for crates/database/tests/tls.rs, reachable only from this
# machine on port 13340, with a certificate for "localhost" of an authority made for it.
#
# Usage: Build/Scripts/rustDatabaseTls.sh up|down
#
# "up" prints the line to export: TYPO3_RUST_TEST_POSTGRES_TLS is the directory with ca.pem
# (the authority) and other-ca.pem (an authority the server does not have).

set -euo pipefail

name=typo3-rust-test-postgres-tls
directory="${TMPDIR:-/tmp}/typo3-rust-test-postgres-tls"

if [ "${1:-}" = "down" ]; then
    docker rm -f "$name" >/dev/null 2>&1 || true
    rm -rf "$directory"
    exit 0
fi
[ "${1:-}" = "up" ] || { echo "usage: $0 up|down" >&2; exit 1; }

docker rm -f "$name" >/dev/null 2>&1 || true
rm -rf "$directory"
mkdir -p "$directory"
cd "$directory"
for authority in ca other-ca; do
    openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj "/CN=$authority of typo3-rust tests" \
        -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign" \
        -keyout "$authority.key" -out "$authority.pem" 2>/dev/null
done
openssl req -newkey rsa:2048 -nodes -subj "/CN=localhost" -keyout server.key -out server.csr 2>/dev/null
printf 'subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n' > server.ext
openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 30 \
    -extfile server.ext -out server.crt 2>/dev/null
chmod 644 server.key

docker run -d --name "$name" -p 127.0.0.1:13340:5432 --tmpfs /var/lib/postgresql \
    -e POSTGRES_USER=typo3rust -e POSTGRES_PASSWORD=typo3rust -v "$directory":/certificates:ro \
    postgres:18-alpine sh -c 'cp /certificates/server.crt /certificates/server.key /tmp/ \
        && chown postgres /tmp/server.crt /tmp/server.key && chmod 600 /tmp/server.key \
        && exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=/tmp/server.crt -c ssl_key_file=/tmp/server.key' \
    >/dev/null
for _ in $(seq 1 60); do
    if docker exec "$name" pg_isready -q -U typo3rust 2>/dev/null; then
        # the entrypoint starts the server twice; wait for the second start
        sleep 2
        docker exec "$name" pg_isready -q -U typo3rust && break
    fi
    sleep 1
done
echo "export TYPO3_RUST_TEST_POSTGRES_TLS=$directory"
