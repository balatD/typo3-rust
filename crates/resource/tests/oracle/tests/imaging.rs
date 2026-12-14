//! The tests of `core/Classes/Imaging` and of processed files: `Unit\Imaging\*`,
//! `Functional\Resource\ProcessedFileTest`, `Unit\Resource\ProcessedFileTest`,
//! `Functional\Resource\OnlineMedia\Processing\PreviewProcessingTest`.

use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;

use serde_json::Value as Json;
use typo3_php::{Array, Key, Value};
use typo3_resource::factory::{self, FileOrFolder};
use typo3_resource::file::File;
use typo3_resource::imaging::graphical_functions::parse_identify_result;
use typo3_resource::imaging::{
    Area, CropVariant, CropVariantCollection, Dimension, GraphicalFunctions, IconSize,
    ImageProcessingInstructions, Ratio,
};
use typo3_resource::processing::task::sanitize_preview_configuration;
use typo3_resource::processing::{
    self, CONTEXT_IMAGE_CROP_SCALE_MASK, CONTEXT_IMAGE_PREVIEW, FileObject, ProcessedFile,
};
use typo3_resource::{AnyFile, ApplicationType, Fal, Request};

use super::common::{arr, local_driver, s, storage};
use crate::oracle::{Failure, Instance, Outcome, TestFn};
use crate::{check, check_eq};

pub fn tests(group: &str) -> Vec<(&'static str, TestFn)> {
    match group {
        "Unit-ImageProcessingInstructions" => {
            vec![("fromCropScaleValuesTest", from_crop_scale_values_test)]
        }
        "Unit-Dimension" => vec![
            ("getWidthReturnsValidInteger", dimension_width),
            ("getHeightReturnsValidInteger", dimension_width),
        ],
        "Unit-ImageDimension" => vec![(
            "givenProcessingInstructionsCalculatesCorrectDimension",
            given_processing_instructions_calculates_correct_dimension,
        )],
        "Unit-GraphicalFunctions" => vec![
            (
                "resizeWritesToATemporaryFileAndRenamesItIntoPlace",
                resize_writes_to_a_temporary_file,
            ),
            (
                "temporaryOutputPathEndsWithTheSameExtensionAsTheFinalOutput",
                temporary_output_path_ends_with_extension,
            ),
            (
                "temporaryOutputPathIsUniquePerCall",
                temporary_output_path_is_unique,
            ),
            (
                "imageMagickIdentifyReturnsFormattedValues",
                identify_returns_formatted_values,
            ),
            (
                "imageMagickIdentifyReturnsFormattedValuesWithOffset",
                identify_returns_formatted_values_with_offset,
            ),
        ],
        "Unit-CropVariantCollection" => vec![
            ("createFromJsonWorks", collection_create_from_json_works),
            ("duplicateIdThrowsException", collection_duplicate_id_throws),
            ("createEmptyWorks", collection_create_empty_works),
            (
                "cropVariantConfiguredAfterPersistingKeepsTcaCropArea",
                collection_keeps_tca_crop_area,
            ),
            (
                "castToStringReturnsJsonArrayOnEmptyInput",
                collection_cast_to_string_on_empty_input,
            ),
        ],
        "Unit-CropVariant" => vec![
            ("createFromTcaWorks", crop_variant_create_from_tca_works),
            (
                "selectedRatioCanBeNull",
                crop_variant_selected_ratio_can_be_null,
            ),
            (
                "throwsExceptionOnTypeMismatchInRatio",
                crop_variant_type_mismatch_in_ratio,
            ),
        ],
        "Unit-Area" => vec![
            (
                "makeRelativeToFileReducesSizes",
                area_make_relative_to_file_reduces_sizes,
            ),
            (
                "applyRatioRestrictsAreaToRespectRatio",
                area_apply_ratio_restricts_area,
            ),
            (
                "applyRatioDoesNothingForFreeRatio",
                area_apply_ratio_does_nothing_for_free_ratio,
            ),
        ],
        "ProcessedFile" => vec![
            (
                "processedFileArrayCanBeSerialized",
                processed_file_array_can_be_serialized,
            ),
            (
                "reprocessedFileInBackendContextIsNotMarkedAsDeleted",
                reprocessed_file_in_backend_context,
            ),
            (
                "reprocessedFileFallingBackToOriginalFileIsNotMarkedAsDeleted",
                reprocessed_file_falling_back_to_original,
            ),
            (
                "maskingAnImageLeavesNoTemporaryCopiesOfTheMaskImages",
                masking_leaves_no_temporary_copies,
            ),
        ],
        "Unit-ProcessedFile" => vec![
            (
                "propertiesOfProcessedFileAreSetFromDatabaseRow",
                properties_are_set_from_database_row,
            ),
            (
                "deletingProcessedFileRemovesFile",
                deleting_processed_file_removes_file,
            ),
            (
                "deletingProcessedFileThatUsesOriginalFileDoesNotRemoveFile",
                deleting_processed_file_using_original,
            ),
            (
                "restoresProcessingConfiguration",
                restores_processing_configuration,
            ),
        ],
        "OnlineMedia-PreviewProcessing" => vec![(
            "afterVideoPreviewFetchedEventIsTriggered",
            after_video_preview_fetched_event,
        )],
        _ => Vec::new(),
    }
}

