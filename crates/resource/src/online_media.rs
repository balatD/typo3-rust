//! `OnlineMedia`: files with the id of a video at YouTube or Vimeo, created from its URL, with
//! public URL, metadata and preview image of the provider (`OnlineMediaHelperRegistry`,
//! `YouTubeHelper`, `VimeoHelper`, `PreviewService`).

use std::rc::Rc;

use typo3_php::{Array, Value};

use crate::file::File;
use crate::folder::Folder;
use crate::index::file_index_repository;
use crate::mime::{ExceptionItem, ExceptionResource, add_exception_item};
use crate::storage::DuplicationBehavior;
use crate::values::{self, get, string_at};
use crate::{Error, Fal, class, factory};

/// The HTTP requests of FAL (`RequestFactory`), implemented by the host.
pub trait HttpClient: std::fmt::Debug {
    /// `GeneralUtility::getUrl()` of an HTTP URL: the body, `None` if the request failed.
    fn get(&self, url: &str) -> Result<Option<Vec<u8>>, Error>;

    /// A GET request with headers. The error is the message for the log.
    fn request(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpAnswer, String>;
}

/// The response to a request of [`HttpClient::request`].
#[derive(Debug, Clone, Default)]
pub struct HttpAnswer {
    pub status: u16,
    pub content_type: Vec<String>,
    pub body: Vec<u8>,
}

/// The helpers of `$GLOBALS['TYPO3_CONF_VARS']['SYS']['fal']['onlineMediaHelpers']`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provider {
    YouTube,
    Vimeo,
}

/// An `OnlineMediaHelperInterface` with the file extension it is registered for.
struct Helper<'f> {
    provider: Provider,
    extension: &'f str,
}

/// What `transformUrlToFile()` finds: a new file or the existing one of
/// `OnlineMediaAlreadyExistsException`.
pub enum OnlineMedia {
    Added(Rc<File>),
    AlreadyExists(Rc<File>),
}

fn helper<'f>(extension: &'f str, class_name: &str) -> Result<Helper<'f>, Error> {
    let provider = match class_name.trim_start_matches('\\') {
        "TYPO3\\CMS\\Core\\Resource\\OnlineMedia\\Helpers\\YouTubeHelper" => Provider::YouTube,
        "TYPO3\\CMS\\Core\\Resource\\OnlineMedia\\Helpers\\VimeoHelper" => Provider::Vimeo,
        other => {
            return Err(Error::unsupported(format!(
                "the online media helper {other}"
            )));
        }
    };
    Ok(Helper {
        provider,
        extension,
    })
}

/// `OnlineMediaHelperRegistry::hasOnlineMediaHelper()`.
pub fn has_online_media_helper(fal: &Fal, extension: &str) -> bool {
    let helpers = &fal.configuration.online_media_helpers;
    helpers
        .iter()
        .any(|(registered, _)| registered == extension)
}

/// `OnlineMediaHelperRegistry::getOnlineMediaHelper()`.
fn online_media_helper<'f>(fal: &'f Fal, file: &File) -> Result<Option<Helper<'f>>, Error> {
    let extension = file.extension();
    fal.configuration
        .online_media_helpers
        .iter()
        .find(|(registered, _)| *registered == extension)
        .map(|(registered, class_name)| helper(registered, class_name))
        .transpose()
}

/// `OnlineMediaHelperRegistry::transformUrlToFile()`: `None` for URLs no helper knows.
pub fn transform_url_to_file(
    fal: &Fal,
    url: &str,
    target_folder: &Folder,
    allowed_extensions: &[String],
) -> Result<Option<OnlineMedia>, Error> {
    for (extension, class_name) in &fal.configuration.online_media_helpers {
        if !allowed_extensions.is_empty() && !allowed_extensions.contains(extension) {
            continue;
        }
        let helper = helper(extension, class_name)?;
        if let Some(media_id) = helper.media_id_of_url(url) {
            return helper
                .transform_media_id_to_file(fal, &media_id, target_folder)
                .map(Some);
        }
    }
    Ok(None)
}

/// `getPublicUrl()` of the helper of the file, `None` without helper.
pub fn public_url(fal: &Fal, file: &Rc<File>) -> Result<Option<String>, Error> {
    let Some(helper) = online_media_helper(fal, file)? else {
        return Ok(None);
    };
    Ok(Some(helper.watch_url(&online_media_id(fal, file)?)))
}

