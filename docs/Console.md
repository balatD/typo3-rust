# The console

[Back to the README](../README.md)

**State: being built.** This page is the plan the work follows.

`typo3-rust` is installed once for the user and manages all TYPO3 Rust projects on the machine: create,
start, stop, watch, save and restore them, add extensions, and give AI assistants access to them.

## Principles

- **Started without arguments** it opens the control center. In an empty directory it offers to create
  a project there.
- **Every action is also a command** that works in scripts: no question without a terminal, `--yes` and
  `--json`, exit codes, colors and animations only on a terminal, `NO_COLOR` respected.
- **An error says what to do next.** An unknown command names the similar one. No command prints the
  whole help because of a mistake.
- **Nothing is lost:** no command overwrites or deletes a site without a question or `--yes`, and it
  says what it deletes.
- **Local only:** all servers listen on 127.0.0.1.

## Commands

| Command | What it does |
|---|---|
| `typo3-rust` | control center: all projects with their state, start, stop, open, log, requests, snapshots |
| `new [<directory>]` | creates a project: empty site, demo or Camino; with an extension or a sitepackage, if wanted |
| `list` | all projects with state and address |
| `start`, `stop`, `restart`, `open`, `logs` `[<project>]` | the project of the directory or the named one, in the background; `stop --all` |
| `dev` | runs the project in the terminal: reload, rebuild, live requests, keys |
| `make extension`, `make sitepackage`, `make plugin`, `make module`, `make content` | adds files with tests to the project |
| `snapshot [<name>]`, `snapshot list`, `snapshot restore`, `snapshot delete` | saves and restores database, files and settings of a project |
| `update` | brings list of extensions and database up to date; `start` and `dev` do it by themselves |
| `user list`, `user create`, `user password` | backend users |
| `doctor` | checks Rust, image library, settings, ports, database and extensions, and says how to repair |
| `convert`, `test`, `package`, `demo` | as in [Writing extensions](Extensions.md) and [Development](Development.md) |
| `mcp`, `ai install` | the server and the skills for [AI assistants](#ai-assistants) |
| `add`, `remove` | puts an existing project on the list, or takes it off; its files stay |
| `completions <shell>`, `self update` | tab completion, new version of the tool |

`snapshot` used to mean what `update` does now.

## State of the user

`~/.typo3-rust/`, or `TYPO3_RUST_HOME`, readable only for the user:

| Path | Content |
|---|---|
| `projects.json` | name, directory and port of each project |
| `run/<project>/` | control socket and log of a running server |
| `source/` | the checkout the installed tool uses |

A project keeps its port. A running server is asked and stopped through its socket, never by a process
number that may belong to another program by now. Snapshots are in the project, in `snapshots/`.

## Look

The colors of the banner: orange `#ff8a4c` as main color, rust `#e4572e` as accent, `#ffb066` for
highlights; green, yellow and red only for states. An own logotype in text, no logo of TYPO3.
Animations are short, never delay a command and are off without a terminal, with `NO_COLOR`,
`--no-animation` or `TYPO3_RUST_ANIMATION=0`.

## AI assistants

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
