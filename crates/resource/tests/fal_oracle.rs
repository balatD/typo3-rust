//! The upstream FAL tests, replayed against the recordings of `oracle/ResourceOracleTest.php`:
//! one test per group. Tests listed in `known_failures.txt` are expected to differ; `cargo test
//! -p typo3-resource --test fal_oracle -- --ignored --nocapture summary` prints the pass rate per
//! group and, with `FAL_ORACLE_BLESS=1`, rewrites the list.

mod oracle;

macro_rules! group {
    ($name:ident, $group:literal) => {
        #[test]
        fn $name() {
            oracle::check_group($group);
        }
    };
}

group!(
    default_upload_folder_resolver,
    "DefaultUploadFolderResolver"
);
group!(file_reference, "FileReference");
group!(file_repository, "FileRepository");
group!(index_extractor_registry, "Index-ExtractorRegistry");
group!(index_file_index_repository, "Index-FileIndexRepository");
group!(index_indexer, "Index-Indexer");
group!(index_metadata_repository, "Index-MetaDataRepository");
group!(local_driver, "LocalDriver");
group!(metadata_aspect, "MetaDataAspect");
group!(
    mime_type_compatibility_type_guesser,
    "MimeTypeCompatibilityTypeGuesser"
);
group!(
    online_media_preview_processing,
    "OnlineMedia-PreviewProcessing"
);
group!(processed_file, "ProcessedFile");
group!(relative_css_path_fixer, "RelativeCssPathFixer");
group!(resource_factory, "ResourceFactory");
group!(resource_storage, "ResourceStorage");
group!(resource_storage_move_file, "ResourceStorageMoveFile");
group!(search_file_search_query, "Search-FileSearchQuery");
group!(security_svg_sanitizer, "Security-SvgSanitizer");
group!(service_extractor_service, "Service-ExtractorService");
group!(
    service_resource_consistency_service,
    "Service-ResourceConsistencyService"
);
group!(storage_repository, "StorageRepository");
group!(synchronize_folder_relations, "SynchronizeFolderRelations");
group!(
    text_extraction_plain_text_extractor,
    "TextExtraction-PlainTextExtractor"
);
group!(unit_abstract_driver, "Unit-AbstractDriver");
group!(unit_abstract_file, "Unit-AbstractFile");
group!(
    unit_abstract_hierarchical_filesystem_driver,
    "Unit-AbstractHierarchicalFilesystemDriver"
);
group!(unit_area, "Unit-Area");
group!(unit_crop_variant, "Unit-CropVariant");
group!(unit_crop_variant_collection, "Unit-CropVariantCollection");
group!(unit_dimension, "Unit-Dimension");
group!(unit_driver_registry, "Unit-DriverRegistry");
group!(unit_file, "Unit-File");
group!(unit_file_extension_filter, "Unit-FileExtensionFilter");
group!(unit_file_name_filter, "Unit-FileNameFilter");
group!(unit_file_name_validator, "Unit-FileNameValidator");
group!(unit_file_reference, "Unit-FileReference");
group!(unit_folder, "Unit-Folder");
group!(unit_graphical_functions, "Unit-GraphicalFunctions");
group!(unit_image_dimension, "Unit-ImageDimension");
group!(
    unit_image_processing_instructions,
    "Unit-ImageProcessingInstructions"
);
group!(unit_indexer, "Unit-Indexer");
group!(unit_metadata_aspect, "Unit-MetaDataAspect");
group!(unit_processed_file, "Unit-ProcessedFile");
group!(unit_storage_repository, "Unit-StorageRepository");

#[test]
fn every_fixture_has_a_test() {
    let source = include_str!("fal_oracle.rs");
    for group in oracle::groups() {
        assert!(
            source.contains(&format!("\"{group}\"")),
            "no test for {group}"
        );
    }
}

#[test]
fn a_changed_recording_fails() {
    let failed = oracle::replay_with_tampered_result("ResourceStorageMoveFile");
    assert!(failed.is_some(), "a tampered recording must not pass");
}

#[cfg(feature = "html")]
#[test]
fn link_resources() {
    oracle::bridges::link_resources();
}

#[cfg(feature = "datahandler")]
#[test]
fn datahandler_storages() {
    oracle::bridges::datahandler_storages();
}

#[test]
#[ignore = "prints the pass rate of all groups"]
fn summary() {
    oracle::summary();
}
