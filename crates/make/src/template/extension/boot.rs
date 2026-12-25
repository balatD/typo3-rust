//! Boots a copy of the instance with the extension; run with `typo3-rust test`.

use typo3_server::testing::TestInstance;

#[test]
fn the_site_works_with_the_extension() {
    let instance = TestInstance::boot(__ident__::register, |_| Ok(())).unwrap();
    let extensions = instance.directory().join("typo3conf/system/extensions.yaml");
    let extensions = std::fs::read_to_string(extensions).unwrap();
    assert!(extensions.contains("- __key__\n"), "{extensions}");
    let page = instance.get("/");
    assert_eq!(page.status, 200, "{}", page.body);
}
