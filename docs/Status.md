# Status

[Back to the README](../README.md)

This page lists what is missing. The [porting log](../PORTING.md) has the details per subsystem.
Percentages are estimates, not measurements. A request that needs something missing answers with
status 501 ("Not supported by the Rust port yet").

## Limits

- **Database:** SQLite only. MySQL, MariaDB and PostgreSQL are not supported.
- **One request at a time:** the server handles TYPO3 requests on a single thread.
- **Cache:** the page cache lives in memory and is empty after a restart.
- **Extensions:** PHP code does not run, so extensions need a Rust version.
- **Setup:** an instance starts from a snapshot that the PHP original writes. There is no installer.
- **Security:** the code has had no security audit.

## In progress

- The default theme of TYPO3 v14, Camino, as a showcase: the website and editing it in the backend

## Open

### Frontend
- The Extbase plugins of TYPO3, such as the login plugin `felogin` (the demo uses a plain form)
- GIFBUILDER and the SVG content object
- Multi-factor login of website users

### Backend
- Modules for users, permissions, the log, sites, TypoScript and the reports
- URL suggestions while typing a page title
- Multi-factor login and login notification mails
- Workspaces
- Some form fields, such as the country select, and form functions of extensions

### Files
- Uploading SVG files, because the SVG sanitizer is not ported
- Storage drivers other than the local one

### Whole areas
- **System extensions:** form, install, workspaces, scheduler, redirects, indexed_search, impexp,
  linkvalidator, dashboard, adminpanel, webhooks, reactions, seo and others

## After the port

1. **Tools for developers:** a guide for contributors, a development server with hot reloading, a way to
   add extensions to the server without changing its code, and a build of the finished package.
2. **Native Rust instead of emulated PHP**, for more requests and more speed; see
   [PHP emulation](PhpEmulation.md#the-plan-after-100).
