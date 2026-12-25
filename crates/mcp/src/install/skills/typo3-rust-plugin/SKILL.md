---
name: typo3-rust-plugin
description: Creates or changes a frontend plugin with own records in a TYPO3 Rust project - controller, model and repository in Rust, table (TCA), Fluid templates and test. Use when the user wants a list or detail view of records such as news, events, products or people, or an Extbase plugin.
---

# Create a plugin

Controllers, models and repositories are Rust code in the crate of the extension. Everything else is in
the usual TYPO3 files, with YAML instead of PHP.

1. Create it in an extension of the project:

   ```bash
   typo3-rust make plugin Books --record Book --title "Books"
   ```

   With several extensions add `--extension <key>`. An extension without Rust code gets a crate.

2. The result lists the records and shows one. These files belong together:

   | What | File |
   |---|---|
   | Controller, model, repository | `src/books.rs` |
   | Table with its fields | `Configuration/TCA/tx_<extension>_domain_model_book.yaml` |
   | Templates, one for each action | `Resources/Private/Templates/Book/List.fluid.html`, `Show.fluid.html` |
   | Actions that may be called | `ext_localconf.yaml`, `controllerActions` |
   | Test | `tests/books.rs` |

3. A new field `price` needs three places: the column and `showitem` in the TCA, and in the model

   ```rust
   .property(Property::new("price", Type::string()).default(""))
   .accessors("price")
   ```

   The name of the property is the lower camel case form of the column: `publish_date` is `publishDate`.

4. A new action needs a method in `schema()`, a branch in `call_action()`, its name in
   `controllerActions` and a template. Actions that must not be cached, such as forms, also go into
   `nonCacheableControllerActions`, with the same form. Link to it with `f:link.action`: an address written
   by hand has no `cHash` and answers with 404. Tests take the link from the page, as in `tests/books.rs`.

5. Then:

   ```bash
   typo3-rust update
   typo3-rust test
   ```

   The first test builds the server and takes minutes. Compiler errors name the file in `src/`.

6. Show the user the result: they add the plugin to a page in the module Layout and create records in
   the module Records. The plugin shows records of the pages chosen as record storage.

## More of the interface

`crates/felogin/` in the checkout of TYPO3 Rust is a complete plugin with settings, queries and mails,
`crates/extbase/tests/blog_example/` has relations, validation and forms. If something of Extbase is
missing, the page answers with status 501 and its name: tell the user, do not work around it with SQL.
