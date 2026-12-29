# Status

[Back to the README](../README.md)

This page lists what is missing. The [porting log](../PORTING.md) has the details per subsystem.
Percentages are estimates, not measurements. A request that needs something missing answers with
status 501 ("Not supported by the Rust port yet").

## Limits

- **Database:** SQLite, MariaDB, MySQL and PostgreSQL, one connection. [Import](Import.md) takes the
  content of an existing TYPO3 project. [Databases](Databases.md) names what is compared with the original on each system.
- **One request at a time:** the server handles TYPO3 requests on a single thread.
- **Cache:** the page cache lives in memory and is empty after a restart.
- **Extensions:** PHP code does not run, so extensions need a [Rust version](Extensions.md). `typo3-rust import` takes over
  their configuration and templates and [names the rest](Import.md#extensions).
- **Setup:** `typo3-rust new` creates a site. There is no installer in the browser and no
  extension manager.
- **Composer:** the extensions of an instance come from `typo3conf/system/extensions.yaml`, not from
  Composer.
- **Security:** the code has had no security audit.

## Import of existing projects

`typo3-rust import` is new; [Import](Import.md) says what it does. Missing are:

- Projects of other versions than 14; `--check` reads them
- A second database connection, and tables mapped to one
- Views, triggers, procedures, foreign keys and generated columns
- Dumps of PostgreSQL, and dumps other programs than `mysqldump` and `mariadb-dump` wrote, such as phpMyAdmin
- `additional.php`: its settings are named and not taken over
- Functions and variables for conditions that extensions add in PHP and that have no Rust code. In the user TSconfig, only administrators
  can log in with one

## Open

### Frontend
- Mail spools, and mail services other than SMTP and sendmail
- GIFBUILDER
- Dates in languages (`stdWrap.formattedDate`, `strftime`, `pattern` of `f:format.date`): names of months and days for
  the languages TYPO3 has translations for, names of time zones for UTC and Europe. Other languages have numeric dates
  only. `strftime` uses the language of the page; TYPO3 needs its locale on the server for that
- Error handlers of a site in PHP, other than the three classes of the core
- A site with the base `/` and an address of its own as error page, such as `https://my-site/404`: the server cannot
  know that the address is its own, handles one request at a time and waits for itself, up to 30 seconds. Use the page
  (`t3://page?uid=…`) or give the site a base with its host
- PHP functions of extensions in `userFunc`, `preUserFunc` and `postUserFunc`: the page shows no content of them. The
  function is named in the log and among the problems of the page. Functions for conditions, data processors and hooks
  of the page renderer [can be written in Rust](Extensions.md#the-rust-crate)
- Website users with an active MFA provider cannot log in; TYPO3 has no second step for them either

### Backend
- MFA providers of extensions
- Workspaces
- Form functions of extensions
- Classes of extensions for suggestions in relation fields (`receiverClass`, `renderFunc`) and for
  generated passwords
- Fields that store date and time in columns of the database made for them (`dbType`), such as those of the timeline
  items of bootstrap_package: their form answers with status 501
- Return addresses with a scheme (`https://…`); local ones work

### Files
- SVG files in encodings other than UTF-8, UTF-16, ISO-8859-1 and ASCII: they cannot be uploaded
- Storage drivers other than the local one

### Forms (EXT:form)
- Moving form definitions from files to the database: neither the command `form:definition:transfer`
  (`TransferFormDefinitionCommand`) nor the upgrade wizard `FileFormsToDatabaseUpgradeWizard`
- The wizard `FinisherTranslationLanguageUpgradeWizard`, the hook
  for imports with impexp and the forms in the Configuration module
- The hook `buildFormDefinitionValidationConfiguration`: with it the form editor answers with status 501

### Console commands
`typo3-rust command` runs `scheduler:run`, `scheduler:execute`, `scheduler:list`, `backend:resetpassword`,
`form:cleanup:uploads`, `redirects:checkintegrity`, `redirects:cleanup` and those that extensions bring in Rust. These of the core are missing:

- **core:** `asset:publish`, `cache:flush`, `cache:flushtags`, `cache:warmup`, `extension:list`, `extension:setup`,
  `dumpautoload` (`extension:dumpclassloadinginformation`), `language:domain:list`, `language:domain:search`, `language:update`,
  `lint:yaml`, `mailer:spool:send` (`swiftmailer:spool:send`), `messenger:consume`, `referenceindex:update`, `site:list`,
  `site:show`, `site:sets:list`, `site:validate`, `upgrade:run`, `upgrade:list`, `upgrade:mark:undone`
- **backend, install, extensionmanager:** `backend:lock`, `backend:unlock`, `backend:user:create`, `setup`, `setup:begroups:default`, `install:password:set`, `extension:activate`,
  `extension:deactivate`
- **lowlevel:** `cleanup:deletedrecords`, `cleanup:flexforms`, `cleanup:localprocessedfiles`, `cleanup:missingrelations`,
  `cleanup:orphanrecords`, `configuration:show`, `configuration:set`, `configuration:remove`, `debug:backend:modules`,
  `debug:backend:routes`, `syslog:list`
- **others:** `cleanup:previewlinks`, `cleanup:versions`, `workspace:autopublish`, `fluid:analyse`, `fluid:cache:warmup`,
  `fluid:namespaces`, `fluid:schema:generate`, `form:definition:transfer`, `impexp:export`,
  `impexp:import`, `styleguide:generate`, `styleguide:example:var-dump`

`typo3-rust` has its own ways for some, such as `update` for `extension:setup` and `user create` for `backend:user:create`.

### Scheduler (EXT:scheduler)
- The tasks of other system extensions: links of linkvalidator, recycler, reports and the list of extensions. **Tasks
  without Rust code are shown and never run**, see [the console](Console.md#scheduler)
- Garbage of the cache backends `FileBackend` and `RedisBackend` and of own ones, tables and files on another database
  connection: such a task fails and says so, and the form for optimizing tables answers with status 501 if some tables
  are on another connection
- `AdditionalFieldProviderInterface`, which TYPO3 has deprecated: its form and saving such a task answer with
  status 501 and the name of the class
- The migration of tasks from before TYPO3 14

### Redirects (EXT:redirects)
- `RedirectWasHitMessage`, which EXT:webhooks sends
- `redirects:cleanup --days` takes whole numbers only, PHP also understands "1 month 2"

### SEO (EXT:seo)
- The dashboard widget "Pages without meta description", because EXT:dashboard is not ported

### Whole areas
- **System extensions:** install, workspaces, indexed_search, impexp,
  linkvalidator, dashboard, adminpanel, webhooks, reactions, recycler, lowlevel, opendocs,
  styleguide and others

## What extensions can do

[Backend pages, listeners of 125 events, and hooks of the DataHandler](Extensions.md#the-rust-crate) can be written in Rust.
Without an interface are:

- 2 of the 69 events that decide about access: those of indexed_search and lowlevel
- Other hooks, middlewares, field controls of FormEngine and login services
- `before` and `after` of listeners

The server names hooks and middlewares it does not call when it starts, `typo3-rust convert` also listeners.

## Content Security Policy

Backend and frontend send the policies of `Configuration/ContentSecurityPolicies.yaml` of the extensions,
of `csp.yaml` of a site and of the resolutions that were accepted in `System > Content Security Policy`.
Only system maintainers can use the module.

Browsers report violations to `@http-reporting`. Anybody can call it, so the Rust server has limits:

- Only a report with the signature of a policy is stored.
- A report has at most 64 KiB (status 413).
- At most 100 reports of an anonymized address and 1000 altogether are accepted in a minute, and none
  while 50,000 are stored (status 429). "Remove all" in the module makes room.

A semicolon or a comma in an address is encoded in the header, because it would end the directive or the
policy.

A source like `'hash-proxy-{"type":"sha256","glob":"EXT:site/Resources/Public/*.js"}'` stands for the hashes
of files. With `urls` instead of `glob` the server requests these addresses itself, and uses their hashes for
a week or until it restarts. `resources` takes `EXT:` and `PKG:` only.

## The status report

`System > Reports > Status Report` (EXT:reports) checks the instance as the Rust server sees it.
Checks of extensions written in PHP are not called.

Unchanged from TYPO3: trusted hosts pattern, file deny pattern, XML/T3D export files, HTTPS and `lockSSL`,
reference index, permissions of created files and folders, missing and inconsistent files of the storages,
WebP and AVIF support, conflicting redirects (with EXT:redirects).

| Check | What it means here |
|---|---|
| TYPO3 | The version this port is based on, and the version of the port. Nobody asks typo3.org for releases. |
| File System | The server can write `typo3temp/`, the database file and its folder; `fileadmin/` and `typo3conf/sites/` should be writable. Missing folders are created. |
| Registrations of extensions | What extensions register and no Rust code calls, see [Configuration](Configuration.md#how-typo3_conf_vars-is-computed). A warning. |
| Checks of extensions | The part of these that takes part in permissions. An error: what such a check forbids is allowed. |
| Server | The version of the server and of SQLite, the operating system and the application context. |
| Image library | GraphicsMagick or ImageMagick as `GFX/processor` says, and whether the server found it and can run it. |
| Database schema | An error when tables, fields or indexes are missing, which `typo3-rust update` adds. A notice for what is unused or different. |
| Well-known password | Backend users that can log in with the password of the demo. At most 10 users are checked at a time, because each takes a moment; the others follow when the report is opened again. |

Left out, because they are only about PHP: replaced classes (part of the registrations), PHP modules,
Memcached, the MySQL character set, `.htaccess`, exception handlers, the install tool, upgrade wizards,
the response of the web server and Composer. The mail with the report is a task of EXT:scheduler, which is
not ported. In TYPO3 v14 the system information in the toolbar has no messages from this report; "About
TYPO3 CMS" shows its highest severity.

## After the port

**Native Rust instead of emulated PHP**, for more requests and more speed; see
[PHP emulation](PhpEmulation.md#the-plan-after-100).
