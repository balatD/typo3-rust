<p align="center">
  <img src="docs/images/readme-header.svg" alt="TYPO3 Rust: an experimental port of TYPO3 CMS to Rust" width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/state-experimental-e4572e" alt="State: experimental">
  <a href="https://github.com/balatD/typo3-rust/releases/latest"><img src="https://img.shields.io/github/v/release/balatD/typo3-rust?color=ff8700" alt="Newest release"></a>
  <img src="https://img.shields.io/badge/progress-~76%25-ffb066" alt="Progress: about 76 percent">
  <img src="https://img.shields.io/badge/based%20on-TYPO3%2014.3.13-ff8700" alt="Based on TYPO3 14.3.13">
  <img src="https://img.shields.io/badge/Rust-edition%202024-000000?logo=rust" alt="Rust edition 2024">
  <img src="https://img.shields.io/badge/database-SQLite%20%7C%20MariaDB%20%7C%20MySQL%20%7C%20PostgreSQL-003b57" alt="Databases: SQLite, MariaDB, MySQL, PostgreSQL">
  <img src="https://img.shields.io/badge/license-GPL--2.0--or--later-blue" alt="License: GPL-2.0-or-later">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#import-a-typo3-site">Import a site</a> ·
  <a href="#progress">Progress</a> ·
  <a href="#the-console">Console</a> ·
  <a href="docs/Status.md">What is open</a> ·
  <a href="docs/PhpEmulation.md">PHP emulation</a> ·
  <a href="docs/Building.md">Building and testing</a> ·
  <a href="PORTING.md">Porting log</a>
</p>

> [!WARNING]
> **This is an experiment. Do not use it in production.**
> The project exists only to learn more about Rust and TYPO3 at the same time. It is incomplete,
> has had no security audit and gets no support or updates.
> It is not an official TYPO3 project and is not affiliated with the TYPO3 Association or TYPO3 GmbH.

