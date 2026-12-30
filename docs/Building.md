# Building and testing

[Back to the README](../README.md)

## Requirements

| Tool | Used for |
|---|---|
| Rust, edition 2024 (developed with 1.100) | building and testing the port |
| Docker, only for recordings, the other database systems and `typo3-rust convert` | installing the PHP packages and running the PHP original |
| GraphicsMagick or ImageMagick, optional | scaling images, found in `PATH`; without them the original files are shown |

There is no Cargo feature to choose and no database server to set up: SQLite is built in.
The other database systems are optional and run in Docker, see below.

## Build

```bash
cargo build --release -p typo3-cli                           # target/release/typo3-rust
Build/Scripts/runTests.sh -b docker -s composer -- install   # once: vendor/, needed by some tests
```

Use `--release` for the server, because password hashing is slow in debug builds.
The [demo server page](../crates/server/README.md) explains the demo instance and the options.

## Workspace

The Cargo workspace has 42 crates below `crates/`.

| Layer | Crates |
|---|---|
| PHP and base | `php`, `core`, `database`, `localization`, `mail` |
| Configuration | `configuration`, `schema`, `typoscript`, `expression-language`, `condition`, `site`, `routing` |
| Templates and HTML | `fluid`, `fluid-typo3`, `html`, `html-sanitizer`, `page-renderer` |
| Content | `page`, `resource`, `datahandler`, `authentication` |
| Extensions | `extbase`, `felogin`, `belog`, `beuser`, `form`, `redirects`, `scheduler`, `seo` |
| Extensions of others | `bootstrap-package` |
| Applications | `frontend`, `backend-utility`, `backend`, `server`, `dev-server` |

The PHP original stays in `typo3/sysext/`.

## Test

```bash
Build/Scripts/rustTest.sh                                   # everything: tests, clippy, checkout unchanged
Build/Scripts/rustTest.sh -C -- -p typo3-backend            # one crate, without clippy
Build/Scripts/rustTest.sh -d mariadb,mysql,postgres         # also on the database servers
cargo test -p typo3-backend --test backend_login            # one test binary, as usual
```

The tests replay recordings. They need the files in `vendor/`, but neither Docker nor PHP.

`rustTest.sh` builds all test binaries and runs several of them at the same time (`-j`), where
`cargo test` runs one after the other. Then it runs clippy and checks that no test changed a file
of the checkout or its modification time. Its exit code is 0 only when all of that holds. The
output of every test binary is in `target/rust-test/`. With `-m <file>` it afterwards applies
the mutations of the file one at a time and expects a test to fail for each: a line holds the
source file, a perl substitution, the package and the test binary, separated by tabs.

Tests are built with optimization (`[profile.test]` in `Cargo.toml`), because the replays run
thousands of requests; `cargo build` stays unoptimized.

No test writes into the checkout. Where a page shows the modification time of a file, as in
`backend.css?1797929237`, the replay names the recorded time in the table
`Environment::mtimes`, and the port reads it from there.

### Other database systems

```bash
Build/Scripts/rustDatabases.sh up        # MariaDB 10.4 and 11.8, MySQL 8.0 and 8.4, PostgreSQL 10 and 18
Build/Scripts/rustDatabases.sh status
Build/Scripts/rustDatabases.sh clean     # drops databases that tests left behind
Build/Scripts/rustDatabases.sh down      # removes the containers named typo3-rust-test-*
TYPO3_RUST_TEST_DATABASES=mariadb,mysql,postgres cargo test -p typo3-backend --test backend_login
```

The servers are the oldest and the newest version of each system TYPO3 v14 supports. They
listen on 127.0.0.1 only (ports 13310, 13311, 13320, 13321, 13330, 13331), keep their data in
memory and have throwaway passwords. Without `TYPO3_RUST_TEST_DATABASES` the tests run on
SQLite and need no Docker. With it, a replay also runs on both servers of each system named:
every scenario creates a database of its own (`t3rt_…`) and drops it afterwards, so suites
run at the same time. `crates/database/tests/services/mod.rs` is the one helper for that.

### Projects for the import

```bash
Build/Scripts/rustImportProjects.sh build                # three projects of TYPO3 in Docker, with content
python3 -I Build/Scripts/import/check.py mariadb         # imports one and compares it with the original
python3 -I Build/Scripts/import/use.py mariadb           # logs in, saves, uploads, deletes; the original must not notice
Build/Scripts/import/archive.sh <archive>                # imports the recording with an installation from an archive
Build/Scripts/rustImportProjects.sh record classic       # the recording for `cargo test -p typo3-project --test import`
Build/Scripts/rustImportExtensions.sh build              # the first with a sitepackage, news and container
Build/Scripts/rustImportProjects.sh remove               # the projects, their containers and database
```

