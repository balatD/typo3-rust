---
name: typo3-rust-content-element
description: Creates or changes a content element (CType) in a TYPO3 Rust project - fields, Fluid template, backend preview, icon, labels and test. Use when the user wants a new content element, content block, teaser, card, accordion or similar for editors, or new fields in tt_content.
---

# Create a content element

A content element needs no Rust code. It lies in an extension of the project, mostly the sitepackage
(`typo3-rust.json` lists the extensions).

1. Create it. The name is singular and in upper camel case:

   ```bash
   typo3-rust make content Teaser --title "Teaser"
   ```

   With several extensions add `--extension <key>`. The command extends existing files and prints what
   it could not add safely; add that yourself.

2. It has header, text and one image. Adapt what differs:

   | What | File in the extension |
   |---|---|
   | Fields of the form | `Configuration/TCA/Overrides/tt_content.yaml`, `showItemList` |
   | Frontend | `Resources/Private/Templates/Content/Teaser.fluid.html` |
   | Preview in the backend | `Resources/Private/Templates/Preview/Teaser.fluid.html` |
   | Data for the template | `Configuration/TypoScript/Teaser.typoscript`, `dataProcessing` |
   | Labels | `Resources/Private/Language/locallang.xlf` |
   | Test | `tests/requests.yaml` |

3. For a new field put an entry before the `addRecordType` entry, and the field into its `showItemList`.
   The prefix of the field is the extension key:

   ```yaml
   - addTCAcolumns:
       table: tt_content
       columnArray:
         my_site_link:
           label: LLL:EXT:my_site/Resources/Private/Language/locallang.xlf:content.teaser.link
           config: {type: link}
   ```

   The column in the database follows from the TCA. The template has the field as `{data.my_site_link}`.

4. Look at existing fields before you add one: header, subheader, header_link, bodytext, image and
   assets exist, and lists of records can be `type: inline` or `type: file`.

5. Update the database and run the tests:

   ```bash
   typo3-rust update
   typo3-rust test
   ```

6. Add the new field to the records and to `contains` in `tests/requests.yaml`, so that the test
   covers it.

## Rules

- Everything a template shows is escaped. Use `f:format.html` only for rich text fields, never
  `f:format.raw` for input of editors.
- Styles go into the CSS of the sitepackage, with the class of the template.
- YAML, templates and TypoScript replace PHP files. Do not create files in `Classes/`,
  `ext_localconf.php` or `Configuration/TCA/Overrides/*.php`.
