//! `SERVER.skipUnsupportedContent`: a content element without Rust code is left out, everything else
//! stays as without the setting.

#[path = "../../extbase/tests/oracle_extension/mod.rs"]
mod oracle_extension;
mod support;

use std::path::PathBuf;
use std::rc::Rc;

use support::{repository, snapshot};
use tempfile::TempDir;
use typo3_authentication::password_hashing::{Algorithm, PasswordHash};
use typo3_backend::http::IncomingRequest;
use typo3_database::{Connection, Row, Value};
use typo3_frontend::Response;
use typo3_server::Config;
use typo3_server::environment::migrate;
use typo3_server::local::LocalInstance;
use typo3_server::pages::{Login, Options, Verdict, check};

/// One type for each way an element can fail.
const TYPOSCRIPT: &str = r"
config.contentObjectExceptionHandler = 1
tt_content = CASE
tt_content.key.field = CType
tt_content.text = TEXT
tt_content.text.field = header
tt_content.text.wrap = <p>|</p>
tt_content.needsphp_list = COA
tt_content.needsphp_list.5 = TEXT
tt_content.needsphp_list.5.value = frame-of-the-plugin
tt_content.needsphp_list.10 = EXTBASEPLUGIN
tt_content.needsphp_list.10.extensionName = NeedsPhp
tt_content.needsphp_list.10.pluginName = List
tt_content.needsphp_cached < tt_content.needsphp_list
tt_content.needsphp_cached.10.pluginName = Cached
tt_content.half = COA
tt_content.half.10 = LOAD_REGISTER
tt_content.half.10.leak = leaked-register
tt_content.half.20 = USER
tt_content.half.20.userFunc = Vendor\Test->changes
tt_content.half.30 = SVG
tt_content.half.30.renderMode = inline
tt_content.half.30.src = EXT:core/Resources/Public/Icons/Extension.svg
tt_content.box = COA
tt_content.box.10 = TEXT
tt_content.box.10.value = <div class=box>
tt_content.box.20 = RECORDS
tt_content.box.20.tables = tt_content
tt_content.box.20.source.field = records
tt_content.box.30 = TEXT
tt_content.box.30.value = </div>
tt_content.default = SVG
tt_content.default.renderMode = inline
tt_content.default.src = EXT:core/Resources/Public/Icons/Extension.svg
tt_content.oops = USER
tt_content.oops.userFunc = Vendor\Test->oops
tt_content.gone = USER
tt_content.gone.userFunc = Vendor\Test->gone
page = PAGE
page.10 = CONTENT
page.10.table = tt_content
page.10.select.orderBy = sorting
page.10.select.where = {#colPos}=0
page.20 = TEXT
page.20.data = register:leak
page.20.wrap = <i>|</i>
";

struct Site {
    directory: TempDir,
    config: Config,
}

fn connection(directory: &TempDir) -> Connection {
    Connection::open(&directory.path().join("database.sqlite").to_string_lossy()).unwrap()
}

impl Site {
    /// The elements have the uids 1, 2, … in this order.
    fn new(is_on: bool, elements: &[(&str, &str)]) -> Self {
        let directory = TempDir::new().unwrap();
        snapshot(directory.path());
        let config = Config {
            instance: directory.path().to_path_buf(),
            repository: repository(),
            extensions: PathBuf::new(),
            register: |registration| {
                registration
                    .extensions
                    .extend(oracle_extension::extensions());
                let functions = &mut registration.user_functions;
                functions.register(
                    "Vendor\\Test->changes",
                    Rc::new(|renderer, _, _| {
                        let services = renderer.services()?;
                        services.page_titles.borrow_mut().record_title = "leaked-title".into();
                        let mut page_renderer = services.page_renderer.borrow_mut();
                        page_renderer.add_header_data("<!-- leaked-head -->");
                        page_renderer.asset_collector.add_inline_style_sheet(
                            "leak",
                            "leaked-asset",
                            &Default::default(),
                            &Default::default(),
                        );
                        let request = renderer.request_mut();
                        let headers = &mut request.page_parts.response_headers;
                        headers.insert("X-Leak".into(), vec!["leaked-header".into()]);
                        request.page_parts.response_status = Some(418);
                        let user = request.frontend_user.clone().expect("a frontend user");
                        user.borrow_mut().set_key("ses", "leak", 1.into());
                        let mut cache = request.cache_collector.borrow_mut();
                        cache.add_unlimited_tag("leaked-tag");
                        Ok("leaked-content".into())
                    }),
                );
                functions.register(
                    "Vendor\\Test->oops",
                    Rc::new(|_, _, _| {
                        Err(typo3_frontend::Error::Exception {
                            code: 5,
                            message: "broken".into(),
                        })
                    }),
                );
                functions.register(
                    "Vendor\\Test->gone",
                    Rc::new(|_, _, _| Err(typo3_frontend::Error::NotUtf8)),
                );
            },
        };
        // Without the extensions of the testing framework, and with files of its own
        let recording = directory.path().join("instance.json");
        let content = std::fs::read_to_string(&recording).unwrap();
        let mut environment: serde_json::Value = serde_json::from_str(&content).unwrap();
        let packages = environment["packages"].as_array_mut().unwrap();
        packages.retain(|package| {
            !["json_response", "private_container"].contains(&package["key"].as_str().unwrap())
        });
        std::fs::write(&recording, environment.to_string()).unwrap();
        assert!(migrate(&config, &[]).unwrap());
        std::fs::remove_file(&recording).unwrap();
        let system = directory.path().join("typo3conf/system");
        let plugin = |name: &str, uncached: &str| {
            format!(
                "- configurePlugin:\n    extensionName: NeedsPhp\n    pluginName: {name}\n    controllerActions: {{Vendor\\NeedsPhp\\ListController: list}}\n    nonCacheableControllerActions: {uncached}\n"
            )
        };
        let additional = format!(
            "- set: {{path: [SERVER], value: {{skipUnsupportedContent: {is_on}}}}}\n- set: {{path: [FE, cacheHash, enforceValidation], value: false}}\n- set: {{path: [FE, pageNotFoundOnCHashError], value: false}}\n{}{}",
            plugin("List", "{Vendor\\NeedsPhp\\ListController: list}"),
            plugin("Cached", "{}"),
        );
        std::fs::write(system.join("additional.yaml"), additional).unwrap();
        let database = connection(&directory);
        let typoscript = TYPOSCRIPT.replace('\'', "''");
        database
            .execute_batch(&format!("UPDATE sys_template SET config = '{typoscript}'"))
            .unwrap();
        for (index, (kind, text)) in elements.iter().enumerate() {
            let uid = Value::Int(index as i64 + 1);
            let is_nested = text.starts_with("nested");
            let column = if *kind == "box" { "records" } else { "header" };
            let row = [
                ("uid", uid.clone()),
                ("pid", Value::Int(1)),
                ("sorting", uid),
                ("CType", Value::from(*kind)),
                ("colPos", Value::Int(if is_nested { 5 } else { 0 })),
                (column, Value::from(*text)),
            ];
            let row: Row = row.map(|(name, value)| (name.to_string(), value)).into();
            database.insert("tt_content", &row).unwrap();
        }
        Self { directory, config }
    }

    fn boot(&self) -> LocalInstance {
        LocalInstance::boot(&self.config).unwrap()
    }

    fn get(&self, path: &str) -> Response {
        self.boot().get("http", "localhost", path)
    }

    fn post(&self, body: &str) -> Response {
        let request = IncomingRequest {
            method: "POST".into(),
            headers: vec![
                ("Host".into(), "localhost".into()),
                (
                    "Content-Type".into(),
                    "application/x-www-form-urlencoded".into(),
                ),
            ],
            body: Some(body.into()),
            ..LocalInstance::visit("http", "localhost", "/")
        };
        self.boot().request(&request)
    }
}

fn body(response: &Response) -> &str {
    let start = response.body.find("<body").unwrap_or(0);
    &response.body[start..]
}

#[test]
fn only_the_element_is_left_out() {
    for kind in ["needsphp_list", "needsphp_cached", "half"] {
        let elements = [("text", "before"), (kind, "x"), ("text", "after")];
        let site = Site::new(true, &elements).get("/");
        assert_eq!(site.status, 200, "{kind}: {}", site.body);
        assert!(
            site.body.contains("<p>before</p><p>after</p>"),
            "{kind}: {}",
            body(&site)
        );
        assert!(!site.body.contains("frame-of-the-plugin"), "{kind}");
        assert_eq!(site.problems.len(), 1, "{:?}", site.problems);
        let start = format!("Left out: content element 2 ({kind}): ");
        assert!(site.problems[0].starts_with(&start), "{:?}", site.problems);

        let response = Site::new(false, &elements).get("/");
        assert_eq!(response.status, 501, "{kind}");
    }
}

/// Title, head, assets, headers, status, registers and cache tags are as before the element.
#[test]
fn nothing_of_a_half_rendered_element_stays() {
    let site = Site::new(true, &[("half", "x"), ("text", "after")]);
    let response = site.get("/");
    assert_eq!(response.status, 200);
    assert!(!response.body.contains("leaked"), "{}", response.body);
    assert!(!response.headers.has("X-Leak"));
    assert_eq!(response.headers.line("X-Leak"), "");
    assert_eq!(response.headers.line("Set-Cookie"), "");
    assert!(response.body.contains("<i></i>"), "{}", body(&response));
}

/// The element fails in a box, which stays with its other content.
#[test]
fn the_innermost_record_is_left_out() {
    let site = Site::new(
        true,
        &[
            ("box", "tt_content_2,tt_content_3,tt_content_4"),
            ("text", "nested one"),
            ("half", "nested"),
            ("text", "nested two"),
        ],
    );
    let response = site.get("/");
    let expected = "<div class=box><p>nested one</p><p>nested two</p></div>";
    assert!(response.body.contains(expected), "{}", body(&response));
    assert!(response.problems[0].contains("element 3 (half)"));
}

#[test]
fn other_errors_are_those_of_the_original() {
    let site = Site::new(true, &[("oops", "x"), ("half", "x")]);
    let response = site.get("/");
    assert_eq!(response.status, 200);
    assert!(body(&response).contains("Oops, an error occurred!"));
    assert_eq!(response.problems.len(), 2, "{:?}", response.problems);
    let response = Site::new(true, &[("gone", "x")]).get("/");
    assert_eq!(response.status, 500, "{}", response.body);
}

#[test]
fn the_page_is_not_cached() {
    for elements in [&[("half", "x")][..], &[("text", "x")][..]] {
        let site = Site::new(true, elements);
        let instance = site.boot();
        let first = instance.get("http", "localhost", "/");
        assert_eq!(first.status, 200);
        let sql = "INSERT INTO tt_content (uid, pid, sorting, CType, colPos, header) VALUES (9, 1, 9, 'text', 0, 'new')";
        connection(&site.directory).execute_batch(sql).unwrap();
        let second = instance.get("http", "localhost", "/");
        let is_new = second.body.contains("<p>new</p>");
        assert_eq!(is_new, elements[0].0 == "half", "{elements:?}");
        assert_eq!(second.problems, first.problems);
    }
}

/// Nobody is told that a form was sent or that a detail page exists.
#[test]
fn requests_for_the_element_fail() {
    let plugin = Site::new(true, &[("needsphp_list", "x"), ("text", "after")]);
    let response = plugin.get("/?tx_needsphp_list%5Baction%5D=list");
    assert_eq!(response.status, 501, "{}", response.body);
    let response = plugin.post("tx_needsphp_list%5Bname%5D=x");
    assert_eq!(response.status, 501, "{}", response.body);
    assert!(
        response
            .body
            .contains("detail pages and forms of the plugin needsphp_list")
    );
    // The login form beside it
    let response = plugin.post("logintype=login&user=a&pass=b");
    assert_eq!(response.status, 200, "{}", response.body);
    assert!(response.body.contains("<p>after</p>"));

    // Also when it is in a box, which would be left out otherwise
    let site = Site::new(
        true,
        &[("box", "tt_content_2"), ("needsphp_list", "nested")],
    );
    let response = site.get("/?tx_needsphp_list%5Baction%5D=list");
    assert_eq!(response.status, 501, "{}", response.body);
    // Nobody knows whose form it is
    let other = Site::new(true, &[("box", "tt_content_2"), ("half", "nested")]);
    assert_eq!(other.post("name=x").status, 501);
    assert_eq!(other.get("/?name=x").status, 200);
}

/// The note has nothing of the record but uid and type, and nothing of the request.
#[test]
fn a_backend_user_sees_a_note() {
    let site = Site::new(
        true,
        &[("needsphp_list", "secret-header"), ("<b>half", "x")],
    );
    let note = "typo3-rust-left-out";
    let instance = site.boot();
    assert!(!instance.get("http", "localhost", "/").body.contains(note));
    let session = instance.log_in("admin", "localhost").unwrap();
    let response = instance.request(&session.request("/?a=secret-request", None));
    let texts: Vec<&str> = response.body.split(note).skip(1).collect();
    assert_eq!(texts.len(), 2, "{}", body(&response));
    assert!(texts[0].contains("Content element 1 (needsphp_list) is not shown to visitors: Vendor\\NeedsPhp\\ListController has no Rust code."), "{}", texts[0]);
    assert!(texts[1].contains("Content element 2 (&lt;b&gt;half)"));
    assert!(!body(&response).contains("secret"), "{}", body(&response));
    // It does not come into the cache
    assert!(!instance.get("http", "localhost", "/").body.contains(note));
}

/// The page module names plugins without Rust code, also one with an own preview.
#[test]
fn the_page_module_has_a_warning() {
    let site = Site::new(true, &[("text", "x"), ("needsphp_list", "a-header")]);
    let path = site.directory.path();
    let system = path.join("typo3conf/system/additional.yaml");
    let preview = |site: &Site| {
        let instance = site.boot();
        let session = instance.log_in("admin", "localhost").unwrap();
        let url = session.url("web_layout", "&id=1").unwrap();
        instance.request(&session.request(&url, None))
    };
    let warning = "Not shown to visitors: Vendor\\NeedsPhp\\ListController has no Rust code";
    let response = preview(&site);
    assert_eq!(response.status, 200, "{}", response.body);
    assert_eq!(
        response.body.matches(warning).count(),
        1,
        "{}",
        response.body
    );
    assert!(response.body.contains("a-header"));
    let additional = std::fs::read_to_string(&system).unwrap();
    std::fs::write(
        &system,
        additional.replace("Content: true", "Content: false"),
    )
    .unwrap();
    assert!(!preview(&site).body.contains("Not shown to visitors"));
}

/// An editor without a right for the page is a visitor.
#[test]
fn an_editor_without_access_sees_no_note() {
    let site = Site::new(true, &[("half", "x")]);
    let sql = "INSERT INTO be_users (uid, pid, username, password, admin, usergroup, db_mountpoints) VALUES (77, 0, 'reader', 'x', 0, '55', '1'); INSERT INTO be_groups (uid, pid, title) VALUES (55, 0, 'Readers')";
    connection(&site.directory).execute_batch(sql).unwrap();
    let instance = site.boot();
    let session = instance.log_in("reader", "localhost").unwrap();
    let visit = || instance.request(&session.request("/", None)).body;
    assert!(!visit().contains("typo3-rust-left-out"));
    let database = connection(&site.directory);
    let sql = "UPDATE pages SET perms_everybody = 1";
    database.execute_batch(sql).unwrap();
    assert!(visit().contains("typo3-rust-left-out"));
    let sql = "UPDATE be_users SET db_mountpoints = '' WHERE uid = 77";
    database.execute_batch(sql).unwrap();
    assert!(!visit().contains("typo3-rust-left-out"));
}

#[test]
fn a_title_provider_is_skipped() {
    for is_on in [true, false] {
        let site = Site::new(is_on, &[("text", "x")]);
        let sql = "UPDATE sys_template SET config = config || '
config.pageTitleProviders.own.provider = Vendor\\Title
config.pageTitleProviders.own.before = record'";
        connection(&site.directory).execute_batch(sql).unwrap();
        let response = site.get("/");
        if is_on {
            assert_eq!(response.status, 200, "{}", response.body);
            assert!(response.body.contains("<title>Hello from Rust</title>"));
            assert_eq!(
                response.problems,
                ["Left out: the page title provider Vendor\\Title"]
            );
        } else {
            assert_eq!(response.status, 501);
        }
    }
}

#[test]
fn the_setting_is_true_or_false() {
    let site = Site::new(true, &[]);
    let path = site
        .directory
        .path()
        .join("typo3conf/system/additional.yaml");
    std::fs::write(
        path,
        "- set: {path: [SERVER, skipUnsupportedContent], value: 1}\n",
    )
    .unwrap();
    let error = LocalInstance::boot(&site.config).err().unwrap().to_string();
    assert!(error.contains("skipUnsupportedContent"), "{error}");
}

/// `typo3-rust check`: every page with its causes. No session or entry in the log stays.
#[test]
fn all_pages_are_checked() {
    let site = Site::new(
        true,
        &[
            ("half", "x"),
            ("half", "x"),
            (
                "text",
                "<a href=\"/missing\">a</a> <a href=\"/b?x=1\">b</a> <a href=\"https://other.example/\">c</a>",
            ),
        ],
    );
    let database = connection(&site.directory);
    for (uid, pid, slug, more) in [
        (2, 1, "/b", ""),
        (3, 1, "/members", ", fe_group = '1', extendToSubpages = 1"),
        (4, 3, "/members/below", ""),
        (5, 1, "/hidden", ", hidden = 1"),
        (6, 1, "/folder", ", doktype = 254"),
        (7, 6, "/folder/page", ""),
        (8, 1, "/later", ", starttime = 4000000000"),
        (9, 1, "/deleted", ", deleted = 1"),
    ] {
        let sql = format!(
            "INSERT INTO pages (uid, pid, slug, title, doktype) VALUES ({uid}, {pid}, '{slug}', 'P', 1); UPDATE pages SET uid = uid{more} WHERE uid = {uid};"
        );
        database.execute_batch(&sql).unwrap();
    }
    let rows = |table: &str| {
        let sql = format!("SELECT COUNT(*) AS count FROM {table}");
        database.fetch_all(&sql, &[]).unwrap()[0]["count"].as_int()
    };
    let before = (rows("fe_sessions"), rows("sys_log"));
    let report = check(&site.config, &Options::default(), &|_| {}).unwrap();
    let mut found: Vec<(&str, Option<i64>, Verdict)> = report
        .pages
        .iter()
        .map(|page| (page.path.as_str(), page.page, page.verdict))
        .collect();
    found.sort_by_key(|(path, ..)| *path);
    assert_eq!(
        found,
        [
            ("/", Some(1), Verdict::Problem),
            ("/b", Some(2), Verdict::Good),
            ("/b?x=1", None, Verdict::Good),
            ("/folder/page", Some(7), Verdict::Good),
            ("/members", Some(3), Verdict::Login),
            ("/members/below", Some(4), Verdict::Login),
            ("/missing", None, Verdict::Problem),
        ]
    );
    let causes = report.causes();
    let texts: Vec<(&str, usize, usize)> = causes
        .iter()
        .map(|cause| (cause.text.as_str(), cause.pages, cause.elements))
        .collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(
        texts.iter().any(|(text, pages, elements)| {
            text.starts_with("Content is left out, half: the file") && (*pages, *elements) == (1, 2)
        }),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|(text, ..)| text.contains("404")),
        "{texts:?}"
    );
    assert_eq!(report.incomplete(), 1);
    let summaries = report.summaries();
    assert_eq!(summaries.len(), 1);
    assert_eq!(
        summaries[0].to_string(),
        "of 7 pages, 3 are complete, 1 works with something left out, and 1 does not work. 2 were not checked: they need a login."
    );
    assert_eq!((rows("fe_sessions"), rows("sys_log")), before);

    let limited = Options {
        limit: 2,
        ..Options::default()
    };
    let report = check(&site.config, &limited, &|_| {}).unwrap();
    assert_eq!((report.pages.len(), report.skipped > 0), (2, true));
}

