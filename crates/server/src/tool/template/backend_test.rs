//! Requests the module as two users, and a page that is closed; run with `typo3-rust test`.

use typo3_server::testing::TestInstance;

fn boot() -> TestInstance {
    TestInstance::boot(__ident__::register, |database| {
        database.execute_batch(
            "DELETE FROM pages; DELETE FROM tt_content;
            INSERT INTO pages (uid, pid, title, slug, doktype, is_siteroot) VALUES (1, 0, 'Home', '/', 1, 1);
            INSERT INTO pages (uid, pid, title, slug, doktype, module)
            VALUES (2, 1, 'Open', '/open', 1, ''), (3, 1, 'Closed', '/closed', 1, '__name___closed'),
                (4, 3, 'Below', '/closed/below', 1, '');
            DELETE FROM tx___name___domain_model_item;
            INSERT INTO tx___name___domain_model_item (uid, pid, title, hidden) VALUES (1, 1, 'Hidden & listed', 1);
            INSERT INTO be_groups (uid, title, groupMods) VALUES (90, 'Only the module', '__name___overview');
            INSERT INTO be_users (uid, username, password, usergroup)
            SELECT 90, 'editor', password, '90' FROM be_users WHERE username = 'admin';",
        )
    })
    .unwrap()
}

#[test]
fn the_module_lists_items_for_those_who_may_read_them() {
    let instance = boot();
    let path = "/typo3/module/__name__/overview";
    let visitor = instance.get(path);
    assert!(!visitor.body.contains("Hidden"), "{}", visitor.body);
    assert_ne!(visitor.status, 200);

    let admin = instance.login("admin", "password").unwrap();
    let page = admin.get(path);
    assert_eq!(page.status, 200, "{}", page.body);
    assert!(page.body.contains("Hidden &amp; listed"), "{}", page.body);

    let editor = instance.login("editor", "password").unwrap();
    assert_eq!(editor.get(path).status, 403);
}

#[test]
fn nobody_reads_a_closed_page() {
    let instance = boot();
    assert_eq!(instance.get("/open").status, 200);
    assert_eq!(instance.get("/closed").status, 403);
    assert_eq!(instance.get("/closed/below").status, 403);
}
