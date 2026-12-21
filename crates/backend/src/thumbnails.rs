//! Thumbnails of files in the backend: the file references of a record field as the Record API
//! resolves them (`RelationResolver::resolveFileReferences()`) and the preview of one reference
//! (`RecordFieldPreviewProcessor::prepareFiles()`).

use std::rc::Rc;

use typo3_fluid_typo3::icon::IconSize;
use typo3_php::{Array, Key};
use typo3_resource::FileReference;
use typo3_resource::imaging::CropVariantCollection;
use typo3_resource::processing::CONTEXT_IMAGE_CROP_SCALE_MASK;

use crate::Error;
use crate::fal::{BackendFal, fal_error};
use crate::php::{to_int, to_string};
use crate::shell::Shell;

/// The visible file references of a field of a record in the live workspace, in their order:
/// the relations of the `RelationHandler` with the rows the `GreedyDatabaseBackend` returns
/// (no deleted or hidden references).
pub(crate) fn record_file_references(
    fal: &BackendFal<'_>,
    table: &str,
    row: &Array,
    field: &str,
) -> Result<Vec<Rc<FileReference>>, Error> {
    let uid = row.get(&Key::from("uid")).map(to_int).unwrap_or(0);
    let references =
        typo3_resource::file_repository::find_by_relation(&fal.fal, table, field, uid, Some(0))
            .map_err(fal_error)?;
    let mut visible = Vec::new();
    for reference in references {
        let property = |name: &str| reference.reference_property(name).map_err(fal_error);
        if property("hidden")?.to_bool() {
            continue;
        }
        if to_int(&property("sys_language_uid")?) != 0 {
            return Err(Error::unsupported(
                "language overlays of file references in the Record API",
            ));
        }
        visible.push(reference);
    }
    Ok(visible)
}

/// The thumbnail (or the icon) of a file reference in content previews.
pub(crate) fn preview_thumbnail(
    shell: &Shell<'_, '_>,
    fal: &BackendFal<'_>,
    reference: &Rc<FileReference>,
) -> Result<String, Error> {
    let file = reference.original_file();
    let render = |icon: Rc<typo3_fluid_typo3::icon::Icon>, title: &str| {
        icon.set_title(Some(title));
        icon.render(None).map_err(crate::view::fluid_error)
    };
    if file.is_missing(&fal.fal).map_err(fal_error)? {
        let icon = crate::fal::icon(
            shell,
            &(
                "mimetypes-other-other".to_string(),
                Some("overlay-missing".to_string()),
            ),
            IconSize::Medium,
        )?;
        let title = format!(
            "{} {}",
            shell.sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:warning.file_missing")?,
            file.name()
        );
        return render(icon, &title);
    }
    if fal.fal.configuration.graphics.thumbnails
        && (file.is_image(&fal.fal).map_err(fal_error)?
            || file.is_media_file(&fal.fal).map_err(fal_error)?)
    {
        let crop = reference
            .property(&fal.fal, "crop")
            .map_err(fal_error)?;
        let crop_area = CropVariantCollection::create(&to_string(&crop), &Array::new())
            .crop_area("default");
        let mut configuration = Array::new();
        configuration.insert("maxWidth", 64);
        configuration.insert("maxHeight", 64);
        if !crop_area.is_empty() {
            let absolute = crop_area
                .make_absolute(
                    &reference.property(&fal.fal, "width").map_err(fal_error)?,
                    &reference.property(&fal.fal, "height").map_err(fal_error)?,
                )
                .map_err(fal_error)?;
            configuration.insert("crop", absolute.to_value());
        }
        let processed = file
            .process(&fal.fal, CONTEXT_IMAGE_CROP_SCALE_MASK, &configuration)
            .map_err(fal_error)?;
        let alternative = reference.alternative(&fal.fal).map_err(fal_error)?;
        let alternative = if alternative.is_empty() || alternative == "0" {
            reference.name()
        } else {
            alternative
        };
        let attributes = vec![
            (
                "src".to_string(),
                processed
                    .public_url(&fal.fal)
                    .map_err(fal_error)?
                    .unwrap_or_default(),
            ),
            (
                "width".into(),
                to_string(&processed.property(&fal.fal, "width").map_err(fal_error)?),
            ),
            (
                "height".into(),
                to_string(&processed.property(&fal.fal, "height").map_err(fal_error)?),
            ),
            ("alt".into(), alternative),
            ("loading".into(), "lazy".into()),
        ];
        return Ok(format!(
            "<img {}/>",
            typo3_backend_utility::php::implode_attributes(&attributes)
        ));
    }
    let identifiers = crate::fal::file_icon_identifiers(shell, &fal.fal, &file)?;
    let icon = crate::fal::icon(shell, &identifiers, IconSize::Medium)?;
    render(icon, &file.name())
}
