//! Requests the pages of the plugin on a copy of the instance; run with `typo3-rust test`.

use typo3_server::testing::TestInstance;

#[test]
fn lists_and_shows_records() {
    let instance = TestInstance::boot(__ident__::register, |database| {
        database.execute_batch(
            "DELETE FROM pages; DELETE FROM tt_content;
            INSERT INTO pages (uid, pid, title, slug, doktype, is_siteroot) VALUES (1, 0, 'Home', '/', 1, 1);
            INSERT INTO tt_content (uid, pid, CType, pages) VALUES (1, 1, '__signature__', '1');
            DELETE FROM tx___name___domain_model___record__;
            INSERT INTO tx___name___domain_model___record__ (uid, pid, title, description, hidden)
            VALUES (1, 1, 'First & only', 'What it is about', 0), (2, 1, 'Not visible', '', 1);",
        )
    })
    .unwrap();

    let list = instance.get("/");
    assert_eq!(list.status, 200, "{}", list.body);
    assert!(list.body.contains("First &amp; only"), "{}", list.body);
    assert!(!list.body.contains("Not visible"), "{}", list.body);

    let link = list.body.split("href=\"").find_map(|part| {
        let link = part.split('"').next()?;
        link.contains("%5Baction%5D=show")
            .then(|| link.replace("&amp;", "&"))
    });
    let show = instance.get(&link.expect("a link to the record"));
    assert_eq!(show.status, 200, "{}", show.body);
    assert!(show.body.contains("What it is about"), "{}", show.body);
}
