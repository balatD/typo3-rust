//! `FileCollector`, the `FilesProcessor` and the `FILES` content object.

use std::rc::Rc;

use typo3_fluid_typo3::resource::{self as fluid_resource, FalProvider, Resource};
use typo3_php::{Array as PhpArray, Value as PhpValue};
use typo3_resource::{Fal, FilterMode, class, factory};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::data_processing::{applies, wrapped};
use crate::fal::{FrontendFal, fal_error};
use crate::renderer::{ContentObjectRenderer, conf_array, conf_truthy};
use crate::{Array, Error, Value};

type FalResult<T> = std::result::Result<T, typo3_resource::Error>;

/// `GeneralUtility::intExplode(',', $list, true)`.
fn int_explode_non_empty(list: &str) -> Vec<i64> {
    list.split(',')
        .filter(|item| !typo3_core::php::trim(item).is_empty())
        .map(crate::php::string_to_int)
        .collect()
}

/// `FileCollector`.
#[derive(Default)]
pub(crate) struct FileCollector {
    files: Vec<Resource>,
}

impl FileCollector {
    /// `addFiles()`: files that cannot be found are left out.
    pub(crate) fn add_files(&mut self, fal: &Fal, uids: &[i64]) -> FalResult<()> {
        for uid in uids {
            match factory::get_file_object(fal, *uid, None) {
                Ok(file) => self.files.push(Resource::File(file)),
                Err(error) if error.is(class::RESOURCE) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// `addFileReferences()`: references that do not exist are left out.
    pub(crate) fn add_file_references(&mut self, fal: &Fal, uids: &[i64]) -> FalResult<()> {
        for uid in uids {
            match factory::get_file_reference_object(fal, *uid, None, false) {
                Ok(reference) => self.files.push(Resource::Reference(reference)),
                Err(error) if error.is(class::RESOURCE_DOES_NOT_EXIST) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// `addFilesFromRelation()` with `getFileReferences()`: the references of the record, those
    /// of its translation for translated records.
    pub(crate) fn add_files_from_relation(
        &mut self,
        fal: &Fal,
        tca: &typo3_core::Tca,
        table: &str,
        field: &str,
        record: &Array,
    ) -> FalResult<()> {
        let uid = match record.get("uid") {
            Some(uid) if uid.truthy() => uid.to_int(),
            _ => 0,
        };
        let mut references = match find_by_relation(fal, table, field, uid)? {
            Some(references) => references,
            None => return Ok(()),
        };
        let localized = match record.get("_computed") {
            Some(Value::Array(computed)) => computed.get("localizedUid").cloned(),
            _ => None,
        }
        .filter(|value| !value.is_null())
        .or_else(|| {
            record
                .get("_LOCALIZED_UID")
                .filter(|value| !value.is_null())
                .cloned()
        });
        if let Some(localized) = localized {
            if !tca.has(table) {
                return Err(typo3_resource::Error::exception(
                    "TYPO3\\CMS\\Core\\Schema\\Exception\\UndefinedSchemaException",
                    1661540376,
                    format!("No TCA schema exists for the name \"{table}\"."),
                ));
            }
            if tca.is_language_aware(table) {
                references = typo3_resource::file_repository::find_by_relation(
                    fal,
                    table,
                    field,
                    localized.to_int(),
                    None,
                )?;
            }
        }
        self.files
            .extend(references.into_iter().map(Resource::Reference));
        Ok(())
    }

    /// `addFilesFromFileCollections()`: collections that cannot be found or loaded are left out.
    pub(crate) fn add_files_from_file_collections(
        &mut self,
        fal: &Fal,
        uids: &[i64],
    ) -> FalResult<()> {
        for uid in uids {
            if *uid <= 0 {
                continue;
            }
            let items = typo3_resource::collection::find_by_uid(fal, *uid)
                .and_then(|collection| collection.items(fal));
            match items {
                Ok(items) => self.files.extend(items.into_iter().map(|item| match item {
                    typo3_resource::collection::CollectionItem::File(file) => Resource::File(file),
                    typo3_resource::collection::CollectionItem::Reference(reference) => {
                        Resource::Reference(reference)
                    }
                })),
                Err(error) if error.is(class::RESOURCE) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// `addFilesFromFolders()`: folders that cannot be found are left out.
    pub(crate) fn add_files_from_folders(
        &mut self,
        fal: &Fal,
        identifiers: &[String],
        recursive: bool,
    ) -> FalResult<()> {
        for identifier in identifiers {
            if identifier.is_empty() || identifier == "0" {
                continue;
            }
            if identifier.starts_with("t3://folder") {
                return Err(typo3_resource::Error::unsupported(
                    "t3://folder links as folders of files",
                ));
            }
            let folder = match factory::get_folder_object_from_combined_identifier(fal, identifier)
            {
                Ok(folder) => folder,
                Err(error) if error.is(class::RESOURCE) => continue,
                Err(error) => return Err(error),
            };
            match folder.files(
                fal,
                0,
                0,
                FilterMode::UseOwnAndStorageFilters,
                recursive,
                "",
                false,
            ) {
                Ok(files) => self.files.extend(files.into_values().map(Resource::File)),
                Err(error) if error.is(class::RESOURCE) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// `sort()`: a stable sort by the natural, case-insensitive order of a property.
    pub(crate) fn sort(&mut self, fal: &Fal, property: &str, order: &str) -> FalResult<()> {
        let order = order.to_lowercase();
        if property.is_empty() || self.files.len() < 2 {
            return Ok(());
        }
        if order == "random" || order == "rand" {
            return Err(typo3_resource::Error::unsupported(
                "random sorting of files (shuffle())",
            ));
        }
        let multiplier = if order == "descending" || order == "desc" {
            -1
        } else {
            1
        };
        let mut keyed = Vec::with_capacity(self.files.len());
        for file in self.files.drain(..) {
            let value = if file.has_property(fal, property)? {
                Some(typo3_resource::values::string(
                    &file.property(fal, property)?,
                ))
            } else {
                None
            };
            keyed.push((value, file));
        }
        keyed.sort_by(|(a, _), (b, _)| match (a, b) {
            (Some(a), Some(b)) => {
                let compared = typo3_php::standard::strnatcasecmp(a.as_bytes(), b.as_bytes());
                (compared * multiplier).cmp(&0)
            }
            _ => std::cmp::Ordering::Equal,
        });
        self.files = keyed.into_iter().map(|(_, file)| file).collect();
        Ok(())
    }

    pub(crate) fn into_files(self) -> Vec<Resource> {
        self.files
    }
}

/// `FileRepository::findByRelation()` as `getFileReferences()` calls it: `None` for the cases
/// it catches (a file that does not exist, invalid arguments).
fn find_by_relation(
    fal: &Fal,
    table: &str,
    field: &str,
    uid: i64,
) -> FalResult<Option<Vec<Rc<typo3_resource::FileReference>>>> {
    match typo3_resource::file_repository::find_by_relation(fal, table, field, uid, None) {
        Ok(references) => Ok(Some(references)),
        Err(error) if error.is(class::FILE_DOES_NOT_EXIST) || error.is(class::INVALID_ARGUMENT) => {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// The references of a record field as the flex form processor and the Record API read them.
pub(crate) fn file_references(
    renderer: &ContentObjectRenderer<'_>,
    table: &str,
    field: &str,
    record: &Array,
) -> Result<Vec<PhpValue>, Error> {
    let services = renderer.services()?;
    let fal = services.fal(renderer.request())?;
    let mut collector = FileCollector::default();
    collector
        .add_files_from_relation(&fal.get(), &services.tca, table, field, record)
        .map_err(fal_error)?;
    Ok(values(&fal, collector.into_files()))
}

/// Resources as template values.
pub(crate) fn values(fal: &Rc<FrontendFal>, files: Vec<Resource>) -> Vec<PhpValue> {
    let provider: Rc<dyn FalProvider> = fal.clone();
    files
        .into_iter()
        .map(|file| fluid_resource::value(file, provider.clone()))
        .collect()
}

/// `TypoScriptService::explodeConfigurationForOptionSplit()`.
pub(crate) fn explode_configuration_for_option_split(
    configuration: &TypoScriptArray,
    split_count: usize,
) -> Vec<TypoScriptArray> {
    let mut result = vec![TypoScriptArray::new(); split_count];
    if split_count == 0 {
        return result;
    }
    for (key, value) in configuration {
        match value {
            ArrayValue::Array(nested) => {
                for (index, item) in explode_configuration_for_option_split(nested, split_count)
                    .into_iter()
                    .enumerate()
                {
                    result[index].insert(key.clone(), ArrayValue::Array(item));
                }
            }
            ArrayValue::Value(value) => {
                let split = crate::utility::explode_option_split(
                    &[(key.as_str(), Some(value.as_str()))],
                    split_count,
                );
                for (entry, item) in result.iter_mut().zip(split) {
                    entry.insert(
                        key.clone(),
                        ArrayValue::Value(item.get(key.as_str()).cloned().unwrap_or_default()),
                    );
                }
            }
        }
    }
    result
}

impl ContentObjectRenderer<'_> {
    /// The FAL of the request.
    pub(crate) fn fal(&self) -> Result<Rc<FrontendFal>, Error> {
        self.services()?.fal(self.request())
    }

    /// `FilesContentObject::render()`.
    pub(crate) fn render_files(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        if let Some(condition) = conf_array(conf, "if.").filter(|c| !c.is_empty())
            && !self.check_if(condition)?
        {
            return Ok(String::new());
        }
        let register = self.request.register_stack.depth() - 1;
        let original_file = self.current_file.clone();
        let collector = self.find_and_sort_files(conf)?;
        let files = collector.into_files();
        let count = files.len();
        let split = explode_configuration_for_option_split(conf, count);
        let start = self
            .std_wrap_value("begin", conf, Value::Int(0))?
            .to_int()
            .clamp(0, count as i64);
        let limit = self
            .std_wrap_value("maxItems", conf, Value::Int(count as i64))?
            .to_int();
        let end = (start.saturating_add(limit)).clamp(start, count as i64);
        if let Some(register) = self.request.register_stack.get_mut(register) {
            register.insert("FILES_COUNT".into(), Value::Int(limit.min(count as i64)));
        }
        let mut content = String::new();
        for (counter, index) in (start..end).enumerate() {
            let index = index as usize;
            if let Some(register) = self.request.register_stack.get_mut(register) {
                register.insert("FILE_NUM_CURRENT".into(), Value::Int(counter as i64));
            }
            self.current_file = Some(files[index].clone());
            let object = match split[index].get("renderObj") {
                Some(ArrayValue::Value(object)) => object.clone(),
                Some(ArrayValue::Array(_)) => "Array".to_string(),
                None => String::new(),
            };
            let Some(render_conf) = conf_array(&split[index], "renderObj.").cloned() else {
                return Err(Error::type_error(
                    "TYPO3\\CMS\\Frontend\\ContentObject\\ContentObjectRenderer::cObjGetSingle(): Argument #2 ($conf) must be of type array, null given",
                ));
            };
            content.push_str(&self.cobj_get_single(&object, &render_conf)?);
        }
        self.current_file = original_file;
        let std_wrap = conf_array(conf, "stdWrap.").cloned().unwrap_or_default();
        Ok(self
            .std_wrap_internal(content, Some(&std_wrap))?
            .unwrap_or_default())
    }

    /// `FilesContentObject::findAndSortFiles()`.
    fn find_and_sort_files(&mut self, conf: &TypoScriptArray) -> Result<FileCollector, Error> {
        let fal = self.fal()?;
        let mut collector = FileCollector::default();
        if conf_truthy(conf, "references")
            || conf_array(conf, "references.").is_some_and(|r| !r.is_empty())
        {
            let list = self
                .std_wrap_value("references", conf, Value::from(""))?
                .to_php_string();
            collector
                .add_file_references(&fal.get(), &int_explode_non_empty(&list))
                .map_err(fal_error)?;
            if let Some(references) = conf_array(conf, "references.").filter(|r| !r.is_empty()) {
                let references = references.clone();
                self.add_file_references(&references, &mut collector, &fal)?;
            }
        }
        if conf_truthy(conf, "files") || conf_array(conf, "files.").is_some_and(|f| !f.is_empty()) {
            let list = self
                .std_wrap_value("files", conf, Value::from(""))?
                .to_php_string();
            collector
                .add_files(&fal.get(), &int_explode_non_empty(&list))
                .map_err(fal_error)?;
        }
        if conf_truthy(conf, "collections")
            || conf_array(conf, "collections.").is_some_and(|c| !c.is_empty())
        {
            let list = self
                .std_wrap_value("collections", conf, Value::from(""))?
                .to_php_string();
            collector
                .add_files_from_file_collections(&fal.get(), &int_explode_non_empty(&list))
                .map_err(fal_error)?;
        }
        if conf_truthy(conf, "folders")
            || conf_array(conf, "folders.").is_some_and(|f| !f.is_empty())
        {
            let list = self
                .std_wrap_value("folders", conf, Value::from(""))?
                .to_php_string();
            let identifiers: Vec<String> = typo3_core::php::trim_explode(",", &list, false)
                .into_iter()
                .map(str::to_string)
                .collect();
            let recursive = conf_array(conf, "folders.")
                .is_some_and(|folders| conf_truthy(folders, "recursive"));
            collector
                .add_files_from_folders(&fal.get(), &identifiers, recursive)
                .map_err(fal_error)?;
        }
        let sorting = self
            .std_wrap_value("sorting", conf, Value::from(""))?
            .to_php_string();
        if !sorting.is_empty() {
            let sorting_conf = conf_array(conf, "sorting.").cloned().unwrap_or_default();
            let direction = self
                .std_wrap_value("direction", &sorting_conf, Value::Null)?
                .to_php_string();
            collector
                .sort(&fal.get(), &sorting, &direction)
                .map_err(fal_error)?;
        }
        Ok(collector)
    }

    /// `FilesContentObject::addFileReferences()`.
    fn add_file_references(
        &mut self,
        references: &TypoScriptArray,
        collector: &mut FileCollector,
        fal: &Rc<FrontendFal>,
    ) -> Result<(), Error> {
        let field = self.std_wrap_value("fieldName", references, Value::Null)?;
        if !field.truthy() {
            return Ok(());
        }
        let field = field.to_php_string();
        let mut element = Some(self.data.clone());
        let current_id = match self.data.get("uid") {
            Some(uid) if uid.truthy() => uid.clone(),
            _ => Value::Int(0),
        };
        let table_name = self.current_table().to_string();
        let foreign_table = self
            .std_wrap_value("table", references, Value::from(table_name.as_str()))?
            .to_php_string();
        let foreign_uid = self
            .std_wrap_value("uid", references, current_id.clone())?
            .to_int();
        let current_is_int = matches!(current_id, Value::Int(id) if id == foreign_uid);
        if (!foreign_table.is_empty() && foreign_table != table_name)
            || (foreign_uid != 0 && !current_is_int)
        {
            let services = self.services()?;
            let pages = services.page_repository();
            let mut record = pages
                .get_raw_record(&foreign_table, foreign_uid, &["*"])
                .map_err(crate::services::page_error)?;
            pages
                .version_ol(&foreign_table, &mut record, true, false)
                .map_err(crate::services::page_error)?;
            element = match record {
                Some(record) => pages
                    .get_language_overlay(&foreign_table, record, None)
                    .map_err(crate::services::page_error)?
                    .map(|record| crate::bridge::record_to_array(&record)),
                None => None,
            };
        }
        if let Some(element) = element {
            let services = self.services()?;
            let table = if foreign_table.is_empty() {
                table_name
            } else {
                foreign_table
            };
            collector
                .add_files_from_relation(&fal.get(), &services.tca, &table, &field, &element)
                .map_err(fal_error)?;
        }
        Ok(())
    }
}

/// `FilesProcessor::process()`.
pub(crate) fn files_processor(
    renderer: &mut ContentObjectRenderer<'_>,
    configuration: &TypoScriptArray,
    mut data: PhpArray,
) -> Result<PhpArray, Error> {
    if !applies(renderer, configuration)? {
        return Ok(data);
    }
    let fal = renderer.fal()?;
    let services = renderer.services()?;
    let mut collector = FileCollector::default();
    if conf_truthy(configuration, "references")
        || conf_array(configuration, "references.").is_some_and(|r| !r.is_empty())
    {
        let list = wrapped(renderer, "references", configuration, Value::from(""))?.to_php_string();
        collector
            .add_file_references(&fal.get(), &int_explode_non_empty(&list))
            .map_err(fal_error)?;
        if let Some(references) = conf_array(configuration, "references.").filter(|r| !r.is_empty())
        {
            let references = references.clone();
            let field = wrapped(renderer, "fieldName", &references, Value::Null)?;
            if field.truthy() {
                let table = wrapped(
                    renderer,
                    "table",
                    &references,
                    Value::from(renderer.current_table()),
                )?;
                if table.truthy() {
                    let record = renderer.data.clone();
                    collector
                        .add_files_from_relation(
                            &fal.get(),
                            &services.tca,
                            &table.to_php_string(),
                            &field.to_php_string(),
                            &record,
                        )
                        .map_err(fal_error)?;
                }
            }
        }
    }
    let files = wrapped(renderer, "files", configuration, Value::Null)?;
    if files.truthy() {
        collector
            .add_files(&fal.get(), &int_explode_non_empty(&files.to_php_string()))
            .map_err(fal_error)?;
    }
    let collections = wrapped(renderer, "collections", configuration, Value::Null)?;
    if collections.truthy() {
        collector
            .add_files_from_file_collections(
                &fal.get(),
                &int_explode_non_empty(&collections.to_php_string()),
            )
            .map_err(fal_error)?;
    }
    let folders = wrapped(renderer, "folders", configuration, Value::Null)?;
    if folders.truthy() {
        let identifiers: Vec<String> =
            typo3_core::php::trim_explode(",", &folders.to_php_string(), true)
                .into_iter()
                .map(str::to_string)
                .collect();
        let folders_conf = conf_array(configuration, "folders.")
            .cloned()
            .unwrap_or_default();
        let recursive = wrapped(renderer, "recursive", &folders_conf, Value::Bool(false))?.truthy();
        collector
            .add_files_from_folders(&fal.get(), &identifiers, recursive)
            .map_err(fal_error)?;
    }
    let sorting = wrapped(renderer, "sorting", configuration, Value::Null)?;
    if sorting.truthy() {
        let sorting_conf = conf_array(configuration, "sorting.")
            .cloned()
            .unwrap_or_default();
        let direction = wrapped(
            renderer,
            "direction",
            &sorting_conf,
            Value::from("ascending"),
        )?;
        collector
            .sort(
                &fal.get(),
                &sorting.to_php_string(),
                &direction.to_php_string(),
            )
            .map_err(fal_error)?;
    }
    let name = wrapped(renderer, "as", configuration, Value::from("files"))?.to_php_string();
    data.insert(
        name.as_str(),
        PhpValue::Array(values(&fal, collector.into_files()).into_iter().collect()),
    );
    Ok(data)
}
