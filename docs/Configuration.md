# Configuration without PHP

[Back to the README](../README.md)

**State: in progress.** Until it is finished, `typo3-rust snapshot` still evaluates the PHP files.

TYPO3 keeps its configuration in PHP files, which have to be executed. The port replaces them with
YAML files that the server combines itself, for the active extensions and in their loading order.
Logic belongs in Rust.

## Files

| PHP | YAML |
|---|---|
| `Configuration/TCA/<table>.php` | `Configuration/TCA/<table>.yaml` |
| `Configuration/TCA/Overrides/<name>.php` | `Configuration/TCA/Overrides/<name>.yaml`, a list of [operations](#operations) |
| `ext_localconf.php` | `ext_localconf.yaml`, a list of operations |
| other files below `Configuration/` that return an array | the same path with `.yaml` |

An extension has them in its own directory. Those of the system extensions are in
`crates/configuration/data/<extension key>/`, because `typo3/sysext/` stays the unchanged original,
and are part of the binary. They are generated where the PHP file only returns data, and written by
hand where it has code; [code.txt](../crates/configuration/oracle/code.txt) lists the files with code.
A PHP file without a YAML file is an error when it is needed, and never ignored.

```bash
# converts the PHP files again and records their values for the test
docker run --rm -v "$PWD":/app -w /app php:8.3-cli php crates/configuration/oracle/convert.php
```

`ext_tables.sql`, `ext_conf_template.txt`, TypoScript, labels and site sets are not PHP and stay.

## Values

Keys, types and order are those of the PHP array: `1`, `'1'` and `1.0` differ. Class constants and
enum cases are written as their value.

A mapping with the single key `$get` is replaced by a value of the configuration. `default` is used
when it is missing:

```yaml
passwordPolicy:
  $get: {conf: [BE, passwordPolicy], default: ''}
```

`conf` reads `TYPO3_CONF_VARS`, `tca` the TCA as it is at this point, and `rust` calls a function
registered in Rust, for values only code can provide.

## Operations

Each entry has one operation and optionally `when`. They run from top to bottom. Paths are lists,
because keys contain dots and slashes. In `Overrides/` they start in the TCA, in
`ext_localconf.yaml` in `TYPO3_CONF_VARS`.

```yaml
- set: {path: [pages, columns, hidden, config, default], value: 1}
- unset: {path: [pages, columns, sys_language_uid, exclude]}
- when: {not: {extension: seo}}
  addFieldsToPalette: {table: pages, palette: metatags, fields: '--linebreak--, description', position: 'after:keywords'}
```

| Operation | Effect |
|---|---|
| `set`, `unset` | writes or removes the value at `path` |
| `setIfEmpty` | `set` when the value is empty as in PHP |
| `append` | adds `value` to the list at `path` |
| `merge` | `array_replace_recursive()` with `value` at `path` |
| `addTCAcolumns`, `addToAllTCAtypes`, `addFieldsToPalette`, `addTcaSelectItem`, `addTcaSelectItemGroup`, `addRecordType`, `addUserSetting`, `addStaticFile`, `registerPlugin` | the method of this name, with its parameters by name |
| `addTypoScriptSetup`, `addTypoScriptConstants`, `addService`, `configurePlugin` | the same in `ext_localconf.yaml` |
| `rust` | a function registered in Rust |

| Condition | True when |
|---|---|
| `extension: <key>` | the extension is active |
| `isset: {tca: [...]}` or `{conf: [...]}` | the value exists and is not null |
| `true: {conf: [...]}` or `{extensionConfiguration: [<key>, <name>]}` | the value is true as in PHP |
| `not: <condition>`, `all: [...]`, `any: [...]` | combinations |

An unknown operation, condition or function is an error that names the file and the entry.

## How it is tested

The result has to be equal to what the original computes for the same extensions, including types and
order. The recordings cover each system extension alone with its requirements, all together, and the
demo instances.