/// `getMetaData()` of the helper of the file, `None` without helper.
pub fn metadata(fal: &Fal, file: &Rc<File>) -> Result<Option<Array>, Error> {
    let Some(helper) = online_media_helper(fal, file)? else {
        return Ok(None);
    };
    let mut metadata = Array::new();
    let embed = helper.oembed_data(fal, &online_media_id(fal, file)?)?;
    if let Some(embed) = embed.filter(|embed| !embed.is_empty()) {
        let int = |name: &str| get(&embed, name).map_or(0, values::int);
        metadata.insert("width", int("width"));
        metadata.insert("height", int("height"));
        if !file.property(fal, "title")?.to_bool() {
            let title = string_at(&embed, "title");
            metadata.insert(
                "title",
                Value::String(typo3_php::string::strip_tags(title.as_bytes(), None)),
            );
        }
        metadata.insert("author", string_at(&embed, "author_name"));
    }
    Ok(Some(metadata))
}

/// `getPreviewImage()` of the helper of the file, `None` without helper: the path of the
/// preview in `typo3temp/`, fetched unless it exists; no file is there if that failed.
pub fn preview_image(fal: &Fal, file: &Rc<File>) -> Result<Option<String>, Error> {
    let Some(helper) = online_media_helper(fal, file)? else {
        return Ok(None);
    };
    let media_id = online_media_id(fal, file)?;
    let directory = format!("{}/typo3temp/assets/online_media/", fal.public_path());
    if !fal.fs().is_dir(&directory) {
        fal.fs().mkdir_deep(&fal.configuration, &directory)?;
    }
    let prefix = match helper.provider {
        Provider::YouTube => "youtube",
        Provider::Vimeo => "vimeo",
    };
    let path = format!(
        "{directory}{prefix}_{}.jpg",
        crate::driver::local::md5_hex(media_id.as_bytes())
    );
    if fal.fs().file_exists(&path) {
        return Ok(Some(path));
    }
    if let Some(image) = helper.fetch_preview(fal, &media_id)?
        && fal.fs().write(&path, &image).is_ok()
    {
        fal.fs().fix_permissions(&fal.configuration, &path, false);
    }
    Ok(Some(path))
}

/// `PreviewService::updatePreviewImage()`.
pub fn update_preview_image(fal: &Fal, file: &Rc<File>) -> Result<String, Error> {
    let Some(preview) = preview_image(fal, file)? else {
        return Err(Error::exception(
            class::INVALID_ARGUMENT,
            1695130495,
            format!(
                "No online media helper exists for extension {}",
                file.extension()
            ),
        ));
    };
    if fal.fs().file_exists(&preview) {
        fal.fs().unlink(&preview);
        for processed in crate::processing::repository::find_all_by_original_file(fal, file)? {
            processed.delete(fal, false)?;
        }
    }
    Ok(preview_image(fal, file)?.unwrap_or_default())
}

/// `AbstractOnlineMediaHelper::getOnlineMediaId()`: the trimmed contents of the file.
fn online_media_id(fal: &Fal, file: &Rc<File>) -> Result<String, Error> {
    if file.size(fal)? > 2048 {
        return Ok(String::new());
    }
    match file.contents(fal) {
        Ok(contents) => {
            Ok(String::from_utf8_lossy(typo3_php::string::trim(&contents)).into_owned())
        }
        Err(error)
            if error.is(class::INSUFFICIENT_FILE_ACCESS_PERMISSIONS)
                || error.is(class::ILLEGAL_FILE_EXTENSION) =>
        {
            Ok(String::new())
        }
        Err(error) => Err(error),
    }
}

fn rawurlencode(value: &str) -> String {
    String::from_utf8_lossy(&typo3_php::string::rawurlencode(value.as_bytes())).into_owned()
}

/// `GeneralUtility::getUrl()`.
fn get_url(fal: &Fal, url: &str) -> Result<Option<Vec<u8>>, Error> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(Error::unsupported(format!(
            "GeneralUtility::getUrl() of \"{url}\""
        )));
    }
    match &fal.http_client {
        Some(client) => client.get(url),
        None => Err(Error::unsupported(
            "HTTP requests without client of the host (Fal::http_client)",
        )),
    }
}

