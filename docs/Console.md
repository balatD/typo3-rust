# The console

[Back to the README](../README.md)

`typo3-rust` is installed once for the user and manages all TYPO3 Rust projects on the machine: create,
start, stop, watch, save and restore them, and add extensions.

## Installation

```bash
curl -fsSL https://raw.githubusercontent.com/balatD/typo3-rust/main/install.sh | sh
```

The script gets the newest release for macOS (Apple silicon, Intel) or Linux (x86_64, aarch64; any
distribution, the program is linked statically), about 42 MB, and puts it into
`~/.typo3-rust/versions/<version>`. It needs `curl` or `wget`, and neither Rust nor a C compiler nor git.
It links the program into the first of `~/.local/bin`, `~/bin`, `~/.cargo/bin` and `/usr/local/bin` that
is in the `PATH`, uses no sudo and changes no file of the shell; if no directory fits, it prints the
line to add.

| Command | What it does |
|---|---|
| `typo3-rust self update` | installs the newest release; the one before stays, older ones are removed |
| `typo3-rust self update --previous` | goes back to the version before, and again to the newer one |
| `sh ~/.typo3-rust/current/install.sh --previous` | the same if the new version does not start at all |
| `./install.sh --from-source` in a checkout | builds `main` in `~/.typo3-rust/source`; needs git, a C compiler and [Rust](https://rustup.rs). `self update` then builds, too |

- The new version is unpacked and started once beside the old one, then a link changes in one step.
  If the download breaks off or something is wrong, nothing changes.
- Running projects use the new version after `typo3-rust restart <project>`.
- Without a release for the system the script builds from source.
- **An installation built from source before there were releases** moves to the releases with
  `self update` or the script. Projects, snapshots and `~/.typo3-rust/source` stay. Delete `source/` only if
  no project uses it: a demo created with it has links to it, in `typo3conf/ext/` or in `source/var/`.
- `TYPO3_RUST_HOME` and `TYPO3_RUST_BIN` name other directories for the tool and the link.

Extensions with their own Rust code need Rust and a C compiler. The sources for them are in the release.

### What the checks prove

The script compares the SHA-256 sum of the archive before it unpacks anything. The sum comes from the
same place as the archive: it finds a broken download, but not a release somebody has manipulated.
For that there is an attestation of GitHub, which says that the workflow of this repository built the
file, and from which commit. With the [GitHub CLI](https://cli.github.com), signed in:

```bash
gh attestation verify ~/.typo3-rust/current/typo3-rust --repo balatD/typo3-rust
```

This covers the installed program. To check all files before anything runs, download the archive from the
[releases](https://github.com/balatD/typo3-rust/releases) and verify it the same way. The attestation does
not say that the code is good, and `curl … | sh` trusts this repository for the script itself.

Without an installation, to work on the port: `cargo build -p typo3-cli`, then `target/debug/typo3-rust`.

## First project

```bash
typo3-rust new
```

It asks for the directory, the name of the site, its content (empty, demo or Camino), an extension for
your own code, the port and the password of the administrator, and starts the site. Each option on
the command line answers its question; `--yes`, or a run without a terminal, takes the defaults:

```bash
typo3-rust new shop --content camino --extension sitepackage --title "My shop" --yes
```

- The password is generated, unless you type one or pass it with `--password-stdin`. It is shown once.
- A project without own Rust code starts in about a second and needs no Rust: the tool itself is
  the server.
- `typo3-rust` in an empty directory offers the same.
- If something fails, the directory is as before.

### On a database server

Without `--database` the site keeps its database in a file of SQLite. With it, it uses a server:

```bash
export TYPO3_DB_PASSWORD=…
typo3-rust new shop --database mariadb --database-host 127.0.0.1 --database-port 3306 \
    --database-name shop --database-user shop --yes
```

- `--database` takes `sqlite`, `mariadb`, `mysql` or `postgres`. On a terminal the tool asks for host,
  port, name, user and password; the password is not shown while you type.
- **The password is not written into the project** unless you choose that. By default
  `settings.yaml` only names an environment variable, `TYPO3_DB_PASSWORD` or the one of
  `--database-password-env`, which has to be set whenever the project runs. If you choose the file, the
  password is in `settings.yaml`, which only you can read and which Git ignores.
- The database is created if the user may do that. If not, the tool prints the statement an
  administrator has to run, and changes nothing.
- **A database that has tables is not used** unless you confirm it, or pass `--database-with-tables`:
  then what TYPO3 needs is added and nothing is removed. No command ever drops a database.
- Port, name, directory and extension key are checked before the database is touched. If something
  fails later, the tool says what is left in the database; it removes only tables it created itself,
  and only when the database had none before.
- `start` and `dev` wait up to 30 seconds for a database that is not there yet
  (`TYPO3_RUST_DATABASE_WAIT` in seconds changes that), then end with an error that has no password.
  While the database is away later, the site answers 503 and goes on when it is back.
- `doctor` shows version, character set, collation, SQL mode, missing rights and differences to the
  schema. `config show` hides the password.
- `demo` always uses SQLite.

## Control center

`typo3-rust` without a command shows all projects. The panels follow the size of the terminal.

| Key | Effect |
|---|---|
| `↑` `↓` | choose a project |
| `⏎` | open the site, or start the project |
| `space` | start or stop |
| `r` | restart |
| `o`, `b` | open the site or the backend |
| `s` | save a snapshot |
| `⇥`, `1` to `4` | requests, log, snapshots, doctor |
| `→`, `←` | into the view at the right, and back; there `⏎` restores a snapshot and `d` deletes it |
| `n` | new project |
| `x` | take the project off the list |
| `?`, `q` | all keys, quit; running projects keep running |

## Commands

`typo3-rust help` lists them, `typo3-rust help <command>` explains one. Where `<project>` is missing, the
project of the current directory is meant, also from below it.

| Command | What it does |
|---|---|
| `new [<directory>]` | creates a project |
| `import <project> [<directory>]` | makes a project from one of TYPO3 (PHP), which stays as it is; `--check` only says what would be taken over, see [Import](Import.md) |
| `list` | all projects with state and address |
| `start`, `stop`, `restart`, `open`, `logs` `[<project>]` | the project in the background; `stop --all`, `open --backend`, `logs --follow` |
| `add [<directory>]`, `remove [<project>]` | puts an existing project or a single instance on the list, or takes it off; its files stay |
| `demo <demo\|camino> [<directory>]` | puts an instance without a project on the list, with the public password `password`; `--start` starts it |
| `dev` | runs the project in the terminal, see [Development](Development.md#development-server) |
| `make <skeleton>` | adds an extension, a sitepackage, a plugin, a module or a content element; without a name it asks |
| `test`, `convert`, `package` | see [Writing extensions](Extensions.md) and [Development](Development.md#final-package) |
| `check` | requests all pages and says what does not work, grouped by cause; `--compare <address>` compares with the original, see [Import](Import.md#the-check-of-all-pages) |
| `snapshot [<name>]`, `snapshot list`, `snapshot restore`, `snapshot delete` | see [below](#snapshots) |
| `user list`, `user create`, `user password` | backend users |
| `command [<name> <arguments>]` | lists the console commands of the extensions, or runs one, see [below](#commands-of-typo3) |
| `routes [<text>]` | addresses of the sites and the backend |
| `config show [<path>]` | the settings of the site, or a part of the configuration such as `SYS` |
| `update` | brings the list of extensions and the database up to date; `start` and `dev` do it by themselves |
| `doctor` | checks the machine and the project, and says how to repair what is wrong |
| `serve` | the plain server for one instance; `typo3-rust --instance <directory>` does the same |
| `self update`, `completions <shell>` | new version, tab completion for fish, zsh and bash |

`snapshot` used to mean what `update` does now.

### In scripts

- Without a terminal nothing is asked. `--yes` answers questions with yes; where a question is
  necessary and there is no `--yes`, the command ends with an error.
- `--json` writes the result to the standard output, also an error: `{"error": …, "next": …}`.
- Exit codes: 0, 1 for an error, 2 for wrong arguments, 130 after a cancelled question.
- Everything about the way to the result goes to the standard error.
- Colors are used only on a terminal and not with `NO_COLOR`; animations not with `--no-animation` or
  `TYPO3_RUST_ANIMATION=0`.

## Commands of TYPO3

`typo3-rust command` is `bin/typo3` of the original: it lists the commands of the active extensions that have
Rust code, and runs one with its arguments and its exit code. Extensions [bring their own](Extensions.md#console-commands).

```bash
typo3-rust command                              # the list
typo3-rust command booklist:export --help
typo3-rust --project ~/sites/shop command booklist:export books.csv
```

- Options for `typo3-rust` stand before `command`, everything after the name belongs to the command.
- Names can be shortened as in the original, `book:exp` for `booklist:export`.
- It works beside a running server and with every database.
- **In a [package](Development.md#final-package)** the server runs them itself, without this tool:
  `<package>/<server> command <name>`.
- Of TYPO3 itself the three commands of the [scheduler](#scheduler), `backend:resetpassword` and `form:cleanup:uploads`
  are ported, see the [status](Status.md#console-commands).

### Scheduler

With `typo3/cms-scheduler` in the project, cron starts the tasks that are due, for example every five minutes:

```
*/5 * * * * cd /path/to/project && /home/me/.local/bin/typo3-rust command scheduler:run
```

In a [package](Development.md#final-package) the server does it: `/path/to/<package>/<server> command scheduler:run`.
Nothing installs this line for you. "Setup check" in the module `Administration > Scheduler` shows the command for the running
server, and when the scheduler ran last.

| Command | What it does |
|---|---|
| `scheduler:list` | tasks with their state; `-g <group>` only those of a group, `--watch=<seconds>` again and again |
| `scheduler:run` | tasks that are due; `--task=<uid>` only this one if it is due, `-f` also if it is not, `--stop` forgets that it runs |
| `scheduler:execute` | `--task=<uid>` or `--task=g:<group>` runs tasks at once; without them it asks |

- The exit code of `scheduler:run` is 1 when a task failed. `-vv` also names those that ran.
- Two processes do not run a task at once unless the task allows it. A process that was killed blocks its task for
  1440 minutes (`EXTENSIONS.scheduler.maxLifetime`), or until `--stop`.
- **A task whose class or command has no Rust code is shown as "not run" and never runs.** Each `scheduler:run` reports it
  as an error as long as it is due; its record does not change.
- **The garbage collection of recyclers follows links, as TYPO3 does:** files behind a symbolic link in a recycler are
  deleted, too, also outside of the storage. `form:cleanup:uploads` does the same for a link with the name of an upload folder.

## Snapshots

A snapshot has the database, `typo3conf/` and `fileadmin/` without processed images. It can be taken while
the server runs. Any text can be its name.

```bash
typo3-rust snapshot "before the new design"
typo3-rust snapshot restore "before the new design"
```

- **Restoring first saves the present state** as another snapshot. A running server pauses meanwhile.
- A restoration is complete or undone, also if the machine stops in the middle: the next command
  undoes it.
- Snapshots are in `snapshots/` of the project, readable only for you and ignored by Git, because they
  have the encryption key and the password hashes.
- File storages outside of `fileadmin/` and extensions are not part of it.
- **The database of a server** is saved through the connection as `database.dump.gz`: tables as the
  server describes them and rows as values, read at one moment and row by row, without `mysqldump` or
  `pg_dump`. Restoring is complete or undone here, too: PostgreSQL takes it in one transaction; on
  MariaDB and MySQL the tables are loaded under other names and swapped with one `RENAME TABLE`.
  Tables named `typo3_restore_…` and `typo3_old_…` belong to that and are removed afterwards.
- A file of SQLite at another place than `database.sqlite` of the instance is not saved: `snapshot` says so
  and ends.
- A snapshot goes back only into the kind of database it came from: one of SQLite is refused by a
  project on a server, and the other way round.

## Users

`user create` and `user password` ask for the password without showing it, read it with `--password-stdin`, or
generate it. It has to meet the password policy of the site and is hashed as its configuration says.
A new password ends all sessions of the user.

## Safety

- All servers listen on 127.0.0.1.
- A running project is asked and stopped through its socket, never by a process number that may
  belong to another program by now. After a crash or a restart of the machine it counts as stopped.
- Two commands at once wait for each other; two starts at once are one server.
- A project in the background ends by itself when its directory is deleted.
- A project keeps its port. If another program uses it, the error names the program.
- Requests on the screen and in the log have no cookies, form fields or tokens. Of a query they show the
  names, and values only for the numbers of `id`, `type` and `L`.
- `config show` hides passwords, keys and tokens by the name of the setting.

## Files of the tool

`~/.typo3-rust/`, or `TYPO3_RUST_HOME`, readable only for the user:

| Path | Content |
|---|---|
| `projects.json` | name, directory and port of each project |
| `run/<project>/` | socket, lock and log of the project; the log starts again at 4 MB, the last one is `log.old` |
| `versions/<version>/` | an installed release with its files; do not change them, updates remove old versions |
| `current`, `previous` | links to the version in use and the one before |
| `source/` | the checkout of a tool that was built from source |
| `installed-from` | `release` or `source`, for `self update` |
| `demo-instance/`, `camino-instance/` | demos created without a directory |

If the path is too long for a socket, it is in `/tmp/typo3-rust-<user id>/`, a directory only the user can
open.

A project that was moved is found again with `typo3-rust add` in its new directory, and keeps name and
port if the directory still has its name.

## Look

The colors of the banner: orange `#ff8a4c` as main color, rust `#e4572e` as accent, `#ffb066` for
highlights; green, yellow and red only for states. Terminals without true color get the nearest of 256.
An own logotype in text, no logo of TYPO3. Animations are short and never delay a command.

## Inside

| Crate | Content |
|---|---|
| `typo3-cli` | commands, messages (`ui.rs`), questions (`ask.rs`), screens (`screen/`), and the engine that watches, builds and restarts (`engine.rs`) |
| `typo3-project` | projects, instance, control socket, snapshots, users; without output, for other tools, too |
| `typo3-make` | the skeletons |
| `typo3-dev-server` | the server a running project uses |

`start` runs the tool again in the background, with the same engine as `dev`. The engine starts the
development server, which reports requests on its standard output, and answers on the socket with one
line of JSON for each event. A test requires every command to be in the overview.

```bash
cargo test -p typo3-cli -p typo3-project              # also the screens, in a pseudo terminal
```

## AI assistants

`typo3-rust mcp` and `typo3-rust ai install` give assistants access to a project, see
[AI assistants](AI.md).
