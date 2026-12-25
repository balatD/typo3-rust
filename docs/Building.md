# Building and testing

[Back to the README](../README.md)

## Requirements

| Tool | Used for |
|---|---|
| Rust, edition 2024 (developed with 1.100) | building and testing the port |
| Docker, only for recordings and `typo3-rust convert` | installing the PHP packages and running the PHP original |
| GraphicsMagick or ImageMagick, optional | scaling images, found in `PATH`; without them the original files are shown |

There is no Cargo feature to choose and no database server to set up: SQLite is built in.

## Build

```bash
cargo build --release -p typo3-cli                           # target/release/typo3-rust
Build/Scripts/runTests.sh -b docker -s composer -- install   # once: vendor/, needed by some tests
```

Use `--release` for the server, because password hashing is slow in debug builds.
The [demo server page](../crates/server/README.md) explains the demo instance and the options.

## Workspace

The Cargo workspace has 30 crates below `crates/`.

| Layer | Crates |
|---|---|
| PHP and base | `php`, `core`, `database`, `localization`, `mail` |
| Configuration | `configuration`, `schema`, `typoscript`, `expression-language`, `condition`, `site`, `routing` |
| Templates and HTML | `fluid`, `fluid-typo3`, `html`, `html-sanitizer`, `page-renderer` |
| Content | `page`, `resource`, `datahandler`, `authentication` |
| Extensions | `extbase`, `felogin`, `belog`, `beuser` |
| Applications | `frontend`, `backend-utility`, `backend`, `server`, `dev-server` |

The PHP original stays in `typo3/sysext/`.

## Test

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
```

The tests replay recordings. They need the files in `vendor/`, but neither Docker nor PHP.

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
