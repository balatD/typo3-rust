# Databases

[Back to the README](../README.md)

A project uses a SQLite file unless you choose a server: MariaDB from 10.4.3, MySQL from 8.0.17 or
PostgreSQL from 10, the versions TYPO3 v14 supports.

```bash
export TYPO3_DB_PASSWORD=...
typo3-rust new shop --database mariadb --database-user root
```

The tool creates the database when it is missing, and the settings only name the variable with the
password. [Console](Console.md#on-a-database-server) has all options, [Settings](#settings) the
configuration by hand.

[Import](Import.md) takes the content of an existing TYPO3 project, also from one system to another. The
sections below describe how databases work here and what is tested.

## Principles

- **The same answers as the original on the same database.** The original is recorded on each system
  (`runTests.sh -d mariadb|mysql|postgres`), and the Rust server on that system has to match. Where
  systems differ in TYPO3, such as sorting and comparison of texts, they differ here in the same way.
- **One connection type with a platform,** as Doctrine DBAL has it: quoting of names, limits, text
  functions, `FIND_IN_SET`, types of result values, last insert id, transactions, error classes and codes.
  Values come back with the types the PHP drivers return, because the code above depends on them.
- **No SQL of one system outside `typo3-database` and `typo3-schema`.** A test enforces it.
- **Values are always bound,** names are quoted by the platform, and `LIKE` is escaped by the platform.
- **Credentials** are in `settings.yaml` as `DB.Connections.Default`, as in TYPO3, the password from an
  environment variable. They never appear in logs, errors, `config show` or answers to assistants.
- **Limits that stay:** one connection (no table mapping to a second one), requests one after another.

## Tests

- `cargo test` needs no database server and runs everything on SQLite, as today.
- `Build/Scripts/rustDatabases.sh up` starts MariaDB 10.4 and 11.8, MySQL 8.0 and 8.4 and PostgreSQL
  10 and 18 in Docker, reachable only from this machine: the oldest and the newest version TYPO3 v14
  supports. `TYPO3_RUST_TEST_DATABASES=mariadb,mysql,postgres` then runs the suites on them, too;
  `Build/Scripts/rustTest.sh -d mariadb,mysql,postgres` does both.
- Each test has a database of its own, so suites run at the same time.
- A recording that is equal on all systems after normalization is stored once, with the systems it was
  recorded on. Differences are stored per system, never hidden by a weaker comparison:
  `<fixture>.systems.json` beside the fixture lists groups of servers and, for each group, the changes
  that turn the SQLite recording into theirs. [Building and testing](Building.md) describes how they
  are recorded.
- Rows of a table are compared in the order of their creation on SQLite only. The other systems
  return rows without `ORDER BY` in an order of their own, so there the rows are compared by `uid`.

### What the systems answer differently

Found by recording the same requests of the original on all systems:

| Difference | Systems |
|---|---|
| Texts compare and sort without case and by language rules (`utf8mb4_unicode_ci`): a login with the user name in another case succeeds, lists of users and exported records come in another order | MariaDB, MySQL |
| Columns of TCA type `json` have a JSON type; the server returns the text with sorted keys and spaces | MySQL |
| Times are stored in 32 bit columns: a start or end time after 2038-01-19 is refused | PostgreSQL |
| Floating point and decimal columns come back as text, such as `"0"` | PostgreSQL |
| Rows without `ORDER BY` come in the order of the primary key, or of the storage after updates | all but SQLite |
| The counter of a table follows rows inserted with their `uid` (MariaDB, MySQL) or does not (PostgreSQL); SQLite has no counter for most tables | all |
| Column names with capitals, as `TSconfig`, need quotes in SQL | PostgreSQL |
| A text that is no number is refused for a numeric column, on PostgreSQL an empty one, too; SQLite stores it | all but SQLite |
| The system information names the server: `MySQL 8.4.13`, `PostgreSQL 18.7` | all |

The answers to requests were otherwise the same on all systems in what was recorded: the frontend
with content elements and menus, the page and list modules, the form engine, the logins and the
operations of the DataHandler.

### What is compared on the servers

Recorded on all six servers and replayed there with `TYPO3_RUST_TEST_DATABASES`:

| Suite | Test |
|---|---|
| Frontend: content elements, menus, links | `typo3-frontend`, `content_rendering` |
| Frontend: files of extensions and storages, options of TypoScript | `typo3-frontend`, `extension_files` |
| Frontend: error pages, pages of type Link and Shortcut, static routes, route enhancers | `typo3-frontend`, `error_pages`, one scenario of the enhancers without MariaDB and MySQL |
| Frontend: logins, sessions, page cache, menus with restricted pages | `typo3-frontend`, `frontend_login` |
| Backend: login | `typo3-backend`, `backend_login` |
| Backend: page and list module | `typo3-backend`, `backend_modules` |
| Backend: form engine | `typo3-backend`, `form_engine` |
| Backend: download of records | `typo3-backend`, `record_download` |
| Backend: live search | `typo3-backend`, `live_search` |
| Backend and frontend: previews of pages with access rules, at another time or for a group | `typo3-backend`, `preview_access` |
| Backend: numeric searches of the record list | `typo3-backend`, `record_list_search` |
| Backend: info and reports modules | `typo3-backend`, `info_modules` |
| Backend users, groups, permissions | `typo3-beuser`, `beuser` |
| DataHandler | `typo3-datahandler`, `datahandler_oracle`, with the SQLite recordings |
| Form definitions of all storages | `typo3-form`, `foundation` |
| Forms: rows of submitted values | `typo3-form`, `frontend` |
| Forms in the backend: manager, editor, storages, permissions, content elements, lists | `typo3-form`, `data_handler`, `content_element`, `file_list`, `manager`, `editor` |
| Scheduler: module, forms, permissions | `typo3-scheduler`, `scheduler` |
| Redirects: hooks, visitors, changed addresses with undo, modules, forms, commands | `typo3-redirects`, `requests` |
| Schema and connection | `typo3-schema`, `typo3-database` |

The other recordings are compared on SQLite only. `Build/Scripts/rustTest.sh -d` lists them at its
end as replays without a recording on a server. By the name of their oracle:

| Crate | Not compared on servers |
|---|---|
| `backend` | AccessListeners, BackendAccess, BackendActions, BackendExtbase, BackendFiles, BackendGaps, BackendShell, Bookmarks, Camino, Csp, FormEngineFiles, FormEngineStyleguide, LinkBrowser, LiveSearchListeners, LoginListeners, LoginLogo, Mfa, PasswordReset, PolicyListeners, RecordPages, RecordTools, SiteConfiguration, StatusReport, SudoMode, SvgFiles, TypoScriptModules, UserRecords, UserSettings |
| `belog` | Belog |
| `beuser` | BeuserDebug, InitiatePasswordReset, SwitchUser |
| `extbase` | Mvc, Persistence, Property, Validation |
| `felogin` | Felogin |
| `fluid-typo3` | FluidTypo3 |
| `form` | FormFrontend, FormSubmission |
| `frontend` | Camino, ContentObjectRenderer, Debug, EidAndLinks, FrontendExtbase, FrontendLoginStorage, MountPointLinks, PageRendering, Protection |
| `page` | Page |
| `resource` | ImageProcessing, Resource |
| `routing` | Routing |
| `site` | Site, SiteWriter |
| `typoscript` | FrontendTypoScript |

RecordPages is recorded on the servers, but its fixtures leave out the database of a step that
changed nothing, and two recordings do not agree on these steps; its replay on servers is open.
Bookmarks writes values in its setup that PostgreSQL refuses for a `uuid` column.

Six requests are compared without the order of rows for which the original has none, on PostgreSQL
only, where rows without an order come as the storage holds them after earlier updates
(`ROWS_IN_STORAGE_ORDER` in `crates/backend/tests/common/module_requests.rs`): the list of the
content of a page with records of the same `sorting` (PostgreSQL 10), the users to compare, and the
list of sessions in four requests. A missing, additional or changed row still fails there; of a
session the written time and the id are compared through the table `be_sessions` instead.

Ten requests of the redirects are compared without the order of the error messages, on every server. The
DataHandler reads the errors of a second without an order, and the same server puts them the one or the other way
round. The number and the text of the messages are still compared.

47 lists of redirects are compared without the order of their rows on the servers
(`REDIRECTS_OF_THE_SAME_HOST` in the same file): they are sorted by the host only, and several of their redirects have
the same one. Each row is compared as a whole. SQLite compares their order, too, and all other lists of redirects keep
it on the servers.

The times of a server recording are moved to the clock of the SQLite recording. In the frontend logins
that put 4 ends of cache entries one second off; they are set to the time of the recorded request plus
the lifetime of 100 seconds.

## Schema

`typo3-schema` creates and updates the tables of an instance on every system, from the
`ext_tables.sql` of the packages and the TCA. The statements are those of TYPO3 with Doctrine DBAL
4.4, compared with recordings of the original on MariaDB 10.4 and 11.8, MySQL 8.0 and 8.4 and
PostgreSQL 10 and 18.

- **What is added is run:** new tables, fields and indexes.
- **What changes or removes something is only reported,** with the statements the database
  analyzer of TYPO3 offers: another type, default or collation of a field, another index, an unused
  table, field or index, and on MariaDB and MySQL another storage engine or character set of a
  table. The original changes the storage engine even when it only adds; here that is pending, too.
- **PostgreSQL and SQLite** run an update in one transaction: an error leaves the database as it
  was.
- **MariaDB and MySQL** end a transaction with every such statement. Each statement is complete or
  did not happen; after an error the statements before it stay, the message says how many, and the
  next update does the rest. The content is never touched.

| Difference | Systems |
|---|---|
| Text columns have the character set and collation of `defaultTableOptions`, tables the storage engine InnoDB | MariaDB, MySQL |
| An index has the length the definition gives, such as `title(40)`; elsewhere the whole column | MariaDB, MySQL |
| `FULLTEXT` and `SPATIAL` indexes are ordinary indexes | PostgreSQL, SQLite |
| Index names are unique in the database: `parent_<hash>` | PostgreSQL, SQLite |
| No `unsigned`; `uid` is an identity column; `ENUM` is a `VARCHAR`, `SET` is refused by the server | PostgreSQL |
| Defaults of `TEXT`, `BLOB` and `JSON` are expressions like `DEFAULT ('')` | MySQL |
| JSON is a `LONGTEXT` with a check | MariaDB |
| A UUID is a `CHAR(36)` with the comment `(DC2Type:guid)` | MariaDB, MySQL |
| An index is renamed with `RENAME INDEX`; before 10.5.2 it is dropped and created | MariaDB |
| A column whose name is a reserved word cannot have an index with a length, as in the original | MariaDB, MySQL |

## Parts

| Part | Content |
|---|---|
| Connection and SQL | platforms, drivers, query and expression builder, restrictions, raw SQL of all crates |
| Schema | `CREATE TABLE` and updates per system from `ext_tables.sql` and TCA; what could lose content is only reported |
| Tests | services, recordings per system, parallel suites |
| Sessions, caches, locks | what TYPO3 stores in the database and how it behaves with several requests |
| Console | `new --database`, `update`, snapshots, `doctor`, `package`, assistants read in a read-only transaction |
| Import | an existing TYPO3 project: database, files, sites, settings, see [Import](Import.md) |

## Connection and SQL

**State:** `typo3-database` connects to SQLite, MariaDB from 10.4.3, MySQL from 8.0.17 and PostgreSQL from
10, the versions the install tool of TYPO3 v14 accepts. The server and the console open the database of
`DB.Connections.Default`, see [Console](#console).

### Settings

`DB.Connections.Default` is read like `ConnectionPool` reads it:

| Setting | Meaning |
|---|---|
| `driver` | `mysqli` or `pdo_mysql` (MariaDB and MySQL), `pdo_pgsql`, `pdo_sqlite` |
| `host`, `port`, `unix_socket`, `user`, `password`, `dbname` | as in TYPO3; `path` for SQLite |
| `url` | `pdo-mysql://user:password@host:3306/name?charset=utf8mb4`; wins over the single settings |
| `charset` | `utf8` unless set, as in TYPO3; use `utf8mb4` for MariaDB and MySQL |
| `defaultTableOptions` | `charset`, `collation`, `engine` of new tables (`tableoptions` and `collate` are taken over) |
| `initCommands` | statements after connecting, one per line |
| `ssl_ca`, `ssl_cert`, `ssl_key` | TLS for `mysqli`; `driverOptions` 1007 to 1009 for `pdo_mysql` |
| `sslmode`, `sslrootcert`, `sslcert`, `sslkey` | TLS for PostgreSQL |
| `driverOptions` | the timeout for connecting (`2`, for `mysqli` `0`) and whether the certificate is checked (`1014`, for `mysqli` `21`) |

Everything else is an error that names the setting: `persistent`, `ssl_capath`, `ssl_cipher`, `sslcrl`,
`gssencmode`, `driverMiddlewares`, another `wrapperClass`, other drivers and other `driverOptions`.

- **TLS** is done by rustls, at least TLS 1.2. PostgreSQL follows `sslmode` of libpq: `disable`, `prefer`
  (the default: TLS when the server has it, unchecked), `require`, `verify-ca` and `verify-full`, which
  alone checks the name. Without `sslrootcert` the authorities of the operating system count (Debian and Ubuntu:
  the package `ca-certificates`). MariaDB and
  MySQL use TLS when one of the `ssl_*` settings is there and check authority and name unless the option
  says no; without `ssl_ca` the authorities of Mozilla count.
- **Passwords:** PostgreSQL logs in with SCRAM-SHA-256 and requires the proof of the server, or with md5
  for old servers. A password in clear text is only sent over TLS, a socket or to the own machine; libpq
  would send it anywhere. No message or debug output contains the password.
- **Time:** a server has 10 seconds to accept a connection, PostgreSQL also for the login, unless the
  setting says more.
  Statements have no limit, as in PHP.
- **A server that restarts** does not stop the HTTP server: a statement that only reads connects again
  and goes on. A statement that writes fails once, because nobody knows whether it ran, and so does an
  open transaction. A connection that idled for 30 seconds is asked before a write. While the server is
  away, requests are answered with status 503.

### What comes back

Values have the types the drivers of PHP return, recorded with PHP 8.2 on every system. `mysqli` and
`pdo_mysql` agree except where noted.

| | SQLite | MariaDB, MySQL | PostgreSQL |
|---|---|---|---|
| integer columns | integer | integer; `BIGINT UNSIGNED` above 2^63 and `YEAR` are text | integer |
| `DECIMAL` | number | text, `"10.50"` | text, `"10.50"` |
| `DOUBLE`, `FLOAT` | number | number | text, `"0.5"` |
| `SUM()` of integers, `AVG()` | number | text, `"18"` and `"2.5714"` | integer, and text for `AVG()` |
| `7 / 2` | `3` | `"3.5000"` | `3` |
| comparison as a value, `uid = 1` | `1` | `1` | `true`: PostgreSQL has booleans |
| a bound value that is selected | its type | its type | text |
| JSON columns | the text as stored | MySQL: normalized, keys sorted | `json` as stored, `jsonb` normalized |
| name of `COUNT(*)` | `COUNT(*)` | `COUNT(*)` | `count` |
| alias without quotes, `AS myAlias` | `myAlias` | `myAlias` | `myalias` |
| `CHAR(3)` with `'ab'` | `ab` | `ab` | `ab ` with the padding |
| rows of an `UPDATE` that changes nothing | counted | not counted | counted |

### What the systems do differently

All of this is TYPO3 on that system, recorded from the original, and the port does the same.

| | SQLite | MariaDB, MySQL | PostgreSQL |
|---|---|---|---|
| `=` on texts | exact | without case and accents, trailing spaces ignored (`utf8mb4_unicode_ci`) | exact |
| `like()` of the expression builder | without case for ASCII | without case | `ILIKE`: without case |
| `LIKE` in raw SQL | as above, and no escape character without `ESCAPE` | as above | with case |
| `ORDER BY` a text | by bytes | by the collation | by the locale of the database, bytes in the test servers |
| `NULL` in `ORDER BY` | first | first | last |
| rows without `ORDER BY` | by `uid` | by `uid` | by storage: an updated row moves to the end |
| `LENGTH()` | characters | bytes | characters |
| `UPPER()`, `LOWER()` | ASCII only | all letters | all letters |
| a text for an integer column, `'abc'` or `''` | 0 with the typed `insert()`, else stored as it is | 0 with the typed `insert()`, else an error | an error |
| a text compared with a number, `title = 0` | no row | every row whose text is no number | an error |
| too long, too large, negative for unsigned | stored | an error (strict mode) | an error |
| `1 / 0` | `NULL` | `NULL` | an error |
| a column that is neither grouped nor aggregated | allowed | MySQL: an error; MariaDB allowed | an error |
| `WHERE flags & 2`, a number as condition | allowed | allowed | an error: `(flags & 2) <> 0` |
| `"text"` in double quotes | a name, or a text when there is no such name | a text | a name |
| `'a' || 'b'` | `ab` | `0`: a logical or | `ab` |
| `UPDATE` or `DELETE` with a subquery on the same table | allowed | MySQL: an error | allowed |
| `lastInsertId()` after an insert with a given `uid` | that `uid` | that `uid` | the last value of the sequence, which is not moved: later inserts can collide |
| `lastInsertId()` when nothing was generated | the last row id | an error | the last value of the sequence; an error before the first |
| `truncate()` | counter goes on | counter starts again | counter goes on |
| an insert without columns | an error | a row of defaults | an error |
| after an error in a transaction | goes on | goes on | every statement fails until the rollback |
| a NUL character in a text | stored when bound; `quote()` cuts there | stored | cut there, silently |
| a boolean for a `TINYINT` column, `"5"` | 5 | `mysqli` 5, `pdo_mysql` 1 | – |

### Rules for SQL in the other crates

`crates/database/tests/neutral_sql.rs` reads the string literals of all crates but `typo3-database` and
`typo3-schema` and fails on:

- functions and words of one system, wherever they stand: `instr(`, `IIF(`, `PRAGMA`, `sqlite_master`,
  `VACUUM`, `AUTOINCREMENT`, `INSERT OR`, `typeof(`, `COLLATE NOCASE`, `FIND_IN_SET(`, `IFNULL(`,
  `GROUP_CONCAT(`, `REPLACE INTO`, `ON DUPLICATE KEY`, `UNIX_TIMESTAMP(`, `SIGNED`, `information_schema`,
  `ILIKE`, `string_to_array`, `ON CONFLICT`, `pg_…`, `LASTVAL`, `RETURNING`, and `ESCAPE '` written by hand;
- names quoted by hand, `"uid" = 1` or `"pages"."uid"`: MySQL reads them as texts, and a text equals 0
  there. Plain names need no quotes, others go through `quote_identifier()`;
- inside of statements: `||`, `::`, backticks, `LIKE`, `CAST(`, `CONCAT(`, `SUBSTR(`, `LENGTH(`, `TRIM(`,
  `UPPER(`, `LOWER(`, `IF(`, `LPAD(` and its relatives, `rowid`, `LIMIT -1`, `LIMIT 1, 2`, `GLOB`,
  `TRUNCATE`, `NOW()`, `RANDOM()`, `REGEXP`, `TRUE`, `FALSE`, `NULLS FIRST`, JSON and date functions.

The expression builder has these for every system; `Connection` has `table_names()`, `table_info()`,
`truncate()`, and for SQLite files `copy_into()`, `vacuum()` and `integrity_check()`.

### Recordings

`Build/Scripts/rustDatabaseOracle.sh` runs the scenarios in `crates/database/oracle/scenarios/` with
TYPO3's `Connection`, `QueryBuilder` and `ExpressionBuilder` on SQLite and the six servers, with `mysqli`
and with `pdo_mysql`, and writes `crates/database/tests/fixtures/systems/`: the SQL text, rows with their
types, affected rows, generated ids, and class, code and SQLSTATE of exceptions. Equal answers are stored
once with the names of their systems. `crates/database/tests/oracle.rs` replays them on SQLite and on the
servers `TYPO3_RUST_TEST_DATABASES` names. `Build/Scripts/rustDatabaseTls.sh up` starts a PostgreSQL with
TLS for `tests/tls.rs`.

## Console

**State:** the server and the commands of the console work with the database of the settings.

| Command | On a database server |
|---|---|
| `new --database` | asks for the connection, creates the database if it may, never uses one with tables unasked, see [Console](Console.md#on-a-database-server) |
| `start`, `dev`, `serve` | wait for the database at the start; 503 while it is away later |
| `update` | creates and changes tables with the statements of the system |
| `user …`, `routes`, `config show` | as on SQLite; the password of the database is hidden |
| `doctor` | version, character set, collation, SQL mode, missing rights, differences to the schema |
| `snapshot` | an own dump through the connection; a restoration is complete or undone |
| `package` | the database stays on its server; the package connects with the settings of the instance |
| `demo` | always SQLite |
| assistants (MCP) | read in a read-only transaction of one moment; writes of a rendering are discarded |

- The password is nowhere but in the environment or in `settings.yaml`: not in messages, the log, the
  503 page, `doctor`, `config show` or the answers of the assistants.
- Messages of a server lose the values they repeat (`near '…'`, `Duplicate entry '…'`, `Key (…)=(…)`);
  names of tables and columns stay.
- A dump is read and written row by row. Measured with 500 MB in 250 rows on MariaDB 11.8, MySQL 8.4 and
  PostgreSQL 18: at most 38 MB of memory while dumping and 92 to 143 MB while restoring. One row is in
  memory several times: with a field of 50 MB it was 392 to 485 MB.
- A row larger than `max_allowed_packet` of MariaDB or MySQL is refused when the dump is loaded, before
  anything has changed; the message names the table and the limit.
- Tests of a project (`typo3-rust test`) run on a copy of the SQLite file; a project on a server is
  refused with that reason.
- The recorded scenarios of the DataHandler replay on all six servers with the fixtures of SQLite:
  rows are compared by uid, and the sessions on MariaDB and MySQL have the `sql_mode` of the
  original's functional tests. `DataHandler-DatetimeLegacy` is not compared on PostgreSQL, where the
  original does not run it.
- Prepared statements are closed after each use: MariaDB and MySQL have one limit for those of all
  connections.
- PostgreSQL keeps the times of TYPO3 in 32 bits. The demo content has one start time in 2100, which
  becomes the last possible one there, in 2038.
