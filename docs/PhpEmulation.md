# PHP emulation

[Back to the README](../README.md)

TYPO3's behaviour depends on how PHP works. The port gives the same answers only because it rebuilds
these parts of PHP in Rust. No PHP interpreter is involved.

| Part of PHP | Where | Why TYPO3 needs it |
|---|---|---|
| Values, loose comparison, type conversion, ordered arrays | `typo3-php` | nearly everywhere, for example TCA and TypoScript |
| `preg_match()` and friends | `typo3-php` | parsers, routing, link detection |
| `serialize()`, `json_encode()`, base64, CSV | `typo3-php` | user settings, form tokens, cache identifiers |
| Date formats and time zones | `typo3-php`, `typo3-backend-utility` | dates in lists, forms and content |
| Sorting by language (`Collator`, with ICU4X) | `typo3-php` | file lists with umlauts and accents |
| `htmlspecialchars()`, `strip_tags()`, `parse_url()`, `number_format()` | `typo3-frontend`, `typo3-site` | rendering and links |
| libxml2 and the `masterminds/html5` parser | `typo3-html-sanitizer` | cleaning rich text |
| Symfony ExpressionLanguage, Routing and YAML | `typo3-expression-language`, `typo3-routing`, `typo3-site` | conditions, URLs, site configuration |
| Password hashes (Argon2, bcrypt, PBKDF2, phpass and older) | `typo3-authentication` | existing logins keep working |

Quirks are kept on purpose, even odd ones: if the original gives a strange answer, the port gives the
same strange answer. Several crates still have their own copies of PHP functions, which belong in
`typo3-php`.

PHP functions that TYPO3 configuration calls by name (`userFunc`, `itemsProcFunc`) need a Rust
version. Without one, a form with an `itemsProcFunc` answers with status 501, and a `userFunc` is
skipped, as TYPO3 does when the class does not exist.

## The plan after 100%

The emulation makes it possible to compare the port with the original, but it costs speed: values are
converted at runtime, arrays behave like PHP arrays, and one thread handles all TYPO3 requests.

Once the port is complete, these parts are to be replaced by native Rust components:

- Rust types instead of PHP values where the shape of the data is known, for example records and TCA
- compiled templates and TypoScript instead of evaluating them with PHP semantics
- requests on several threads, which the shared, single-threaded PHP values prevent today

Each step has to pass the same recorded tests as before.