They are made with Composer from packagist (`mariadb`, `sqlite`, and `v13` with TYPO3 13.4 when it is named) and from the archive of a release (`classic`),
and lie in `var/import-projects/`. The check compares every file and table of the original before and
after the import, then the rows and the pages of both.

## Make a release

The version is `version` in `[workspace.package]` of `Cargo.toml`, and the tag is the same with a `v`: `v0.1.0`.
The tags of TYPO3 (`v14.3.13`) are not versions of the port and start nothing. From version 1.0 on the
pattern of the tags in [release.yml](../.github/workflows/release.yml) has to be extended.

1. Set the version in `Cargo.toml`, run `cargo check` for `Cargo.lock`, run `Build/Scripts/rustTest.sh` and commit to `main`.
2. When `Cargo.lock` has new crates, check their licenses: `Build/Scripts/rustRelease.py files /tmp/files <COPYRIGHT-library.html of the
   Rust toolchain>`. A crate without its license text gets it in `Build/Release/crates/`.
   Optional: start the workflow "Release" by hand on GitHub. It builds and tries everything and publishes nothing.
3. Tag this commit and push the tag:

   ```bash
   git tag -a v0.1.0 -m "TYPO3 Rust 0.1.0"
   git push origin v0.1.0
   ```

4. The workflow builds the four programs, packs the archives, installs and uses them on macOS, Ubuntu, Debian 11 and
   Alpine, attests them and leaves a **draft** under "Releases".
5. Look at the draft: four archives and `SHA256SUMS`. Write the notes, then publish it as latest release. From this moment
   `install.sh` and `self update` install it.

A release with a mistake is not changed. Delete it on GitHub, so that the one before is the latest again, and publish a new
version. Who has the bad one goes back with `typo3-rust self update`.

| Script | What it does |
|---|---|
| `Build/Scripts/rustReleaseBuild.sh <target>` | builds the program without symbols and without paths of the machine |
| `Build/Scripts/rustRelease.py` | the files of an archive, the licenses of all crates, the check for paths, the archive |
| `Build/Scripts/rustReleaseSmoke.sh <directory>` | installs the archives of a directory from a local web server and uses them |

The program for Linux is linked against musl, so it needs no library of the system:

```bash
docker run --rm -v "$PWD:/typo3-rust" -w /typo3-rust rust:1.100-alpine3.23 sh -c \
  'apk add build-base cmake linux-headers perl && Build/Scripts/rustReleaseBuild.sh aarch64-unknown-linux-musl'
```

An archive has the layout of a checkout with only what the program reads: `typo3/sysext` without tests and TypeScript,
the crates without tests, the text of the documentation, and the PHP packages for `typo3-rust convert`. A new crate whose
license does not fit to GPL-3.0-or-later, or that has no license text, fails the build. The list of licenses that fit is in
`rustRelease.py`.

## How the comparison works

1. A PHP test, called an oracle, runs the original TYPO3 in Docker and records its answers.
2. A Rust test sends the same input to the port and compares the results: status, headers, body,
   and where data is written also the database and the files.
3. To prove that a test can fail, the port is broken on purpose once.

```bash
Build/Scripts/rustOracle.sh typoscript                                                     # single functions
Build/Scripts/rustFunctionalOracle.sh crates/backend/oracle/LinkBrowserOracleTest.php      # whole requests
```

Recording overwrites the fixtures in `crates/<crate>/tests/fixtures/`.

### Recordings of the other database systems

```bash
Build/Scripts/rustFunctionalOracle.sh -j 3 -d sqlite,mariadb,mysql,postgres crates/backend/oracle/BackendLoginOracleTest.php
Build/Scripts/rustRecordingDifferences.py report    # what differs, and what was set aside as random or time
Build/Scripts/rustRecordingDifferences.py store     # writes <fixture>.systems.json
```

The fixture stays the SQLite recording. The other systems record into
`var/recordings/<system>-<version>/` (`-i <version>` for one version, `-j` for several
recordings at the same time). `store` writes `<fixture>.systems.json` beside the fixture: the
servers the recording holds for and, as changes of the SQLite recording, what a server answers
differently. The `CREATE` statements of a server are stored once per set of extensions in
`crates/schema/tests/fixtures/systems/<system>-<version>/`. SQLite has to be recorded in the
same run, because times of files and of the clock are part of a recording.

Two recordings never agree in tokens, password hashes and times. `store` sets such values
aside where both sides have a value of the same shape at the same place, and keeps the value
of the SQLite recording. A wrong guess therefore shows as a failing replay on that system; the
comparison itself is never weaker. On systems other than SQLite the rows of a table are
compared in the order of their `uid`, because only SQLite returns rows as they were created.
