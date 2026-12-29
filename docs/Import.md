# Importing a TYPO3 project

[Back to the README](../README.md)

You have a project of TYPO3 14 (PHP) and want it as a project of TYPO3 Rust:

```bash
typo3-rust import ~/projects/shop --check     # says what will be taken over, writes nothing
typo3-rust import ~/projects/shop             # creates ~/projects/shop-rust and starts it
```

The original stays exactly as it is: its files and its database are only read. PHP is not needed.
If something fails, nothing is left; after an interruption (Ctrl+C, a crash) the same command removes
what was written and starts again.

At the end a list says what was taken over, what does not work, and what you have to decide.

**How much of a site works depends on its extensions.** PHP code of extensions does not run. Sites with the
system extensions and their own templates come over almost completely. Sites whose theme or content needs PHP
do not work well yet: of a site with Bootstrap Package, no page was complete and most failed. With `news` or
`container`, their content is left out. `--check` names this before anything is written.

## The database is in DDEV or Docker

Its server usually listens only inside of its network. Export it and import the file:

```bash
cd ~/projects/shop
ddev export-db --file=/tmp/shop.sql.gz
typo3-rust import . ../shop-rust --dump /tmp/shop.sql.gz
```

`--dump` takes the output of `ddev export-db`, `mysqldump` and `mariadb-dump`, also compressed with
gzip. The file is only read: no statement in it is run, and a file with statements that these programs
do not write is refused.

Or name the address the server has on this machine, which `ddev describe` shows:

```bash
export SHOP_PASSWORD=db
typo3-rust import ~/projects/shop --source-host 127.0.0.1 --source-port 32801 \
    --source-user db --source-password-env SHOP_PASSWORD
```

## The new database