/// `--compare`: only GET requests to the one address, not faster than four in a second, and no
/// redirect is followed.
#[test]
fn the_original_is_only_read() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    elsewhere.set_nonblocking(true).unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let other = elsewhere.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let mut heads = Vec::new();
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0; 4096];
            let length = stream.read(&mut buffer).unwrap();
            let head = String::from_utf8_lossy(&buffer[..length]).into_owned();
            let (status, body) = match head.starts_with("GET /b ") {
                true => (format!("302 Found\r\nLocation: http://{other}/secret"), ""),
                false => (
                    "200 OK".to_string(),
                    "<title>Old</title><body><h1>Gone</h1><p>one</p></body>",
                ),
            };
            let length = body.len();
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            )
            .unwrap();
            heads.push(head);
        }
        heads
    });
    let site = Site::new(true, &[("text", "one")]);
    let sql = "INSERT INTO pages (uid, pid, slug, title, doktype) VALUES (2, 1, '/b', 'P', 1)";
    connection(&site.directory).execute_batch(sql).unwrap();
    let options = Options {
        compare: Some(address),
        // The sitemap comes after them
        limit: 2,
        ..Options::default()
    };
    let start = std::time::Instant::now();
    let report = check(&site.config, &options, &|_| {}).unwrap();
    assert!(start.elapsed() >= std::time::Duration::from_millis(500));
    assert_eq!(
        report.pages[0].differences,
        [
            "title \"Hello from Rust\" instead of \"Old\"",
            "missing headings: \"h1 Gone\"",
            "text: 1 of 2 lines missing, 0 additional, first \"Gone\"",
        ]
    );
    assert_eq!(report.pages[1].differences, ["status 200 instead of 302"]);
    for head in server.join().unwrap() {
        assert!(head.starts_with("GET /"), "{head}");
        assert!(!head.to_lowercase().contains("cookie:"), "{head}");
    }
    assert!(elsewhere.accept().is_err(), "the redirect was followed");
}

