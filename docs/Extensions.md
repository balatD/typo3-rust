# Writing extensions

[Back to the README](../README.md)

An extension keeps its usual TYPO3 files. Only its PHP classes are replaced by a Rust crate. It can
lie anywhere on disk, and adding one changes nothing in this repository.

| Part | Where it comes from |
|---|---|
| Templates, labels, TypoScript, site sets, FlexForms, CSS, JavaScript | the files, read by the Rust server |
| TCA, `ext_localconf.php`, `ext_tables.sql`, `Services.yaml` | the files, evaluated by **PHP in Docker** with `typo3-rust snapshot` |
| Controllers, models, repositories, validators, ViewHelpers, event listeners, `userFunc`, `itemsProcFunc` | the Rust crate, compiled into the server |

There are no plugins at runtime: Rust has no stable binary interface. The tool generates a small
crate that depends on the server and your extensions, and builds one binary from it.

## First extension

You need Rust, Docker and, once, the PHP packages and the tool:

```bash
Build/Scripts/runTests.sh -b docker -s composer -- install
cargo build -p typo3-server
export PATH="$PWD/target/debug:$PATH"
```

Then, in any empty directory:

```bash
typo3-rust new-extension packages/book_list
typo3-rust snapshot
typo3-rust test
typo3-rust dev
```

Open <http://127.0.0.1:8080/booklist-items>. The list is empty. Log in at
<http://127.0.0.1:8080/typo3/> as `admin` with the password `password`, open the page
"BookList Items" in the module Records, create an item, and it appears on the page.

The project now has this structure:

| Path | Content |
|---|---|
| `typo3-rust.json` | the list of extensions |
| `packages/book_list/` | the extension |
| `instance/` | database, sites, files and the snapshot of PHP (`instance.json`) |
| `build/` | the generated crate; do not edit it, do not commit it |

## The project file

```json
{
  "extensions": ["packages/book_list", "/somewhere/else/my_theme"]
}
```

Paths are relative to the file or absolute. An extension without `Cargo.toml`, such as a theme, is
only listed. After a change of the list run `typo3-rust snapshot` and start `typo3-rust dev` again.

## The snapshot

`typo3-rust snapshot` runs the original TYPO3 in Docker with your extensions and stores the result
in `instance/`.

- **The first time** it creates the instance: a page "Home", one page for each plugin, the
  administrator `admin` and an own encryption key. The site uses the site sets of the extensions; if
  none defines a `PAGE`, `instance/typo3conf/sites/main/setup.typoscript` has a simple one.
- **Later** it updates the configuration and adds new tables, fields and indexes to the database.
  Records, files and sites stay. Fields and tables that are gone from the TCA or changed their type
  stay as they are. A new plugin gets no page; add it in the backend.

Settings of `TYPO3_CONF_VARS` belong in an `ext_localconf.php`, because `instance.json` is written
again each time.

## The Rust crate

The library exports one function, which the server calls at each boot:

```rust
pub fn register(registration: &mut typo3_server::Registration) {
    registration.extensions.push(
        Extension::new("book_list")
            .class(item())
            .repository(RepositoryDefinition::new(ITEM_REPOSITORY))
            .controller(ItemController),
    );
}
```

`crates/felogin/` is a complete example: the login plugin of TYPO3 with controllers, settings, database
access, mails and events of its own.

- `registration.extensions` takes the classes under their PHP names. `ext_localconf.php` and the TCA
  refer to these names, no PHP class has to exist.
- `registration.user_functions.register("Vendor\\Class->method", …)` adds a `userFunc`.
- `registration.items_processors.insert("Vendor\\Class->method".into(), …)` adds an `itemsProcFunc`.

A missing class or `itemsProcFunc` answers with status 501 and its name. A missing `userFunc` is
skipped without a message, as TYPO3 does when the PHP class does not exist.

Dependencies on the crates of TYPO3 Rust have no path and no version, since the generated workspace
knows them:

```toml
[dependencies]
typo3-extbase.workspace = true
```

So Cargo builds the crate only inside of `build/`, which has a link to it. Open `build/` in the
editor to get completion for your code.

### System extensions

The login plugin `felogin` is part of the server. Require it in the `composer.json` of your extension, and
the next `typo3-rust snapshot` activates it:

```json
"require": { "typo3/cms-felogin": "^14.3" }
```

A listener takes the event by its Rust type:

```rust
use typo3_extbase::event::Event;
use typo3_felogin::event::BeforeRedirectEvent;

Extension::new("book_list").event_listener(
    BeforeRedirectEvent::CLASS,
    |event: &mut BeforeRedirectEvent, _| {
        event.redirect_url = "/welcome".into();
        Ok(())
    },
)?
```

Other system extensions with own plugins or modules answer with status 501.

### Mails

Mails go to a file (`mbox`) or nowhere (`null`); other transports answer with status 501. The settings
belong in the `ext_localconf.php`, and `/instance` is the directory of the instance. Do not put the file
below `typo3temp/` or `fileadmin/`, which the server publishes: the mails have links to reset passwords.

```php
$GLOBALS['TYPO3_CONF_VARS']['MAIL']['transport'] = 'mbox';
$GLOBALS['TYPO3_CONF_VARS']['MAIL']['transport_mbox_file'] = '/instance/mails.mbox';
$GLOBALS['TYPO3_CONF_VARS']['MAIL']['defaultMailFromAddress'] = 'me@example.com';
$GLOBALS['TYPO3_CONF_VARS']['MAIL']['defaultMailFromName'] = 'My site';
```

`crates/extbase/tests/blog_example/` shows more of the interface: relations, validation, forms and
own model methods.

## Tests

`typo3-rust test` runs the tests of all extensions of the project. `TestInstance` boots a copy of the
instance with records of the test and answers requests without a network; see
`tests/plugin.rs` of the new extension. The instance itself is not touched.

## Limits

- Linux and macOS only: the generated crate uses symbolic links.
- Files are public only below `Resources/Public/`. Links that lead out of it are not served.
- The extension runs with all rights of the server. Compile only code you trust.
- PHP classes in `Classes/` are used only during `typo3-rust snapshot`, for example by `Services.yaml`.
