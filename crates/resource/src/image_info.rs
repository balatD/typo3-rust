//! `Type\File\ImageInfo`: image dimensions from PHP's `getimagesize()` (with the EXIF orientation
//! of `exif_read_data()`), SVG documents and ImageMagick/GraphicsMagick `identify`.

use crate::imaging::GraphicalFunctions;
use crate::imaging::svg::SvgDocument;
use crate::{Error, Fal};

/// What `getimagesize()` reports: width, height and the `IMAGETYPE_*` constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageSize {
    pub width: i64,
    pub height: i64,
    pub image_type: i64,
}

fn be16(data: &[u8], at: usize) -> Option<i64> {
    Some(i64::from(u16::from_be_bytes([
        *data.get(at)?,
        *data.get(at + 1)?,
    ])))
}

fn le16(data: &[u8], at: usize) -> Option<i64> {
    Some(i64::from(u16::from_le_bytes([
        *data.get(at)?,
        *data.get(at + 1)?,
    ])))
}

fn be32(data: &[u8], at: usize) -> Option<i64> {
    Some(i64::from(u32::from_be_bytes(
        data.get(at..at + 4)?.try_into().ok()?,
    )))
}

fn le32(data: &[u8], at: usize) -> Option<i64> {
    Some(i64::from(u32::from_le_bytes(
        data.get(at..at + 4)?.try_into().ok()?,
    )))
}

fn le24(data: &[u8], at: usize) -> Option<i64> {
    Some(
        i64::from(*data.get(at)?)
            | i64::from(*data.get(at + 1)?) << 8
            | i64::from(*data.get(at + 2)?) << 16,
    )
}

/// `getimagesize()` for the formats of `php_getimagesize_from_stream()` this port reads:
/// `None` where PHP returns false; `Err` for formats not ported.
pub fn getimagesize(data: &[u8]) -> Result<Option<ImageSize>, Error> {
    let size = |width: Option<i64>, height: Option<i64>, image_type: i64| -> Option<ImageSize> {
        Some(ImageSize {
            width: width?,
            height: height?,
            image_type,
        })
    };
    if data.starts_with(b"GIF") {
        return Ok(size(le16(data, 6), le16(data, 8), 1));
    }
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Ok(jpeg_size(data));
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        if data.get(12..16) == Some(b"IHDR") {
            return Ok(size(be32(data, 16), be32(data, 20), 3));
        }
        return Ok(None);
    }
    if data.starts_with(b"BM") {
        let header = le32(data, 14).unwrap_or(0);
        if header == 12 {
            return Ok(size(le16(data, 18), le16(data, 20), 6));
        }
        if header > 12 {
            let height = le32(data, 22).map(|h| (h as i32).unsigned_abs() as i64);
            return Ok(size(le32(data, 18).map(|w| w as i32 as i64), height, 6));
        }
        return Ok(None);
    }
    if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        return Ok(tiff_size(data));
    }
    if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        return Ok(webp_size(data));
    }
    if data.starts_with(b"8BPS") {
        return Ok(size(be32(data, 18), be32(data, 14), 5));
    }
    if data.starts_with(&[0, 0, 1, 0]) {
        let count = le16(data, 4).unwrap_or(0);
        let mut width = 0;
        let mut height = 0;
        for index in 0..count as usize {
            let at = 6 + index * 16;
            let (Some(w), Some(h)) = (data.get(at).copied(), data.get(at + 1).copied()) else {
                break;
            };
            let w = if w == 0 { 256 } else { i64::from(w) };
            let h = if h == 0 { 256 } else { i64::from(h) };
            if w >= width && h >= height {
                width = w;
                height = h;
            }
        }
        return Ok(Some(ImageSize {
            width,
            height,
            image_type: 17,
        }));
    }
    if data.get(4..8) == Some(b"ftyp")
        || data.starts_with(b"FWS")
        || data.starts_with(b"CWS")
        || data.starts_with(&[0xFF, 0x4F, 0xFF, 0x51])
    {
        return Err(Error::unsupported(
            "image sizes of AVIF, HEIF, SWF and JPEG 2000 files (getimagesize())",
        ));
    }
    Ok(None)
}

fn jpeg_size(data: &[u8]) -> Option<ImageSize> {
    let mut at = 2;
    loop {
        while data.get(at) == Some(&0xFF) {
            at += 1;
        }
        let marker = *data.get(at)?;
        at += 1;
        match marker {
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                return Some(ImageSize {
                    height: be16(data, at + 3)?,
                    width: be16(data, at + 5)?,
                    image_type: 2,
                });
            }
            0xD9 | 0xDA => return None,
            0x01 | 0xD0..=0xD7 => {}
            _ => {
                let length = be16(data, at)? as usize;
                if length < 2 {
                    return None;
                }
                at += length;
            }
        }
    }
}

