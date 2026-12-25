//! The file storage tree: `FileStorage\TreeController` (data, filter, root line) with the
//! `FileStorageTreeProvider` and `ListUtility::resolveSpecialFolderNames()`.

use std::rc::Rc;

use indexmap::IndexMap;
use typo3_fluid_typo3::icon::IconSize;
use typo3_frontend::Response;
use typo3_php::{Array, Key, Value};
use typo3_resource::filter::{FilterResult, NameFilter};
use typo3_resource::{FilterMode, Folder, class, folder_role};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::event::{AfterFileStorageTreeItemsPreparedEvent, FileStorageTreeItem};
use crate::fal::{BackendFal, fal_error};
use crate::php::{path, to_int, to_string};
use crate::shell::Shell;
use crate::tree::json_response;

/// An item of `prepareFolderInformation()` with the additions of the callers.
#[derive(Debug, Clone)]
struct Item {
    resource: Folder,
    identifier: String,
    name: String,
    storage: i64,
    path_identifier: String,
    has_children: bool,
    parent_identifier: Option<String>,
    record_type: &'static str,
    depth: i64,
    loaded: bool,
}

/// `rawurlencode()`.
fn rawurlencode(value: &str) -> String {
    typo3_routing::php::rawurlencode(value.as_bytes())
}

/// `ListUtility::resolveSpecialFolderName()`.
pub(crate) fn resolve_special_folder_name(
    shell: &Shell<'_, '_>,
    fal: &typo3_resource::Fal<'_>,
    folder: &Folder,
) -> Result<String, Error> {
    let name = folder.name().to_string();
    let role = folder.role(fal).map_err(fal_error)?;
    if role == folder_role::DEFAULT {
        return Ok(name);
    }
    let label = shell
        .language()
        .translate(
            &format!("role_folder_{role}"),
            "core.resources.folder",
            &Array::new(),
            None,
        )
        .map_err(crate::controller::localization_error)?
        .unwrap_or_else(|| role.clone());
    let label = crate::php::htmlspecialchars(&label);
    if !label.is_empty() && label != "0" && label != name {
        return Ok(format!("{label} ({name})"));
    }
    Ok(name)
}

/// `ListUtility::resolveSpecialFolderNames()`: the folders by their resolved names, the last
/// folder of a name wins at the position of the first.
fn resolve_special_folder_names(
    shell: &Shell<'_, '_>,
    fal: &typo3_resource::Fal<'_>,
    folders: impl IntoIterator<Item = Folder>,
) -> Result<IndexMap<String, Folder>, Error> {
    let mut resolved = IndexMap::new();
    for folder in folders {
        resolved.insert(resolve_special_folder_name(shell, fal, &folder)?, folder);
    }
    Ok(resolved)
}

struct Provider<'s, 'h, 'a> {
    shell: &'h Shell<'s, 'a>,
    fal: &'h BackendFal<'h>,
}

