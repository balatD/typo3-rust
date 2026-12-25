//! Requests the backend module on a copy of the instance; run with `typo3-rust test`.

use typo3_server::testing::TestInstance;

#[test]
fn shows_the_pages_a_user_may_see() {
    let instance = TestInstance::boot(__ident__::register, |database| {
        database.execute_batch(
            "DELETE FROM pages; DELETE FROM be_users;
            INSERT INTO be_users (uid, username, password, admin, options) VALUES (1, 'admin', '-', 1, 3), (2, 'editor', '-', 0, 3);
            INSERT INTO pages (uid, pid, title, slug, doktype, is_siteroot, tstamp) VALUES (1, 0, 'Home & more', '/', 1, 1, 1700000000);",
        )
    })
    .unwrap();

    let page = instance
        .get_backend("admin", "__signature__", "")
        .unwrap();
    assert_eq!(page.status, 200, "{}", page.body);
    assert!(page.body.contains("Home &amp; more"), "{}", page.body);

    // A user without access to the module and the page
    let page = instance
        .get_backend("editor", "__signature__", "")
        .unwrap();
    assert!(!page.body.contains("Home &amp; more"), "{}", page.body);
}
