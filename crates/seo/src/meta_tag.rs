//! `MetaTagGenerator`.

use typo3_fluid_typo3::resource::Resource;
use typo3_frontend::extension::{php_float, php_string};
use typo3_frontend::{ContentObjectRenderer, Error};
use typo3_page::Field;
use typo3_php::{Array, Value};
use typo3_resource::imaging::CropVariantCollection;
use typo3_resource::{Fal, FileReference, processing};

const MAX_WIDTH: i64 = 2000;

struct SocialImage {
    url: String,
    width: f64,
    height: f64,
    alternative: Value,
}

/// `generate()`.
pub fn generate(renderer: &mut ContentObjectRenderer<'_>) -> Result<(), Error> {
    let services = renderer.services()?;
    let page = &services.page.page_record;
    let field = |name: &str| page.get(name).map_or_else(String::new, Field::as_string);
    let filled =
        |name: &str| Some(field(name)).filter(|value: &String| !value.is_empty() && value != "0");
    let add = |property: &str, content: &str, sub_properties: Array| -> Result<(), Error> {
        let mut page_renderer = services.page_renderer.borrow_mut();
        page_renderer
            .meta_tags
            .with_manager_for_property(property, |manager| {
                manager.add_property(property, content, &sub_properties, false, "")
            })??;
        Ok(())
    };
    let mut needs_card = false;
    if let Some(description) = filled("description") {
        add("description", &description, Array::new())?;
    }
    for (prefix, name) in [("og", "og"), ("twitter", "twitter")] {
        for part in ["title", "description"] {
            if let Some(content) = filled(&format!("{name}_{part}")) {
                needs_card = true;
                add(&format!("{prefix}:{part}"), &content, Array::new())?;
            }
        }
        let image_field = format!("{name}_image");
        if filled(&image_field).is_none() {
            continue;
        }
        for image in social_images(renderer, &image_field)? {
            needs_card = true;
            let mut sub_properties = Array::new();
            if prefix == "og" {
                sub_properties.insert("url", image.url.as_str());
                sub_properties.insert("width", image.width);
                sub_properties.insert("height", image.height);
            }
            if image.alternative.to_bool() {
                sub_properties.insert("alt", image.alternative);
            }
            add(&format!("{prefix}:image"), &image.url, sub_properties)?;
        }
    }
    let card = filled("twitter_card").or(needs_card.then(|| "summary".to_string()));
    if let Some(card) = card {
        add("twitter:card", &card, Array::new())?;
    }
    let is_on = |name: &str| page.get(name).is_some_and(Field::is_truthy);
    let robots = match (is_on("no_index"), is_on("no_follow")) {
        (false, false) => return Ok(()),
        (true, false) => "noindex,follow",
        (false, true) => "index,nofollow",
        (true, true) => "noindex,nofollow",
    };
    add("robots", robots, Array::new())
}

/// `generateSocialImages()` for the files of a field.
fn social_images(
    renderer: &ContentObjectRenderer<'_>,
    field: &str,
) -> Result<Vec<SocialImage>, Error> {
    let record = &renderer.request().page.page_record;
    let (provider, files) = renderer.related_files("pages", field, record)?;
    let fal = provider.fal();
    let references = files.into_iter().filter_map(|file| match file {
        Resource::Reference(reference) => Some(reference),
        _ => None,
    });
    references
        .map(|reference| {
            let image = social_image(&fal, &reference)?;
            let size = |name: &str| -> Result<f64, Error> {
                Ok(php_float(&image.property(&fal, name)?).floor())
            };
            Ok(SocialImage {
                url: match image.public_url(&fal)? {
                    Some(url) => renderer.absolute_url(&url)?,
                    None => String::new(),
                },
                width: size("width")?,
                height: size("height")?,
                alternative: reference.property(&fal, "alternative")?,
            })
        })
        .collect()
}

/// `processSocialImage()`: the file itself, unless it is too wide or cropped.
fn social_image(fal: &Fal<'_>, reference: &FileReference) -> Result<Resource, Error> {
    let property = |name: &str| -> Result<Option<Value>, Error> {
        Ok(match reference.has_property(fal, name)? {
            true => Some(reference.property(fal, name)?),
            false => None,
        })
    };
    let crop = property("crop")?.map_or_else(String::new, |crop| php_string(&crop));
    let variant = property("cropVariant")?.filter(Value::to_bool);
    let variant = variant.map_or_else(|| "social".to_string(), |name| php_string(&name));
    let area = CropVariantCollection::create(&crop, &Array::new()).crop_area(&variant);
    let (width, height) = (
        reference.property(fal, "width")?,
        reference.property(fal, "height")?,
    );
    let absolute = area.make_absolute(&width, &height)?;
    let file = reference.original_file();
    if php_float(&width) <= MAX_WIDTH as f64 && area.is_empty() {
        return Ok(Resource::File(file));
    }
    let mut configuration = Array::new();
    configuration.insert("crop", absolute.to_value());
    configuration.insert("maxWidth", MAX_WIDTH);
    let context = processing::CONTEXT_IMAGE_CROP_SCALE_MASK;
    let processed = file.process(fal, context, &configuration)?;
    Ok(Resource::Processed(processed))
}
