# Contributing to the Rust port

This guide is about the Rust code in `crates/`. [CONTRIBUTING.md](CONTRIBUTING.md) belongs to the
original TYPO3 and describes how to contribute there.

## How the port works

The PHP code in `typo3/sysext/` is the specification. Nobody describes in words what a function
should do: a PHP script, called an **oracle**, runs the original and records its answers, and a Rust
test requires the same answers, byte for byte.

1. Record what PHP does.
2. See the Rust test fail.
3. Port the code, including its quirks.
4. See the test pass, then break the port on purpose and see it fail again.

Whatever is not ported returns `Unsupported`, which the server turns into status 501. An approximation
that is nearly right is worse than a 501, because nobody notices it.

## Setup

```bash
Build/Scripts/runTests.sh -b docker -s composer -- install      # once, PHP packages for the oracles
cargo build -p typo3-cli
target/debug/typo3-rust demo demo
target/debug/typo3-rust dev --instance var/demo-instance
```

The [development server](docs/Development.md) rebuilds and restarts when you change a crate.

## Where things are

| You want to change | Crate |
|---|---|
| PHP values, arrays, comparison, regular expressions, `serialize()` | `php` |
| Database connection, queries, restrictions | `database` |
| Tables and fields of `ext_tables.sql` and the TCA | `schema` |
| Paths, packages, TCA access | `core` |
| TCA and other configuration of extensions, from YAML | `configuration` |
| TypoScript, conditions | `typoscript`, `condition`, `expression-language` |
| Sites, settings, URLs | `site`, `routing` |
| Labels | `localization` |
| Templates, ViewHelpers | `fluid` (the engine), `fluid-typo3` (those of TYPO3) |
| HTML parsing and cleaning, rich text | `html`, `html-sanitizer` |
| Pages, rootline | `page` |
| Files, images | `resource` |
| Assets, meta tags, page titles | `page-renderer` |
| Content objects, stdWrap, links, frontend requests | `frontend` |
| Saving records | `datahandler` |
| Login, sessions, passwords | `authentication` |
| Backend modules and forms | `backend`, `backend-utility` |
| Controllers, models, validation for extensions | `extbase` |
| Login plugin | `felogin` |
| Canonical links, hreflang, meta tags, XML sitemaps | `seo` |
| Mails | `mail` |
| HTTP server | `server`, `dev-server` |
| The [console](docs/Console.md): commands, projects, skeletons | `cli`, `project`, `make` |

In each crate, `oracle/` has the PHP side, `tests/fixtures/` the recordings and `tests/` the Rust side.
[PORTING.md](PORTING.md) lists the state of every subsystem.

## Finding something to do

- Click through the demo until a page says "Not supported by the Rust port yet". The text names what
  is missing.
- Search the code: `grep -rn 'unsupported("' crates/frontend/src`
- Read the lists of failing upstream tests: `crates/datahandler/tests/known_failures.txt` and
  `crates/resource/tests/known_failures.txt`
- Read [what is open](docs/Status.md).

## A complete example: `stdWrap.strtotime`

The search above once showed this line in `crates/frontend/src/std_wrap.rs`:

```rust
"strtotime" => return Err(Error::unsupported("stdWrap.strtotime")),
```

**1. Read the original**, in `ContentObjectRenderer.php`:

```php
public function stdWrap_strtotime($content = '', $conf = []): int|false
{
    if ($conf['strtotime'] !== '1') {
        $content .= ' ' . $conf['strtotime'];
    }
    return strtotime($content, $GLOBALS['EXEC_TIME']);
}
```

**2. Record it.** `crates/frontend/oracle/ContentObjectRendererOracleTest.php` already runs stdWrap, so
it only needs more cases. Choose the odd ones, too: empty, a space, both parts of the condition.

```php
foreach ([
    ['2024-12-05', '1'], ['2024-12-05 12:34:56', '1'], ['@1733400000', '1'], ['tomorrow', '1'], ['', '1'], [' ', '1'],
    ['', '+1 day'], ['', '2024-12-05'], ['', 'yesterday'],
] as [$content, $value]) {
    yield self::stdWrap('strtotime = ' . $value . ' of "' . $content . '"', $content, ['strtotime' => $value]);
}
```

```bash
Build/Scripts/rustFunctionalOracle.sh crates/frontend/oracle/ContentObjectRendererOracleTest.php
```

Check with `git diff --stat` that only your recording changed.

**3. See the test fail.**

```bash
cargo test -p typo3-frontend --test oracle
```

```text
strtotime = 1 of "2024-12-05": expected "1733356800", got error Unsupported("stdWrap.strtotime")
strtotime = 1 of "": expected "", got error Unsupported("stdWrap.strtotime")
```

The second line is the reason for recording instead of guessing: `strtotime('')` is `false`, while
`strtotime(' ')` is the current time.

**4. Port it.** The port already has a `strtotime()` for some formats, in `typo3-fluid-typo3`. Look for
such a function before you write one. It returns an error for formats it does not know, which stays
an `Unsupported` here:

```rust
"strtotime" => {
    let mut text = content.to_php_string();
    let value = value.to_php_string();
    if value != "1" {
        text = format!("{text} {value}");
    }
    if text.is_empty() {
        Value::Bool(false)
    } else {
        let timestamp = typo3_fluid_typo3::date::strtotime(&text, self.request.exec_time)
            .map_err(|_| Error::unsupported(format!("strtotime(\"{text}\")")))?;
        Value::Int(timestamp)
    }
}
```

What stays open is recorded as such: the oracle marks `strtotime = + 2 weekdays` as unsupported, and the
test requires the error for it.

**5. Prove that the test can fail.** Replace `text.is_empty()` by `false` and run the test again:

```text
strtotime = 1 of "": expected String(""), got String("1733400000")
```

Take the change back, run the test once more, update the numbers in `PORTING.md`, and commit the
oracle, the recording and the port together.

## Two kinds of oracles

| Kind | File | Command |
|---|---|---|
| Single functions, fast | `crates/<crate>/oracle/generate.php` | `Build/Scripts/rustOracle.sh typoscript` |
| Whole instances and requests | `crates/<crate>/oracle/*OracleTest.php` | `Build/Scripts/rustFunctionalOracle.sh <file>` |

Recordings must be the same on every machine. Set the time, the modification times of files and random
values in the oracle, and never record absolute paths.

## Security checks

This applies to everything that decides about access: permissions, tokens, signatures, visibility,
file mounts, passwords.

- Record the denied requests as well as the allowed ones: the wrong user, the changed signature, the
  hidden record.
- Remove the checks you ported **one at a time**. A test has to fail for each. If none does, add a
  recording. Removing several at once proves nothing, because one of them may hide the others.
- Never relax a check to make a test pass.
- Report a vulnerability of the original TYPO3 to its security team ([SECURITY.md](SECURITY.md)), not
  in an issue here.

## Running only what you need

```bash
cargo test -p typo3-frontend                                     # one crate
cargo test -p typo3-frontend --test oracle                       # one file in tests/
cargo test -p typo3-cli --bin typo3-rust engine                  # tests by name
cargo tree --workspace --invert typo3-html --depth 1             # which crates use this one
cargo test -p typo3-cli --test tools -- --ignored                # new extension for real
```

The tests of `typo3-backend` and `typo3-datahandler` take longest. Before a pull request run
`cargo clippy -p <crate> --all-targets` and `rustfmt --edition 2024` on the files you changed. The style is that of the code around
yours: few comments, no abstraction for a single use, no unrelated changes. Commit messages follow
`git log`, such as `feat(frontend): …` or `fix(server): …`.