/// Pages behind a login are only checked as the website user the caller names.
#[test]
fn pages_behind_a_login() {
    let site = Site::new(true, &[("text", "x")]);
    let database = connection(&site.directory);
    let hash = PasswordHash::new(Algorithm::Bcrypt, &Default::default()).unwrap();
    let hash = hash.hashed_password(b"password").unwrap().unwrap();
    database
        .execute_batch(&format!(
            "INSERT INTO fe_groups (uid, pid, title) VALUES (5, 1, 'Members');
            INSERT INTO fe_users (uid, pid, username, password, usergroup) VALUES (3, 1, 'secret-name', '{hash}', '5'), (4, 1, 'disabled', '{hash}', '5');
            UPDATE fe_users SET disable = 1 WHERE uid = 4;
            INSERT INTO pages (uid, pid, title, slug, doktype, fe_group, perms_everybody) VALUES (801, 1, 'Members', '/members', 1, '5', 1), (802, 1, 'Others', '/others', 1, '6', 1);
            INSERT INTO tt_content (uid, pid, sorting, CType, colPos, header) VALUES (81, 801, 1, 'half', 0, 'x'), (82, 801, 2, 'text', 0, '<a href=\"/members-only\">a</a><a href=\"/?logintype=logout\">b</a>');"
        ))
        .unwrap();
    let login = |user: &str, password: &str| Options {
        login: Some(Login {
            user: user.into(),
            password: password.into(),
        }),
        ..Options::default()
    };
    let report = check(&site.config, &Options::default(), &|_| {}).unwrap();
    assert_eq!(report.count(Verdict::Login), 2, "{report:?}");
    assert!(report.pages.iter().all(|page| !page.as_user));

    let report = check(&site.config, &login("secret-name", "password"), &|_| {}).unwrap();
    let page = |path: &str| report.pages.iter().find(|page| page.path == path);
    let members = page("/members").unwrap();
    assert_eq!((members.status, members.as_user), (200, true), "{report:?}");
    assert_eq!(members.left_out, [81]);
    assert_eq!(page("/others").unwrap().verdict, Verdict::Login);
    assert_eq!(page("/members-only").unwrap().status, 404);
    assert!(page("/?logintype=logout").is_none());
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("secret-name") && !json.contains("\"password\""));
    let sessions = database
        .fetch_all("SELECT * FROM fe_sessions WHERE ses_userid = 3", &[])
        .unwrap();
    assert!(sessions.is_empty(), "the check logs out");

    for (user, password) in [
        ("secret-name", "wrong"),
        ("disabled", "password"),
        ("no", "password"),
    ] {
        let error = check(&site.config, &login(user, password), &|_| {}).unwrap_err();
        let error = error.to_string();
        assert!(error.contains("could not log in"), "{error}");
        assert!(!error.contains("secret-name"), "{error}");
    }
}

