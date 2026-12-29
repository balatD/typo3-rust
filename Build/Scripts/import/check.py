"""Imports a project of rustImportProjects.sh and compares it with the original.

Usage: python3 -I Build/Scripts/import/check.py <mariadb|sqlite|classic> [options of `typo3-rust import`]

The original must be the same before and after: every file with its content, mode and time, and the
checksums of all tables. Then the numbers of rows and the pages of both are compared. Needs
`rustImportProjects.sh up` and `cargo build -p typo3-cli`.
"""

import hashlib
import json
import os
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

ROOT = os.path.realpath(os.path.join(os.path.dirname(__file__), "../../.."))
PORTS = {"mariadb": 13421, "sqlite": 13422, "classic": 13423}
PASSWORD = "typo3rust-import"
LEFT_OUT = re.compile(r"^(cache_.*|be_sessions|fe_sessions|sys_lockedrecords|sys_file_processedfile)$")


def without_visits(name, database, work):
    """The new database without what the requests of the import to its pages wrote: the time of the last
    change of a page nobody had visited, and the files of extensions, whose paths Composer projects do not have."""
    copy = os.path.join(work, "compared.sqlite")
    shutil.copy(database, copy)
    connection = sqlite3.connect(copy)
    if name != "classic":
        connection.execute("DELETE FROM sys_file WHERE storage = 0 AND identifier LIKE '/typo3/sysext/%'")
        connection.execute("DELETE FROM sys_file_metadata WHERE file NOT IN (SELECT uid FROM sys_file)")
    if name == "sqlite":
        connection.execute("ATTACH ? AS old", (sqlite_file(name),))
        connection.execute("UPDATE pages SET SYS_LASTCHANGED = 0 WHERE uid IN (SELECT uid FROM old.pages WHERE SYS_LASTCHANGED = 0)")
    connection.commit()
    connection.close()
    return copy


def files(directory):
    """Every file with content, mode and time; what PHP itself writes while it answers is left out."""
    result = {}
    for path, directories, names in os.walk(directory):
        for name in names + directories:
            full = os.path.join(path, name)
            relative = os.path.relpath(full, directory)
            if relative.startswith(("var/cache", "var/log", "var/lock", "var/transient", "typo3temp")):
                continue
            data = os.lstat(full)
            content = b""
            if os.path.isfile(full) and not os.path.islink(full):
                with open(full, "rb") as file:
                    content = hashlib.sha256(file.read()).digest()
            result[relative] = (data.st_mode, data.st_mtime_ns, content)
    return result


def query(database, sql):
    command = ["docker", "exec", "-e", "MYSQL_PWD=" + PASSWORD, "typo3-rust-import-db", "mariadb", "-uroot", "-Nse", sql, database]
    return [line.split("\t") for line in subprocess.check_output(command, text=True).splitlines()]


def database(name):
    """Checksums and numbers of rows by table."""
    if name == "sqlite":
        return None, rows(sqlite_file(name))
    tables = [row[0] for row in query("import_" + name, "SHOW TABLES")]
    listed = ", ".join("`%s`" % table for table in tables if not LEFT_OUT.match(table))
    sums = query("import_" + name, "CHECKSUM TABLE " + listed)
    counts = {table: int(query("import_" + name, "SELECT COUNT(*) FROM `%s`" % table)[0][0]) for table in tables}
    return sums, counts


def sqlite_file(name):
    directory = os.path.join(ROOT, "var/import-projects", name, "var/sqlite")
    return os.path.join(directory, next(f for f in os.listdir(directory) if f.endswith(".sqlite")))


def rows(file):
    connection = sqlite3.connect("file:%s?mode=ro" % file, uri=True)
    tables = [row[0] for row in connection.execute("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")]
    return {table: connection.execute('SELECT COUNT(*) FROM "%s"' % table).fetchone()[0] for table in tables}


def content(file):
    """All rows with their types, by table; the columns in the order of their names."""
    connection = sqlite3.connect("file:%s?mode=ro" % file, uri=True)
    connection.row_factory = sqlite3.Row
    result = {}
    for table in rows(file):
        found = connection.execute('SELECT * FROM "%s"' % table)
        result[table] = sorted(repr(sorted((key, row[key]) for key in row.keys())) for row in found)
    return result


def require_free(port):
    """Another server on this port would answer instead of the imported project."""
    with socket.socket() as probe:
        if probe.connect_ex(("127.0.0.1", port)) == 0:
            sys.exit("port %d is taken" % port)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *arguments):
        return None


def get(port, host, path):
    request = urllib.request.Request("http://127.0.0.1:%d%s" % (port, path), headers={"Host": host})
    opener = urllib.request.build_opener(NoRedirect)
    try:
        response = opener.open(request, timeout=60)
    except urllib.error.HTTPError as error:
        response = error
    return response.status, response.headers.get("Location"), response.read().decode("utf-8", "replace")


def comparable(html):
    for pattern, replacement in [
        (r"\.(css|js|png|jpg|gif|svg|xsl)\?\d+", r".\1"),
        (r'/typo3temp/assets/[^"]+', "/typo3temp/assets/…"),
        (r'/_processed_/[^" ]+', "/_processed_/…"),
        (r"/_assets/[0-9a-f]{32}/", "/_assets/…/"),
        (r"/typo3/sysext/([a-z_]+)/Resources/Public/", "/_assets/…/"),
        (r"Request: [0-9a-f]{13}", "Request: …"),
        (r'nonce="[^"]+"', 'nonce="…"'),
        (r'(data-id=")[^"]+(" aria-hidden="true" id="[^"]+-)[^"-]+("[^>]+\]\[)[^\]]+', r"\1…\2…\3…"),
        (r'value="[^"]{40,}"', 'value="…"'),
        (r"\s+", " "),
    ]:
        html = re.sub(pattern, replacement, html)
    return html


