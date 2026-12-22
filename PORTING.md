# Porting TYPO3 to Rust

This repository forks TYPO3 v14.3.13 and rewrites it in Rust, one subsystem at
a time. The PHP code stays in place as the reference until a subsystem is fully
replaced. The port is a derivative work of TYPO3 and is licensed GPL-2.0-or-later
like the original. Ported libraries keep their licence: `typo3-fluid` is
LGPL-3.0-or-later like `typo3fluid/fluid`; the Symfony ports (ExpressionLanguage, YAML,
Routing) are MIT-derived, and `typo3-html-sanitizer` is MIT like `typo3/html-sanitizer` and
`masterminds/html5` it ports. A binary combining them is distributable under GPL-3.0-or-later.

## How a subsystem is ported

1. Port the PHP classes into a crate under `crates/`, keeping upstream behaviour,
   including its quirks (PHP string functions, array ordering, exception codes).
2. Record what the **upstream PHP code** does with an oracle, then require the Rust
   output to match it case for case. Error cases match by upstream exception code.
   - **Unit level:** `crates/<crate>/oracle/generate.php` feeds inputs (upstream
     unit test data providers, repository files, hand-written edge cases) through
     the PHP classes. Run with `Build/Scripts/rustOracle.sh <crate>` (`php:8.3-cli`
     via Docker). Compared by `crates/<crate>/tests/oracle.rs`.
   - **Functional level:** `crates/<crate>/oracle/*OracleTest.php` is a
     `FunctionalTestCase` that sets up real instances (CSV datasets on SQLite,
     site configurations, fixture extensions in `crates/<crate>/oracle/Extensions/`)
     and writes inputs and results to `crates/<crate>/tests/fixtures/`. Run with
     `Build/Scripts/rustFunctionalOracle.sh <test file>`. Paths are normalized to
     `/instance` (the test instance) and `/repository` (this checkout); the Rust
     side maps them back through `Environment::mounts`.
3. Prove each oracle test can fail by breaking the port once.

Setup: `COMPOSER_ROOT_VERSION=14.3.13 composer install` (the repository carries no
TYPO3 version history), Docker for both oracle levels. `cargo test --workspace` replays
the recorded fixtures without Docker or PHP; it needs `vendor/` only for the XLIFF files
of Symfony that the localization oracle reads.

Open consolidation: `typo3-site` and `typo3-frontend` have their own PHP value models and
PHP function emulations (`json_encode`, `parse_url`, `date`, `number_format`,
`htmlspecialchars`, `strip_tags`, mbstring case mapping, `preg_*`, `hash`, `round`), and
TYPO3 utilities (`MathUtility`, `cmpIP`, `PathUtility::getCanonicalPath`, `Locale`,
`xml2array`, croppers), written in parallel before `typo3-php` existed. They belong in
`typo3-php`/`typo3-core`.

Global state of the PHP code (`$GLOBALS['TYPO3_CONF_VARS']`, `Environment`, the
package manager) becomes explicit input structs in Rust (`typo3_core::Environment`,
`PackageManager`, `include_tree::Context`).

## Status

