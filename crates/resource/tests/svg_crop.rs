//! Replays the crops recorded by
//! `Build/Scripts/rustFunctionalOracle.sh crates/resource/oracle/SvgCropOracleTest.php`.

use serde_json::Value as Json;
use typo3_resource::Error;
use typo3_resource::imaging::svg::SvgDocument;
use typo3_resource::imaging::{Area, ImageDimension};

/// Documents whose namespaces the DOM renames, and references to their own entities.
const UNSUPPORTED: [&str; 5] = [
    "namespaces",
    "prefixed root",
    "svg as second namespace",
    "other namespace",
    "entity",
];

#[test]
fn crops_svg_documents_like_the_dom() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");
    let recorded: Vec<Json> =
        serde_json::from_str(include_str!("fixtures/imaging/svg-crop.json")).expect("fixture");
    assert_eq!(recorded.len(), 64);
    for case in &recorded {
        let name = case["name"].as_str().unwrap();
        let svg = match case["svg"].as_str() {
            Some(svg) => svg.to_string(),
            None => std::fs::read_to_string(format!("{root}{name}")).unwrap(),
        };
        let area = |index: usize| case["area"][index].as_f64().unwrap();
        let dimension = |index: usize| case["dimension"][index].as_i64().unwrap();
        let result = SvgDocument::from_string(&svg).and_then(|document| {
            document.crop_scale(
                &Area::new(area(0), area(1), area(2), area(3)),
                ImageDimension::new(dimension(0), dimension(1)),
            )
        });
        match result {
            Ok(xml) => assert_eq!(Some(xml.as_str()), case["xml"].as_str(), "{name}"),
            Err(Error::Unsupported(_)) => assert!(UNSUPPORTED.contains(&name), "{name}"),
            Err(Error::Exception { code, .. }) => {
                assert_eq!(Some(code), case["exception"].as_i64(), "{name}");
            }
            Err(error) => panic!("{name}: {error}"),
        }
    }
}