/// A site that sends visitors to its login form has pages that were not checked, not redirects.
#[test]
fn a_redirect_to_the_login_is_a_login() {
    let site = Site::new(true, &[("text", "x")]);
    let sql = "INSERT INTO pages (uid, pid, title, slug, doktype, fe_group) VALUES (801, 1, 'Members', '/members', 1, '5'), (802, 1, 'Login', '/login', 1, '')";
    connection(&site.directory).execute_batch(sql).unwrap();
    let sites = site.directory.path().join("typo3conf/sites");
    let directory = std::fs::read_dir(sites).unwrap().next().unwrap().unwrap();
    let file = directory.path().join("config.yaml");
    let config = std::fs::read_to_string(&file).unwrap();
    assert!(!config.contains("errorHandling: ["), "{config}");
    let handler = "errorHandling:\n  - {errorCode: 403, errorHandler: LoginRedirect, loginRedirectTarget: 't3://page?uid=802', loginRedirectParameter: return_url}\n";
    std::fs::write(&file, format!("{config}\n{handler}")).unwrap();
    let report = check(&site.config, &Options::default(), &|_| {}).unwrap();
    let members = report.pages.iter().find(|page| page.path == "/members");
    let members = members.unwrap();
    assert!((300..400).contains(&members.status), "{members:?}");
    assert_eq!(members.verdict, Verdict::Login);
}