impl Provider<'_, '_, '_> {
    /// `prepareFolderInformation()`.
    fn prepare_folder_information(
        &self,
        folder: &Folder,
        alternative_name: Option<&str>,
        parent_folder: Option<&Folder>,
        children: Option<&IndexMap<String, Folder>>,
    ) -> Result<Item, Error> {
        let fal = &self.fal.fal;
        let name = alternative_name.map_or_else(|| folder.name().to_string(), str::to_string);
        let storage = folder.storage();
        let parent_folder = match parent_folder {
            Some(parent) => Some(parent.clone()),
            None => match folder.parent_folder(fal) {
                Ok(parent) => Some(parent),
                Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => None,
                Err(error) => return Err(fal_error(error)),
            },
        };
        let (record_type, is_storage) = if folder
            .role(fal)
            .map_err(fal_error)?
            .contains(folder_role::MOUNT)
        {
            ("sys_filemount", true)
        } else if parent_folder.is_none()
            || folder.identifier() == storage.root_level_folder(true).identifier()
        {
            ("sys_file_storage", true)
        } else {
            ("sys_file", false)
        };
        let has_children = if !storage.is_browsable(fal) {
            false
        } else {
            match children {
                Some(children) => !children.is_empty(),
                None => {
                    match folder.subfolders(fal, 0, 0, FilterMode::UseOwnAndStorageFilters, false) {
                        Ok(subfolders) => !subfolders.is_empty(),
                        Err(error)
                            if error.is(class::INVALID_ARGUMENT)
                                || error.is(class::INSUFFICIENT_FOLDER_READ_PERMISSIONS) =>
                        {
                            false
                        }
                        Err(error) => return Err(fal_error(error)),
                    }
                }
            }
        };
        Ok(Item {
            resource: folder.clone(),
            identifier: rawurlencode(&folder.combined_identifier()),
            name,
            storage: storage.uid(),
            path_identifier: rawurlencode(folder.identifier()),
            has_children,
            parent_identifier: (!is_storage).then(|| {
                rawurlencode(
                    &parent_folder
                        .as_ref()
                        .map(Folder::combined_identifier)
                        .unwrap_or_default(),
                )
            }),
            record_type,
            depth: 0,
            loaded: false,
        })
    }

    /// `getRootNodes()`.
    fn root_nodes(&self) -> Result<Vec<Item>, Error> {
        let mut items = Vec::new();
        for storage in self.fal.file_storages()? {
            items.extend(self.folders_in_storage(&storage)?);
        }
        Ok(items)
    }

    /// `getFoldersInStorage()`.
    fn folders_in_storage(
        &self,
        storage: &Rc<typo3_resource::ResourceStorage>,
    ) -> Result<Vec<Item>, Error> {
        let mut items = Vec::new();
        for (folder, name) in self.mounts_in_storage(storage) {
            let mut item = self.prepare_folder_information(&folder, Some(&name), None, None)?;
            item.depth = 0;
            item.loaded = true;
            items.push(item);
            if storage.is_browsable(&self.fal.fal) {
                items.extend(self.subfolders(&folder, 1)?);
            }
        }
        Ok(items)
    }

    /// `getMountsInStorage()`.
    fn mounts_in_storage(
        &self,
        storage: &Rc<typo3_resource::ResourceStorage>,
    ) -> Vec<(Folder, String)> {
        let mounts = storage.file_mounts();
        if !mounts.is_empty() {
            return mounts
                .into_values()
                .map(|mount| {
                    let title = mount
                        .data
                        .get(&Key::from("title"))
                        .map(to_string)
                        .unwrap_or_default();
                    (mount.folder, title)
                })
                .collect();
        }
        if self.fal.is_admin() {
            return vec![(storage.root_level_folder(true), storage.name())];
        }
        Vec::new()
    }

    /// `getSubfolders()`.
    fn subfolders(&self, folder: &Folder, depth: i64) -> Result<Vec<Item>, Error> {
        let fal = &self.fal.fal;
        let mut subfolders = IndexMap::new();
        if !folder.is_inaccessible() {
            let folders = folder
                .subfolders(fal, 0, 0, FilterMode::UseOwnAndStorageFilters, false)
                .map_err(fal_error)?;
            subfolders = resolve_special_folder_names(self.shell, fal, folders.into_values())?;
            // uksort() with strnatcasecmp(): the order of equal keys is the one of the sort
            subfolders.sort_by(|a, _, b, _| {
                typo3_php::standard::strnatcasecmp(a.as_bytes(), b.as_bytes()).cmp(&0)
            });
        }
        let mut items = Vec::new();
        for (name, subfolder) in &subfolders {
            let children = if subfolder.is_inaccessible() {
                IndexMap::new()
            } else {
                subfolder
                    .subfolders(fal, 0, 0, FilterMode::UseOwnAndStorageFilters, false)
                    .map_err(fal_error)?
            };
            let mut item = self.prepare_folder_information(
                subfolder,
                Some(name),
                Some(folder),
                Some(&children),
            )?;
            item.depth = depth;
            item.loaded = false;
            items.push(item);
        }
        Ok(items)
    }

    /// `getFilteredTree()`.
    fn filtered_tree(&self, search: &str) -> Result<IndexMap<String, Folder>, Error> {
        let fal = &self.fal.fal;
        let mut found = IndexMap::new();
        for storage in self.fal.file_storages()? {
            let processing: Vec<String> = storage
                .processing_folders(fal)
                .map_err(fal_error)?
                .iter()
                .map(|folder| folder.identifier().to_string())
                .collect();
            let search = search.to_string();
            storage.add_file_and_folder_name_filter(NameFilter::callback(
                "TYPO3\\CMS\\Backend\\Tree\\FileStorageTreeProvider::{closure}",
                move |_fal, name, _identifier, parent, _driver| {
                    // stripos()
                    let parent = parent.to_ascii_lowercase();
                    if processing
                        .iter()
                        .any(|identifier| parent.contains(&identifier.to_ascii_lowercase()))
                    {
                        return Ok(FilterResult::Exclude);
                    }
                    if name
                        .to_ascii_lowercase()
                        .contains(&search.to_ascii_lowercase())
                    {
                        return Ok(FilterResult::Keep);
                    }
                    Ok(FilterResult::Exclude)
                },
            ));
            let result = (|| -> Result<(), typo3_resource::Error> {
                let mut files = Vec::new();
                let mut folders = Vec::new();
                let mounts = storage.file_mounts();
                if !mounts.is_empty() {
                    for identifier in mounts.keys() {
                        let folder = storage.get_folder(fal, identifier, false)?;
                        files.extend(
                            storage
                                .files_in_folder(fal, &folder, 0, 0, true, true, "", false)?
                                .into_values(),
                        );
                        folders.extend(
                            storage.folder_identifiers_in_folder(fal, identifier, true, true)?,
                        );
                    }
                } else {
                    let root = storage.root_level_folder(true);
                    files.extend(
                        storage
                            .files_in_folder(fal, &root, 0, 0, true, true, "", false)?
                            .into_values(),
                    );
                    folders.extend(storage.folder_identifiers_in_folder(
                        fal,
                        root.identifier(),
                        true,
                        true,
                    )?);
                }
                for file in files {
                    let folder = file.parent_folder(fal)?;
                    found.insert(folder.combined_identifier(), folder);
                }
                for identifier in folders {
                    let folder = storage.get_folder(fal, &identifier, false)?;
                    found.insert(folder.combined_identifier(), folder);
                }
                Ok(())
            })();
            match result {
                Ok(()) => {}
                Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => {}
                Err(error) => {
                    storage.reset_file_and_folder_name_filters_to_default();
                    return Err(fal_error(error));
                }
            }
            storage.reset_file_and_folder_name_filters_to_default();
        }
        Ok(found)
    }
}

