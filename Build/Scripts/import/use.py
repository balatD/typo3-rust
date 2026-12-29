"""Uses an imported project as people do on the first day, and looks whether the original notices.

Usage: python3 -I Build/Scripts/import/use.py <mariadb|sqlite|classic>

Logs in to the backend and the website with the passwords of the original (Argon2i, Argon2id and bcrypt, one
user with a second factor), saves a page, uploads, replaces and deletes files, changes files on the disk, and
compares the original before and after: every file, and the checksums of its tables. Needs
`rustImportProjects.sh up`, `cargo build -p typo3-cli` and GraphicsMagick.
"""

import base64
import hashlib
import hmac
import html
import http.cookiejar
import importlib.util
import json
import os
import re
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

SPEC = importlib.util.spec_from_file_location("check", os.path.join(os.path.dirname(os.path.abspath(__file__)), "check.py"))
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)

FAILED = []


def expect(name, is_right, detail=""):
    print(("ok      " if is_right else "FAILED  ") + name + ("" if is_right else ": " + str(detail)[:400]))
    if not is_right:
        FAILED.append(name)


class Browser:
    def __init__(self, port, host):
        self.base, self.host = "http://127.0.0.1:%d" % port, host
        self.cookies = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.cookies))

    def open(self, path, fields=None, files=None):
        body, headers = None, {"Host": self.host, "Referer": "http://%s/typo3/" % self.host}
        if files:
            boundary = "----typo3rust"
            parts = []
            for name, value in (fields or {}).items():
                parts.append('--%s\r\nContent-Disposition: form-data; name="%s"\r\n\r\n%s\r\n' % (boundary, name, value))
            body = "".join(parts).encode()
            for name, (filename, content) in files.items():
                body += ('--%s\r\nContent-Disposition: form-data; name="%s"; filename="%s"\r\nContent-Type: application/octet-stream\r\n\r\n' % (boundary, name, filename)).encode()
                body += content + b"\r\n"
            body += ("--%s--\r\n" % boundary).encode()
            headers["Content-Type"] = "multipart/form-data; boundary=" + boundary
        elif fields is not None:
            body = urllib.parse.urlencode(fields).encode()
        address = re.sub(r"^http://[^/]+", "", path)
        request = urllib.request.Request(self.base + address, data=body, headers=headers)
        try:
            response = self.opener.open(request, timeout=120)
        except urllib.error.HTTPError as error:
            response = error
        content = response.read()
        self.content = content
        return response.status, response.url, content.decode("utf-8", "replace")


def hidden(form):
    fields = {}
    for tag in re.findall(r"<input[^>]*>", form):
        attribute = {k: html.unescape(v) for k, v in re.findall(r'([\w-]+)="([^"]*)"', tag)}
        if attribute.get("type") == "hidden" and "name" in attribute:
            fields[attribute["name"]] = attribute.get("value", "")
    return fields


def backend(port, host, user, password):
    """The browser after the login form, with the page it got."""
    browser = Browser(port, host)
    _, _, page = browser.open("/typo3/login")
    fields = dict(hidden(page), username=user, userident=password)
    status, url, page = browser.open("/typo3/login?loginProvider=1433416747", fields)
    return browser, status, url, page


def is_inside(browser):
    status, url, page = browser.open("/typo3/main")
    return status == 200 and "/typo3/main" in url and "ajaxUrls" in page


def website(port, host, user, password):
    browser = Browser(port, host)
    _, _, page = browser.open("/login")
    form = re.search(r'<form target="_top".*?</form>', page, re.S).group(0)
    action = html.unescape(re.search(r'action="([^"]+)"', form).group(1))
    fields = dict(hidden(form), user=user, **{"pass": password, "submit": "Login"})
    browser.open(action, fields)
    return browser