/// Only a comparison shows that a page fails in the original, too, and only with the same error.
#[test]
fn errors_of_the_original_are_named() {
    use std::io::{Read, Write};
    let site = Site::new(true, &[("gone", "x")]);
    for (original, expected) in [(None, 0), (Some(500), 1), (Some(503), 0), (Some(200), 0)] {
        let server = original.map(|status| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            let answer = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0; 4096]).unwrap();
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
            });
            (address, answer)
        });
        let options = Options {
            compare: server.as_ref().map(|(address, _)| address.clone()),
            limit: 1,
            ..Options::default()
        };
        let report = check(&site.config, &options, &|_| {}).unwrap();
        if let Some((_, answer)) = server {
            answer.join().unwrap();
        }
        let summary = &report.summaries()[0];
        assert_eq!(summary.broken, 1, "{report:?}");
        assert_eq!(summary.broken_in_original, expected, "{original:?}");
        assert_eq!(report.causes()[0].in_original, expected);
        let has_sentence = summary.to_string().contains("in the original");
        assert_eq!(has_sentence, expected > 0, "{summary}");
    }
}

/// A page with a condition or a function that only PHP has works, but lacks something.
#[test]
fn conditions_and_functions_in_php_leave_something_out() {
    for change in [
        "\n[isShop()]\npage.30 = TEXT\n[global]",
        "\npage.30 = USER\npage.30.userFunc = Vendor\\Unknown->render",
    ] {
        let site = Site::new(true, &[("text", "x")]);
        let sql = format!("UPDATE sys_template SET config = config || '{change}'");
        connection(&site.directory).execute_batch(&sql).unwrap();
        let limit = Options {
            limit: 1,
            ..Options::default()
        };
        let report = check(&site.config, &limit, &|_| {}).unwrap();
        let summary = &report.summaries()[0];
        assert_eq!((summary.incomplete, summary.broken), (1, 0), "{report:?}");
    }
}