Without an option it is a file of SQLite in the new project. The options of
[`new --database`](Console.md#on-a-database-server) choose a server, whatever system the original has:

```bash
export TYPO3_DB_PASSWORD=…
typo3-rust import ~/projects/shop --database mariadb --database-name shop_rust
```

- The database is created when it is missing. One with tables is refused; with
  `--database-with-tables` it is used as long as no table has a name the import needs.
- The content is read as it is at one moment, row by row, over a connection that cannot write.
- While a file of SQLite is read, writes of the running original wait. Import when nobody works there.
- A table with 2 million rows (1 GB as a dump) took 40 s from MariaDB to SQLite, and 87 s from the dump,
  with 44 MB of memory at most, measured on a laptop.
- **Tables no extension here knows** are copied, too, and named.
- **Left out** are caches, sessions, locks and the list of processed images. TYPO3 makes them again.
- Views, triggers, procedures and foreign keys are not taken over.

Where the new system cannot hold a value, the nearest one is stored, and the list names the column, the
number of values and some of the records:

| Value | Where | Becomes |
|---|---|---|
| Times after 2038-01-19 in columns of 32 bits | PostgreSQL | the last possible time |
| `0000-00-00`, times beyond 24 hours | PostgreSQL | empty |
| Dates that do not exist, such as 2024-02-30 | MariaDB, MySQL, PostgreSQL | empty |
| Whole numbers above 2^63 | SQLite, PostgreSQL | the largest number |
| Texts in columns of numbers, which SQLite stores | MariaDB, MySQL, PostgreSQL | the number they begin with, or 0 |
| Bytes that are no UTF-8 in texts | all | � |
| NUL characters in texts | PostgreSQL | removed |
| JSON that is none | all | empty |
| A text longer than its column, which SQLite stores | MariaDB, MySQL, PostgreSQL | the column gets longer |

## Settings

`config/system/settings.php` (in classic mode `typo3conf/system/settings.php`) becomes
`instance/typo3conf/system/settings.yaml`, which only you can read. The encryption key is the same, so
that links, hashes and logins stay valid.

- `getenv('NAME')` and `$_ENV['NAME']` become [`$get: {env: NAME}`](Configuration.md#values).
- **The password of the database** is not taken over: the new project has its own database.
- **The password of the mail server** is not written into a file. It comes from the environment variable
  `TYPO3_MAIL_PASSWORD`, unless you import with `--keep-passwords`.
- **`additional.php` is code and is not run.** The list names each setting it assigns, with file and line.
  Write what you need into [`additional.yaml`](Configuration.md#operations).
- `SERVER.skipUnsupportedContent` is on, see [below](#content-that-needs-php-code).

## Extensions

Every active extension is copied to `packages/` with its templates, assets, TypoScript, site sets and tables.
Its PHP configuration becomes YAML, as with [`convert`](Extensions.md#converting-an-extension).

- **Docker is only needed for the rest:** what Rust code does not understand goes to the converter in PHP, and so do
  tables with outdated TCA. Without Docker both are named in the report.
- **A statement nobody understands is left out** and named with file and line. The rest of the file is used.
  A file the server cannot load is left out as a whole, so that the project starts.
- **PHP code does not run.** The report names the plugins, ViewHelpers, data processors, middlewares, event listeners,
  hooks, commands and tasks of each extension. What takes part in permissions says "this check does not take
  place": read these entries before the site goes online.
- **The Content Security Policy** of an extension comes along as a whole. If a rule is not understood, the report says that
  the site is less protected than before: write the file by hand before the site goes online.
- **Hooks that keep records together**, such as those of b13/container: while the extension has no Rust code, the
  server refuses to copy, move, delete, restore or translate an element that others belong to, and says why. Editing
  works, and so do all commands for whole pages. This is known from a column in which a record names another one of its
  table, such as `tx_container_parent`, also when the registration of the hook could not be read. The report names every
  other hook of this kind as "protects data", because nobody can tell what it does.
- Content Blocks are not read. Files of a library in `vendor/` that a template names have to be copied.
- Files that start with a dot, `node_modules/`, keys, links that leave the extension and the `vendor/` directory of
  Composer in an extension are not copied. Version 0.2.0 left out every directory named `vendor`, also below
  `Resources/`: import the project again, or copy these directories. The start of the server and `typo3-rust doctor`
  name them for bootstrap_package.
- A site set whose extension is missing is taken out of the site, because the site would not answer otherwise.

### bootstrap_package

This program has the PHP code of [bk2k/bootstrap-package](https://github.com/benjaminkott/bootstrap_package) in
Rust: data processors, ViewHelpers, conditions, SCSS and the icons in the forms of the backend. It runs when a project
has the extension, there is nothing to set up. Templates, TypoScript, SCSS and images are those of your copy.

- **It was compared with version 16.0.1.** With another version 16, or with changed PHP code of the extension, it runs
  as well. The report, the start of the server and `typo3-rust doctor` say so: compare the pages with the original.
  Other major versions get no Rust code.
- **Rust code of the project for the same class comes first.**
- **Fonts from Google Fonts are left out**, and `typo3-rust check` names every page with one. The original copies the
  fonts from Google to the server; a link to Google would tell Google the address of every visitor.
- **SCSS becomes CSS** when a page needs it for the first time, and again when a file or a setting has changed. The
  check at the end of the import does that already. The compiler is [grass](https://github.com/connorskees/grass),
  not scssphp; colors that are calculated from `hsl()` can differ by 1 of 255.
- `@import` reads only SCSS and CSS files of active extensions. A stylesheet has 30 seconds, 1 GB of memory and
  16 MB of source. An error in it is an error of the page, with the file and the line, and the server waits a while
  before it tries again.
- Source maps (`cssSourceMapping`) are left out.

### Content that needs PHP code

With `SERVER.skipUnsupportedContent: true` in `settings.yaml` a content element that needs PHP code is left out, and
the rest of the page works. **It is a help for the time after an import**, not a setting for a finished site:
visitors get status 200 although something is missing. New projects do not have it, there such a page answers with
status 501.

- Only the innermost element is left out, not the container it is in. What it changed before it failed, such as
  title, headers, assets and cache tags, is undone.
- These parts are left out, too, because neither the content nor access depends on them: page title providers, the
  hook `generateMetaTags`, and the provider of one sitemap in the index.
- Everything else still answers with status 501: page templates, menus, middlewares, login services.
- **A request for the element itself answers with status 501**, such as the detail page of a news plugin or a form
  that is sent. Otherwise a visitor would think that the form has arrived.
- A page with something left out is not cached.
- Backend users who may see the page find a note in place of the element.

The log at each start, `typo3-rust doctor` and the control center say how many elements are concerned,
`typo3-rust check` names each of them.

## The check of all pages

After the import every page is requested once, in each language it is translated to. The same at any time:

```bash
typo3-rust check                                      # pages, links on them and the sitemap
typo3-rust check --compare https://www.example.com    # and the differences to the original
typo3-rust check --login anna                         # and the pages behind a login, as this website user
```

- The result starts with a sentence for each site: how many pages are complete, how many work with something left out,
  and how many do not work.
- The causes are grouped: "15 pages: The page title provider … is left out" instead of 15 errors.
- Pages are requested as a visitor without login. The summary says how many were not checked because they need one.
- `--login` checks those as the website user you name. The password is asked for, or comes with `--password-stdin` or
  `--password-env NAME`. Neither name nor password are in the report. The check logs in like the user, so it changes
  the time of the last login, and logs out at the end. It does not follow links with parameters on these pages: one of
  them could delete something.
- The project does not have to run. A check leaves what visits leave: processed images and their records.
- `--compare` sends only GET requests to this address, at most four in a second, and follows no redirects. It compares
  status, title, headings and the lines of text. With several sites name one with `--site`. Only this comparison shows
  that a page has the same error in the original. Such causes come last.
- `--limit` is the most requests (5000), `--all` shows all pages of a cause.

## The report

The list at the end is also in the new project, as `import-report.md` for people and `import-report.json` for scripts:
first in short how many pages of each site work and whether a protection of the original is missing, then what was taken
over, what needs a decision, what does not work, and the next steps. It has no passwords, no mail
addresses and no texts of records. Pages are named by their uid.

## Users

Passwords, second factors and rights are as before: everybody logs in with the old password.

One thing can stop a login to the backend: a condition in the TSconfig of a user or a group with a function
or variable that an extension adds in PHP. Nobody can tell whether it is true, and so which rights it gives.
Administrators log in, the condition is false for them. Others get status 501. The list names users and groups with
conditions if an extension of the project has such functions, and the log of the server names the condition.

## Files and sites

- The directories of all local storages are copied, also those beside `fileadmin/`. Where the file
  system can (APFS, Btrfs, XFS), copies are clones, which take no time and no space. `_processed_/` is left out.
- A storage outside of the web directory moves into the instance, and its record gets the new path.
  Files of storages that are not public are not served.
- **`.htaccess` has no effect.** The list names files with such rules in storages: what they protect can
  be public.
- **Nothing outside of the project is read**, also not over symbolic links. Allow a directory with
  `--outside`, for example the shared `fileadmin` of a deployment:

  ```bash
  typo3-rust import /var/www/releases/12 ~/shop-rust --outside /var/www/shared
  ```

- Copies are files of their own: what you change, replace or delete in the new project never reaches the original.
- Processed images are made again, which needs GraphicsMagick or ImageMagick on this machine. Without it pages show
  images in their original size, and the list says so.
- The sites come with all their files and with what they import from other directories of the
  configuration. A site whose `base` has a host still answers only to this host. To see it on your
  machine, change `base` to `/` in the new project.

## Other versions

Only TYPO3 14 is imported. The step from an older version changes the database, which TYPO3 itself has to
do. `--check` also reads older projects as far as possible.

From TYPO3 13, in a **copy** of the project with a copy of its database:

```bash
composer require --with-all-dependencies "typo3/cms-core:^14.3" …   # all typo3/cms-* packages of composer.json
vendor/bin/typo3 extension:setup
vendor/bin/typo3 upgrade:run
typo3-rust import .
```

If Composer stops in `ClassAliasMapGenerator`, run `composer install` once more. Extensions need a version for
TYPO3 14. From older versions go one major version after the other. In a project with SQLite `upgrade:run` can
fail with an error of Doctrine. The import does not notice what a wizard has not done, except tasks of the
scheduler, which it names.

Tasks of the scheduler from before TYPO3 14 that no wizard has migrated are named; they do not run.

## All options

`typo3-rust help import` lists them. `--json` gives the list of findings to scripts.
