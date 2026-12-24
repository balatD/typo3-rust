# typo3-server

HTTP server for the Rust port of TYPO3. It boots one instance from its directory and
serves its frontend, its backend below `/typo3/` (login, the backend shell, the Page, the List
and the Media module) and the public resources of its packages (`/typo3/sysext/*/Resources/Public/…`,
`/typo3conf/ext/…`, `/_assets/…`, `/typo3temp/…`) and of the default storage (`/fileadmin/…`).

## Demo instance

`typo3-rust demo demo` creates it in `var/demo-instance/`: core extensions with the backend, a page tree
in English with German translations, content elements of several types incl. hidden, scheduled and
translated ones, a backend layout, categories, a few files in `fileadmin/`, an administrator and an
editor with a group and the file mount "User uploads", the sitepackage
`crates/server/demo/Extensions/rust_demo`. Another directory can be given as second argument.

```bash
cargo run --release -p typo3-server -- demo demo
cargo run --release -p typo3-server -- --instance var/demo-instance --listen 127.0.0.1:8080
```

The records, files and settings are in `content/demo.json`, without passwords and keys, which each
instance gets anew. PHP writes this file, and `var/demo-instance/` with the recording of its
configuration, for changes of the content and for the tests:

```bash
Build/Scripts/rustFunctionalOracle.sh crates/server/demo/DemoInstanceTest.php
```

- Frontend: <http://127.0.0.1:8080/> and <http://127.0.0.1:8080/de/>. The site uses the set
  `rust-demo/site` of the sitepackage: `typo3/fluid-styled-content` and a PAGEVIEW template with
  the main menu (two levels), the language menu, a breadcrumb and the content columns of the
  backend layout ("Our products" shows main, sidebar and footer). Content elements render like
  upstream, images and files included: the page "Gallery" (German "Galerie") shows text and
  media, an image grid and a download list from `fileadmin/` with German metadata. Images are
  processed with GraphicsMagick or ImageMagick as `GFX` in the settings configures them; if the
  binary is not at the configured path, the server looks for it in `PATH`. Without it, it starts with
  `processor_enabled = false` like an upstream instance without a processor and the pages show
  the original files. The click-enlarge popups (`eID=tx_cms_showpic`) and the files of
  non-public storages (`eID=dumpFile`) are served.
- Backend: <http://127.0.0.1:8080/typo3/>, users `admin` (administrator) and `editor` (group
  "Editors": Layout, Records, Preview, Media and the user modules, mount point "Home", English and
  German, some content types), both with the password `password`. The backend shell works: topbar
  with toolbar items, module menu, page tree with filter and context menu, user settings, system
  information, the clear cache actions, which flush the page cache of the frontend.
- Page module (Content > Layout): rendered like upstream: document header with view
  modes, language selector, view, edit and clear cache buttons, page info boxes, the backend layout
  of the page (default layout, `backend_layout` records, `mod.web_layout.BackendLayouts`), content
  elements with their previews, hidden and scheduled elements, the language comparison view.
- List module (Content > Records): listing of the tables of a page with sorting,
  pagination, search, column selection, translations and the clipboard; the "Storage"
  folder has a small page size to show the pagination. The context menu works for records of all
  tables.
- Changing data goes through the DataHandler: hide/unhide, delete, copy, cut and paste (context
  menu, Page module, List module clipboard and multi record selection), drag and drop of content
  elements and of pages in the page tree, editable page titles, the new content element wizard
  (creating a divider directly), the new record view, the localization wizard and the move page
  and move content element wizards. Error messages of the DataHandler appear as flash messages.
- Record editing (`record_edit`, FormEngine): the edit forms of pages and content elements (incl.
  rich text with CKEditor), new records, saving with "save", "save and close", "save and view",
  "save and new", closing, notifications. Inline records (IRRE) and flex forms work with their
  AJAX requests; country fields, `itemsProcessors` and `itemsProcFunc` functions without a Rust
  handler answer with status 501.
- Creating pages: the page wizard of the page tree and the "+ Page" buttons, "Create multiple
  pages" and the page position map. New standard, shortcut and link pages on the root level get a
  site configuration in `typo3conf/sites/`, which the running server uses at once.
- Setup module (Sites > Setup, administrators only): overview, details and forms of the site configurations
  with their languages, error handling, routes and sets, and the settings editor. Saved sites and
  settings apply to the next request.  The server passes its environment to `%env()%` placeholders.
