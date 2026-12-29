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

You need Rust and, once, [the console](Console.md#installation). Then:

```bash
typo3-rust new library --extension plugin --extension-key book_list
cd library
typo3-rust test
typo3-rust dev
```

Open the page `/booklist-items` of the site, whose address `dev` shows. The list is empty. Log in at `/typo3/`
as `admin` with the password `new` has shown, open the page "BookList Items" in the module Records,
create an item, and it appears on the page.

The project now has this structure:

| Path | Content |
|---|---|
| `typo3-rust.json` | the list of extensions |
| `packages/book_list/` | the extension |
| `instance/` | database, sites, files, and in `typo3conf/system/` the [settings and the list of extensions](Configuration.md#an-instance) |
| `build/` | the generated crate; do not edit it, do not commit it |

## Skeletons

`typo3-rust make` adds files with a working test to a project. `typo3-rust help make plugin` explains the
options of each; without an answer it takes the default or names the question.

| Command | Creates |
|---|---|
| `make extension packages/book_list` | a small extension: composer.json, YAML configuration, Rust crate, icon, labels. With `--sample` also a plugin with list and detail view, and a listener that closes pages for visitors |
| `make sitepackage --title "Our Club"` | the theme of a site, see below |
| `make plugin Books` | controller, model and repository in `src/books.rs`, table, templates |
| `make module Statistics` | a backend module: registration, controller in `src/statistics.rs`, template, icon, labels |
| `make content Teaser` | a content element: fields, template, preview, icon, labels |

- The last three extend an extension of the project; with several name it with `--extension book_list`.
  An extension without Rust code gets a crate for a plugin or module. Sitepackage and content elements
  need no Rust code, and no Cargo to run.
- **Nothing is overwritten.** Files such as `ext_localconf.yaml`, `Overrides/tt_content.yaml`, `src/lib.rs`
  and `locallang.xlf` get additions, comments and order stay. If a file is written in a way that
  allows no safe addition, the command prints what belongs where.
- Run `typo3-rust update` afterwards, or `typo3-rust dev`, which does it by itself.

### The sitepackage

It has a site set, page templates (`PAGEVIEW`) with layout and partials, main menu, language menu, breadcrumb and
section menu, three page layouts, CSS for light and dark, and a preset for the text editor. It works
without JavaScript.

- **A new project starts with content:** a start page with introduction, cards and footer, a page with
  the usual elements and one with a sidebar. All of it are records in the backend. They come from
  `Initialisation/content.yaml`, which is read once, when the instance is created. A project that has an
  instance gets no records.
- **Any accent color is readable.** The setting colors pictures as it is; buttons, links and text get a
  darker or lighter tone of it.

- A new instance uses it by itself. A project with one site gets the site set added to it; with several
  answer `--site <name>`.
- Choose the page layouts in the page properties below Appearance: "Start page" for the first page and
  "Page" or "Page with sidebar" for its subpages. The footer of the start page appears on all pages
  below it, unless they have an own one.
- Name, accent color, color scheme and footer text are settings of the site, in the module Setup.

## The project file

```json
{
  "extensions": ["packages/book_list", "/somewhere/else/my_theme"]
}
```

Paths are relative to the file or absolute. An extension without `Cargo.toml`, such as a theme, is
only listed. A running project follows changes of the list.

## Converting an extension

`typo3-rust convert` translates the PHP configuration of an existing extension to YAML. Rust code reads the files
and runs nothing, which is enough for a usual sitepackage. Of 37 public extensions it reads 243 of 324 files completely, more
than the converter in PHP alone did (202). Only two things need Docker: files with something the Rust code does
not understand, whose classes then run in a container without network and with all directories read-only, and
outdated TCA, which the migration of TYPO3 changes. Without Docker the command says what is missing.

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
| `ContentSecurityPolicies.php` | the mutations by scope, as a whole or not at all: a policy without one of its rules is another one |
| `Services.php`, `ext_tables.php`, `ext_emconf.php` | a message: not used |

It translates assignments, `.=`, `??=`, `[] =`, `unset()`, `array_replace_recursive()`, the methods of
`ExtensionManagementUtility` and `ExtensionUtility` that have an operation, conditions, loops over fixed
lists, and variables and functions that only structure the file. Comments are not copied.

It also knows `getMajorVersion()` and `version_compare()` (as TYPO3 14.3.13), the settings of an extension in a
variable, `addPiFlexFormValue()`, and constants and enums of classes that are written as values.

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
| Hooks of the DataHandler (`processDatamapClass`, `processCmdmapClass`, `checkModifyAccessList`, `clearCachePostProc`) | `data_handler_hook`, see [below](#hooks-of-the-datahandler) |
| `userFunc`, `itemsProcFunc` | `user_functions`, `items_processors` |
| Data processors | `data_processor`, see [below](#data-processors) |
| Functions and variables for conditions (`Configuration/ExpressionLanguage.php`) | `condition_provider`, see [below](#functions-and-variables-for-conditions) |
| `render-preProcess` and `render-postProcess` of the page renderer | `page_renderer_pre_process`, `page_renderer_post_process`, see [below](#hooks-of-the-page-renderer) |
| Page title providers (`config.pageTitleProviders`), providers of XML sitemaps (EXT:seo) | `page_title_provider`, `sitemap_provider`, see [below](#titles-and-sitemaps) |
| Own field evaluations (`formevals`) | `evaluation`, for `evaluateFieldValue()`, and `evaluation_script` for `returnFieldJS()` |
| Previews in the page module (`previewRenderer`) | `preview_renderer`, for the content below the header |
| Console commands | `command`, see [below](#console-commands) |
| FormEngine nodes: elements, field information, field wizards | `form_node`, see [below](#formengine-nodes); a form that uses one without Rust code answers with status 501 |
| Scheduler tasks | `provide(TaskDefinition::new(…))`, see [below](#scheduler-tasks) |
| Field controls, form data providers, `USER:` conditions of `displayCond` | `field_control`, `form_data_provider`, `display_condition`, see [below](#formengine-nodes) |
| Middlewares of the frontend | `frontend_middleware`, see [below](#frontend-middlewares) |
| Notifications of the backend (`updateSignalHook`) | `update_signal` |
| Other hooks (`SC_OPTIONS`), middlewares of the backend, own login services | no interface yet; the YAML file keeps the registration, but **nothing calls them** |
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
prints the first list when it starts, without the hooks, middlewares, FormEngine nodes and data providers that have Rust code. It does not know the listeners and says nothing about them. Listeners that PHP code registers, such as `Services.php` or
a compiler pass, are not found.

With a login service that an extension registers with `addService` the server does not start, because it
would ignore the service.

Commands for the scheduler need a line in `Configuration/SchedulableCommands.yaml`, the converter does not
write it.

## Creating and updating the instance

`typo3-rust update` creates the instance or brings it up to date. It needs neither PHP nor Docker.
`typo3-rust start` and `typo3-rust dev` do the same at their start and when a file changes, so you need the command only
before `typo3-rust test` and `typo3-rust package`.

- **The first time** it creates a page "Home", one page for each plugin, the administrator `admin`
  with a generated password that is shown once, and an own encryption key. The site uses the site sets of the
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
- `registration.items_processors.insert("Vendor\\Class->method".into(), …)` adds an `itemsProcFunc`. One that needs
  the database or other services is `Extension::items_processor()`. It also gets the record.
- `Extension::record_label("Vendor\\Class->method", …)` is the `label_userFunc` of a table. It returns the title of a
  record, which you must not escape.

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

`typo3-rust make module Statistics --extension book_list` creates a module and its target. The module is registered as
usual in `Configuration/Backend/Modules.yaml`. Pages without an entry in the menu belong in `Routes.yaml`, AJAX
requests in `AjaxRoutes.yaml`:

```yaml
booklist_statistics:
  parent: content
  access: user
  iconIdentifier: book-list-module-statistics
  labels: book_list.module_statistics
  path: /module/book-list/statistics
  routes:
    _default:
      target: Vendor\BookList\Controller\StatisticsController::index
```

The Rust code of the target, `src/statistics.rs`, has the same name:

```rust
const INDEX: &str = "Vendor\\BookList\\Controller\\StatisticsController::index";

pub fn register(registration: &mut Registration) {
    registration
        .extensions
        .push(Extension::new("book_list").backend_route(INDEX, index));
}

fn index(context: &RouteContext) -> Result<Response> {
    let mut view = context.module_view("Statistics/Index");
    view.title = "Statistics".into();
    view.variables.insert("pages", changed_pages(context)?);
    Ok(context.module_response(view))
}
```

`changed_pages()` reads the records and leaves out the pages the user may not see.

- **The server checks access before it calls the target**: the login, the token, `access` of the module,
  `inheritAccessFromModule`, `methods`, `referrer` and `sudoMode`. Only `access: public` on one of the few paths of
  the login lets visitors in without a login. On these paths any other route answers 401 without a user. This is
  stricter than TYPO3, which accepts every token there and runs the target.
- **Which records the user may see is up to the target**, as in PHP.
- `context.uri()` creates links with the token the route needs, `context.argument()` returns a placeholder of the
  path, `context.request` has the parameters.
- `context.module_view()` renders `Resources/Private/Templates/Statistics/Index.html` with the document header,
  `Response::new()` returns anything else.
- A target without Rust code answers with status 501 and its name.

### Events

A listener takes the event by its Rust type. An extension registers it in one of two ways:

| Method | Events | What the listener gets besides the event |
|---|---|---|
| `core_event_listener` | those in `typo3_server::event`: access to records and pages, logins, passwords, mails, files, trees, modules, TSconfig, page cache, downloads of records, the live search, Content Security Policies | database, TCA, `TYPO3_CONF_VARS` |
| `event_listener` | those of Extbase, beuser and felogin | Extbase |

The wrong method for an event does not compile. This listener, `src/access.rs` of
`make extension --sample`, answers with 403 for pages
with "Closed for visitors" as their "Contains Plugin", and for the pages below them:

```rust
Extension::new("book_list")
    .core_event_listener(AfterPageWithRootLineIsResolvedEvent::CLASS, access::deny_closed_pages)?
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
  where TYPO3 does so too. `before` and `after` of PHP do not exist. The mails the backend itself sends about
  logins come after all listeners.
- **An error never grants access**: the request ends with status 500.
- **As in TYPO3, an event covers only its own place**, so test the page you want to protect.
  `RecordAccessGrantedEvent` is asked for the pages above the requested one, not for the page itself. The example
  above does not hide the page in menus, for which there is `FilterMenuItemsEvent`.

### Data processors

A processor has the class name of the PHP code, and the `identifier` of its tag `data.processor`. It works in
FLUIDTEMPLATE, PAGEVIEW and inside of other processors:

```rust
use typo3_frontend::extension::{DataProcessing, FrontendExtension};

fn notes(renderer: &mut ContentObjectRenderer<'_>, conf: &DataProcessing<'_>, mut data: Array) -> Result<Array, Error> {
    if !conf.applies(renderer)? {
        return Ok(data);
    }
    // stdWrap for `as`, "notes" without it
    let name = conf.text(renderer, "as", "notes")?;
    data.insert(name.as_str(), "text");
    Ok(data)
}

Extension::new("book_list").data_processor("Vendor\\BookList\\DataProcessing\\Notes", Some("book-notes"), notes)
```

`conf.processor` is the TypoScript of the processor, `conf.content_object` that of the object it is in.

### Functions and variables for conditions

What a class in `Configuration/ExpressionLanguage.php` adds, for the same context (`typoscript` in TypoScript and
TSconfig):

```rust
Extension::new("book_list").condition_provider(|site_of_page| {
    let site_of_page = site_of_page.clone();
    ConditionProvider::new("typoscript")
        .variable("shop", 1.into())
        .function("isShop", move |variables, arguments| Ok(true.into()))
})
```

`site_of_page` finds the site of a page. In the TSconfig of a user there is neither a page nor a site. An error of a
function ends the request, as in PHP.

### Hooks of the page renderer

`render-preProcess` changes which files a page includes, `render-postProcess` the rendered tags. `ext_localconf.yaml`
registers the function in the list of PHP; both run in the frontend only:

```rust
Extension::new("book_list").page_renderer_pre_process("Vendor\\BookList\\Hooks\\Assets->add", |renderer, assets| {
    assets.header_data.push("<!-- books -->".into());
    Ok(())
})
```

A hook without Rust code is left out, and `typo3-rust check` names it on each page.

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
- `context` also has labels (`label()`), the time (`exec_time`, `timezone()`) and the classes and commands of all extensions
  (`instance.registry`, a `typo3_extbase::Registry`).
- The server does not start if a hook has Rust code but no entry in one of the four lists.
- `typo3_extbase::hook_services(context)` has the database, the sites, the user and the page cache, as in a module.
  `context.process_datamap()` writes further records as a DataHandler of its own.
  `context.host()` adds flash messages and sets update signals.

### Frontend middlewares

A middleware answers a request before TYPO3 looks for a page, or lets it pass.
`Configuration/RequestMiddlewares.yaml` registers the class with its place, as in PHP:

```yaml
frontend:
  vendor/book-list/old-addresses:
    target: Vendor\BookList\Middleware\OldAddresses
    before: [typo3/cms-frontend/base-redirect-resolver]
```

```rust
use typo3_extbase::middleware::MiddlewareHost;
use typo3_extbase::mvc::Response;
use typo3_extbase::{Extension, Result};

fn old_addresses(host: &dyn MiddlewareHost) -> Result<Option<Response>> {
    if host.request().uri.path != "/books.php" {
        return Ok(None);
    }
    let response = Response::new("text/html; charset=utf-8", "").with_status(301);
    Ok(Some(response.with_header("location", "/books")))
}

Extension::new("book_list").frontend_middleware("Vendor\\BookList\\Middleware\\OldAddresses", old_addresses)
```

- `None` stands for `$handler->handle($request)`. A middleware can neither change the request nor the response of
  the page.
- `host` has the database, the sites, the files, the links (`link_service()`, `site_link()`) and `cached()` and
  `cache()` for own data in the page cache. There is no page and no TypoScript yet.
- **Check every address before you redirect to it.** Values of the visitor in a `location` header lead to other
  sites.
- The server does not start if a middleware has Rust code but is not registered.

### FormEngine nodes

A node renders a part of a form: an element, an information or a wizard at a field. `ext_localconf.yaml` registers
the class for a `renderType` as in PHP; the highest priority wins, also over the elements of TYPO3:

```yaml
- set:
    path: [SYS, formEngine, nodeRegistry, 1735000000]
    value: {nodeName: bookListRating, priority: 40, class: Vendor\BookList\Form\RatingElement}
```

The Rust code has the same name. It gets what `render()` of PHP reads:

```rust
use typo3_extbase::form_node::{FormNodeContext, NodeResult};
use typo3_extbase::{Extension, Result};
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::Array;
use typo3_php::array::ArrayPath;

fn rating(context: &FormNodeContext) -> Result<NodeResult> {
    let mut result = NodeResult::default();
    if context.data.at(&["command"]).and_then(|command| command.as_str()) == Some("new") {
        return Ok(result);
    }
    let information = context.field_information(Array::new(), &mut result)?;
    let label = context.label("rating")?;
    result.html = format!("{label}{information}<div id=\"rating\">…</div>");
    result.module(JavaScriptModuleInstruction::create("@vendor/book-list/rating.js", None));
    Ok(result)
}

Extension::new("book_list").form_node("Vendor\\BookList\\Form\\RatingElement", rating)
```

- `context.data` is `$this->data` after all data providers: `databaseRow`, `processedTca` of all fields,
  `parameterArray`, `renderData`. Dates are objects, `FormNodeContext::timestamp()` reads them.
- `context.extbase.services()` has the database, the request, the user, the icons and templates (`fluid()`),
  `context.host` the labels and helpers of `BackendUtility` (`utility()`) and links to routes (`uri()`).
- `field_information()`, `field_control()` and `field_wizard()` take the defaults of the element, add scripts to the
  result and return the HTML. `label()` and `fieldset()` are those of `AbstractFormElement`,
  `context.form.render()` renders another node, such as an element of TYPO3 with changed data.
- **Escape every value yourself**, as in PHP: the HTML goes into the form as it is.
- Node resolvers have no interface here.

`field_control` registers the button next to a field in the same way, its function returns a `FieldControl` or
`None`. `form_data_provider` is `addData()` of a class in `SYS/formEngine/formDataGroup`: it changes the array of the
form before it is rendered. `display_condition` has the name `Vendor\\Class->method` of a `displayCond` that starts with
`USER:`. Hiding a field with it is no protection, the DataHandler still accepts its value.

### Console commands

A command does something without a browser. `typo3-rust command` lists the commands of the project, and
`typo3-rust command <name> …` runs one:

```rust
use typo3_extbase::command::{Argument, Command, CommandContext, Input, Opt, Output, Style};
use typo3_extbase::{Extension, Result};

fn export(context: &CommandContext, input: &mut Input, output: &Output) -> Result<i64> {
    let file = input.argument_text("file");
    let connection = context.extbase.services().connection();
    let books = connection.fetch_all("SELECT title FROM tx_booklist_domain_model_item", &[])?;
    if input.has_flag("verbose") {
        output.writeln(&format!("{} books", books.len()))?;
    }
    Style::new(output).success(&format!("Exported to {file}"))?;
    Ok(0)
}

Extension::new("book_list").command(
    Command::new("booklist:export", "Writes all books to a file", export)
        .argument(Argument::required("file", "The new file"))
        .option(Opt::required("format", Some("f"), "csv or json").default("csv")),
)
```

- The number is the exit code, 0 for success. An error is written to the standard error and ends with its code or 1.
- Arguments and options are those of Symfony Console: `Argument::required`, `optional`, `Opt::flag`, `required`, `optional`,
  `negatable`, each with `.array()` and `.default()`. Every command has `--help`, `--quiet`, `-v` to `-vvv`,
  `--no-interaction` and `--no-ansi`. A description may be a label (`LLL:EXT:…`).
- `Style` writes messages, `Table` tables, `confirm()` asks; without a terminal or with `--no-interaction` the answer is no.
- `.with_user()` runs the command with the rights of `_cli_`, an administrator that is created if it is missing.
  Without it there is no backend user. `.not_schedulable()` keeps the command out of the scheduler.
- The command runs in a process of its own, also beside a running server. When it flushes the page cache, the
  server does so before its next request.
- A `console.command` of the PHP extension without Rust code is not in the list and cannot run.
- For the scheduler, `Configuration/SchedulableCommands.yaml` names the commands with their descriptions:
  `booklist:export: Writes all books to a file`.

### Scheduler tasks

A task class implements `TaskClass`. As in PHP, the TCA of `tx_scheduler_task` registers its type
(`addRecordType` in `Configuration/TCA/Overrides/tx_scheduler_task.yaml`, the `value` of the item is the class):

```rust
use typo3_extbase::command::CommandContext;
use typo3_extbase::{Extension, Result};
use typo3_php::Array;
use typo3_scheduler::{Task, TaskClass, TaskDefinition};

struct RemindTask;

impl TaskClass for RemindTask {
    fn parameters(&self, _: &Array, given: &Array) -> Array {
        let days = given.get(&"number_of_days".into()).cloned();
        [("number_of_days", days.unwrap_or(7.into()))].into_iter().collect()
    }

    fn execute(&self, task: &Task, context: &CommandContext) -> Result<bool> {
        let connection = context.extbase.services().connection();
        // …
        Ok(true)
    }
}

Extension::new("book_list")
    .provide(TaskDefinition::new("Vendor\\BookList\\Task\\RemindTask", RemindTask))
```

- `parameters()` is `setTaskParameters()` and `getTaskParameters()` in one: what it returns is stored, in the columns of the
  type or else as JSON. `additional_information()` is the text beside the title.
- `Ok(false)` and an error are a failed task. The next run is noted before the task starts.
- `AfterTaskExecutionEvent` is an [event](#events) after each task, `ModifyNewSchedulerTaskWizardItemsEvent` one with the types
  in the wizard for a new task.
- The form of a task has the fields of its type in the TCA. `AdditionalFieldProviderInterface` is not supported.
- **Only administrators can create, change and run tasks**, as in TYPO3. A task runs later with all rights.

### System extensions

The login plugin `felogin`, `form` and `seo` are part of the server. Require one in the `composer.json` of
your extension, and it is active from the next start:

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

### Titles and sitemaps

EXT:seo is part of the server. With `seo` in the list of extensions and its site set
`typo3/seo-sitemap`, `/sitemap.xml` has the pages of the site. Set the `base` of the site to its full address:
with `/` the addresses in sitemaps and canonical links have no host, as in TYPO3.

```rust
use typo3_frontend::extension::FrontendExtension;
use typo3_seo::SitemapExtension;

Extension::new("book_list")
    .page_title_provider("Vendor\\BookList\\TitleProvider", title)
    .sitemap_provider("Vendor\\BookList\\BookSitemap", BookSitemap)
```

- TypoScript names the classes, as in PHP: `config.pageTitleProviders.books.provider` and
  `plugin.tx_seo.config.xmlSitemap.sitemaps.books.provider`. A class without Rust code answers with
  status 501 and its name. TYPO3 skips a class that does not exist.
- `title` gets the content object renderer with the page record. An empty title leaves it to the next
  provider.
- `BookSitemap` implements the trait `SitemapProvider`: `items()` returns all entries, `define_url()`
  adds `loc` to those that are shown. **`items()` has to leave out what the visitor may not see.** For
  records of one table `TYPO3\CMS\Seo\XmlSitemap\RecordsXmlSitemapDataProvider` needs only TypoScript; as in
  TYPO3 it lists records with user groups (`fe_group`) for everybody.
- `ModifyUrlForCanonicalTagEvent` and `ModifyHrefLangTagsEvent` change the links in the head of a page. Both are
  for `core_event_listener`.
- `href_lang_generator` adds hreflang tags with a content object renderer, before these listeners.

### Mails

Mails go out by SMTP or sendmail, or for development to a file (`mbox`) or nowhere (`null`);
[Configuration](Configuration.md) has the details. The settings belong in `settings.yaml`, a password in an
environment variable:

```yaml
MAIL:
  transport: smtp
  transport_smtp_server: 'mail.example.com:465'
  transport_smtp_encrypt: true
  transport_smtp_username: me@example.com
  transport_smtp_password: {$get: {env: MAIL_PASSWORD}}
  defaultMailFromAddress: me@example.com
  defaultMailFromName: My site
```

With `mbox`, `transport_mbox_file: /instance/mails.mbox` is the file; `/instance` is the directory of the
instance. Do not put it below `typo3temp/` or `fileadmin/`, which the server publishes: the mails have
links to reset passwords.

`crates/extbase/tests/blog_example/` shows more of the interface: relations, validation, forms and
own model methods.

## Tests

`typo3-rust test` runs the tests of all extensions of the project, on copies of the instance. The
instance itself is not touched.

**Without Rust code:** `tests/requests.yaml` is a list of requests. A table under `records` has exactly
these records during the test. The status is 200 if there is none.

```yaml
- name: the content element Teaser is rendered
  records:
    pages:
      - {uid: 1, pid: 0, title: Home, slug: /, doktype: 1, is_siteroot: 1}
    tt_content:
      - {uid: 1, pid: 1, CType: mysite_teaser, header: 'A & B'}
  get: /
  status: 200
  contains: ['A &amp; B']
  excludes: [Not visible]
```

Plugins with Rust code answer with status 501 in these requests.

**In Rust:** `TestInstance` boots the copy with the code of the extension. `get("/path")` requests a page,
`get_backend("editor", "my_module", "&id=1")` a backend module with the rights of a user. See the tests
of a new plugin or module.

## Limits

- Linux and macOS only: the generated crate uses symbolic links.
- Files are public only below `Resources/Public/`. Links that lead out of it are not served.
- The extension runs with all rights of the server. Compile only code you trust.
- PHP classes in `Classes/` and `Services.yaml` are not used.