> [!NOTE]
> **Coded entirely with AI, reviewed manually.**
> All Rust code in this repository was written by AI and manually reviewed by
> [balatD](https://github.com/balatD).

TYPO3 Rust is a fork of [TYPO3 CMS](https://typo3.org) that rewrites it in Rust, one subsystem at a
time. The original PHP code stays in the repository as the reference: its answers are recorded, and
the Rust code has to give the same ones, down to the HTML, the HTTP headers and the database rows.

Whatever is not ported yet answers with status 501 and says so instead of guessing.

## Install

On macOS and Linux, for Intel and ARM, without administrator rights, PHP, Docker or Rust:

```bash
curl -fsSL https://raw.githubusercontent.com/balatD/typo3-rust/main/install.sh | sh
```

Then create a site. The tool starts it and shows its address and the login:

```bash
typo3-rust new my-site --content camino      # TYPO3's default theme with example pages
typo3-rust new my-demo --content demo        # a small demo with forms, a login and images
```

`typo3-rust self update` gets a new version, and `--previous` goes back. [Installation](docs/Console.md#installation) has the
details, also how to check where a download was built.

## Import a TYPO3 site

```bash
typo3-rust import ~/projects/shop --check    # says what will work, writes nothing
typo3-rust import ~/projects/shop            # creates ~/projects/shop-rust and starts it
```

It takes over database, files, sites, settings, and the configuration and templates of extensions. The original is only
read. It needs TYPO3 14; a project in DDEV comes over with a dump of its database.

| Site | Result |
|---|---|
| system extensions and own templates | 100 of 100 compared pages equal to the original |
| [Bootstrap Package](https://github.com/benjaminkott/bootstrap_package) 16 | HTML of 117 of 122 compared pages equal; fonts from Google are left out |
| extensions with other PHP code | their content is left out, and a report names it |

These are test sites. [Import](docs/Import.md) explains the rest.

## Progress

**Overall: about 76%**

`██████████████████████████████░░░░░░░░░░`

| Area | Progress | Works | Open |
|---|---|---|---|
| **Frontend rendering** | `█████████░` 94% | pages, content elements, menus, TypoScript, Fluid, routing with enhancers, languages, record links, error pages, website login, page cache | GIFBUILDER, menus of PHP functions |
| **Files and images** | `██████████` 95% | file storage, metadata, crops, thumbnails, galleries, protected downloads, YouTube and Vimeo, sanitized SVG | remote storage drivers |
| **Saving records** | `█████████░` 88% | create, edit, copy, move, translate, delete, history with rollback, reference index, permissions, hooks of extensions | workspaces |
| **Backend** | `██████████` 99% | login with second factor, password reset by mail, page tree, page wizard, Layout, Records and Media modules, users, groups, permissions, user settings, log, page info, preview, sites, TypoScript and Page TSconfig, edit forms with nested records and flex forms, link browser, clipboard, bookmarks, record download, live search, status report, Content Security Policies | details, see [Status](docs/Status.md#backend) |
| **Extbase and plugins** | `████████░░` 77% | plugins, modules and backend pages written in Rust: controllers, models, database access, forms, validation, uploads, mails by SMTP, frontend middlewares, data processors, functions for conditions, FormEngine nodes, console commands, listeners that decide about access; the login plugin with password recovery | form functions and cache backends of extensions |
| **Setup and configuration** | `█████████░` 94% | new sites, [import](docs/Import.md) of TYPO3 14 projects, updates of the database and the configuration of all system extensions, without PHP and Docker; reading the PHP configuration of other extensions | Composer installations, an installer in the browser |
| **System extensions** | `████░░░░░░` 41% | form with its editor, seo with sitemaps, redirects, scheduler, reports, filelist, rte_ckeditor, fluid_styled_content, felogin, beuser, belog, info, setup, viewpage, tstemplate | workspaces, search, recycler, dashboard, link validator, install tool and more |

The percentages are estimates. [Status](docs/Status.md) lists what is missing, and the
[porting log](PORTING.md) has the recorded cases per subsystem.

<p align="center">
  <img src="docs/images/camino.jpg" alt="Start page of TYPO3's default theme Camino: header with menu, language and color mode switch, and a hero with a photo" width="100%">
  <br><em>Camino, the default theme of TYPO3 v14, unchanged, rendered by the Rust port and editable in its backend. <a href="#install">Try it</a>.</em>
</p>

<p align="center">
  <img src="docs/images/backend-layout.png" alt="Layout module of the backend with the page tree and content elements with image previews" width="100%">
</p>

## PHP, emulated

TYPO3 relies on many habits of PHP. To give the same answers, the port rebuilds them in Rust: loose
comparison, ordered arrays, `serialize()`, `preg_match()`, date formats and more. No PHP runs in the
server, so **PHP classes of extensions do not work**. Their templates and TypoScript do, their PHP configuration becomes
[YAML](docs/Extensions.md#converting-an-extension), and their PHP classes have to be [written in Rust](docs/Extensions.md).
For Bootstrap Package 16 that is done and part of the tool. See [PHP emulation](docs/PhpEmulation.md).

This is a stage, not the goal. First the port has to reach 100% and behave like the original. After
that, the plan is to replace the emulated PHP parts with native Rust components, one at a time, to
handle more requests and answer them faster. The recorded tests stay and show that the results do not
change.

## The console

One tool manages all TYPO3 Rust projects on your machine: create, start, stop and watch them, save and restore snapshots,
and add extensions, sitepackages and content elements.

<p align="center">
  <img src="docs/images/console.gif" alt="The console creates a project with the theme Camino, shows it in the control center with live requests, and saves and restores a snapshot" width="100%">
</p>

Only extensions with their own Rust code need [Rust](https://rustup.rs) (1.100) and a C compiler.

| Command | What it does |
|---|---|
| `typo3-rust` | opens the control center; in an empty directory it offers to create a project |
| `typo3-rust new` | creates a project: empty, demo or Camino, with an extension or a sitepackage, on SQLite, MariaDB, MySQL or PostgreSQL |
| `typo3-rust import` | makes a project from one of TYPO3 14 (PHP), which stays as it is, and reports what does not work |
| `typo3-rust check` | requests every page and names the causes of problems, with `--compare` also against another site |
| `typo3-rust dev` | shows requests live, reloads on changes and rebuilds Rust code |
| `typo3-rust make` | adds an extension, sitepackage, plugin, backend module or content element |
| `typo3-rust snapshot` | saves database, settings and files; `snapshot restore` brings them back |
| `typo3-rust command` | runs commands of TYPO3, such as `scheduler:run` |
| `typo3-rust ai install` | connects AI assistants such as Claude Code, Cursor or Codex with the project |

[All commands](docs/Console.md). Assistants can only read until you allow more, and never see passwords, keys or
data of website users; [AI assistants](docs/AI.md) explains what they can do and what this does not protect against.

## From the sources

Needs Git, Rust and a C compiler:

```bash
git clone https://github.com/balatD/typo3-rust.git
cd typo3-rust
cargo build --release -p typo3-cli
target/release/typo3-rust demo demo           # creates var/demo-instance
target/release/typo3-rust --instance var/demo-instance --listen 127.0.0.1:8080
```

| | Address | Login |
|---|---|---|
| Website | <http://127.0.0.1:8080/> | `member` / `password` (page "Login") |
| Backend | <http://127.0.0.1:8080/typo3/> | `admin` / `password` or `editor` / `password` |

To see the theme Camino with its demo website instead:

```bash
target/release/typo3-rust demo camino         # creates var/camino-instance
target/release/typo3-rust --instance var/camino-instance --listen 127.0.0.1:8081
```

These logins are for the local demos only. Keep the server on `127.0.0.1`.

## Documentation

- [Console](docs/Console.md): all commands, snapshots, installation
- [Import](docs/Import.md): a project of TYPO3 (PHP) becomes one of TYPO3 Rust
- [AI assistants](docs/AI.md): MCP server, skills, limits
- [Status](docs/Status.md): what is open and what is limited
- [Configuration](docs/Configuration.md): the YAML files that replace PHP configuration
- [PHP emulation](docs/PhpEmulation.md): which parts of PHP are rebuilt, and where
- [Building and testing](docs/Building.md): crates, builds, tests and recordings
- [Contributing](CONTRIBUTING-RUST.md): how to port something, with a complete example
- [Writing extensions](docs/Extensions.md): extensions with Rust code, outside of this repository
- [Development server and final package](docs/Development.md): reloading on changes, a package without this checkout
- [Porting log](PORTING.md): every subsystem with its recorded cases and known gaps
- [Demo server](crates/server/README.md): the demo instance and the server options

## License

GPL-2.0-or-later, like TYPO3. The port is a derivative work of TYPO3, copyright © 1999-2026 by
Kasper Skårhøj and the TYPO3 contributors. Some ported libraries keep their own license and some crates
are under Apache-2.0 alone, so a built program is distributable under GPL-3.0-or-later; see the [porting log](PORTING.md).
Each download contains the license texts of everything in it (`NOTICE.txt`, `THIRD-PARTY-LICENSES.txt`).
Its source is the tag of the same version in this repository.
TYPO3 is a trademark of the TYPO3 Association.