| Upstream | Crate | State |
|---|---|---|
| `core/Classes/TypoScript/Tokenizer/LossyTokenizer` | `typo3-typoscript` | done, 741/741 unit oracle cases |
| `core/Classes/TypoScript/AST/AstBuilder`, nodes, `toArray()`, `flatten()` | `typo3-typoscript` | done, 741/741 unit oracle cases |
| `TypoScript/IncludeTree`: `SysTemplateTreeBuilder`, `TreeFromLineStreamBuilder`, visitors | `typo3-typoscript` | done for the frontend, 29/29 functional scenarios |
| `FrontendTypoScriptFactory` (settings, condition lists, setup, config, page) | `typo3-typoscript` | done without cache, 29/29 functional scenarios |
| Path and package helpers (`getFileAbsFileName`, `resolvePackagePath`, `FileNameValidator`) | `typo3-core` | done as far as the include tree needs them |
| TCA access and `TcaSchema` restriction capabilities | `typo3-core` (`tca`) | from a JSON snapshot; a loader for the PHP TCA files is open |
| `Database`: connection (SQLite), `QueryBuilder` (SELECT, recursive CTEs, joins with restrictions in ON), `ExpressionBuilder`, restrictions (deleted, hidden, start/end time, frontend group, workspace, root level, page id list, doktype exclusion) | `typo3-database` | done for SQLite; MySQL/MariaDB/PostgreSQL open |
| `SysTemplateRepository::getSysTemplateRowsByRootline()` | `typo3-typoscript` | done, 29/29 functional scenarios on the recorded database |
| Symfony YAML parsing, `YamlFileLoader` (imports, globs, placeholders) | `typo3-site` | done, 452 parser + 156 loader functional cases |
| Site sets (`SetRegistry`, ordering, invalid sets), settings (definitions, types, composition) | `typo3-site` | done, 38+40 sets, 1,709 type cases, 22 compositions |
| `SiteConfiguration`, `Site`, `SiteLanguage`, `Uri`, `Locale`, site lookups | `typo3-site` | done without cache/writer, 46 sites + 22 invalid, 216 lookups; `Site::typoscript_site()` feeds the include tree |
| PHP engine semantics: values, arrays, `zend_compare`, conversions, `preg_match` (PCRE2 10.42) | `typo3-php` | shared by the ports; grows as they need it |
| `symfony/expression-language` (evaluation, no compiler) | `typo3-expression-language` | done, 12,558/12,558 unit oracle cases; needs the static PCRE2 from `.cargo/config.toml` |
| Condition evaluation (`ExpressionLanguage\Resolver`, TYPO3 providers, `RequestWrapper`, matcher variables, routing and site base-variant evaluators) | `typo3-condition` | done, 17,136 functional cases (26,612 results and verdicts) in 26 scenarios; the TypoScript oracle evaluates conditions with it |
| `typo3fluid/fluid` (parser, rendering, layouts/sections/partials, template paths, components, all standalone ViewHelpers; no compiler) | `typo3-fluid` | done, 12,550/12,550 unit oracle cases incl. all 761 repository templates with stubbed TYPO3 ViewHelpers |
| TYPO3 Fluid ViewHelpers (`sysext/fluid`, 79 classes) | – | open |
| `PageRepository`, `RootlineUtility`, context aspects | `typo3-page` | done for SQLite, 3,624/3,624 functional oracle calls in 21 scenarios; events without core listeners dropped |
| Routing: `SiteMatcher`, `PageRouter` (match and generate), slug candidates, enhancers (Simple, Plugin, Extbase, PageType), aspects (static value/range, locale, persisted alias/pattern), cHash calculation and validation | `typo3-routing` | done for SQLite, 15,496/15,496 functional oracle cases; `limitToPages` takes an evaluator until the routing condition provider exists |
| `PageRenderer`, `AssetCollector`/`AssetRenderer`, meta tag managers, page title providers, system resource URIs, import maps | `typo3-page-renderer` | done, 761/761 functional oracle cases byte for byte; backend application type and render hooks open |
| Localization: XLIFF 1.2/2.0, `LocalizationFactory`, translation domains, `LanguageService`, `Locales`, Extbase `LocalizationUtility::translate()` | `typo3-localization` | done, 3,391 unit + 14,165 functional oracle steps; ICU named arguments open |
| Frontend request pipeline: middleware stack in upstream order, `PageInformationFactory`, `RequestHandler` (PAGE object, assets, meta, title, uncached elements), redirects (shortcut, mount point, base, cHash), `ErrorController` with Fluid error pages | `typo3-frontend` | **milestone reached:** 38/38 recorded frontend responses identical (status, headers, body byte for byte), plus 20/20 content rendering responses (site set `typo3/fluid-styled-content`, PAGEVIEW with menus and content areas, English, German with fallback, French strict, hidden and access restricted content; images and files of `fileadmin/` processed with ImageMagick: textmedia in all ten positions and several column layouts, image, textpic, click-enlarge popups, crop variants and focus areas, audio, video, YouTube and Vimeo, uploads with icons, thumbnails, sizes, descriptions, sorting and file collections, file and folder links, the FAL ViewHelpers and file content objects, German file references and metadata); eID scripts `tx_cms_showpic` and `dumpFile` (99 valid, rejected and tampered requests on a public and a private storage incl. image processing, the database and new files); page cache, CSP, user sessions (frontend login), other eID scripts open |
| HTTP server (`typo3-rust` binary, demo instance snapshot) | `typo3-server` | runs: frontend, static resources, backend; see `crates/server/README.md` |
| Backend application up to login: middleware stack, route table (151 routes), `UriBuilder`, `BackendUserAuthentication`, sessions, request tokens, rate limiting, password hashing (argon2i/id, bcrypt, pbkdf2, phpass, blowfish, md5), `LoginController` | `typo3-backend` | done, 130 backend requests in 67 scenarios byte for byte incl. sessions and logs; MFA, login mails, sys_news open |
| Backend shell: `BackendController` (topbar, module menu, toolbar items), module registry with access checks, page tree (data, filter, mounts, permissions), page context menu, user settings, icons, bookmarks list, live search form, clear cache, module frames | `typo3-backend` | done, 107/111 requests byte for byte (4 by status: module content); prebuilt backend JS runs with zero console errors |
| Page module: `PageLayoutController`, page context, doc header (`ButtonBar`, language selector, record identity), `BackendLayoutView` and data providers, grid, `ContentFetcher`, content previews (standard renderer, Fluid preview templates), language comparison view | `typo3-backend` | done read-only, part of 114/114 requests byte for byte in 4 scenarios (admin, editor, TSconfig overrides); thumbnails of content previews with the FAL forms below; workspaces, `TCEMAIN.preview` open |
| List module: `RecordListController`, `DatabaseRecordList` (tables, sorting, pagination, search levels, translations), column selector, clipboard panel; record context menu (`RecordProvider`) | `typo3-backend` | done, part of the same 114 requests; writes see the next rows; download answers 501 |
| Backend actions: `SimpleDataHandlerController` (`tce_db`, `record_process`), visibility toggle, `Clipboard` (pads, selection, paste, delete, panel, context menu and List module commands), `NewContentElementController` (wizard), `NewRecordController` (`db_new`), localization wizard, move page and move content element wizards with the page browser, rich text through `typo3-html`, flash messages of the session, update signals | `typo3-backend` | done for the live workspace: 171/171 requests in 3 scenarios (admin, editor, wizard TSconfig) byte for byte incl. `sys_log`, `sys_history`, `sys_refindex` and the touched tables after every request; pages, element information and history see the next rows |
| Creating pages: page wizard (`PageWizardController`, `WizardController`, `PageWizardProvider` with the FormEngine steps of `wizardSteps`), "Create multiple pages" (`pages_new`), page position map (`db_new_pages`, `PagePositionMap`) | `typo3-backend` | done: 102/102 requests in 4 scenarios (admin, editor, two TSconfig ones) byte for byte incl. the touched tables; new pages on the root level that get a site configuration (`CreateSiteConfiguration`) answer 501 |
| Element information (`ElementInformationController`): records, files and folders, references, previews; labels of the core `itemsProcFunc`s (`TcaItemsProcessorFunctions`, `TcaSystemLanguageCollector`, `BackendLayoutView`) | `typo3-backend` | done: 63/63 requests in 2 scenarios (admin, editor with file mount) byte for byte; the file size label in other languages than English, exclude fields of flex forms and MFA providers of groups answer 501 |
| Record history (`ElementHistoryController`, `RecordHistory`, `RecordHistoryRollback`), `DiffUtility` with `lolli42/finediff`, `FlexFormValueFormatter` | `typo3-backend`, `typo3-backend-utility` | done for the live workspace: 85/85 requests in 2 scenarios (admin, editor) byte for byte incl. the database after every rollback (field, record, everything); workspaces answer 501 |
| FormEngine: `EditDocumentController` (save, save and view/new/close, delete, `columnsOnly`, record locks), contextual edit sidebar, data providers, containers and elements (input, link, number, text, rich text with CKEditor through `typo3-html`, check, radio, select incl. select and category trees, group, datetime, slug, language, code editor with TypoScript completion, inline records), `FormSelectTreeAjaxController`, locked records in tree and modules | `typo3-backend` | done for the live workspace: 123/123 requests in 7 scenarios (admin, editor, locks, translated as admin and editor, trees, tree mounts) byte for byte; file fields with the FAL forms below; workspaces, color/password/uuid/json fields, `itemsProcFunc`, trees in flex forms open |
| Media module and FAL in the backend: file storage tree (`ajax_filestorage_tree_*`), `FileListController` (tile and list view, sorting, search, columns, pagination, clipboard), file context menu (`FileProvider`), `FileController` (`tce_file`, `ajax_file_process`, `ajax_file_exists`), `ResourceController` (rename), `ExtendedFileUtility`, backend user file mounts and permissions, FAL of the DataHandler (file mount checks, `UpdateFileIndexEntry`, soft references) and of rich text links, names outside ASCII sorted by the collation of the user's language (ICU4X, 130 recorded collations), `FileDownloadController`, online media by URL (`OnlineMediaController`, `FileUpdateOnlineMediaController`, YouTube and Vimeo helpers behind the `HttpClient` of the host) | `typo3-backend`, `typo3-resource` | done: 261/261 requests in 11 scenarios (admin, editor with file mount, reader, user TSconfig, names, Swedish, downloads, online media with recorded HTTP responses) byte for byte incl. the database, `fileadmin/` and the requested URLs after every request; thumbnails, "New Folder"/"New File" and `file_edit` with the FAL forms below; uploads of SVG files (`SvgSanitizer`) and names outside ASCII in Greenlandic (not in ICU4X) answer 501 |
| FAL forms in the backend: FormEngine file fields (`FilesControlContainer`, `FileReferenceContainer`, file reference palettes, `TcaFiles` children, localized references, placeholders), `imageManipulation` element and `ajax_wizard_image_manipulation`, `ajax_file_reference_create`/`_details`/`ajax_record_inline_expandcollapse`, `ImageProcessController` (`/typo3/image/process`, deferred processing), saving references and crops through the DataHandler, thumbnails (FormEngine, Page module previews, Filelist tiles and list, `thumbUrl` of uploads), `sys_file_metadata` editing and localization, `ElementBrowserController` with the file, folder, create-folder, create-file and record browsers, `EditFileController` | `typo3-backend` | done for the live workspace: 80/80 requests in 2 scenarios (admin, editor with file mount) byte for byte incl. the database and `fileadmin/` after every request; inline records (IRRE) other than file references, the inline view state of new records (`uc[inlineView]`), `file_reference_synchronizelocalize` and workspaces answer 501 |
| Link browser: `LinkBrowserController` (`wizard_link`) for link fields and `BrowseLinksController` (`rteckeditor_wizard_browse_links`) for CKEditor, link handlers for pages, URLs, email, telephone, records, files and folders, `link_browser_encodetypolink`, the explanation of links in FormEngine, link classes as CKEditor styles, page tree with alternative entry points and `altElementBrowserMountPoints` | `typo3-backend` | done for the live workspace: 248/248 requests in 4 scenarios (admin, editor with restricted mounts, user TSconfig) incl. the database after every request (236 byte for byte, 12 login and shell requests by status); link handlers of extensions, links to files that are not indexed and workspaces answer 501 |
| `DataHandler` (datamap and cmdmap: create, update, copy, move, localize, delete, undelete; value checks, relations incl. IRRE/MM/FAL references, flex forms, slugs, permissions, `sys_log`, `sys_history`, reference index, soft references, core hooks, rich text transformation via `typo3-html`) | `typo3-datahandler` | live workspace done: 626/645 recorded upstream functional tests (905 runs) byte for byte incl. the database afterwards; failures listed in `tests/known_failures.txt` (14 workspaces, 5 test-local listeners/recording limits); workspaces, extension hooks and events open |
| `typo3/html-sanitizer` 2.4.0 with the parser and serializer of `masterminds/html5` 2.12.0 and the libxml2 DOM behaviour they rely on (name validation, namespaces, C strings) | `typo3-html-sanitizer` | done, 952/952 sanitizer cases and 321/321 behavior API cases (PHP 8.3 with libxml2 2.9.14; the functional image with libxml2 2.13.9 agrees except for one namespace prefix conflict PHP 8.2's DOM extension handles differently) |
| `core/Classes/Html`: `HtmlParser`, `RteHtmlParser` (both directions), `SimpleParser`, `HtmlCropper`, `DefaultSanitizerBuilder`, `PreviewSanitizerBuilder`, `I18nSanitizerBuilder`, `SanitizerBuilderFactory`, `UnwrapTagVisitor`; `LinkService` resolve/asString with the core link handlers; `Richtext::getConfiguration()` | `typo3-html` | done, 1,798 unit oracle cases (1,763 identical, 29 FAL/file lookups unsupported on both sides, 6 `<svg>` unsupported: `SvgSanitizer` is not ported); file and folder links need a `Resources` implementation of the host; PSR-14 events without core listeners not dispatched |
| FAL (`core/Classes/Resource`): `StorageRepository`, `ResourceStorage` (capabilities, permissions, file mounts, public URLs, file and folder operations, conflict modes, name sanitizing), `LocalDriver`, `File`/`Folder`/`FileReference`, `ResourceFactory`, `FileRepository`, index (`Indexer`, `FileIndexRepository`, `MetaDataRepository`), MIME type detection like libmagic, filters, search, `DefaultUploadFolderResolver`, `SynchronizeFolderRelations`, consistency checks; `core/Classes/Imaging` (`GraphicalFunctions` with GraphicsMagick/ImageMagick command lines, image dimensions, crop variants) and processing (`ProcessedFile`, preview and crop/scale/mask tasks, deferred backend processing) | `typo3-resource` | 590/728 recorded upstream functional and unit tests byte for byte incl. database and file system, 98/98 recorded image processing runs (command lines and `sys_file_processedfile`); the rest listed with reasons in `tests/known_failures.txt` (mock-only unit tests, `SvgSanitizer`, extractor registry, text extraction, frontend overlays); collections and the extractor registry open |
| Database writes: typed inserts, bulk insert, update/delete, transactions with savepoints, table schema info | `typo3-database` | done for SQLite, used by the DataHandler |
| `BackendUtility` (records, titles, paths, processed values, dates, access), `TcaSchema` with sub schemata, page and module TSconfig | `typo3-backend-utility` | the API the modules and FormEngine use; TSconfig conditions, imports and site-set page TSconfig open |
| Backend user, groups, mounts, page permissions, TSconfig, sessions, request tokens, password hashing | `typo3-authentication` | shared by backend and frontend (backend preview in the frontend) |
| TYPO3 Fluid integration (`RenderingContextFactory`, namespaces), ViewHelpers of `fluid`, `core` and `backend` (Extbase forms and actions, `f:sanitize.html`, `f:transform.html`, `f:debug` stubbed), `IconRegistry`/`IconFactory`; FAL in templates: files, file references, processed files and folders as PHP objects, Extbase's `ImageService`, `f:image`, `f:uri.image`, `f:image.srcset` (`SrcsetAttribute`), `f:media` with the `RendererRegistry` (audio, video, YouTube and Vimeo from the stored media id, no network), `f:link.file`, `ce:link.clickEnlarge` | `typo3-fluid-typo3` | done, 2,920 ViewHelper cases and all 1,472 icons × sizes/states/overlays; `f:cObject`, `f:format.html`, `f:link.typolink`, `f:render.contentArea`/`record`/`text`, `f:format.date` with `strftime` formats and the FAL ViewHelpers run in the content rendering responses; file dump URLs of `f:link.file` for non-public storages; Extbase file models answer 501 |
| `ContentObjectRenderer`: stdWrap dispatcher and functions (incl. typolink, parseFunc with `lib.parseFunc(_RTE)`, makelinks, externalBlocks, HTMLparser, htmlSanitize, numRows), getData (incl. `DB:`), `cObjGetSingle` with references, TEXT, COA(_INT), CASE, LOAD/RESTORE_REGISTER, USER(_INT), CONTENT, RECORDS, HMENU (TMENU with states, specials directory, list, rootline, language, updated, keywords, categories, browse), FLUIDTEMPLATE, PAGEVIEW (backend layouts, content areas), FILES (references, files, file collections, folders, sorting, `begin`/`maxItems`, option split), IMAGE (layouts and source collections, `imageLinkWrap` with popups and direct links), IMG_RESOURCE, `getImgResource()` (crops, masks), getData `file:`, data processors (menu, language-menu, database-query, split, comma-separated-value, flex-form, site, site-language, page-content, record-transformation with the record API incl. file fields and relations, files, gallery), FAL on `typo3-resource` with the metadata overlay of translated pages, `NormalizedParams` | `typo3-frontend` | done, 4,575/4,575 functional oracle cases (104 on files with recorded ImageMagick runs) plus the content rendering responses; SVG, GIFBUILDER, EXTBASEPLUGIN, RECORDS from categories, `strtotime`, `formattedDate`, menu `userfunction` return `Unsupported` (501); without FAL settings of the instance (`Instance::set_fal`) files are unsupported too |
| typolink: `LinkFactory`, `TypoLinkCodecService`, `LinkService`, `LinkResult`, page links (sections, languages, mount points, access restricted pages, fallback link text), url, email (spam protection), telephone and legacy links, ATagParams, targets, popups, file and folder links (`FileOrFolderLinkBuilder`, `t3://file`, `t3://folder`, `file:`, file paths), record links (`DatabaseRecordLinkBuilder` with page TSconfig from packages, site sets, the site and pages, with conditions and imports), `linkVars`, `queryParameters`, `returnLast = result` | `typo3-frontend` | done, 44 typolink, 28 file link, 87 parseFunc, 10 htmlSanitize and 10 HTMLparser oracle cases plus the content rendering responses and 17 recorded pages of record links, link variables and ViewHelper links; `userFunc` returns `Unsupported` |
| `EvaluateModifierFunctionEvent` (custom `:=` functions) | `typo3-typoscript` | missing: unknown functions keep the value |
| `LosslessTokenizer`, `CommentAwareAstBuilder`, TSconfig factories | – | open |
| everything else | – | open |

## Order

Frontend rendering first, because it gives an end-to-end target early: a page
from the database rendered byte-identical to TYPO3 (reached: see
`crates/frontend/tests/page_rendering.rs`).

1. TypoScript include tree, constants, conditions (done)
2. Site configuration, sets and settings, routing (`core/Classes/Site`,
   `core/Classes/Settings`, `core/Classes/Routing`)
3. Database layer with restrictions (`core/Classes/Database`)
4. Fluid (`typo3fluid/fluid` from `vendor/`, plus `sysext/fluid` ViewHelpers)
5. Frontend: request handling, `ContentObjectRenderer`, cObjects, data processors,
   `PageRenderer`, images and files on FAL (done: fluid_styled_content renders like
   upstream incl. processed images, the demo site uses it with a PAGEVIEW sitepackage)
6. Then the backend (decided: only after the first frontend page renders identically),
   DataHandler, Extbase and the remaining system extensions. Reached so far: login,
   shell, Page and List module, backend actions, DataHandler for the live workspace,
   FormEngine and the Media module on the ported FAL: the backend can edit and save
   records and manage files.
7. Next: FAL on top of `typo3-resource` (file fields and the file browser in FormEngine,
   thumbnails, metadata editing, images in the frontend), workspaces and the remaining
   backend modules
