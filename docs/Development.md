# Development server and final package

[Back to the README](../README.md)

[Install the console](Console.md#installation) once.

## Development server

```bash
typo3-rust dev                                  # the project in the current directory
typo3-rust dev --instance var/demo-instance     # an instance without a project, to work on the port
```

The screen shows the addresses, each request with status and time, reloads and builds. An answer 501
says what is not ported, an answer from 500 the error. Keys: `o` site, `b` backend, `r` reload, `R` build, `l`
filter, `s` [snapshot](Console.md#snapshots), `q` stop, `?` all others. Without a terminal it prints the same as
lines.

It listens on `127.0.0.1` only. A project has its own port; `--port 8081` changes it. If the project
runs in the background already, the screen only looks at it, and `q` leaves it running.

A project without Rust code uses the server of the installed tool and needs no build. On Linux that server has
mimalloc as allocator; one built for a project with Rust code has the allocator of the system. With
`--instance` the server is always built from the checkout and follows `crates/`.

| You change | What happens | Takes about |
|---|---|---|
| Template, TypoScript, TSconfig, YAML, XLIFF, FlexForm, CSS, JavaScript, image | The site boots again in the running server | 0.2 to 0.5 s |
| Rust code of an extension or in `crates/` | Build, then restart; the old server answers until the new one is ready | 3 to 10 s |
| TCA, `ext_localconf.yaml`, `ext_tables.sql`, `composer.json`, `settings.yaml`, the list in `typo3-rust.json` | [The instance is updated](Extensions.md#creating-and-updating-the-instance), new tables and fields included, then the site boots again | 0.5 s |

`typo3-rust start` does the same in the background, `typo3-rust logs --follow` shows it. The times are from an Apple laptop with the debug build. The browser reloads by itself. Logins and
the database stay.

- **The code does not compile:** the old server keeps running, the terminal shows the errors of the
  compiler, and the pages show a bar.
- **The site does not boot,** for example because of invalid YAML: the old state stays, with the error
  in the terminal and on the pages.
- **The instance cannot be updated,** for example because of an unknown operation in
  `ext_localconf.yaml` or a PHP file without its YAML file: the same. The message names the file and
  the entry.

Not watched: `fileadmin/`, `typo3temp/`, the database, `Classes/` and `Tests/`. After a change in
`crates/cli/`, build the tool itself again.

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

- Without own Rust code in the project the installed tool is the server of the package, and nothing is built. Otherwise
  the package is a release build; `--debug` builds faster and runs slower.
- GraphicsMagick or ImageMagick should be in the `PATH` of the target. Without them the pages show the
  original images.
- Left out: sessions, `typo3temp/`, processed images (they come back on the first request), and
  everything of an extension besides `Configuration/`, `Resources/`, `composer.json` and `ext_*`.
- An existing directory is never overwritten, because it may hold the data of a running instance.
- **Refused:** an instance with the public encryption key of the PHP tests, with which everybody could
  sign logins. Recordings of PHP have it. The message says how to replace it; all sessions end.
- **Warnings:** the command names every user with the password `password`, as the demos have it. Change it before anybody
  else can reach the server.
- **Host name:** new instances answer to any host name. The command warns until `SYS.trustedHostsPattern`
  in `settings.yaml` is the name of the site, for example `'example\.com'`.
- Files keep their modes: `settings.yaml` stays readable only for its owner.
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

## The size of requests

A request, such as an upload, may have 16 MiB. A larger one is answered with status 413. This setting
in `typo3conf/system/settings.yaml` changes it, in MiB, and also the limit the backend shows:

```yaml
SERVER: {maxRequestSize: 64}
```

## All commands

`typo3-rust help` lists them, and [The console](Console.md#commands) explains them. `typo3-rust --instance <directory>`
still starts the normal server.
