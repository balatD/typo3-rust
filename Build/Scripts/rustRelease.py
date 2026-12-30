#!/usr/bin/env python3
"""The parts of a release of TYPO3 Rust: what an archive contains, its licenses, and checks.

  rustRelease.py check-tag <tag>                  the tag is the version of Cargo.toml
  rustRelease.py licenses <file>                  the licenses of all crates in the program
  rustRelease.py files <directory> <html>          everything of an archive but the program (needs Docker);
                                                  <html> has the licenses of the library of Rust
  rustRelease.py check-program <program>          it contains no path of this machine
  rustRelease.py archive <files> <program> <target> <output directory>

docs/Building.md explains how a release is made.
"""

import argparse
import gzip
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RELEASE = ROOT / "Build/Release"
TARGETS = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-musl",
    "x86_64-unknown-linux-musl",
]

# composer:2 of 2026-12
COMPOSER = "composer@sha256:e9b7acaf51666397cca0df2e570b7e1bf01a3bb8154737244025b6e215baaa0e"

# Licenses of libraries that may be part of a program under GPL-3.0-or-later
ALLOWED = {
    "0BSD", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0",
    "CC0-1.0", "CDLA-Permissive-2.0", "GPL-2.0-or-later", "ISC", "LGPL-2.1-or-later",
    "LGPL-3.0-or-later", "MIT", "MIT-0", "Unicode-3.0", "Unlicense", "Zlib",
}
# Crates without the field "license": the file somebody has read, and what it is
READ = {
    ("webpki", "5b698ca13897be3afdb7174256fa1574f8c6892b8bea1a66dd6469d3fe27885a"): "ISC AND BSD-3-Clause",
}
# License texts that are only comments of a source file
IN_SOURCES = {
    "pcre2-sys": "upstream/src/pcre2_compile.c",
    "qrcodegen": "src/lib.rs",
}
# Crates without their license text: it is in Build/Release/crates, from the repository of the crate
FROM_REPOSITORY = {"grass_compiler"}
LICENSE_FILE = re.compile(r"(un)?licen[sc]e|copying|copyright|notice", re.IGNORECASE)

# What the program reads, and the crates for projects with their own Rust code
INCLUDED = [
    ".cargo/config.toml", "Cargo.lock", "Cargo.toml", "LICENSE.txt", "README.md", "composer.json",
    "composer.lock", "crates", "docs/*.md", "install.sh", "typo3/sysext",
]
EXCLUDED = [
    "crates/*/oracle/*", "crates/*/tests/*", "crates/server/demo/*.php", "crates/server/demo/Fixtures/*",
    "typo3/sysext/*/.gitattributes", "typo3/sysext/*/.gitignore",
    "typo3/sysext/*/Resources/Private/TypeScript/*", "typo3/sysext/*/Tests/*",
]
# The search in the documentation reads only text
DOCUMENTATION = re.compile(r"typo3/sysext/[^/]+/Documentation/")


def fail(message):
    sys.exit(f"rustRelease.py: {message}")


def run(*command):
    return subprocess.run(command, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def version():
    found = re.search(r'\[workspace\.package\][^\[]*?^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M | re.S)
    return found.group(1)


def check_tag(tag):
    if tag != f"v{version()}":
        fail(f"the tag {tag!r} is not v{version()}, the version in Cargo.toml")


def is_allowed(expression):
    """Whether one of the choices of an SPDX expression fits. AND binds stronger than OR."""
    tokens = re.findall(r"\(|\)|[^\s()/]+|/", expression)

    def either():
        fits = both()
        while tokens and tokens[0] in ("OR", "/"):
            tokens.pop(0)
            fits = both() or fits
        return fits

    def both():
        fits = one()
        while tokens and tokens[0] == "AND":
            tokens.pop(0)
            fits = one() and fits
        return fits

    def one():
        name = tokens.pop(0)
        if name == "(":
            fits = either()
            if not tokens or tokens.pop(0) != ")":
                raise ValueError(expression)
            return fits
        if tokens and tokens[0] == "WITH":
            name = " ".join([name, tokens.pop(0), tokens.pop(0)])
        return name in ALLOWED

    try:
        fits = either()
    except (IndexError, ValueError):
        return False
    return fits and not tokens


def packages():
    """The packages in the program for any of the targets, those that build it included."""
    used = {}
    for target in TARGETS:
        data = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target))
        known = {package["id"]: package for package in data["packages"]}
        nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
        todo = [key for key in nodes if known[key]["name"] == "typo3-cli"]
        seen = set(todo)
        while todo:
            for dependency in nodes[todo.pop()]["deps"]:
                key = dependency["pkg"]
                if key not in seen and any(kind["kind"] != "dev" for kind in dependency["dep_kinds"]):
                    seen.add(key)
                    todo.append(key)
        used |= {key: known[key] for key in seen}
    return sorted(used.values(), key=lambda package: (package["name"], package["version"]))


