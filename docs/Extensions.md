# Writing extensions

[Back to the README](../README.md)

An extension keeps its usual TYPO3 files. Only its PHP classes are replaced by a Rust crate. It can
lie anywhere on disk, and adding one changes nothing in this repository.

| Part | Where it comes from |
|---|---|
| Templates, labels, TypoScript, site sets, FlexForms, CSS, JavaScript | the files, read by the Rust server |
| TCA, `ext_localconf` and other configuration | [YAML files](Configuration.md) instead of PHP; `typo3-rust convert` translates existing ones |
| `ext_tables.sql`, `ext_conf_template.txt`, `composer.json` | the files |
| Controllers, models, repositories, validators, ViewHelpers, targets of backend routes, event listeners, `userFunc`, `itemsProcFunc` | the Rust crate, compiled into the server |

There are no plugins at runtime: Rust has no stable binary interface. The tool generates a small
crate that depends on the server and your extensions, and builds one binary from it.

## First extension

You need Rust and, once, the tool:

```bash
cargo build -p typo3-server
export PATH="$PWD/target/debug:$PATH"
```

Then, in any empty directory:

```bash
typo3-rust new-extension packages/book_list
typo3-rust snapshot        # creates the instance
typo3-rust test
typo3-rust dev
```

Open <http://127.0.0.1:8080/booklist-items>. The list is empty. Log in at
<http://127.0.0.1:8080/typo3/> as `admin` with the password `password`, open the page
"BookList Items" in the module Records, create an item, and it appears on the page. The module "BookList" lists
all items, also the hidden ones.

The project now has this structure:

| Path | Content |
|---|---|
| `typo3-rust.json` | the list of extensions |
| `packages/book_list/` | the extension |
| `instance/` | database, sites, files, and in `typo3conf/system/` the [settings and the list of extensions](Configuration.md#an-instance) |
| `build/` | the generated crate; do not edit it, do not commit it |

## The project file

```json
{
  "extensions": ["packages/book_list", "/somewhere/else/my_theme"]
}
```

Paths are relative to the file or absolute. An extension without `Cargo.toml`, such as a theme, is
only listed. After a change of the list start `typo3-rust dev` again.

## Converting an extension

`typo3-rust convert` translates the PHP configuration of an existing extension to YAML. It is the only
command that runs its PHP code, in Docker, without network and with all directories read-only.

```bash
typo3-rust convert packages/my_shop            # writes the YAML files next to the PHP files
typo3-rust convert packages/my_shop --force    # replaces YAML files that exist
```

The PHP files stay as they are and are not used any more. Run the command where `typo3-rust.json` is, so that it finds the
classes of the other extensions in the list. Packages of Composer are found in the `vendor/` directory
of the extension.

What it does with the files:

| PHP | Result |
|---|---|
| Files that return data | the values, with class constants and enum cases |
| `Configuration/TCA/*.php` | the same, with values of `TYPO3_CONF_VARS` as `$get`. Outdated TCA is migrated as TYPO3 v14 does it, and each change is printed |
| `TCA/Overrides/`, `SiteConfiguration/Overrides/`, `ext_localconf.php` | a list of [operations](Configuration.md#operations) |
| `ContentSecurityPolicies.php` | a message: write the YAML file by hand |
| `Services.php`, `ext_tables.php`, `ext_emconf.php` | a message: not used |

It translates assignments, `.=`, `??=`, `[] =`, `unset()`, `array_replace_recursive()`, the methods of
`ExtensionManagementUtility` and `ExtensionUtility` that have an operation, conditions, loops over fixed
lists, and variables and functions that only structure the file. Comments are not copied.

**It never guesses.** Any other statement is printed with its line and marked in the YAML file:

```yaml
- $unfinished:
    line: 12
    reason: 'no operation for this method: ExtensionManagementUtility::addToInsertRecords('
    source: "ExtensionManagementUtility::addToInsertRecords('tx_shop_item');"
```

A file with `$unfinished` cannot be loaded. Replace each entry by operations with the same effect, in
the same place, or remove it if it is not needed.

**Outdated TCA in `Overrides/` is not migrated.** TYPO3 migrates the finished TCA, which only exists
with all other extensions. The command names outdated columns it recognizes; change them in the YAML file. Single
options, palettes and types are not checked, and nothing reports them later. If in doubt, run TYPO3 v14 with the
extension and look for the message "Automatic TCA migration done during bootstrap" in its deprecation log.

### What has to become Rust

| PHP | In Rust |
|---|---|
| Controllers, models, repositories, validators, ViewHelpers | the crate of the extension, see [below](#the-rust-crate) |
| Targets of backend routes and modules | `backend_route`, see [below](#backend-pages) |
| Event listeners | `core_event_listener` or `event_listener`, see [below](#events), for the events marked as possible in the output of `convert`; what a listener does with the TCA belongs in `Overrides/` |
| Hooks of the DataHandler (`processDatamapClass`, `processCmdmapClass`, `checkModifyAccessList`) | `data_handler_hook`, see [below](#hooks-of-the-datahandler) |
| `userFunc`, `itemsProcFunc` | `user_functions`, `items_processors` |
| FormEngine nodes, own field evaluations | no interface yet; a form that uses one answers with status 501 |
| Other hooks (`SC_OPTIONS`), middlewares, scheduler tasks, own login services | no interface yet; the YAML file keeps the registration, but **nothing calls them** |
| Calculated configuration, such as `date()` or a file that is read | a fixed value, `$get` with `env`, or nothing |

`typo3-rust convert` ends with the list of what the extension registers and no Rust code calls. Hooks that
take part in permissions come first:

```text
- my_shop: hook processDatamapClass (t3lib/class.t3lib_tcemain.php): Vendor\MyShop\Hooks\Guard: this check does not take place
- my_shop: middleware (frontend): Vendor\MyShop\Middleware\Currency
```

Then it lists the event listeners from `#[AsEventListener]` and `Configuration/Services.yaml`, those of events that
decide about access first. An event is "possible in Rust now" when the server dispatches it:

```text
- my_shop: TYPO3\CMS\Backend\Search\Event\ModifyQueryForLiveSearchEvent: Vendor\MyShop\Listener::__invoke: this check does not take place (the Rust code does not dispatch this event yet)
- my_shop: TYPO3\CMS\Core\Mail\Event\BeforeMailerSentMessageEvent: Vendor\MyShop\Mails::sign, after other (possible in Rust now)
```

Read both lists before you put the site online: a check that is missing is a security problem. The server
prints the first list when it starts, without the hooks that have Rust code. It does not know the listeners and says nothing about them. Listeners that PHP code registers, such as `Services.php` or
a compiler pass, are not found.

With a login service that an extension registers with `addService` the server does not start, because it
would ignore the service.

Commands for the scheduler need a line in `Configuration/SchedulableCommands.yaml`, the converter does not
write it.

## Creating and updating the instance

`typo3-rust snapshot` creates the instance or brings it up to date. It needs neither PHP nor Docker.
`typo3-rust dev` does the same at its start and when a file changes, so you need the command only
before `typo3-rust test` and `typo3-rust package`. (It is named after the recording of PHP it once
wrote.)

- **The first time** it creates a page "Home", one page for each plugin, the administrator `admin`
  with the password `password` and an own encryption key. The site uses the site sets of the
  extensions; if none defines a `PAGE`, `instance/typo3conf/sites/main/setup.typoscript` has a simple
  one.
- **Later** it adds new extensions to the list, removes those that are gone, and adds new tables,
  fields and indexes to the database. Records, files, sites and settings stay. A new plugin gets no
  page; add it in the backend.
- **The database is copied before each change** to `instance/database.sqlite.<date>-<time>`, if it has
  content. Delete old copies yourself.
- What could change or remove content is only reported, such as fields that are gone from the TCA or
  have another type.
- **An error changes nothing** and names the file and the entry.

Settings of `TYPO3_CONF_VARS` belong in `instance/typo3conf/system/settings.yaml` or in the
`ext_localconf.yaml` of an extension.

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

- `registration.extensions` takes the classes under their PHP names. `ext_localconf.yaml` and the TCA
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

### Backend pages

`new-extension` creates a module and its target, `src/backend.rs`. The module is registered as usual in
`Configuration/Backend/Modules.yaml`. Pages without an entry in the menu belong in `Routes.yaml`, AJAX requests
in `AjaxRoutes.yaml`:

```yaml
booklist_overview:
  parent: content
  access: user
  path: /module/booklist/overview
  iconIdentifier: mimetypes-x-content-text
  labels: LLL:EXT:book_list/Resources/Private/Language/locallang_overview.xlf
  routes:
    _default:
      target: Vendor\BookList\Controller\OverviewController::index
```

The Rust code of the target has the same name:

```rust
Extension::new("book_list").backend_route(
    "Vendor\\BookList\\Controller\\OverviewController::index",
    backend::overview,
)
```

```rust
pub fn overview(context: &RouteContext) -> Result<Response> {
    if !context.user()?.check("tables_select", TABLE) {
        return Ok(Response::new("text/plain", "No access to the items").with_status(403));
    }
    let connection = context.extbase.services().connection();
    let sql = format!("SELECT uid, title FROM {TABLE} WHERE deleted = 0 ORDER BY sorting, uid");
    let mut items = Vec::new();
    for row in connection.fetch_all(&sql, &[])? {
        let edit = Array::from_iter([(row["uid"].as_string(), "edit")]);
        let edit = Array::from_iter([(TABLE, edit)]);
        let link = context.uri("record_edit", &Array::from_iter([("edit", edit)]))?;
        items.push(Value::from(Array::from_iter([
            ("title", row["title"].as_string()),
            ("link", link),
        ])));
    }
    let mut view = context.module_view("Overview/Index");
    view.title = "BookList".into();
    view.variables.insert("items", Array::from_iter(items));
    Ok(context.module_response(view))
}
```

- **The server checks access before it calls the target**: the login, the token, `access` of the module,
  `inheritAccessFromModule`, `methods`, `referrer` and `sudoMode`. Only `access: public` on one of the few paths of
  the login lets visitors in without a login.
- **Which records the user may see is up to the target**, as in PHP.
- `context.uri()` creates links with the token the route needs, `context.argument()` returns a placeholder of the
  path, `context.request` has the parameters.
- `context.module_view()` renders `Resources/Private/Templates/Overview/Index.html` with the document header,
  `Response::new()` returns anything else.
- A target without Rust code answers with status 501 and its name.

### Events

A listener takes the event by its Rust type. An extension registers it in one of two ways:

| Method | Events | What the listener gets besides the event |
|---|---|---|
| `core_event_listener` | those in `typo3_server::event`: access to records and pages, logins, files, trees, modules, TSconfig, page cache | database, TCA, `TYPO3_CONF_VARS` |
| `event_listener` | those of Extbase, mails, beuser and felogin | Extbase |

The wrong method for an event does not compile. This listener of the new extension answers with 403 for pages
with "Closed for visitors" as their "Contains Plugin", and for the pages below them:

```rust
Extension::new("book_list")
    .core_event_listener(AfterPageWithRootLineIsResolvedEvent::CLASS, backend::deny_closed_pages)?
```

```rust
pub fn deny_closed_pages(
    event: &mut AfterPageWithRootLineIsResolvedEvent,
    _: &CoreServices,
) -> Result<()> {
    let is_closed = |page: &Record| {
        let module = page.get("module");
        module.is_some_and(|module| module.as_string() == "booklist_closed")
    };
    if event.page_information.root_line.iter().any(is_closed) {
        event.response = Some(event::Response::html("This page is closed.", 403, &[]));
    }
    Ok(())
}
```

- Listeners run in the order the extensions load and register them. The first one that decides ends the search
  where TYPO3 does so too. `before` and `after` of PHP do not exist.
- **An error never grants access**: the request ends with status 500.
- **As in TYPO3, an event covers only its own place**, so test the page you want to protect.
  `RecordAccessGrantedEvent` is asked for the pages above the requested one, not for the page itself. The example
  above does not hide the page in menus, for which there is `FilterMenuItemsEvent`.

### Hooks of the DataHandler

A hook takes part when records are written, moved, copied or deleted. `ext_localconf.yaml` registers the class
in the same lists as in PHP:

```yaml
- set:
    path: [SC_OPTIONS, t3lib/class.t3lib_tcemain.php, processDatamapClass, book_list]
    value: Vendor\BookList\Hooks\Guard
```

The Rust code has the same name. All methods of the trait `DataHandlerHook` are optional:

```rust
use typo3_server::event::{DataHandlerHook, HookContext, HookError};

struct Guard;

impl DataHandlerHook for Guard {
    /// `Some(false)` refuses the change, `access` is what the hooks before have decided.
    fn check_record_update_access(
        &self,
        table: &str,
        _uid: i64,
        _fields: &Array,
        access: Option<bool>,
        context: &mut HookContext,
    ) -> Result<Option<bool>, HookError> {
        if table == TABLE && !context.user.is_admin() {
            return Ok(Some(false));
        }
        Ok(access)
    }
}

Extension::new("book_list").data_handler_hook("Vendor\\BookList\\Hooks\\Guard", Guard)
```

- The hooks of extensions run after those of TYPO3.
- `check_record_update_access` is only asked for changes. New records, deletions and moves need
  `check_modify_access_list` or the methods for commands.
- An error ends the run. What was written before stays, as in PHP.
- The server does not start if a hook has Rust code but no entry in one of the three lists.

### System extensions

The login plugin `felogin` is part of the server. Require it in the `composer.json` of your extension, and
it is active from the next start:

```json
"require": { "typo3/cms-felogin": "^14.3" }
```

Its events work like all others:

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
belong in `settings.yaml`, and `/instance` is the directory of the instance. Do not put the file
below `typo3temp/` or `fileadmin/`, which the server publishes: the mails have links to reset passwords.

```yaml
MAIL:
  transport: mbox
  transport_mbox_file: /instance/mails.mbox
  defaultMailFromAddress: me@example.com
  defaultMailFromName: My site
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
- PHP classes in `Classes/` and `Services.yaml` are not used.
