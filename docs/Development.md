# Development server and final package

[Back to the README](../README.md)

Build the tool once as described in [Writing extensions](Extensions.md#first-extension).

## Development server

```bash
typo3-rust dev                                  # the project in the current directory
typo3-rust dev --instance var/demo-instance     # an instance without a project, to work on the port
```

It listens on `127.0.0.1` only; `--port 8081` chooses another port.

| You change | What happens | Takes about |
|---|---|---|
| Template, TypoScript, TSconfig, YAML, XLIFF, FlexForm, CSS, JavaScript, image | The site boots again in the running server | 0.2 to 0.5 s |
| Rust code of an extension or in `crates/` | Build, then restart; the old server answers until the new one is ready | 3 to 10 s |
| TCA, `ext_localconf.php`, `ext_tables.sql`, `composer.json`, `Services.yaml` | Terminal and page say that `typo3-rust snapshot` has to run | 7 s for the snapshot |

The times are from an Apple laptop with the debug build. The browser reloads by itself. Logins and
the database stay.

- **The code does not compile:** the old server keeps running, the terminal shows the errors of the
  compiler, and the pages show a bar.
- **The site does not boot,** for example because of invalid YAML: the old state stays, with the error
  in the terminal and on the pages.
- **The snapshot is outdated:** run `typo3-rust snapshot` in a second terminal. The server notices the
  result.

Not watched: `fileadmin/`, `typo3temp/`, the database, `Classes/`, `Tests/` and the list in
`typo3-rust.json`. After a change in `crates/server/src/tool/`, build the tool itself again.

The reload script is in the crate `typo3-dev-server`, which only the development server links. It
respects the Content Security Policy of the backend. Do not make this server reachable for others.

## Final package

```bash
typo3-rust package                                              # the project in the current directory
typo3-rust package --instance var/camino-instance --output /tmp/camino
```

This writes a directory and a `.tar.gz` with the binary, the resources and configuration of all
packages, the license and the instance. It runs on other machines of the same platform without this
checkout, Rust, Docker or PHP:

```bash
/tmp/camino/typo3-rust --listen 127.0.0.1:8080
```

- The package is a release build. `--debug` builds faster and runs slower.
- GraphicsMagick or ImageMagick should be in the `PATH` of the target. Without them the pages show the
  original images.
- Left out: sessions, `typo3temp/`, processed images (they come back on the first request), and
  everything of an extension besides `Configuration/`, `Resources/`, `composer.json` and `ext_*`.
- An existing directory is never overwritten, because it may hold the data of a running instance.
- **Warnings:** the command names every user with the password `password` and says when the instance
  has the public encryption key of the demos. Fix both before anybody else can reach the server.
- The server speaks plain HTTP. Put a proxy with TLS in front of it.

### Docker image for Linux

The [Dockerfile](../crates/server/Dockerfile) runs the same command. Its context is the project or an
instance, the checkout is a second context:

```bash
docker build -t my-site -f crates/server/Dockerfile --build-context typo3-rust=. var/camino-instance
docker run --rm -p 127.0.0.1:8080:8080 my-site
```

`--build-arg PACKAGE_OPTIONS=--debug` makes the build faster. All extensions have to lie below the
directory of the project. `/typo3/instance` is a volume with the database and the files.

## All commands

`typo3-rust help` lists them. `typo3-rust --instance <directory>` still starts the normal server.