def license_texts(package, expression):
    if package["name"] in FROM_REPOSITORY:
        file = RELEASE / "crates" / f"{package['name']}.txt"
        return [("LICENSE", file.read_text())]
    directory = Path(package["manifest_path"]).parent
    texts = []
    for path in sorted(directory.rglob("*")):
        if path.is_file() and LICENSE_FILE.match(path.name) and path.suffix not in (".rs", ".c", ".h", ".py"):
            texts.append((str(path.relative_to(directory)), path.read_text(errors="replace")))
    if source := IN_SOURCES.get(package["name"]):
        comments = re.findall(r"/\*.*?\*/", (directory / source).read_text(), re.S)
        comment = next((comment for comment in comments if "Copyright" in comment), None)
        if not comment:
            fail(f"{package['name']}: no license in {source}")
        texts.append((source, comment))
    if not texts and "Apache-2.0" in re.split(r" OR |/", expression):
        texts.append(("Apache-2.0", (RELEASE / "Apache-2.0.txt").read_text()))
    return texts


def licenses(output):
    problems, listed, sections = [], [], []
    for package in packages():
        name = f"{package['name']} {package['version']}"
        expression = package["license"]
        if not expression and package["license_file"]:
            path = Path(package["manifest_path"]).parent / package["license_file"]
            expression = READ.get((package["name"], hashlib.sha256(path.read_bytes()).hexdigest()))
        if not expression:
            problems.append(f"{name} names no license")
            continue
        if not is_allowed(expression):
            problems.append(f"{name}: {expression} does not fit to GPL-3.0-or-later")
        if not package["source"]:
            continue
        texts = license_texts(package, expression)
        if not texts:
            problems.append(f"{name} has no license text")
        listed.append(f"{name}: {expression}")
        section = [f"{'=' * 100}\n{name}\n{expression}\n{package['repository'] or ''}"]
        if package["authors"]:
            section.append("Authors: " + ", ".join(package["authors"]))
        section += [f"--- {file}\n\n{text.strip()}" for file, text in texts]
        sections.append("\n\n".join(section))
    if problems:
        fail("\n  ".join(["licenses:", *problems]))
    head = (
        "The crates in the program typo3-rust and those that build it. libsqlite3-sys contains SQLite,\n"
        "which is in the public domain."
    )
    Path(output).write_text("\n\n".join([head, "\n".join(listed), *sections]) + "\n")
    print(f"{len(listed)} crates")


def php_licenses(vendor):
    """A line for each PHP package with its license and the file that has the text."""
    lines, problems = [], []
    for package in json.loads((vendor / "composer/installed.json").read_text())["packages"]:
        name = f"{package['name']} {package['version']}"
        directory = vendor / package["name"]
        texts = sorted(path.name for path in directory.iterdir() if LICENSE_FILE.match(path.name))
        # More than one license means a choice
        expression = " OR ".join(package.get("license", []))
        if not is_allowed(expression):
            problems.append(f"{name}: {expression or 'no license'} is not in the list")
        if not texts:
            problems.append(f"{name} has no license text")
        lines += [f"    {name}: {expression} (vendor/{package['name']}/{text})" for text in texts]
    if problems:
        fail("\n  ".join(["PHP packages:", *problems]))
    return "\n".join(lines)