def one_time_code(secret, now):
    key = base64.b32decode(secret)
    digest = hmac.new(key, struct.pack(">Q", int(now) // 30), hashlib.sha1).digest()
    offset = digest[-1] & 15
    return "%06d" % ((struct.unpack(">I", digest[offset:offset + 4])[0] & 0x7FFFFFFF) % 1000000)


def logins(port, host):
    for user, password in [("admin", "Import.2026x"), ("bcrypt", "Bcrypt.2026x")]:
        browser, status, url, _ = backend(port, host, user, password)
        expect("backend: %s with the old password" % user, is_inside(browser), (status, url))
        browser, _, _, _ = backend(port, host, user, "wrong")
        expect("backend: %s with a wrong password is refused" % user, not is_inside(browser))
    for user, password in [("member", "Member.2026x"), ("bcrypt", "Bcrypt.2026x")]:
        status, _, page = website(port, host, user, password).open("/members-only")
        expect("website: %s with the old password" % user, status == 200 and "For members." in page, status)
        status, _, page = website(port, host, user, "wrong").open("/members-only")
        expect("website: %s with a wrong password is refused" % user, status == 403 and "For members." not in page, status)

    browser, status, url, page = backend(port, host, "second", "Second.2026x")
    expect("backend: the second factor is asked for", "/auth/mfa" in url and 'name="totp"' in page, (status, url, page[-300:]))
    expect("backend: nobody is inside without it", not is_inside(browser))
    for code, is_right in [("000000", False), (one_time_code("JBSWY3DPEHPK3PXP", time.time()), True)]:
        browser, _, url, page = backend(port, host, "second", "Second.2026x")
        form = re.search(r"<form[^>]*>.*?</form>", page, re.S)
        form = form.group(0) if form else ""
        action = re.search(r'action="([^"]+)"', form)
        browser.open(html.unescape(action.group(1)) if action else url, dict(hidden(form), totp=code))
        expect("backend: second factor, %s code" % ("right" if is_right else "wrong"), is_inside(browser) == is_right, action)


def work(port, host, instance):
    browser, _, _, _ = backend(port, host, "admin", "Import.2026x")
    _, _, main = browser.open("/typo3/main")
    addresses = json.loads(re.search(r'"ajaxUrls":(\{.*?\})', main).group(1))
    records = html.unescape(re.search(r'href="([^"]*/module/content/records[^"]*)"', main).group(1))

    # A page gets another title
    _, _, body = browser.open(records + "&id=1")
    edit = [html.unescape(link) for link in re.findall(r'href="([^"]*/record/edit[^"]*)"', body)]
    edit = [link for link in edit if re.search(r"edit%5Bpages%5D%5B\d+%5D=edit|edit\[pages\]\[\d+\]=edit", link)]
    expect("the list of records has pages to edit", bool(edit), len(body))
    for link in edit:
        _, _, form = browser.open(link)
        if 'value="Files"' in form:
            break
    uid = re.search(r'name="data\[pages\]\[(\d+)\]\[title\]"', form).group(1)
    form = re.search(r'<form[^>]*name="editform".*</form>', form, re.S).group(0)
    fields = {name: value for name, value in hidden(form).items() if not name.startswith(("data[", "control["))}
    fields.update({"data[pages][%s][title]" % uid: "Files & more", "doSave": "1", "_savedok": "1"})
    action = html.unescape(re.search(r'action="([^"]+)"', form).group(1))
    status, _, _ = browser.open(action, fields)
    _, _, page = Browser(port, host).open("/files")
    expect("a page is saved and shown", "<title>Import test: Files &amp; more</title>" in page, (status, re.findall("<title>[^<]*", page)))

    # The picture of a storage is scaled down
    images = re.findall(r'<img[^>]*src="([^"]+)"', page)
    for image in images:
        status, _, _ = browser.open(image)
        content = browser.content
        is_picture = content[:2] == b"\xff\xd8" or content[:4] == b"\x89PNG"
        expect("a processed picture: " + image.split("?")[0], status == 200 and is_picture and "_processed_" in image, (status, content[:20]))
    expect("both pictures are on the page", len(images) == 2, images)

    # Upload, replace, delete
    process = addresses["file_process"]
    fileadmin = os.path.join(instance, "fileadmin")

    def upload(name, content, behaviour):
        fields = {"data[upload][1][target]": "1:/", "data[upload][1][data]": "1", "overwriteExistingFiles": behaviour}
        return browser.open(process, fields, {"upload_1": (name, content)})

    status, _, answer = upload("new.txt", b"uploaded", "cancel")
    path = os.path.join(fileadmin, "new.txt")
    expect("a file is uploaded", os.path.isfile(path) and open(path, "rb").read() == b"uploaded", (status, answer))
    status, _, answer = upload("notes.txt", b"other notes", "replace")
    path = os.path.join(fileadmin, "notes.txt")
    expect("a file of the original is replaced", open(path, "rb").read() == b"other notes", (status, answer))
    status, _, page = Browser(port, host).open("/fileadmin/notes.txt")
    expect("the replaced file is served", page == "other notes", (status, page))
    status, _, answer = browser.open(process, {"data[delete][0][data]": "1:/new.txt"})
    expect("a file is deleted", not os.path.exists(os.path.join(fileadmin, "new.txt")), (status, answer))
    status, _, answer = browser.open(process, {"data[delete][0][data]": "1:/notes.txt"})
    expect("a file that is in use is not deleted", os.path.exists(path) and "still used" in answer, (status, answer))


def on_the_disk(original, instance):
    """Clones share their blocks until one of them is written: also in place, not only by a new file."""
    web = original if original.endswith("classic") else os.path.join(original, "public")
    count = 0
    for storage in ["fileadmin", "media"]:
        for path, _, names in os.walk(os.path.join(instance, storage)):
            for name in names:
                full = os.path.join(path, name)
                old = os.path.join(web, os.path.relpath(full, instance))
                data = os.lstat(full)
                if not os.path.exists(old):
                    continue
                count += 1
                if os.path.islink(full) or data.st_nlink != 1 or data.st_ino == os.stat(old).st_ino:
                    expect("%s is an own file" % full, False)
                with open(full, "r+b") as file:
                    file.write(b"CHANGED HERE")
    expect("files are changed in place, none is a link", count > 0, count)


def main():
    name = sys.argv[1]
    original = os.path.join(check.ROOT, "var/import-projects", name)
    before = check.files(original), check.database(name)
    folder = tempfile.mkdtemp(prefix="typo3-rust-use-")
    environment = dict(os.environ, TYPO3_RUST_HOME=os.path.join(folder, "home"))
    binary = os.path.join(check.ROOT, "target/debug/typo3-rust")
    new = os.path.join(folder, "new")
    instance = os.path.join(new, "instance")
    server = None
    try:
        command = [binary, "--json", "import", original, new, "--no-start"]
        if name != "sqlite":
            command += ["--source-host", "127.0.0.1", "--source-port", "13420"]
        subprocess.run(command, env=environment, check=True, stdout=subprocess.DEVNULL)
        port, host = check.PORTS[name] + 200, "127.0.0.1:%d" % check.PORTS[name]
        check.require_free(port)
        server = subprocess.Popen(
            [binary, "serve", "--instance", instance, "--listen", "127.0.0.1:%d" % port, "--extensions", os.path.join(new, "build/extensions")],
            env=environment, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(120):
            try:
                Browser(port, host).open("/")
                break
            except OSError:
                time.sleep(0.5)
        logins(port, host)
        work(port, host, instance)
        on_the_disk(original, instance)
        after = check.files(original), check.database(name)
        changed = [path for path in before[0] if before[0][path] != after[0].get(path)] + [path for path in after[0] if path not in before[0]]
        expect("no file of the original changed (%d files)" % len(before[0]), not changed, changed)
        counts = [(table, count, after[1][1].get(table)) for table, count in before[1][1].items() if after[1][1].get(table) != count]
        sums = [old for old, new in zip(before[1][0] or [], after[1][0] or []) if old != new]
        expect("no table of the original changed", before[1] == after[1], (counts, sums))
    finally:
        if server:
            server.terminate()
            server.wait()
        shutil.rmtree(folder, ignore_errors=True)
    sys.exit(1 if FAILED else 0)


main()
