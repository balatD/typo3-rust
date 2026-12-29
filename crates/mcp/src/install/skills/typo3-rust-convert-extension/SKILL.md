---
name: typo3-rust-convert-extension
description: Converts an existing TYPO3 extension written in PHP for TYPO3 Rust - translates its configuration to YAML and its classes to Rust. Use when the user wants to port, migrate or reuse a PHP extension or sitepackage, or when an extension has ext_localconf.php, TCA in PHP or Classes/.
---

# Convert a PHP extension

PHP never runs in TYPO3 Rust. A theme without classes is often done after step 2; every PHP class needs a
Rust version.

1. Put the extension into the project and its directory into the list `extensions` of
   `typo3-rust.json`. Commit or copy it first, so that the user can compare.

2. Translate the configuration. Rust code reads it. Only for what that does not understand, PHP code of
   the extension runs in Docker, without network and without writing:

   ```bash
   typo3-rust convert packages/my_shop
   ```

   Read the whole output and keep it for the user.

3. Replace every `$unfinished` entry in the YAML files. A file with one cannot be loaded. The list of
   operations is in `docs/Configuration.md` of TYPO3 Rust (tool `docs_read`). Remove an entry only if its
   effect is not needed, and tell the user.

4. Go through the lists at the end of the output:

   - "this check does not take place" is a security problem. The extension must not go online before the
     check exists in Rust or the user decides that it is not needed.
   - Listeners that are "possible in Rust now" become `event_listener` in the crate.
   - Hooks, middlewares and scheduler tasks have no interface yet. Tell the user what is missing.

5. Translate the classes in `Classes/`: controllers, models and repositories as in the skill
   typo3-rust-plugin, `userFunc` and `itemsProcFunc` as described in `docs/Extensions.md`. Keep the PHP
   class names, configuration and templates refer to them. Keep behavior, also access checks and
   escaping; do not guess what a class of another package does.

6. After each step:

   ```bash
   typo3-rust update
   typo3-rust test
   ```

   Write a test for each page of the extension in `tests/requests.yaml`, or in `tests/` in Rust.

7. Tell the user what works, what is missing and which checks do not take place.