def files(output, rust_licenses):
    output = Path(output)
    if output.exists():
        fail(f"{output} exists")
    # Only files of the commit, so that nothing else of this directory gets into an archive
    names = run("git", "ls-files", "-z", "--", *[f":(glob){path}" if "*" in path else path for path in INCLUDED],
                *[f":(exclude){path}" for path in EXCLUDED]).split("\0")
    # The demos have some pictures of the tests of TYPO3
    for content in (ROOT / "crates/server/demo/content").glob("*.json"):
        demo_files = json.loads(content.read_text())["files"].values()
        names += [file["source"] for file in demo_files if "source" in file and file["source"] not in names]
    for name in filter(None, names):
        if DOCUMENTATION.match(name) and not name.endswith(".rst"):
            continue
        source, target = ROOT / name, output / name
        if source.is_symlink():
            fail(f"{name} is a link")
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(source, target)
    # The PHP packages for `typo3-rust convert`, with the versions and commits of composer.lock.
    # Nothing of them runs here: neither scripts nor plugins.
    subprocess.run(
        ["docker", "run", "--rm", "--user", f"{os.getuid()}:{os.getgid()}", "--volume", f"{output.resolve()}:/app",
         "--env", "COMPOSER_ROOT_VERSION=14.3.13", "--env", "COMPOSER_HOME=/tmp/composer", COMPOSER,
         "install", "--quiet", "--no-dev", "--no-scripts", "--no-plugins", "--prefer-dist", "--ignore-platform-reqs"],
        check=True,
    )
    shutil.rmtree(output / "bin")
    for name in ["GPL-3.0.txt", "LGPL-3.0.txt"]:
        shutil.copy(RELEASE / name, output / name)
    commit = run("git", "rev-parse", "HEAD").strip()
    notice = (RELEASE / "NOTICE.txt").read_text()
    notice = notice.replace("@VERSION@", version()).replace("@COMMIT@", commit)
    (output / "NOTICE.txt").write_text(notice.replace("@PHP@", php_licenses(output / "vendor")))
    (output / "VERSION").write_text(f"v{version()}\n")
    shutil.copy(rust_licenses, output / "RUST-LIBRARY-LICENSES.html")
    licenses(output / "THIRD-PARTY-LICENSES.txt")


def check_program(program):
    content = Path(program).read_bytes()
    places = {str(ROOT), str(Path.home())} - {"/", "/root"}
    found = {place for place in places if place.encode() in content}
    found |= {match.decode(errors="replace") for match in re.findall(rb"/(?:Users|home)/[\w.-]+/[\w./-]*", content)}
    if found:
        fail("\n  ".join([f"{program} contains paths of the machine that built it:", *sorted(found)]))


def archive(directory, program, target, output):
    if target not in TARGETS:
        fail(f"unknown target {target}")
    name = f"typo3-rust-v{version()}-{target}"
    path = Path(output) / f"{name}.tar.gz"
    path.parent.mkdir(parents=True, exist_ok=True)
    time = int(run("git", "log", "-1", "--format=%ct"))
    members = {Path("typo3-rust"): Path(program)}
    members |= {file.relative_to(directory): file for file in Path(directory).rglob("*")}
    # The same input gives the same archive
    with path.open("wb") as raw, gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=time) as packed, \
            tarfile.open(fileobj=packed, mode="w", format=tarfile.GNU_FORMAT) as tar:
        for member, source in sorted(members.items()):
            entry = tar.gettarinfo(source, f"{name}/{member}")
            if not (entry.isdir() or entry.isreg()):
                fail(f"{source} is neither a file nor a directory")
            entry.uid = entry.gid = 0
            entry.uname = entry.gname = ""
            entry.mtime = time
            is_program = entry.isdir() or str(member) in ("typo3-rust", "install.sh")
            entry.mode = 0o755 if is_program else 0o644
            if entry.isreg():
                with source.open("rb") as content:
                    tar.addfile(entry, content)
            else:
                tar.addfile(entry)
    print(f"{path}: {path.stat().st_size / 1e6:.1f} MB")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(required=True)

    def command(name, function, *arguments):
        one = commands.add_parser(name)
        for argument in arguments:
            one.add_argument(argument)
        one.set_defaults(function=function)

    command("check-tag", check_tag, "tag")
    command("licenses", licenses, "output")
    command("files", files, "output", "rust_licenses")
    command("check-program", check_program, "program")
    command("archive", archive, "directory", "program", "target", "output")
    arguments = vars(parser.parse_args())
    arguments.pop("function")(**arguments)


if __name__ == "__main__":
    main()
