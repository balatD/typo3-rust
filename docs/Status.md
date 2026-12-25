# Status

[Back to the README](../README.md)

This page lists what is missing. The [porting log](../PORTING.md) has the details per subsystem.
Percentages are estimates, not measurements. A request that needs something missing answers with
status 501 ("Not supported by the Rust port yet").

## Limits

- **Database:** SQLite only. MySQL, MariaDB and PostgreSQL are not supported.
- **One request at a time:** the server handles TYPO3 requests on a single thread.
- **Cache:** the page cache lives in memory and is empty after a restart.
- **Extensions:** PHP code does not run, so extensions need a [Rust version](Extensions.md).
- **Setup:** `typo3-rust new` creates a site. There is no installer in the browser and no
  extension manager.
- **Composer:** the extensions of an instance come from `typo3conf/system/extensions.yaml`, not from
  Composer.
- **Security:** the code has had no security audit.

## Open

### Frontend
- Mails with attachments, mail spools, and mail services other than SMTP and sendmail
- GIFBUILDER and the SVG content object
- The login form on error pages. Website users with an active MFA provider cannot log in; TYPO3 has
  no second step for them either

### Backend
- MFA providers of extensions, and the command `backend:resetpassword`
- The [status report](#the-status-report)
- The Content Security Policy module
- The live search, and downloading records from the record list
- Workspaces
- Some form fields, such as the country select, and form functions of extensions

### Files
- Uploading SVG files, because the SVG sanitizer is not ported
- Storage drivers other than the local one

### Whole areas
- **System extensions:** form, install, workspaces, scheduler, redirects, indexed_search, impexp,
  linkvalidator, dashboard, adminpanel, webhooks, reactions, seo and others

## What extensions can do

[Backend pages, listeners of 79 events, and hooks of the DataHandler](Extensions.md#the-rust-crate) can be written in Rust.
Without an interface are:

- 10 of the 69 events that decide about access: those of the live search, downloads of records, the Content
  Security Policy, a failed second factor, and of form, indexed_search and lowlevel
- Other hooks, middlewares, scheduler tasks, FormEngine nodes and login services
- `before` and `after` of listeners

The server names hooks and middlewares it does not call when it starts, `typo3-rust convert` also listeners.

## The status report

`system_reports_status` answers 501, because most of its checks are about PHP. The other reports work.

- **Useful as they are:** the reference index, encrypted connection and `lockSSL`, trusted hosts,
  `fileDenyPattern`, exported files, missing files and folders of storages, conflicting redirects
- **Need a new meaning:** version and environment of the Rust server instead of those of PHP, the
  image library of the port instead of ImageMagick, writable folders
- **To leave out:** XCLASSes, PHP modules, Memcached, the MySQL character set, `.htaccess`, exception
  handlers, install tool and Composer checks

## After the port

**Native Rust instead of emulated PHP**, for more requests and more speed; see
[PHP emulation](PhpEmulation.md#the-plan-after-100).