/// `getPreparedItemsForOutput()` with the `FileTreeItem`s as JSON.
fn prepared_items(
    shell: &Shell<'_, '_>,
    fal: &BackendFal<'_>,
    items: Vec<Item>,
) -> Result<Value, Error> {
    let ts_config = shell.ts_config()?;
    let labels = match path(&ts_config, &["options.", "folderTree.", "label."]) {
        Some(Value::Array(labels)) => labels.clone(),
        _ => Array::new(),
    };
    let mut output = Vec::new();
    for item in items {
        let folder = &item.resource;
        let is_storage = item.record_type != "sys_file";
        let mut name = item.name.clone();
        if is_storage && !folder.storage().is_online(&fal.fal) {
            let offline = shell
                .language()
                .translate(
                    "is_offline",
                    "core.db.sys_file_storage",
                    &Array::new(),
                    None,
                )
                .map_err(crate::controller::localization_error)?
                .unwrap_or_default();
            name.push_str(&format!(" ({offline})"));
        }
        let icon = crate::fal::icon(
            shell,
            &crate::fal::folder_icon_identifiers(&fal.fal, folder, is_storage, false)?,
            IconSize::Small,
        )?;
        let mut item_labels = Array::new();
        if let Some(Value::Array(configuration)) = labels.get(&Key::from(
            format!("{}.", folder.combined_identifier()).as_str(),
        )) {
            let label = configuration
                .get(&Key::from("label"))
                .map(to_string)
                .unwrap_or_default();
            if !label.trim().is_empty() {
                let color = configuration
                    .get(&Key::from("color"))
                    .map(to_string)
                    .unwrap_or_else(|| "#ff8722".to_string());
                item_labels.push(Value::Array(
                    [
                        ("label", Value::from(shell.sl(&label)?)),
                        ("color", Value::from(color)),
                        ("priority", Value::Int(0)),
                        ("inheritByChildren", Value::Bool(true)),
                    ]
                    .into_iter()
                    .collect(),
                ));
            }
        }
        output.push(FileStorageTreeItem {
            folder: folder.clone(),
            values: [
                ("type", Value::from("FileTreeItem")),
                ("identifier", Value::from(item.identifier.as_str())),
                (
                    "parentIdentifier",
                    Value::from(item.parent_identifier.as_deref().unwrap_or_default()),
                ),
                ("recordType", Value::from(item.record_type)),
                ("name", Value::from(name)),
                ("prefix", Value::from("")),
                ("suffix", Value::from("")),
                ("tooltip", Value::from("")),
                ("depth", Value::Int(item.depth)),
                ("hasChildren", Value::Bool(item.has_children)),
                ("loaded", Value::Bool(item.loaded)),
                ("icon", Value::from(icon.identifier())),
                (
                    "overlayIcon",
                    Value::from(
                        icon.overlay_icon()
                            .map(|overlay| overlay.identifier())
                            .unwrap_or_default(),
                    ),
                ),
                ("note", Value::from("")),
                ("statusInformation", Value::Array(Array::new())),
                ("labels", Value::Array(item_labels)),
                ("editable", Value::Bool(false)),
                ("deletable", Value::Bool(false)),
                ("pathIdentifier", Value::from(item.path_identifier.as_str())),
                ("storage", Value::Int(item.storage)),
                (
                    "resourceType",
                    Value::from(if is_storage { "storage" } else { "folder" }),
                ),
            ]
            .into_iter()
            .collect(),
        });
    }
    let events = &shell.scope.instance.events;
    let event = events.dispatch(|| AfterFileStorageTreeItemsPreparedEvent {
        query: shell.request.query.clone(),
        items: output.clone(),
    })?;
    let output = event.map_or(output, |event| event.items);
    Ok(Value::Array(
        output.into_iter().map(|item| item.values).collect(),
    ))
}

