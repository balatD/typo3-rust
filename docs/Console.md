# The console

[Back to the README](../README.md)

`typo3-rust` is installed once for the user and manages all TYPO3 Rust projects on the machine: create,
start, stop, watch, save and restore them, and add extensions. The section about
[AI assistants](#ai-assistants) is still a plan.

## Installation

You need git, a C compiler and [Rust](https://rustup.rs). In a checkout of the repository:

```bash
./install.sh
```

The script puts a checkout of its own into `~/.typo3-rust/source`, builds it and links the program
into the first of `~/.local/bin`, `~/bin`, `~/.cargo/bin` and `/usr/local/bin` that is in the `PATH`.
It uses no sudo and changes no file of the shell; if no directory fits, it prints the line to add.
The build takes some minutes the first time.

`typo3-rust self update` gets the latest version and builds it. If the build fails, the old version
stays. Running projects use the new one after `typo3-rust restart <project>`.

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

## Control center

`typo3-rust` without a command shows all projects. The number and size of the panels follow the size
of the terminal.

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
| `list` | all projects with state and address |
| `start`, `stop`, `restart`, `open`, `logs` `[<project>]` | the project in the background; `stop --all`, `open --backend`, `logs --follow` |
| `add [<directory>]`, `remove [<project>]` | puts an existing project or a single instance on the list, or takes it off; its files stay |
| `demo <demo\|camino> [<directory>]` | an instance without a project, with the public password `password` |
| `dev` | runs the project in the terminal, see [Development](Development.md#development-server) |
| `make <skeleton>` | adds an extension, a sitepackage, a plugin, a module or a content element; without a name it asks |
| `test`, `convert`, `package` | see [Writing extensions](Extensions.md) and [Development](Development.md#final-package) |
| `snapshot [<name>]`, `snapshot list`, `snapshot restore`, `snapshot delete` | see [below](#snapshots) |
| `user list`, `user create`, `user password` | backend users |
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

## Users

`user create` and `user password` ask for the password without showing it, read it with `--password-stdin`, or
generate it. It has to meet the password policy of the site and is hashed as its configuration says.
A new password ends all sessions of the user.

## Safety

- All servers listen on 127.0.0.1.
- A running project is asked and stopped through its socket, never by a process number that may
  belong to another program by now. After a crash or a restart of the machine it counts as stopped.
- Two commands at once wait for each other; two starts at once are one server.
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
| `source/` | the checkout of the installed tool |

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

**State: planned.**

`typo3-rust mcp` is a server for the Model Context Protocol on standard input and output, without a
port. `ai install` registers it in a project and writes skills that explain how to work with a
TYPO3 Rust project.

- **Reading:** state, log and errors of the server, sites, page tree, content, table definitions,
  routes, active configuration, what is not ported, documentation.
- **Changing** only with `--allow-write`: records through the DataHandler with the rights of a backend
  user, files of a new extension, snapshots. A snapshot is taken before the first change of a session.
- **Never:** the encryption key, passwords and their hashes, sessions, tokens, credentials of the
  database or mail server, and personal data of website users.
- Content of a site is data. The tools mark it as such, because a page can contain text that is
  addressed to an assistant.
