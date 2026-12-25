//! Requests a page that is closed; run with `typo3-rust test`.

use typo3_server::testing::TestInstance;

#[test]
fn nobody_reads_a_closed_page() {
    let instance = TestInstance::boot(__ident__::register, |database| {
        database.execute_batch(
            "DELETE FROM pages; DELETE FROM tt_content;
            INSERT INTO pages (uid, pid, title, slug, doktype, is_siteroot) VALUES (1, 0, 'Home', '/', 1, 1);
            INSERT INTO pages (uid, pid, title, slug, doktype, module)
            VALUES (2, 1, 'Open', '/open', 1, ''), (3, 1, 'Closed', '/closed', 1, '__name___closed'),
                (4, 3, 'Below', '/closed/below', 1, '');",
        )
    })
    .unwrap();
    assert_eq!(instance.get("/open").status, 200);
    assert_eq!(instance.get("/closed").status, 403);
    assert_eq!(instance.get("/closed/below").status, 403);
}