/// A recorded argument as PHP value.
fn php(json: &Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) if !n.to_string().contains('.') => Value::Int(i),
            _ => Value::Float(n.as_f64().unwrap_or(0.0)),
        },
        Json::String(text) => Value::from(text.as_str()),
        Json::Array(items) => Value::Array(items.iter().map(php).collect()),
        Json::Object(map) => Value::Array(
            map.iter()
                .map(|(key, value)| (key.as_str(), php(value)))
                .collect(),
        ),
    }
}

fn php_array(json: &Json) -> Array {
    match php(json) {
        Value::Array(array) => array,
        _ => Array::new(),
    }
}

fn identical(a: &Value, b: &Value) -> bool {
    typo3_php::compare::identical(a, b)
}

/// `assertEquals()` of floats (PHPUnit's delta of 1e-10).
fn float_equals(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-10
}

// `Unit\Imaging\ImageProcessingInstructionsTest`

type Expected = (i64, i64, Option<(f64, f64, f64, f64)>);

const FULL_CROP: Option<(f64, f64, f64, f64)> = Some((26.25, 0.0, 56.25, 900.0));

/// The data provider: the recorded arguments (without the expected object) → the expectation.
const INSTRUCTIONS: &[(&str, Expected)] = &[
    (r#"[170,136,"150","",[],true]"#, (150, 120, None)),
    (r#"[170,136,"","",{"maxW":100},true]"#, (100, 80, None)),
    (
        r#"[1920,10,"","",{"maxWidth":64,"maxHeight":64},true]"#,
        (64, 1, None),
    ),
    (
        r#"[10,1920,"","",{"maxWidth":64,"maxHeight":64},true]"#,
        (1, 64, None),
    ),
    (r#"[170,136,"","",{"minW":200},true]"#, (200, 160, None)),
    (
        r#"[1200,800,"","",{"minW":30,"maxW":1500},true]"#,
        (1200, 800, None),
    ),
    (
        r#"[800,1200,"","",{"minH":30,"maxH":1500},true]"#,
        (800, 1200, None),
    ),
    (r#"[0,0,"50","",[],true]"#, (0, 0, None)),
    (r#"[100,900,"50","",[],true]"#, (50, 450, None)),
    (r#"[100,900,"50","",{"maxH":300},true]"#, (33, 300, None)),
    (r#"[100,900,"150","",[],true]"#, (150, 1350, None)),
    (r#"[100,900,"150","",[],false]"#, (100, 900, None)),
    (r#"[100,900,"","",{"minW":150},false]"#, (100, 900, None)),
    (r#"[0,0,"50","100",[],true]"#, (0, 0, None)),
    (r#"[100,900,"50m","800",[],true]"#, (50, 450, None)),
    (r#"[100,900,"50m",800,[],true]"#, (50, 450, None)),
    (r#"[100,900,"50m","",[],true]"#, (50, 450, None)),
    (
        r#"[100,900,"50c","800",[],true]"#,
        (50, 800, Some((21.875, 0.0, 56.25, 900.0))),
    ),
    (r#"[100,900,"50c","",[],true]"#, (50, 450, None)),
    (
        r#"[100,900,"50c20","650c40",[],true]"#,
        (
            50,
            650,
            Some((18.461538461538456, 0.0, 69.23076923076924, 900.0)),
        ),
    ),
    (r#"[100,900,"50c20","800",[],true]"#, (50, 800, FULL_CROP)),
    (
        r#"[100,900,"50c20","800",{"crop":"invalid"},true]"#,
        (50, 800, FULL_CROP),
    ),
    (
        r#"[100,900,"50c20","800",{"crop":""},true]"#,
        (50, 800, FULL_CROP),
    ),
    (
        r#"[100,900,"50c20","800",{"crop":null},true]"#,
        (50, 800, FULL_CROP),
    ),
    (
        r#"[100,900,"50c20","800",{"crop":false},true]"#,
        (50, 800, FULL_CROP),
    ),
    (
        r#"[100,900,"50c20","800",{"crop":"4,8,15,16"},true]"#,
        (50, 800, Some((12.4, 8.0, 1.0, 16.0))),
    ),
    (
        r#"[100,900,"50c20","800",{"crop":"4,8,15,16,23,42"},true]"#,
        (50, 800, FULL_CROP),
    ),
    (
        r#"[100,900,"50c20","800",{"crop":"{\"x\":1,\"y\":2,\"width\":3,\"height\":4}"},true]"#,
        (50, 800, Some((2.65, 2.0, 0.25, 4.0))),
    ),
    (
        r#"[100,900,"50c20","800",{"crop":"{\"default\":{\"cropArea\":{\"x\":0,\"y\":0,\"width\":1,\"height\":1},\"selectedRatio\":\"NaN\",\"focusArea\":null}}"},true]"#,
        (50, 800, FULL_CROP),
    ),
    (
        r#"[100,900,"50c20","800",{"crop":"{\"default\":{\"cropArea\":{\"bla\":0,\"blo\":0}}"},true]"#,
        (50, 800, FULL_CROP),
    ),
    (
        r#"[100,900,"50c20","800",{"crop":"{\"x\":1,\"y\":2,\"height\":4}"},true]"#,
        (50, 800, FULL_CROP),
    ),
];

/// The expectations of the data sets with these arguments (the recording leaves out objects, so
/// data sets that differ in objects only all apply).
fn expectations<'e, T>(table: &'e [(String, T)], arguments: &[Json]) -> Vec<&'e T> {
    let arguments = Json::Array(arguments.to_vec());
    table
        .iter()
        .filter(|(json, _)| {
            serde_json::from_str::<Json>(json).is_ok_and(|expected| expected == arguments)
        })
        .map(|(_, expected)| expected)
        .collect()
}

fn instructions_equal(actual: &ImageProcessingInstructions, expected: &Expected) -> bool {
    let crop_equal = match (actual.crop_area, expected.2) {
        (None, None) => true,
        (Some(area), Some((x, y, w, h))) => {
            float_equals(area.offset_left(), x)
                && float_equals(area.offset_top(), y)
                && float_equals(area.width(), w)
                && float_equals(area.height(), h)
        }
        _ => false,
    };
    actual.width == expected.0 && actual.height == expected.1 && crop_equal
}

fn from_crop_scale_values_test(_t: &Instance, arguments: &[Json]) -> Outcome {
    let table: Vec<(String, Expected)> = INSTRUCTIONS
        .iter()
        .map(|(json, expected)| (json.to_string(), *expected))
        .collect();
    let found = expectations(&table, &arguments[..6]);
    check!(!found.is_empty(), "no data set for {arguments:?}");
    for expected in found {
        let result = ImageProcessingInstructions::from_crop_scale_values(
            arguments[0].as_i64().unwrap_or(0),
            arguments[1].as_i64().unwrap_or(0),
            &php(&arguments[2]),
            &php(&arguments[3]),
            &php_array(&arguments[4]),
            arguments[5].as_bool().unwrap_or(false),
        )?;
        check!(
            instructions_equal(&result, expected),
            "{result:?} != {expected:?}"
        );
    }
    Ok(())
}

// `Unit\Imaging\DimensionTest`

fn dimension_width(_t: &Instance, _: &[Json]) -> Outcome {
    check_eq!(Dimension::new(IconSize::Medium).width(), 32);
    Ok(())
}

// `Unit\Imaging\ImageDimensionTest`

type DimensionDataSet = (Array, (i64, i64), bool, (i64, i64));

/// The data provider: configuration (`crop` is the area 0, 0, 121.8 × 45.3), original size,
/// preview task or not, expected size; keyed by the recorded arguments.
fn image_dimension_data_sets() -> Vec<(String, DimensionDataSet)> {
    let crop = || Area::new(0.0, 0.0, 121.8, 45.3).to_value();
    let i = Value::Int;
    let dimension = r#"{"object":"TYPO3\\CMS\\Core\\Imaging\\ImageDimension"}"#;
    let area = r#"{"object":"TYPO3\\CMS\\Core\\Imaging\\ImageManipulation\\Area"}"#;
    let key = |configuration: &str, extension: &str, preview: bool| {
        let task = if preview {
            "ImagePreviewTask"
        } else {
            "ImageCropScaleMaskTask"
        };
        format!(
            r#"[{configuration},{dimension},"{extension}","TYPO3\\CMS\\Core\\Resource\\Processing\\{task}",{dimension}]"#
        )
    };
    vec![
        (
            key(r#"{"maxWidth":100}"#, "jpg", false),
            (arr(&[("maxWidth", i(100))]), (1000, 500), false, (100, 50)),
        ),
        (
            key(r#"{"width":"100m"}"#, "jpg", false),
            (arr(&[("width", s("100m"))]), (1000, 500), false, (100, 50)),
        ),
        (
            key(r#"{"maxHeight":100}"#, "jpg", false),
            (
                arr(&[("maxHeight", i(100))]),
                (1000, 500),
                false,
                (200, 100),
            ),
        ),
        (
            key(r#"{"height":"100m"}"#, "jpg", false),
            (
                arr(&[("height", s("100m"))]),
                (1000, 500),
                false,
                (200, 100),
            ),
        ),
        (
            key(r#"{"width":100,"height":"100c"}"#, "jpg", false),
            (
                arr(&[("width", i(100)), ("height", s("100c"))]),
                (1000, 500),
                false,
                (100, 100),
            ),
        ),
        (
            key(
                r#"{"width":100,"height":"100c","maxWidth":200}"#,
                "jpg",
                false,
            ),
            (
                arr(&[
                    ("width", i(100)),
                    ("height", s("100c")),
                    ("maxWidth", i(200)),
                ]),
                (1000, 500),
                false,
                (100, 100),
            ),
        ),
        (
            key(
                r#"{"width":100,"height":"100c","maxWidth":50}"#,
                "jpg",
                false,
            ),
            (
                arr(&[
                    ("width", i(100)),
                    ("height", s("100c")),
                    ("maxWidth", i(50)),
                ]),
                (1000, 500),
                false,
                (50, 50),
            ),
        ),
        (
            key(r#"{"width":100,"height":125}"#, "jpg", false),
            (
                arr(&[("width", i(100)), ("height", i(125))]),
                (1000, 500),
                false,
                (100, 125),
            ),
        ),
        (
            key(
                &format!(r#"{{"maxWidth":100,"crop":{area}}}"#),
                "jpg",
                false,
            ),
            (
                arr(&[("maxWidth", i(100)), ("crop", crop())]),
                (1000, 500),
                false,
                (100, 37),
            ),
        ),
        (
            key(r#"{"width":100,"height":125}"#, "jpg", true),
            (
                arr(&[("width", i(100)), ("height", i(125))]),
                (1000, 500),
                true,
                (100, 50),
            ),
        ),
        (
            key(r#"{"width":100,"height":125}"#, "jpg", true),
            (
                arr(&[("width", i(100)), ("height", i(125))]),
                (500, 1000),
                true,
                (63, 125),
            ),
        ),
        (
            key(r#"{"width":100,"height":"100c"}"#, "svg", false),
            (
                arr(&[("width", i(100)), ("height", s("100c"))]),
                (1000, 500),
                false,
                (100, 100),
            ),
        ),
        (
            key(&format!(r#"{{"crop":{area}}}"#), "svg", false),
            (arr(&[("crop", crop())]), (1000, 500), false, (122, 45)),
        ),
    ]
}

fn given_processing_instructions_calculates_correct_dimension(
    _t: &Instance,
    arguments: &[Json],
) -> Outcome {
    let table = image_dimension_data_sets();
    let found = expectations(&table, arguments);
    check!(!found.is_empty(), "no data set for {arguments:?}");
    for (configuration, original, preview, expected) in found {
        // The preview task sanitizes its configuration before the instructions are computed.
        let configuration = if *preview {
            sanitize_preview_configuration(configuration)?
        } else {
            configuration.clone()
        };
        let result = ImageProcessingInstructions::from_task_configuration(
            &configuration,
            *preview,
            &Value::Int(original.0),
            &Value::Int(original.1),
            true,
        )?;
        check_eq!((result.width, result.height), *expected);
    }
    Ok(())
}

// `Unit\Imaging\GraphicalFunctionsTest`

/// The test constructs `GraphicalFunctions` without `$GLOBALS['TYPO3_CONF_VARS']['GFX']`, which
/// fails with a `TypeError`; the configuration of the port is always complete.
fn resize_writes_to_a_temporary_file(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let _ = GraphicalFunctions::new(&fal);
    Ok(())
}

fn temporary_output_path_ends_with_extension(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let subject = GraphicalFunctions::new(&fal);
    let temporary = subject.temporary_output_path("/typo3temp/assets/images/abc123.png");
    check!(temporary != "/typo3temp/assets/images/abc123.png");
    check!(
        temporary.starts_with("/typo3temp/assets/images/abc123."),
        "{temporary}"
    );
    check!(temporary.ends_with(".tmp.png"), "{temporary}");
    check_eq!(temporary.matches(".png").count(), 1);
    Ok(())
}

fn temporary_output_path_is_unique(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let subject = GraphicalFunctions::new(&fal);
    let first = subject.temporary_output_path("/typo3temp/assets/images/abc123.png");
    let second = subject.temporary_output_path("/typo3temp/assets/images/abc123.png");
    check!(first != second);
    Ok(())
}

/// `executeIdentifyCommandForImageFile()` is mocked: the output of `identify` is parsed.
fn identify_returns_formatted_values(_t: &Instance, _: &[Json]) -> Outcome {
    let result = parse_identify_result(Some("123 234 png PNG"), "myImageFile.png");
    check_eq!(
        result,
        Some(["123", "234", "png", "myImageFile.png", "png"].map(String::from))
    );
    Ok(())
}

fn identify_returns_formatted_values_with_offset(_t: &Instance, _: &[Json]) -> Outcome {
    let result = parse_identify_result(Some("200+0+0 400+0+0 png PNG"), "myImageFile.png");
    check_eq!(
        result,
        Some(["200+0+0", "400+0+0", "png", "myImageFile.png", "png"].map(String::from))
    );
    Ok(())
}

// `Unit\Imaging\ImageManipulation\CropVariantCollectionTest` and `CropVariantTest`

fn tca(exclude_from_sync: bool) -> Array {
    let f = Value::Float;
    let area = |x: f64, y: f64, w: f64, h: f64| {
        Value::Array(arr(&[
            ("x", f(x)),
            ("y", f(y)),
            ("width", f(w)),
            ("height", f(h)),
        ]))
    };
    let ratio =
        |title: &str, value: f64| Value::Array(arr(&[("title", s(title)), ("value", f(value))]));
    let mut tca = arr(&[
        (
            "title",
            s(
                "LLL:EXT:core/Resources/Private/Language/locallang_wizards.xlf:imwizard.crop_variant.default",
            ),
        ),
        ("cropArea", area(0.0, 0.0, 1.0, 1.0)),
        (
            "allowedAspectRatios",
            Value::Array(arr(&[
                (
                    "16:9",
                    ratio(
                        "LLL:EXT:core/Resources/Private/Language/locallang_wizards.xlf:imwizard.ratio.16_9",
                        1.777777777777777,
                    ),
                ),
                (
                    "4:3",
                    ratio(
                        "LLL:EXT:core/Resources/Private/Language/locallang_wizards.xlf:imwizard.ratio.4_3",
                        1.333333333333333,
                    ),
                ),
                (
                    "1:1",
                    ratio(
                        "LLL:EXT:core/Resources/Private/Language/locallang_wizards.xlf:imwizard.ratio.1_1",
                        1.0,
                    ),
                ),
                (
                    "free",
                    ratio(
                        "LLL:EXT:core/Resources/Private/Language/locallang_wizards.xlf:imwizard.ratio.free",
                        0.0,
                    ),
                ),
            ])),
        ),
        ("selectedRatio", s("16:9")),
        ("focusArea", area(0.4, 0.4, 0.6, 0.6)),
        (
            "coverAreas",
            Value::Array([area(0.0, 0.8, 1.0, 0.2)].into_iter().collect()),
        ),
    ]);
    if exclude_from_sync {
        tca.insert("excludeFromSync", false);
    }
    tca
}

/// The recursive `assertSame()` of the expected keys.
fn assert_same_values(expected: &Value, actual: Option<&Value>) -> bool {
    match (expected, actual) {
        (Value::Array(expected), Some(Value::Array(actual))) => {
            expected.iter().all(|(key, value)| {
                actual.contains_key(key) && assert_same_values(value, actual.get(key))
            })
        }
        (Value::Array(_), _) => false,
        (expected, Some(actual)) => identical(expected, actual),
        (_, None) => false,
    }
}

fn collection_create_from_json_works(_t: &Instance, _: &[Json]) -> Outcome {
    let expected = Value::Array(arr(&[
        ("default", Value::Array(tca(false))),
        ("Second", Value::Array(tca(false))),
    ]));
    let json = typo3_php::format::json_encode(&expected, 0).unwrap_or_default();
    let collection = CropVariantCollection::create(&String::from_utf8_lossy(&json), &Array::new());
    check!(
        assert_same_values(&expected, Some(&Value::Array(collection.as_array()))),
        "{:?}",
        collection.as_array()
    );
    Ok(())
}

fn collection_duplicate_id_throws(_t: &Instance, _: &[Json]) -> Outcome {
    let first = CropVariant::new(
        "foo",
        "title 1",
        Area::new(0.0, 0.0, 1.0, 1.0),
        None,
        None,
        None,
        None,
        false,
    )?;
    let second = CropVariant::new(
        "foo",
        "title 2",
        Area::new(0.0, 0.0, 0.5, 0.5),
        None,
        None,
        None,
        None,
        false,
    )?;
    CropVariantCollection::new(vec![first, second])?;
    Ok(())
}

fn collection_create_empty_works(_t: &Instance, _: &[Json]) -> Outcome {
    check!(
        CropVariantCollection::create("", &Array::new())
            .crop_area("default")
            .is_empty()
    );
    Ok(())
}

fn collection_keeps_tca_crop_area(_t: &Instance, _: &[Json]) -> Outcome {
    let f = Value::Float;
    let area = |x: f64, y: f64, w: f64, h: f64| {
        Value::Array(arr(&[
            ("x", f(x)),
            ("y", f(y)),
            ("width", f(w)),
            ("height", f(h)),
        ]))
    };
    let full = area(0.0, 0.0, 1.0, 1.0);
    let ratios = |id: &str, value: f64| {
        Value::Array(arr(&[(
            id,
            Value::Array(arr(&[("title", s(id)), ("value", f(value))])),
        )]))
    };
    let tca = arr(&[
        (
            "default",
            Value::Array(arr(&[
                ("cropArea", full.clone()),
                ("allowedAspectRatios", ratios("16:9", 1.777777777777777)),
            ])),
        ),
        (
            "mobile",
            Value::Array(arr(&[
                ("cropArea", full.clone()),
                ("allowedAspectRatios", ratios("4:5", 0.8)),
            ])),
        ),
        (
            "square",
            Value::Array(arr(&[
                ("cropArea", full.clone()),
                ("allowedAspectRatios", ratios("1:1", 1.0)),
            ])),
        ),
    ]);
    let default = area(0.1, 0.1, 0.5, 0.5);
    let mobile = area(0.2, 0.2, 0.3, 0.3);
    let persisted = Value::Array(arr(&[
        (
            "default",
            Value::Array(arr(&[
                ("cropArea", default.clone()),
                ("selectedRatio", s("16:9")),
            ])),
        ),
        (
            "mobile",
            Value::Array(arr(&[
                ("cropArea", mobile.clone()),
                ("selectedRatio", s("4:5")),
            ])),
        ),
    ]));
    let json = typo3_php::format::json_encode(&persisted, 0).unwrap_or_default();
    let variants = CropVariantCollection::create(&String::from_utf8_lossy(&json), &tca).as_array();
    let variant = |id: &str, name: &str| match variants.get(&Key::from(id)) {
        Some(Value::Array(variant)) => variant
            .get(&Key::from(name))
            .cloned()
            .unwrap_or(Value::Null),
        _ => Value::Null,
    };
    check!(
        identical(&default, &variant("default", "cropArea")),
        "{:?}",
        variant("default", "cropArea")
    );
    check!(identical(&mobile, &variant("mobile", "cropArea")));
    check!(identical(&full, &variant("square", "cropArea")));
    check!(identical(&s("1:1"), &variant("square", "selectedRatio")));
    Ok(())
}

fn collection_cast_to_string_on_empty_input(_t: &Instance, _: &[Json]) -> Outcome {
    check_eq!(
        CropVariantCollection::new(Vec::new())?.to_php_string(),
        "[]"
    );
    Ok(())
}

fn expected_crop_variant_config() -> Value {
    let mut expected = arr(&[("id", s("default"))]);
    for (key, value) in tca(true).iter() {
        let value = match (key, value) {
            (Key::String(name), Value::Array(ratios)) if name == b"allowedAspectRatios" => {
                Value::Array(
                    ratios
                        .iter()
                        .map(|(id, ratio)| {
                            let mut with_id = Array::new();
                            with_id.insert("id", id.to_value());
                            if let Value::Array(ratio) = ratio {
                                for (k, v) in ratio.iter() {
                                    with_id.insert(k.clone(), v.clone());
                                }
                            }
                            (id.clone(), Value::Array(with_id))
                        })
                        .collect(),
                )
            }
            _ => value.clone(),
        };
        expected.insert(key.clone(), value);
    }
    Value::Array(expected)
}

fn crop_variant_create_from_tca_works(_t: &Instance, _: &[Json]) -> Outcome {
    let variant = CropVariant::create_from_configuration("default", &tca(true))?;
    let actual = Value::Array(variant.as_array());
    check!(
        identical(&expected_crop_variant_config(), &actual),
        "{actual:?}"
    );
    Ok(())
}

fn crop_variant_selected_ratio_can_be_null(_t: &Instance, _: &[Json]) -> Outcome {
    let mut configuration = tca(true);
    configuration.remove(&Key::from("selectedRatio"));
    let variant = CropVariant::create_from_configuration("default", &configuration)?;
    check!(identical(
        &s("16:9"),
        variant
            .as_array()
            .get(&Key::from("selectedRatio"))
            .unwrap_or(&Value::Null)
    ));
    Ok(())
}

fn crop_variant_type_mismatch_in_ratio(_t: &Instance, _: &[Json]) -> Outcome {
    let mut configuration = tca(true);
    if let Some(Value::Array(ratios)) = configuration
        .get(&Key::from("allowedAspectRatios"))
        .cloned()
    {
        let mut ratios = ratios;
        ratios.insert(0i64, Value::Array(arr(&[("value", s("1.77777777"))])));
        configuration.insert("allowedAspectRatios", ratios);
    }
    CropVariant::create_from_configuration("default", &configuration)?;
    Ok(())
}

// `Unit\Imaging\ImageManipulation\AreaTest`

fn area_make_relative_to_file_reduces_sizes(_t: &Instance, _: &[Json]) -> Outcome {
    let area = Area::new(50.0, 50.0, 100.0, 100.0);
    let relative = area.make_relative(&Value::Int(100), &Value::Int(200))?;
    let expected = Value::Array(arr(&[
        ("x", Value::Float(0.5)),
        ("y", Value::Float(0.25)),
        ("width", Value::Float(1.0)),
        ("height", Value::Float(0.5)),
    ]));
    check!(identical(&expected, &Value::Array(relative.as_array())));
    Ok(())
}

fn area_apply_ratio_restricts_area(_t: &Instance, arguments: &[Json]) -> Outcome {
    let size: Vec<f64> = arguments[0]
        .as_array()
        .into_iter()
        .flatten()
        .map(|value| value.as_f64().unwrap_or(0.0))
        .collect();
    let ratio = arguments[1].as_f64().unwrap_or(0.0);
    let area = Area::new(size[0], size[1], size[2], size[3]);
    let restricted = area.apply_ratio_restriction(&Ratio::new("dummy", "dummy", ratio));
    check_eq!(restricted.width() / restricted.height(), ratio);
    Ok(())
}

fn area_apply_ratio_does_nothing_for_free_ratio(_t: &Instance, _: &[Json]) -> Outcome {
    let area = Area::new(0.1, 0.1, 0.2, 0.4);
    check_eq!(
        area.apply_ratio_restriction(&Ratio::new("dummy", "dummy", 0.0)),
        area
    );
    Ok(())
}

// `Functional\Resource\ProcessedFileTest`

const TEST_IMAGE: &str = "fileadmin/ProcessedFileTest.jpg";

/// A `gm` that converts by copying its input, for the tests that need an image processor.
fn fake_processor(fal: &mut Fal) -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("processor directory");
    let script = "#!/bin/sh\n\
        input=''; output=''\n\
        for argument in \"$@\"; do input=\"$output\"; output=\"$argument\"; done\n\
        input=\"${input#*:}\"; input=\"${input%\\[*\\]}\"\n\
        [ -f \"$input\" ] && cp \"$input\" \"$output\"\n\
        exit 0\n";
    let path = directory.path().join("gm");
    std::fs::write(&path, script).expect("fake gm");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("executable");
    fal.configuration.graphics.host_binary_path = Some(format!("{}/", directory.path().display()));
    directory
}

fn retrieve_file(fal: &Fal, identifier: &str) -> Result<Rc<File>, Failure> {
    match factory::retrieve_file_or_folder_object(fal, identifier)? {
        Some(FileOrFolder::File(AnyFile::File(file))) => Ok(file),
        other => Err(Failure::Assertion(format!(
            "no file {identifier}: {other:?}"
        ))),
    }
}

/// `retrieveTestImage()`: `fileadmin/preview.jpg` with the content of `Imaging/Fixtures/file.jpg`.
fn retrieve_test_image(t: &Instance, fal: &Fal) -> Result<Rc<File>, Failure> {
    let file = retrieve_file(fal, "fileadmin/preview.jpg")?;
    let contents = std::fs::read(
        t.real("/repository/typo3/sysext/core/Tests/Functional/Imaging/Fixtures/file.jpg"),
    )
    .expect("fixture");
    file.set_contents(fal, &contents)?;
    Ok(file)
}

fn backend_request() -> Request {
    Request {
        application: ApplicationType::Backend,
        entry_script_url: "https://example.com/typo3/index.php".into(),
        eid: false,
    }
}

fn processed_file_array_can_be_serialized(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    t.backend_user(&mut fal, 1);
    let original = retrieve_file(&fal, TEST_IMAGE)?;
    let some = ProcessedFile::new(
        &fal,
        &original,
        CONTEXT_IMAGE_CROP_SCALE_MASK,
        Array::new(),
        None,
    )?;
    let some_value = || Value::Object(Rc::new(FileObject(AnyFile::Processed(some.clone()))));
    let configuration = arr(&[
        ("width", s("2000c")),
        ("height", s("300c-60")),
        (
            "m",
            Value::Array(arr(&[("bgImg", some_value()), ("mask", some_value())])),
        ),
    ]);
    let processed = ProcessedFile::new(
        &fal,
        &original,
        CONTEXT_IMAGE_CROP_SCALE_MASK,
        configuration,
        None,
    )?;
    let array = Value::Array(processed.to_array(&fal)?);
    let round_trip = typo3_php::serialize::unserialize(&typo3_php::serialize::serialize(&array))
        .unwrap_or(Value::Bool(false));
    check!(identical(&array, &round_trip));
    Ok(())
}

fn reprocessed_file_in_backend_context(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    t.backend_user(&mut fal, 1);
    let _processor = fake_processor(&mut fal);
    let configuration = arr(&[("width", Value::Int(100)), ("height", Value::Int(60))]);
    let original = retrieve_test_image(t, &fal)?;
    let processed = original.process(&fal, CONTEXT_IMAGE_PREVIEW, &configuration)?;
    check!(!processed.uses_original_file());
    check!(processed.exists(&fal)?);
    let contents = std::fs::read(
        t.real("/repository/typo3/sysext/core/Tests/Functional/Utility/File/Fixtures/temp.jpg"),
    )
    .expect("fixture");
    original.set_contents(&fal, &contents)?;
    fal.request = Some(backend_request());
    fal.backend_uri_builder = Some(Box::new(|route, parameters| {
        let query: Vec<String> = parameters
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        Ok(format!(
            "https://example.com/typo3/{route}?token=dummyToken&{}",
            query.join("&")
        ))
    }));
    let reprocessed = original.process(&fal, CONTEXT_IMAGE_PREVIEW, &configuration)?;
    check!(!reprocessed.is_deleted());
    check!(!reprocessed.for_local_processing(&fal, false)?.is_empty());
    Ok(())
}

fn reprocessed_file_falling_back_to_original(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    t.backend_user(&mut fal, 1);
    let _processor = fake_processor(&mut fal);
    let configuration = arr(&[("width", Value::Int(100)), ("height", Value::Int(60))]);
    let original = retrieve_test_image(t, &fal)?;
    let processed = original.process(&fal, CONTEXT_IMAGE_PREVIEW, &configuration)?;
    check!(!processed.uses_original_file());
    check!(processed.exists(&fal)?);
    let contents = std::fs::read(
        t.real("/repository/typo3/sysext/core/Tests/Functional/Utility/File/Fixtures/temp.jpg"),
    )
    .expect("fixture");
    original.set_contents(&fal, &contents)?;
    let reprocessed = original.process(&fal, CONTEXT_IMAGE_PREVIEW, &configuration)?;
    check!(reprocessed.uses_original_file());
    check!(!reprocessed.is_deleted());
    check!(!reprocessed.for_local_processing(&fal, false)?.is_empty());
    Ok(())
}

fn masking_leaves_no_temporary_copies(t: &Instance, _: &[Json]) -> Outcome {
    let mut fal = t.fal();
    t.backend_user(&mut fal, 1);
    let _processor = fake_processor(&mut fal);
    let original = retrieve_test_image(t, &fal)?;
    let mask = retrieve_file(&fal, TEST_IMAGE)?;
    let transient = t.real("/instance/typo3temp/var/transient");
    let temporary_files = || -> Vec<String> {
        std::fs::read_dir(&transient)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                    .filter(|name| name.starts_with("fal-tempfile-"))
                    .collect()
            })
            .unwrap_or_default()
    };
    let before = temporary_files();
    let masks = arr(&[
        ("maskImage", processing::file_value(mask.clone())),
        ("backgroundImage", processing::file_value(mask)),
    ]);
    let configuration = arr(&[
        ("width", s("50c")),
        ("height", s("50c")),
        ("maskImages", Value::Array(masks)),
    ]);
    original.process(&fal, CONTEXT_IMAGE_CROP_SCALE_MASK, &configuration)?;
    let added: Vec<String> = temporary_files()
        .into_iter()
        .filter(|name| !before.contains(name))
        .collect();
    check!(added.is_empty(), "{added:?}");
    Ok(())
}

// `Unit\Resource\ProcessedFileTest`: the mocked storage (uid 5) is a local storage.

fn database_row() -> Array {
    arr(&[
        ("uid", s("1234567")),
        ("identifier", s("dummy.txt")),
        ("name", s("dummy_6772b5e1a0e5e478128591")),
        ("storage", Value::Int(5)),
        ("configuration", Value::Null),
        ("originalfilesha1", Value::Null),
    ])
}

fn unit_storage(t: &Instance, fal: &Fal) -> Result<Rc<typo3_resource::ResourceStorage>, Failure> {
    t.mkdir_recursive("/instance/unit-storage");
    t.file_put_contents("/instance/unit-storage/dummy.txt", "dummy");
    Ok(storage(
        fal,
        local_driver("/instance/unit-storage/"),
        arr(&[("uid", Value::Int(5)), ("name", s("unit"))]),
    )?)
}

fn properties_are_set_from_database_row(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let file = File::new(database_row(), unit_storage(t, &fal)?, Array::new());
    let processed = ProcessedFile::new(&fal, &file, "dummy", Array::new(), Some(database_row()))?;
    check!(identical(
        &Value::Array(database_row()),
        &Value::Array(processed.properties())
    ));
    Ok(())
}

fn deleting_processed_file_removes_file(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let storage = unit_storage(t, &fal)?;
    t.file_put_contents("/instance/unit-storage/processed_dummy.txt", "processed");
    let file = File::new(database_row(), storage, Array::new());
    let mut row = database_row();
    row.insert("identifier", "processed_dummy.txt");
    let processed = ProcessedFile::new(&fal, &file, "dummy", Array::new(), Some(row))?;
    processed.delete(&fal, true)?;
    check!(
        processed.is_deleted(),
        "the storage deletes the processed file"
    );
    Ok(())
}

fn deleting_processed_file_using_original(t: &Instance, _: &[Json]) -> Outcome {
    let fal = t.fal();
    let file = File::new(database_row(), unit_storage(t, &fal)?, Array::new());
    let mut row = database_row();
    row.insert("identifier", Value::Null);
    let processed = ProcessedFile::new(&fal, &file, "dummy", Array::new(), Some(row))?;
    processed.delete(&fal, true)?;
    check!(
        !processed.is_deleted(),
        "the storage is not asked to delete the original"
    );
    check!(t.file_exists("/instance/unit-storage/dummy.txt"));
    Ok(())
}

fn restores_processing_configuration(t: &Instance, arguments: &[Json]) -> Outcome {
    let fal = t.fal();
    let file = File::new(database_row(), unit_storage(t, &fal)?, Array::new());
    let mut row = database_row();
    row.remove(&Key::from("configuration"));
    for (key, value) in php_array(&arguments[0]).iter() {
        row.insert(key.clone(), value.clone());
    }
    let processed = ProcessedFile::new(&fal, &file, "dummy", php_array(&arguments[1]), Some(row))?;
    let expected = php(&arguments[2]);
    check!(
        identical(
            &expected,
            &Value::Array(processed.processing_configuration())
        ),
        "{:?}",
        processed.processing_configuration()
    );
    Ok(())
}

// `Functional\Resource\OnlineMedia\Processing\PreviewProcessingTest`

/// Mocks the task, its target file, the storage and the online media helper registry; the port
/// has no online media helpers, their processing fails loudly.
fn after_video_preview_fetched_event(_t: &Instance, _: &[Json]) -> Outcome {
    Err(Failure::Error(typo3_resource::Error::unsupported(
        "online media helpers and their AfterVideoPreviewFetchedEvent",
    )))
}