- Element information of records, files and folders, and the record history with differences
  and rollback.
- TypoScript and page TSconfig modules (Sites > TypoScript, Page TSconfig, administrators only):
  the records of all pages, the active configuration with the conditions switched on for the
  preview, the includes with their sources, the constant editor and creating records. A change
  shows in the frontend at once.
- Not ported yet: the record download and the other modules. These links and requests answer
  with "Not supported by the Rust port yet" (status 501).
- Media module (Media, `media_management`): the folder tree of the storages with filter, the file
  list in tile and list view with sorting, search, column selection and pagination, the clipboard,
  the context menu of files and folders, the file commands (`tce_file`, the AJAX file process
  of the drag uploader, rename, delete, copy, move, new folder, file exists check), the file
  editor, thumbnails, metadata editing, downloads as ZIP archive and YouTube and Vimeo videos by
  URL. Uploads of `multipart/form-data` requests go through `typo3temp/var/transient/` like PHP's
  upload directory. The editor sees only the file mount "User uploads". Adding a video and its
  preview image are the only requests the server sends to the network (`src/http_client.rs`, with
  TYPO3's default `HTTP` settings); without network the video gets its id as name and no preview.
- With a backend login, the frontend shows hidden pages with the preview badge.
- Frontend login: the page "Login" (<http://127.0.0.1:8080/login>) has the login plugin of
  EXT:felogin for the user `member` with the password `password`. A login leads to the page
  "Members"; the menu and "About us" show an additional entry then. The mail of "Forgot your
  password?" is not sent but written to `var/demo-instance/typo3temp/var/log/mails.mbox`. Its link has no
  host, as in TYPO3, because the site has the base `/`.
- Pages are cached in memory until their records change in the backend, their cache is cleared or
  the server restarts.

`--repository <checkout>` sets the checkout with `typo3/sysext/` (default:
the one the binary was built from). Use `--release`: password hashing (Argon2) is slow in
debug builds.

## Camino instance

A second instance shows the default theme of TYPO3 v14, `typo3/sysext/theme_camino`, unchanged:
the content of its distribution (imported by EXT:impexp), with the color mode toggle, two pages
below "Packing List" for the submenu, and German translations of the start page and "Packing
List" for the language navigation. It is a demo of this port, not a site of the TYPO3 project.

```bash
cargo run --release -p typo3-server -- demo camino
cargo run --release -p typo3-server -- --instance var/camino-instance --listen 127.0.0.1:8080
```

Its content is in `content/camino.json`, which `CaminoInstanceTest.php` writes.

- Frontend: <http://127.0.0.1:8080/> and <http://127.0.0.1:8080/de/>. Color scheme, fixed header
  and the type of the toggle are site settings (`camino.*`) in
  `var/camino-instance/typo3conf/sites/camino/settings.yaml`; restart the server after a change.
- The first request of a page processes its images (WebP in responsive sizes and crops) with
  GraphicsMagick or ImageMagick; without either the pages show the original files.
- Backend: users `admin` and `editor` with the password `password`. The editor may edit the pages
  and content elements in English and German and the files in `fileadmin/camino/` and
  `fileadmin/user_upload/`.
- The login form of EXT:felogin, which the theme styles as well, is not part of it.

## Extensions

The Rust code of extensions is compiled in: `Config::register` adds it to a `Registration`. The binary
of this repository has only that of EXT:felogin, for instances where it is active; plugins and modules of
other extensions answer 501. See
[Writing extensions](../../docs/Extensions.md) for projects with own extensions and
[Development server and final package](../../docs/Development.md) for the other commands of
`typo3-rust`.

## Directory of an instance

- `typo3conf/system/`: [extensions and settings](../../docs/Configuration.md#an-instance), or
  `instance.json`, the recording of an instance of PHP
- `typo3conf/ext/`: extensions, if they are neither system extensions nor part of a project
- `typo3conf/sites/`: the site configuration
- `database.sqlite`: the database, written to by sessions and logs
- `typo3temp/`: files the frontend writes, uploads in `typo3temp/var/transient/`
- `fileadmin/`: the default storage of FAL

Only `typo3temp/` without `var/`, `fileadmin/` and `Resources/Public/` of the extensions are public.