/// `TreeController::fetchDataAction()`.
pub(crate) fn fetch_data(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let provider = Provider {
        shell: &shell,
        fal: &fal,
    };
    let parent = request
        .query
        .get(&Key::from("parent"))
        .filter(|parent| parent.to_bool())
        .map(to_string);
    let items = match parent {
        Some(parent) => {
            let depth = request.query.get(&Key::from("depth")).map_or(1, to_int);
            let parent =
                String::from_utf8_lossy(&typo3_routing::php::rawurldecode(parent.as_bytes()))
                    .into_owned();
            let folder = typo3_resource::factory::get_folder_object_from_combined_identifier(
                &fal.fal, &parent,
            )
            .map_err(fal_error)?;
            provider.subfolders(&folder, depth + 1)?
        }
        None => provider.root_nodes()?,
    };
    Ok(json_response(&prepared_items(&shell, &fal, items)?))
}

/// `TreeController::fetchRootlineAction()`.
pub(crate) fn fetch_rootline(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let identifier = request
        .query
        .get(&Key::from("identifier"))
        .map(to_string)
        .unwrap_or_default();
    if identifier.is_empty() {
        return Ok(crate::controller::json_response("", 400));
    }
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let mut folder = match typo3_resource::factory::get_folder_object_from_combined_identifier(
        &fal.fal,
        &identifier,
    ) {
        Ok(folder) => folder,
        Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => {
            return Ok(crate::controller::json_response("", 403));
        }
        Err(error) if error.is(class::FOLDER_DOES_NOT_EXIST) => {
            return Ok(crate::controller::json_response("", 404));
        }
        Err(error) => return Err(fal_error(error)),
    };
    let mut rootline = Vec::new();
    loop {
        let identifier = folder.combined_identifier();
        rootline.push(identifier.clone());
        let parent = match folder.parent_folder(&fal.fal) {
            Ok(parent) => parent,
            Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => break,
            Err(error) => return Err(fal_error(error)),
        };
        if parent.combined_identifier() == identifier {
            break;
        }
        folder = parent;
    }
    let rootline: Array = rootline.into_iter().rev().map(Value::from).collect();
    let body: Array = [("rootline", Value::Array(rootline))].into_iter().collect();
    Ok(json_response(&Value::Array(body)))
}

/// `TreeController::filterDataAction()`.
pub(crate) fn filter_data(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let search = request
        .query
        .get(&Key::from("q"))
        .map(to_string)
        .unwrap_or_default();
    let shell = Shell::new(scope, request)?;
    let fal = crate::fal::fal(&shell)?;
    let provider = Provider {
        shell: &shell,
        fal: &fal,
    };
    let found = provider.filtered_tree(&search)?;
    let mut items: IndexMap<String, Item> = IndexMap::new();
    for folder in found.into_values() {
        let storage = folder.storage();
        let mut rootline: IndexMap<String, Item> = IndexMap::new();
        let mut next = Some(folder);
        while let Some(current) = next {
            let mut item = provider.prepare_folder_information(&current, None, None, None)?;
            item.loaded = true;
            rootline.insert(current.combined_identifier(), item);
            next = match current.parent_folder(&fal.fal) {
                Ok(parent) => Some(parent),
                Err(error) if error.is(class::INSUFFICIENT_FOLDER_ACCESS_PERMISSIONS) => None,
                Err(error) => return Err(fal_error(error)),
            };
            if next
                .as_ref()
                .is_none_or(|parent| parent.identifier() == "/")
            {
                break;
            }
        }
        let mut storage_item = provider.prepare_folder_information(
            &storage.root_level_folder(true),
            Some(&storage.name()),
            None,
            None,
        )?;
        storage_item.depth = 0;
        rootline.insert(format!("{}:/", storage.uid()), storage_item);
        for (depth, (key, mut item)) in rootline.into_iter().rev().enumerate() {
            item.depth = depth as i64;
            items.insert(key, item);
        }
    }
    items.sort_by(|a, _, b, _| a.as_bytes().cmp(b.as_bytes()));
    Ok(json_response(&prepared_items(
        &shell,
        &fal,
        items.into_values().collect(),
    )?))
}
