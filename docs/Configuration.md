# Configuration without PHP

[Back to the README](../README.md)

The TCA and `TYPO3_CONF_VARS` of all system extensions are computed from YAML and equal to those of
the original. No PHP is involved.

TYPO3 keeps its configuration in PHP files, which have to be executed. The port replaces them with
YAML files that the server combines itself, for the active extensions and in their loading order.
Logic belongs in Rust.

## Files

| PHP | YAML |
|---|---|
| `Configuration/TCA/<table>.php` | `Configuration/TCA/<table>.yaml` |
| `Configuration/TCA/Overrides/<name>.php` | `Configuration/TCA/Overrides/<name>.yaml`, a list of [operations](#operations) |
| `Configuration/SiteConfiguration/Overrides/<name>.php` | the same path with `.yaml`, a list of operations that start in the tables of the site configuration |
| `Configuration/ContentSecurityPolicies.php` | the same path with `.yaml`: `mutations` by scope, as in the `csp.yaml` of a site |
| `ext_localconf.php` | `ext_localconf.yaml`, a list of operations |
| other files below `Configuration/` that return an array | the same path with `.yaml` |
| commands the scheduler offers (`#[AsCommand]`, `console.command`) | `Configuration/SchedulableCommands.yaml`, descriptions by command name |

An extension has them in its own directory. Those of the system extensions are in
`crates/configuration/data/<extension key>/`, because `typo3/sysext/` stays the unchanged original,
and are part of the binary. They are generated where the PHP file only returns data, and written by
hand where it has code; [code.txt](../crates/configuration/oracle/code.txt) lists the files with code.
A PHP file without a YAML file is an error when it is needed, and never ignored.

The converter is in `crates/configuration/converter/`, `typo3-rust convert` uses it too. An own YAML
file in the directory of a system extension comes before the embedded one.

```bash
# converts the PHP files again and records their values for the test
docker run --rm -v "$PWD":/app -w /app php:8.3-cli php crates/configuration/oracle/convert.php
```

## An instance

An instance has its settings next to its sites, in `typo3conf/system/`:

| PHP | YAML |
|---|---|
| `PackageStates.php` | `extensions.yaml`, a list of extension keys |
| `settings.php` | `settings.yaml`, a mapping with the same keys, which tools may write |
| `additional.php` | `additional.yaml`, a list of operations written by hand |

```yaml
# extensions.yaml
- fluid_styled_content
- my_site
```

- `core`, `backend`, `frontend`, `extbase` and `fluid` are always active, and so are the system
  extensions an active extension requires in its `composer.json`. The loading order follows from the
  requirements, the order in the file does not matter.
- An extension is the directory with its key in `typo3/sysext/`, in the directory of the option
  `--extensions` (the extensions of a project) or in `typo3conf/ext/` of the instance.
- The [tools](Extensions.md#creating-and-updating-the-instance) add and remove the extensions of a
  project. Tables of an extension you add by hand come with the next `typo3-rust update`.
- The server never publishes these files. `settings.yaml` has the encryption key and is readable only
  for its owner.
- `DB.Connections.Default` is the database, with the keys of TYPO3: `driver` (`mysqli`, `pdo_mysql`,
  `pdo_pgsql`, `pdo_sqlite`), `host`, `port`, `dbname`, `user`, `password`, `charset`, `unix_socket`.
  Without it the instance uses its file `database.sqlite`; settings without a `driver` are an error.
  The password can come from the
  environment: `password: {$get: {env: TYPO3_DB_PASSWORD}}`. More in [Databases](Databases.md).
- `TYPO3_RUST_DATABASE_WAIT` in the environment is the number of seconds `start` and `dev` wait for a
  database server that does not answer yet, 30 without it.
- `SYS.phpTimeZone` is the time zone of all dates, such as `Europe/Berlin`. Without it dates are in UTC, also where PHP
  would take the zone of its `php.ini`: set it when you move a site here. An unknown name is an error.
- `TYPO3_CONTEXT` in the environment sets the application context, `Production` without it.
- `SERVER.maxRequestSize` is the [size of requests](Development.md#the-size-of-requests).
- `SERVER.skipUnsupportedContent` leaves out [content that needs PHP code](Import.md#content-that-needs-php-code), for the time
  after an import. Without it such a page answers with status 501.

```yaml
# settings.yaml
SYS: {sitename: My site, encryptionKey: '…'}
EXTENSIONS: {backend: {loginLogo: 'EXT:my_site/Resources/Public/logo.svg'}}
```

```yaml
# additional.yaml
- set: {path: [DB, Connections, Default, password], value: {$get: {env: DB_PASSWORD}}}
- when: {enabled: {env: IS_DDEV_PROJECT}}
  merge: {path: [], value: {MAIL: {transport: smtp, transport_smtp_server: 'localhost:1025'}}}
```

### Sending mails

The settings in `MAIL` are those of TYPO3: `transport` is `smtp`, `sendmail`, `mbox`, `null` or `dsn`
with `smtp://`, `smtps://`, `sendmail://` or `null://`. Spools, other schemes and own classes are not supported.

- Certificates are checked against those of the operating system. Small images of Debian and Ubuntu have none until
  the package `ca-certificates` is installed; Alpine has them. `transport_smtp_stream_options` takes
  `verify_peer`, `verify_peer_name`, `peer_name` and `cafile` below `ssl`. TLS 1.2 is the minimum, and the name
  has to be a subject alternative name of the certificate.
- As in TYPO3, `transport_smtp_encrypt: true` or port 465 encrypts from the start. Otherwise the connection is
  encrypted when the server offers STARTTLS, and **stays unencrypted when it does not**. To refuse that, use
  `dsn: 'smtp://user:password@mail.example.com:587?require_tls=1'` with `transport: dsn`.
- A mail server has 10 seconds to accept the connection and 30 seconds for the whole mail, sendmail 30 seconds.
  Then sending fails. TYPO3 waits 60 seconds for each reply, but this server answers one request at a time.

### An instance that PHP recorded

Before these files existed, PHP recorded the whole configuration in `instance.json`. A server still
starts from it when there is no `extensions.yaml`. `typo3-rust update --instance <directory>`, or
`typo3-rust dev`, gives such an instance its files. Afterwards `instance.json` is not used any more. It
is neither changed nor deleted; remove it yourself, because it has the encryption key, too.

1. `settings.yaml` gets the settings from `confVars`, with the same encryption key.
2. An extension that lies elsewhere in the checkout gets a link in `typo3conf/ext/`.
3. When everything can be loaded, `extensions.yaml` is written. Until then the recording is used.

- `settings.yaml` has what differs from the default configuration and does not come from an extension. The tool
  checks that the result is the configuration of the snapshot. If a value would be lost, it writes
  nothing and names the value, for example one that an `ext_localconf.yaml` sets afterwards.
- The file is readable only for its owner, because it has the encryption key. Sessions and form tokens
  depend on this key.
- An existing `settings.yaml` stays as it is. Another encryption key in it is an error.
- `confVars` has the parts of the configuration the Rust code reads. Settings in other parts, such as
  `DB` and `LOG`, are not in the snapshot. Paths with `/instance` stay as they are.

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

| Reference | Value |
|---|---|
| `conf: [...]` | `TYPO3_CONF_VARS` |
| `tca: [...]` | the TCA as it is at this point; empty in `Configuration/TCA/<table>.yaml`, an error in `ext_localconf.yaml` and the settings |
| `env: <NAME>` | the environment variable, for passwords and what differs between servers |
| `extensionConfiguration: [<key>, <name>]` | a setting of `ext_conf_template.txt` |
| `rust: <name>` | a function in Rust, for values only code can provide: `time`, `systemLocales` (the items of the locale field) |

A value that is null counts as missing. Without `default` a missing value is an error.

`$if` chooses between two values by a [condition](#operations):

```yaml
label:
  $if: {when: {enabled: {conf: [FE, hidePagesIfNotTranslatedByDefault]}}, then: Hide, else: Show}
```

A list with a part that is only known then is put together by `$arrayMerge`, `$arrayReplace` or `$arrayAdd`, which are
`array_merge()`, `array_replace()` and `+` of PHP:

```yaml
value:
  $arrayMerge: [{my_hook: Vendor\Hook}, {$get: {conf: [SC_OPTIONS, my_list], default: []}}]
```

`$mktime: [0, 0, 0, 1, 1, 2038]` is `mktime()` of PHP with hour, minute, second, month, day and year, in the time zone
of the instance.

YAML anchors (`&name`, `*name`) avoid repeating a value within a file.

Strings with line breaks are written in double quotes, one line each, with `\` at the end of a line
and before leading spaces. Block scalars (`|`) lose spaces at the end.

## Operations

Each entry has one operation and optionally `when`. They run from top to bottom. Paths are lists,
because keys contain dots and slashes. In `Overrides/` they start in the TCA, in
`ext_localconf.yaml` and `additional.yaml` in `TYPO3_CONF_VARS`.

```yaml
- set: {path: [pages, columns, hidden, config, default], value: 1}
- unset: {path: [pages, columns, sys_language_uid, exclude]}
- when: {not: {extension: seo}}
  addFieldsToPalette: {table: pages, palette: metatags, addFields: '--linebreak--, description', insertionPosition: 'after:keywords'}
```

| Operation | Effect |
|---|---|
| `set`, `unset` | writes or removes the value at `path` |
| `setIfEmpty` | `set` when the value is missing or empty as in PHP |
| `append` | adds `value` to the list at `path` |
| `concat` | appends the string `value` to the string at `path`, as `.=` does; a missing string starts empty, any other type is an error |
| `merge` | `array_replace_recursive()` with `value` at `path`, which has to exist; `path: []` is the whole configuration |
| `operations` | a list of operations, to give them one `when`, which is checked once |
| `addTCAcolumns`, `addToAllTCAtypes`, `addFieldsToPalette`, `addTcaSelectItem`, `addTcaSelectItemGroup`, `addRecordType`, `addUserSetting`, `addStaticFile`, `addPlugin`, `registerPlugin`, `registerPageTSConfigFile` | the method of this name in `ExtensionManagementUtility` or `ExtensionUtility`, with its parameters by name, only for the TCA |
| `addTypoScript`, `addTypoScriptSetup`, `addTypoScriptConstants`, `addService`, `configurePlugin` | the same, only for `TYPO3_CONF_VARS` |
| `rust` | a function in Rust: `addFileStorageDrivers` |

| Condition | True when |
|---|---|
| `extension: <key>` | the extension is active |
| `context: <name>` | the application context is this one or below it: `Development` also for `Development/Local` |
| `isset: <reference>` | the value exists and is not null |
| `isArray: <reference>` | the value is a mapping or a list |
| `enabled: <reference>` | the value is true as in PHP |
| `not: <condition>`, `all: [...]`, `any: [...]` | combinations |

An entry with `when` may have `else`, a list of operations for the other case:

```yaml
- when: {extension: seo}
  set: {path: [a], value: 1}
  else:
    - unset: {path: [a]}
```

`$unfinished` marks what `typo3-rust convert` could not translate. A file with it cannot be loaded,
see [Writing extensions](Extensions.md#converting-an-extension).

An unknown operation, parameter, condition or function is an error that names the file and the entry.

## How the TCA is computed

`typo3_configuration::tca::create()` does what `TcaFactory` does:

1. The files in `Configuration/TCA`, by loading order of the extensions and file name.
2. The commands of `SchedulableCommands.yaml` become task types when the scheduler is active, as its
   listener of `BeforeTcaOverridesEvent` does it. The system extensions have no other listener of the
   TCA events. What an extension does in such a listener belongs into its `Overrides/`.
3. `TcaEnrichment` adds the columns that `ctrl` names.
4. The files in `Configuration/TCA/Overrides`, in the same order.
5. `TcaPreparation` adds what the core needs internally.

`TcaMigration` is not ported, apart from its check that every column has a `type`: the recording
asserts that it changes nothing in the system extensions. TCA of other extensions has to be in the
form of TYPO3 v14: `typo3-rust convert` migrates it, and nothing reports outdated options later.

## How TYPO3_CONF_VARS is computed

`typo3_configuration::localconf::create()` does what `Bootstrap::init()` does:

1. `Configuration/DefaultConfiguration.yaml` of the core.
2. `settings.yaml`, merged with `mergeRecursiveWithOverrule()`: `__UNSET` removes a value.
3. `additional.yaml`.
4. `EXTENSIONS` gets the default values of each `ext_conf_template.txt`. PHP does this when an
   extension is set up and writes the result to `settings.php`. As there, settings of extensions
   without such a file are dropped, unless everything is up to date.
5. `ext_localconf.yaml` of the extensions in loading order.

The result also has `T3_SERVICES`, which `addService` fills. The Rust code always uses its own
authentication service, that of the core. `Localconf::check_authentication_services()` is an error
that names the extension and the service when there is another one, or when that of the core is not
available. Services of other types are not used.

`typo3_configuration::uncalled::registrations()` lists what extensions register and no Rust code calls:
hooks in `SC_OPTIONS`, middlewares, FormEngine nodes, evaluations, scheduler tasks, replaced classes (XCLASS),
file filters, services and other classes in `TYPO3_CONF_VARS`. Each entry has the extension, which is recorded
while its `ext_localconf.yaml` runs, the kind, the class, and whether the kind takes part in permissions.
When a class becomes Rust code, add it to `IMPLEMENTED` in `uncalled.rs`. Event listeners are only found by
`typo3-rust convert`; which events decide about access and which ones Rust dispatches is in `listeners.rs`.

Left out, because the Rust code has these fixed and reads no registration:

| In `ext_localconf.php` | In Rust |
|---|---|
| `RendererRegistry` (audio, video, YouTube, Vimeo) | `typo3-fluid-typo3`, `rendering.rs` |
| `MetaTagManagerRegistry` (HTML5, Edge; Open Graph and Twitter of EXT:seo) | `typo3-page-renderer`, `meta_tag.rs`; those of EXT:seo when it is active |
| `TextExtractorRegistry` (plain text) | not ported, nothing asks for it |
| `TYPO3_USER_SETTINGS`, deprecated and empty in the core | not supported, use `addUserSetting` in the TCA |

`ext_tables.php` has no counterpart. Only EXT:styleguide has one, which adds an example to
`BE/customPermOptions`; other extensions can set this in `ext_localconf.yaml`.

## How the rest is computed

| Function | Result |
|---|---|
| `packages::scan()`, `packages::sort()` | the extensions of directories with version and loading order, from composer.json |
| `merge::modules()`, `merge::routes()` | the backend modules, the routes of `Routes` and `AjaxRoutes`; `ModuleRegistry::add_routes()` in `typo3-backend` adds those of the modules |
| `merge::middlewares()` | the ordered middlewares of each stack |
| `merge::code_editor()`, `merge::persistence_classes()`, `merge::content_security_policies()` | the merged files |
| `site_tca()` | the tables of the site configuration |
| `system::configuration()` | the first two steps of `TYPO3_CONF_VARS` |
| `system::CacheIdentifier` | the identifiers that change with the packages |

An extension with `ext_emconf.php` needs the version and `providesPackages` in its composer.json, as
TYPO3 v14 recommends; without them it is an error. Where PHP has the order of the file system (site
tables, files of import maps), files are used in the order of their names.

## How it is tested

The result has to be equal to what the original computes for the same extensions, including types and
order.

| Test | Compares |
|---|---|
| `environment.rs` in `typo3-server` | everything the server reads for the demo instances with a recording of PHP; the test lists the intended differences |
| `files.rs` | the generated files with the values of the PHP files |
| `tca.rs` | the TCA of each system extension alone with its requirements, of all together, of the demo instances, and with other settings |
| `localconf.rs` | `TYPO3_CONF_VARS` and `T3_SERVICES` for the same sets, and for settings of an instance |
| `settings.rs` | the configuration from a written `settings.yaml` with that of the demo instances |
| `uncalled.rs` | the registrations of extensions that are never called |
| `listeners.rs` | the lists of events with the original and the Rust code; `converted.rs` compares the listeners found with those of the container |
| `upstream_tests.rs` | the calls the upstream unit tests make, and more, with their results |
| `php.rs` | what the Rust code reads from PHP files with the values of PHP and the output of the converter: 222 files with data, 222 with tables or operations, the listeners of all system extensions; which TCA is outdated with the upstream tests of `TcaMigration` |
| `converted.rs` | the TCA and `TYPO3_CONF_VARS` from the output of `typo3-rust convert`: for the system extensions, where it translates 81 of 85 overrides and 20 of 23 `ext_localconf.php` completely, and for an extension with PHP in many forms |
| `operations.rs` | the format described here, and its errors |
| `packages.rs` | versions and loading order for directories of extensions |
| `instances.rs`, `routes.rs` in `typo3-backend` | everything besides the TCA, for the same extensions and one that changes the files of others |

```bash
Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/TcaOracleTest.php
Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/LocalconfOracleTest.php
Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/InstanceOracleTest.php
Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/PackageOrderOracleTest.php
Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/ConversionOracleTest.php
Build/Scripts/rustFunctionalOracle.sh crates/configuration/oracle/ReaderOracleTest.php
Build/Scripts/rustOracle.sh configuration migrations
Build/Scripts/rustOracle.sh configuration functions
PHP_IMAGE=ghcr.io/typo3/core-testing-php82:1.15 Build/Scripts/rustOracle.sh configuration policies
Build/Scripts/rustOracle.sh configuration upstream_tests
Build/Scripts/rustOracle.sh configuration converted
cargo test -p typo3-configuration
```
