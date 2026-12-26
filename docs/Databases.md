# Databases

[Back to the README](../README.md)

**State: being built.** Today only SQLite works. This page is the plan the work follows.

The goal is that an existing TYPO3 site runs with the database it has: MariaDB, MySQL or PostgreSQL, in
the versions TYPO3 v14 supports, besides SQLite.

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
| The system information names the server: `MySQL 8.4.13`, `PostgreSQL 18.7` | all |

The answers to requests were otherwise the same on all systems in what was recorded: the frontend
with content elements and menus, the page and list modules, the form engine, the logins and the
operations of the DataHandler.

## Parts

| Part | Content |
|---|---|
| Connection and SQL | platforms, drivers, query and expression builder, restrictions, raw SQL of all crates |
| Schema | `CREATE TABLE` and updates per system from `ext_tables.sql` and TCA; what could lose content is only reported |
| Tests | services, recordings per system, parallel suites |
| Sessions, caches, locks | what TYPO3 stores in the database and how it behaves with several requests |
| Console | `new --database`, `update`, snapshots, `doctor`, `package`, assistants read in a read-only transaction |
| Import | an existing TYPO3 project: database, files, sites, settings; follows after the parts above |