impl Helper<'_> {
    /// The id `transformUrlToFile()` finds in the URL.
    fn media_id_of_url(&self, url: &str) -> Option<String> {
        let pattern: &[u8] = match self.provider {
            Provider::YouTube => {
                br#"%(?:youtube(?:-nocookie)?\.com/(?:[^/]+/.+/|(?:v|e(?:mbed)?|shorts|live)/|.*[?&]v=)|youtu\.be/)([^"&?/ ]{11})%i"#
            }
            Provider::Vimeo => br"/vimeo\.com\/(?:video\/|event\/)?([0-9a-z\/]+)/i",
        };
        let captures = typo3_php::pcre::preg_match(pattern, url.as_bytes()).ok()??;
        captures
            .get(1)
            .map(|id| String::from_utf8_lossy(id).into_owned())
            .filter(|id| !id.is_empty() && id != "0")
    }

    fn watch_url(&self, media_id: &str) -> String {
        let id = rawurlencode(media_id);
        match self.provider {
            Provider::YouTube => format!("https://www.youtube.com/watch?v={id}"),
            Provider::Vimeo => format!("https://vimeo.com/{id}"),
        }
    }

    /// `getOEmbedData()`.
    fn oembed_data(&self, fal: &Fal, media_id: &str) -> Result<Option<Array>, Error> {
        let watch_url = rawurlencode(&self.watch_url(media_id));
        let url = match self.provider {
            Provider::YouTube => format!(
                "https://www.youtube.com/oembed?url={watch_url}&format=json&maxwidth=2048&maxheight=2048"
            ),
            Provider::Vimeo => {
                format!("https://vimeo.com/api/oembed.json?width=2048&url={watch_url}")
            }
        };
        let body = get_url(fal, &url)?.unwrap_or_default();
        let decoded = std::str::from_utf8(&body)
            .ok()
            .and_then(crate::imaging::json_decode_assoc);
        Ok(match decoded {
            Some(Value::Array(data)) => Some(data),
            _ => None,
        })
    }

    /// The preview image `getPreviewImage()` fetches.
    fn fetch_preview(&self, fal: &Fal, media_id: &str) -> Result<Option<Vec<u8>>, Error> {
        match self.provider {
            Provider::YouTube => {
                for name in [
                    "maxresdefault.jpg",
                    "sddefault.jpg",
                    "hqdefault.jpg",
                    "mqdefault.jpg",
                    "0.jpg",
                ] {
                    let url = format!("https://img.youtube.com/vi/{media_id}/{name}");
                    if let Some(image) = get_url(fal, &url)? {
                        return Ok(Some(image));
                    }
                }
                Ok(None)
            }
            Provider::Vimeo => {
                let thumbnail = self
                    .oembed_data(fal, media_id)?
                    .and_then(|embed| get(&embed, "thumbnail_url").cloned())
                    .filter(Value::to_bool);
                match thumbnail {
                    Some(url) => get_url(fal, &values::string(&url)),
                    None => Ok(None),
                }
            }
        }
    }

    /// `AbstractOEmbedHelper::transformMediaIdToFile()`.
    fn transform_media_id_to_file(
        &self,
        fal: &Fal,
        media_id: &str,
        target_folder: &Folder,
    ) -> Result<OnlineMedia, Error> {
        if let Some(file) = self.find_existing_file(fal, media_id, target_folder)? {
            return Ok(OnlineMedia::AlreadyExists(file));
        }
        let title = self
            .oembed_data(fal, media_id)?
            .and_then(|embed| get(&embed, "title").cloned())
            .filter(Value::to_bool)
            .map_or_else(|| media_id.to_string(), |title| values::string(&title));
        let name = format!("{title}.{}", self.extension);
        // createNewFile()
        let temporary = fal
            .fs()
            .tempnam(&fal.configuration, &fal.var_path, "online_media", "")?;
        fal.fs()
            .write(&temporary, media_id.as_bytes())
            .map_err(|error| Error::exception(class::RUNTIME, 0, error.to_string()))?;
        fal.fs()
            .fix_permissions(&fal.configuration, &temporary, false);
        add_exception_item(
            fal,
            ExceptionItem {
                storage: target_folder.storage(),
                resource: ExceptionResource::Path(temporary.clone()),
                target_file_name: name.clone(),
            },
        );
        target_folder
            .add_file(fal, &temporary, Some(&name), DuplicationBehavior::Rename)
            .map(OnlineMedia::Added)
    }

    /// `findExistingFileByOnlineMediaId()`.
    fn find_existing_file(
        &self,
        fal: &Fal,
        media_id: &str,
        target_folder: &Folder,
    ) -> Result<Option<Rc<File>>, Error> {
        let hash = crate::driver::local::sha1_hex(media_id.as_bytes());
        let folder_hash = target_folder.hashed_identifier()?;
        let entry = file_index_repository::find_by_content_hash(fal, &hash)?
            .into_iter()
            .find(|entry| {
                string_at(entry, "folder_hash") == folder_hash
                    && values::int_at(entry, "storage") == target_folder.storage().uid()
                    && string_at(entry, "extension") == self.extension
            });
        entry
            .map(|entry| factory::get_file_object(fal, values::int_at(&entry, "uid"), Some(entry)))
            .transpose()
    }
}