def paths(name):
    """The recorded addresses, and those of all pages in the menus of the original."""
    with open(os.path.join(ROOT, "Build/Scripts/import/pages.txt")) as file:
        found = [line.split()[1] for line in file]
    for start in ["/"] + (["/styleguide-demo-193/"] if name != "classic" else []):
        _, _, body = get(PORTS[name], "127.0.0.1:%d" % PORTS[name], start)
        found += re.findall(r'href="(/[^"#?]*)"', body)
    if name != "classic":
        # The pages of the styleguide are in no menu
        sql = "SELECT slug FROM pages WHERE pid = 193 AND doktype = 1 AND sys_language_uid = 0"
        if name == "sqlite":
            slugs = [row[0] for row in sqlite3.connect("file:%s?mode=ro" % sqlite_file(name), uri=True).execute(sql)]
        else:
            slugs = [row[0] for row in query("import_" + name, sql)]
        found += ["/styleguide-demo-193" + slug for slug in slugs]
    unique = dict.fromkeys(found)
    return [path for path in unique if not re.search(r"\.(css|js|png|jpg|svg|ico)$", path)]


def main():
    name, options = sys.argv[1], sys.argv[2:]
    original = os.path.join(ROOT, "var/import-projects", name)
    addresses = paths(name)
    # The first visit writes the time of the last change into a page. Then both start with the same.
    for path in addresses:
        get(PORTS[name], "127.0.0.1:%d" % PORTS[name], path)
    console = "typo3/sysext/core/bin/typo3" if name == "classic" else "vendor/bin/typo3"
    subprocess.check_call(["docker", "exec", "typo3-rust-import-" + name, "php", "/app/" + console, "cache:flush"])
    before = files(original), database(name)
    work = tempfile.mkdtemp(prefix="typo3-rust-check-")
    environment = dict(os.environ, TYPO3_RUST_HOME=os.path.join(work, "home"), IMPORT_PW=PASSWORD)
    binary = os.path.join(ROOT, "target/debug/typo3-rust")
    server = None
    failed = False
    try:
        new = os.path.join(work, "new")
        command = [binary, "--json", "import", original, new, "--no-start"] + options
        if name != "sqlite" and "--dump" not in options:
            command += ["--source-host", "127.0.0.1", "--source-port", "13420"]
        start = time.time()
        result = subprocess.run(command, env=environment, capture_output=True, text=True)
        if result.returncode != 0:
            sys.exit("import failed: " + result.stderr + result.stdout)
        print("imported in %.1f s" % (time.time() - start))
        output = json.loads(result.stdout)
        text = result.stdout + result.stderr
        for secret in [PASSWORD, "mail-password-of-the-test"]:
            if secret in text:
                failed = True
                print("SECRET in the output")
        for finding in output["findings"]:
            print("  %-11s %-10s %s: %s" % (finding["severity"], finding["area"], finding["subject"], finding["detail"]))
        after = files(original), database(name)
        print("original unchanged:", before == after, "(%d files, %d tables)" % (len(before[0]), len(before[1][1])))
        failed |= before != after

        if "--database" not in options:
            compared = without_visits(name, os.path.join(new, "instance/database.sqlite"), work)
            new_rows = rows(compared)
            old_rows = before[1][1]
            different = {t: (n, new_rows.get(t)) for t, n in old_rows.items() if not LEFT_OUT.match(t) and new_rows.get(t) != n}
            print("rows: %d in %d tables, different: %s" % (sum(n for t, n in old_rows.items() if not LEFT_OUT.match(t)), len(old_rows), different))
            failed |= bool(different)

            if name == "sqlite":
                # The storage outside of the web directory has another path now
                old, now = content(sqlite_file(name)), content(compared)
                different = [t for t in old if not LEFT_OUT.match(t) and t != "sys_file_storage" and old[t] != now.get(t)]
                print("tables with other content:", different)
                failed |= bool(different)

        with open(os.path.join(new, "instance/typo3conf/system/additional.yaml"), "w") as file:
            file.write("- set: {path: [SYS, phpTimeZone], value: Europe/Berlin}\n")
        port = PORTS[name] + 100
        require_free(port)
        server = subprocess.Popen(
            [binary, "serve", "--instance", os.path.join(new, "instance"), "--listen", "127.0.0.1:%d" % port,
             "--extensions", os.path.join(new, "build/extensions")],
            env=environment, stdout=subprocess.DEVNULL, stderr=open(os.path.join(work, "server.log"), "w"))
        host = "127.0.0.1:%d" % PORTS[name]
        for _ in range(60):
            try:
                get(port, host, "/")
                break
            except OSError:
                time.sleep(0.5)
        equal = 0
        for path in addresses:
            old, now = get(PORTS[name], host, path), get(port, host, path)
            a, b = comparable(old[2]), comparable(now[2])
            if old[:2] == now[:2] and a == b:
                equal += 1
                continue
            at = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
            reason = b[at - 60 if at > 60 else 0:at + 160] if now[0] != 501 else re.sub("<[^>]+>", " ", b)[-160:]
            print("DIFFERENT %s: %s %s, now %s %s\n    old …%s\n    new …%s" % (path, old[0], old[1], now[0], now[1], a[max(0, at - 60):at + 160], reason))
        print("pages: %d of %d are equal" % (equal, len(addresses)))
    finally:
        if server:
            server.terminate()
            server.wait()
        shutil.rmtree(work, ignore_errors=True)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
