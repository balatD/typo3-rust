---
name: typo3-rust-backend-module
description: Creates or changes a module in the backend of a TYPO3 Rust project - registration, controller in Rust, Fluid template, icon, access and test. Use when the user wants an own page, overview, statistics, report or tool for editors or administrators in the TYPO3 backend.
---

# Create a backend module

1. Create it in an extension of the project:

   ```bash
   typo3-rust make module Statistics --title "Statistics" --parent content --access user
   ```

   `--parent` is `content`, `media`, `site` or `admin`; `--access admin` is for administrators only.
   With several extensions add `--extension <key>`.

2. The example lists the pages changed last. Adapt:

   | What | File |
   |---|---|
   | Registration, access, address | `Configuration/Backend/Modules.yaml` |
   | Code of the page | `src/statistics.rs` |
   | Template | `Resources/Private/Templates/Statistics/Index.fluid.html` |
   | Title and labels | `Resources/Private/Language/module_statistics.xlf` |
   | Icon | `Resources/Public/Icons/ModuleStatistics.svg` |
   | Test | `tests/statistics.rs` |

3. Run `typo3-rust update` and `typo3-rust test`.

## Access

The server checks who may open the module. What it shows is up to the module:

- Check pages with `read_page_access()` as the example does, or an editor sees records of pages they
  have no rights for.
- Pass values from requests as parameters of the query, never as part of the SQL text.
- Do not change records with SQL: rights, history and translations would be ignored. Link to the edit
  form of the backend instead.
- Keep the second half of the test, which opens the module as a user without rights.
