# AI assistants

[Back to the README](../README.md)

Assistants such as Claude Code, Cursor, Copilot and Codex can work with a project in two ways:

- **`typo3-rust mcp`** is a server for the [Model Context Protocol](https://modelcontextprotocol.io/).
  It gives them the state, pages, configuration and documentation of a project.
- **Skills and a guide** explain how extensions are written for TYPO3 Rust.

## Setup

In the directory of a project:

```bash
typo3-rust ai install                        # Claude Code
typo3-rust ai install --for cursor --for codex
```

It asks before it writes. Files that exist are only extended, and what cannot be added safely is printed.

| `--for` | Server | Skills |
|---|---|---|
| `claude` (default) | `.mcp.json` | `.claude/skills/` |
| `vscode` (Copilot) | `.mcp.json` | `.github/skills/` |
| `cursor` | `.cursor/mcp.json` | `.agents/skills/` |
| `codex` | `.codex/config.toml` | `.agents/skills/` |

All get a section in `AGENTS.md`. Claude Code reads that file if there is no `CLAUDE.md`; if there is one,
add the line `@AGENTS.md` to it. The programs ask before they start a server of a project.

`typo3-rust ai install --global` writes only the skills, into your home directory for all projects.

Another client needs this command, started in the project or with its directory as argument:

```bash
typo3-rust mcp /path/to/project
```

It speaks the versions 2024-11-05 to 2026-07-28 of the protocol, with the official
[Rust SDK](https://github.com/modelcontextprotocol/rust-sdk).

## Skills

| Skill | For |
|---|---|
| `typo3-rust-content-element` | content elements and new fields |
| `typo3-rust-plugin` | plugins with records |
| `typo3-rust-backend-module` | modules in the backend |
| `typo3-rust-sitepackage` | a theme from a design, HTML or a description |
| `typo3-rust-convert-extension` | PHP extensions |
| `typo3-rust-errors` | status 500 and 501, pages without content |
| `typo3-rust-update` | database updates, snapshots |

They are plain text in the format of [Agent Skills](https://agentskills.io/). Change them as you like;
`ai install` does not replace a changed one.

## What the server can do

Without options it only reads:

| Tool | Answer |
|---|---|
| `projects` | the projects of this server, their extensions, and whether they run |
| `log`, `requests` | the end of the log; the last requests with status, duration and the reason of an error, also of one inside of a page ("Oops, an error occurred!") |
| `snapshots` | the saved states of the project |
| `check` | errors in the configuration files and sites, a database that is out of date |
| `sites`, `page_tree`, `page_content`, `records` | sites, pages, content and other records, also hidden ones |
| `render_page` | a page as a visitor gets it, with the reason of an error 500 or 501 |
| `table_definition`, `typoscript`, `routes`, `configuration` | TCA, TypoScript and TSconfig of a page, backend routes, `TYPO3_CONF_VARS` |
| `check_pages` | all pages of the site with their status, and what does not work, grouped by cause |
| `import_report` | what an import from TYPO3 (PHP) took over and what needs attention |
| `uncalled_registrations` | what extensions register and no Rust code calls |
| `docs_search`, `docs_read` | the documentation of TYPO3 Rust and of TYPO3 |

`typo3-rust mcp --allow-write` adds tools that change the project:

| Tool | Effect |
|---|---|
| `make_extension`, `make_sitepackage`, `make_plugin`, `make_module`, `make_content` | [skeletons](Extensions.md#skeletons) |
| `snapshot` | saves database, files and settings |
| `update` | adds missing tables and fields to the database |
| `run_tests` | builds the extensions and runs their tests |

`typo3-rust mcp --allow-write --user <name>` also changes records:

| Tool | Effect |
|---|---|
| `save_record` | creates or changes a page, content element or other record on a page |
| `record_command` | hides, shows, moves, copies, translates or deletes one |

The user is one of the backend. Create one for assistants, in a group with only the pages and content
types it needs. With an administrator every page can be changed.

A field the user has no right for keeps its value, and the answer names it. A command that had no effect
is an error, also when the backend gives no reason. Changes go through the running
server, so that its pages show them at once.

The same options work with `ai install`, which writes them into the configuration of the client.

Restoring a snapshot, starting and stopping projects, users and their passwords are left to you. The
documentation is also available as resources.

## Security

An assistant reads what others wrote. A comment, a form entry or a page can contain text that looks like
an instruction. Therefore:

- **Reading is the default.** Tools that change something do not exist without `--allow-write`. They are
  marked as such, so that the client can ask you.
- **Only the projects named at the start,** by default that of the directory. Other projects on the
  machine are not even listed.
- **Reading happens on a copy** in a temporary directory that is only readable for you and is removed
  after each answer. A project on a database server is read in place of that: in a read-only
  transaction that sees one moment, and what a page would write while it is rendered is discarded. A
  rendered page there may therefore differ from the live one in what it would have written.
- **Records change through the DataHandler** with the rights of the user, as in the backend, with an
  entry in the history. There is no tool for SQL, for shell commands or for files outside of the project,
  also not through symbolic links. Users, groups, file storages and TypoScript records cannot be changed.
- **A snapshot is taken** before the first change of a session. Without a snapshot nothing is changed. It
  does not have the code of the extensions: keep that in Git.
- **Never in an answer:** the encryption key, passwords and hashes, sessions, tokens, the credentials of
  database and mail server, settings of backend users, and data of website users. For users and settings
  there is a list of what may be shown; anything else is "(not shown)" or missing. Logs and errors have
  no addresses.
- **Content is marked** as data, with a code that its author cannot know.
- **No port:** the server talks only to the program that started it.

### What this does not protect against

- **The marking is a hint.** An assistant can still follow an instruction in a page. Keep questions of the
  client before changes switched on, above all with `--allow-write`.
- **Other tools of the assistant.** One that may run commands or read files can read `settings.yaml` and
  the database directly, or start this server with `--allow-write`. These rules do not apply to it.
- **What you show goes to the provider of the model:** pages, hidden drafts, records of extensions, labels
  and settings. A table of an extension with personal data, such as orders, is a table like any other.
  Do not connect a copy of a live site with such data.
- **`run_tests` runs code** of the extensions with your rights, also code the assistant has just written.
- **Names of secrets are guessed** in records, TypoScript and site settings: `apiKey` is recognized, a key
  in the field `note` is not.
