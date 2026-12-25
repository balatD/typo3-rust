---
name: typo3-rust-sitepackage
description: Builds the theme (sitepackage) of a TYPO3 Rust site from a design, HTML files or a description - page templates, menus, page layouts, content columns, CSS, settings and rich text editor. Use when the user wants to create or change the look of a website, turn HTML, Figma or a screenshot into a TYPO3 theme, or add a page layout.
---

# Build a sitepackage

A sitepackage needs no Rust code. Changes of its files are visible at once while `typo3-rust dev` runs.

1. Create it:

   ```bash
   typo3-rust make sitepackage --title "Our Club"
   ```

   The site uses it at once. If it has a page of its own, the command prints what to change.

2. Take the design apart before you write: colors, fonts and distances, the parts of every page
   (header, footer), the different kinds of pages, and the blocks editors fill with content.

3. Put each part in its place, below `packages/our_club/`:

   | Part of the design | File |
   |---|---|
   | Colors, fonts, distances | custom properties at the start of `Resources/Public/Css/site.css` |
   | Header, menu, footer | `Resources/Private/Templates/Partials/` |
   | Frame of all pages | `Resources/Private/Templates/Layouts/Site.fluid.html` |
   | A kind of page | `Configuration/BackendLayouts/<Name>.tsconfig` and `Resources/Private/Templates/Pages/<Layout>.fluid.html` |
   | A block editors fill | a content element, see the skill typo3-rust-content-element |
   | What an administrator may change | `Configuration/Sets/OurClub/settings.definitions.yaml` |
   | Text styles of editors | `Configuration/RTE/Default.yaml` and `Resources/Public/Css/rte.css` |

4. A page layout named `OurClubWide` in TSconfig uses the template `Pages/OurClubWide.fluid.html`. The
   `identifier` of a column is its name in the template:

   ```html
   <f:render.contentArea contentArea="{content.main}" />
   ```

5. Fixed texts belong in `Resources/Private/Language/locallang.xlf`, not in templates. Text that differs
   from page to page belongs in content elements.

6. Test it with `typo3-rust test`; add pages and columns of your own to `tests/requests.yaml`. Look at
   the pages in a browser: narrow and wide, light and dark, and only with the keyboard.

7. Tell the user to choose the layouts in the page properties, below Appearance: "Start page" for the
   first page, "Page" for its subpages.

## Rules

- Keep what makes the theme accessible: the link to the content, one `main`, names of the menus,
  visible focus, contrast in light and dark.
- Use only fonts and images the user has rights for. Do not load them from other servers.
- A font or script from another server also needs the consent of visitors: ask the user first.
