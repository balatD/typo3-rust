---
name: typo3-rust-update
description: Updates a TYPO3 Rust project safely and undoes changes - database after changes of extensions, copies of the project (snapshots), restoring them. Use before risky changes of records, settings or extensions, after changing TCA or extensions, or when the user wants to go back to an earlier state.
---

# Update, save and restore

Save the project before you change records, settings or the list of extensions:

```bash
typo3-rust snapshot before-redesign
```

A snapshot has the database, the files and the settings, not the code of the extensions. That belongs
into Git.

After a change of TCA, `ext_tables.sql`, `ext_localconf.yaml` or the list in `typo3-rust.json`:

```bash
typo3-rust update
typo3-rust test
```

`update` adds tables and fields. It never removes any and names what is left over. `typo3-rust dev` runs
it by itself.

To go back:

```bash
typo3-rust snapshot list
typo3-rust snapshot restore before-redesign
```

This replaces everything editors changed since then. The state before is saved as another snapshot, whose
name the command prints. Ask the user before you restore or delete a snapshot, and say from when it is;
only then answer the question of the command with `--yes`. The server for AI assistants takes a snapshot
before its first change of a session.