fn tiff_size(data: &[u8]) -> Option<ImageSize> {
    let little = data.starts_with(b"II");
    let u16_at = |at: usize| {
        if little {
            le16(data, at)
        } else {
            be16(data, at)
        }
    };
    let u32_at = |at: usize| {
        if little {
            le32(data, at)
        } else {
            be32(data, at)
        }
    };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    let mut width = None;
    let mut height = None;
    for index in 0..count {
        let entry = ifd + 2 + index * 12;
        let tag = u16_at(entry)?;
        let kind = u16_at(entry + 2)?;
        let value = if kind == 3 {
            u16_at(entry + 8)?
        } else {
            u32_at(entry + 8)?
        };
        match tag {
            256 => width = Some(value),
            257 => height = Some(value),
            _ => {}
        }
    }
    Some(ImageSize {
        width: width?,
        height: height?,
        image_type: if little { 7 } else { 8 },
    })
}

fn webp_size(data: &[u8]) -> Option<ImageSize> {
    match data.get(12..16)? {
        b"VP8 " => Some(ImageSize {
            width: le16(data, 26)? & 0x3FFF,
            height: le16(data, 28)? & 0x3FFF,
            image_type: 18,
        }),
        b"VP8L" => {
            let bits = le32(data, 21)?;
            Some(ImageSize {
                width: (bits & 0x3FFF) + 1,
                height: ((bits >> 14) & 0x3FFF) + 1,
                image_type: 18,
            })
        }
        b"VP8X" => Some(ImageSize {
            width: le24(data, 24)? + 1,
            height: le24(data, 27)? + 1,
            image_type: 18,
        }),
        _ => None,
    }
}

/// The EXIF orientation (tag 0x0112 of IFD0) of a JPEG or TIFF file.
pub fn exif_orientation(data: &[u8]) -> Option<i64> {
    let tiff = if data.starts_with(&[0xFF, 0xD8]) {
        let mut at = 2;
        loop {
            if *data.get(at)? != 0xFF {
                return None;
            }
            let marker = *data.get(at + 1)?;
            let length = be16(data, at + 2)? as usize;
            if marker == 0xE1 && data.get(at + 4..at + 10) == Some(b"Exif\0\0") {
                break &data[at + 10..(at + 2 + length).min(data.len())];
            }
            if marker == 0xDA || marker == 0xD9 {
                return None;
            }
            at += 2 + length;
        }
    } else if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        data
    } else {
        return None;
    };
    let little = tiff.starts_with(b"II");
    let u16_at = |at: usize| {
        if little {
            le16(tiff, at)
        } else {
            be16(tiff, at)
        }
    };
    let u32_at = |at: usize| {
        if little {
            le32(tiff, at)
        } else {
            be32(tiff, at)
        }
    };
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    (0..count).find_map(|index| {
        let entry = ifd + 2 + index * 12;
        (u16_at(entry)? == 0x0112)
            .then(|| u16_at(entry + 8))
            .flatten()
    })
}

/// `ImageInfo::getWidth()` and `getHeight()` of a local file: `getimagesize()` (EXIF aware), the
/// SVG dimensions, else ImageMagick/GraphicsMagick `identify`; `[0, 0]` where nothing can be
/// determined.
pub fn dimensions(fal: &Fal, path: &str) -> Result<(i64, i64), Error> {
    dimensions_with(&mut GraphicalFunctions::new(fal), path)
}

/// [`dimensions`] with the `GraphicalFunctions` that run `identify`.
pub fn dimensions_with(
    functions: &mut GraphicalFunctions,
    path: &str,
) -> Result<(i64, i64), Error> {
    let fal = functions.fal();
    let data = fal.fs().read(path).unwrap_or_default();
    if let Some(size) = getimagesize(&data)? {
        if matches!(exif_orientation(&data), Some(5..=8)) {
            return Ok((size.height, size.width));
        }
        return Ok((size.width, size.height));
    }
    if fal.fs().is_file(path)
        && crate::mime::file_info_mime_type(fal, path, "")?.as_deref() == Some("image/svg+xml")
    {
        match SvgDocument::from_path(fal, path) {
            Ok(document) => {
                let dimension = document.dimensions();
                return Ok((dimension.width, dimension.height));
            }
            Err(error) if crate::imaging::svg::is_invalid_svg(&error) => {}
            Err(error) => return Err(error),
        }
    }
    match functions.image_magick_identify(path) {
        Ok(Some(sizes)) => {
            let int = |value: &str| crate::values::int(&typo3_php::Value::from(value));
            Ok((int(&sizes[0]), int(&sizes[1])))
        }
        Ok(None) => Ok((0, 0)),
        Err(error) if error.class() == Some(crate::class::UNSUPPORTED_FILE) => Ok((0, 0)),
        Err(error) => Err(error),
    }
}

/// `ImageInfo::getSize()`: `filesize()`.
pub fn size(fal: &Fal, path: &str) -> i64 {
    fal.fs().size(path).unwrap_or(0)
}
