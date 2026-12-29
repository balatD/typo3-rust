//! HMENU with `AbstractMenuContentObject` and `TextMenuContentObject` (TMENU), the menu
//! object of `MenuProcessor` and `LanguageMenuProcessor`.

use indexmap::IndexMap;
use typo3_page::{
    DOKTYPE_BE_USER_SECTION, DOKTYPE_SPACER, DOKTYPE_SYSFOLDER, Field, LanguageAspect,
    MountPointInfo, PageInput, PageRepository, Record,
};
use typo3_typoscript::{ArrayValue, TypoScriptArray};

use crate::bridge::record_to_array;
use crate::event::{FilterMenuItemsEvent, listener_error};
use crate::renderer::{ContentObjectRenderer, conf_array, conf_string, conf_truthy, conf_value};
use crate::services::{Services, page_error};
use crate::typolink::{LinkError, LinkResult};
use crate::{Error, Value};

/// The item states besides `NO`, in the order they take precedence.
const CUSTOM_ITEM_STATES: [&str; 9] = [
    "IFSUB", "ACT", "ACTIFSUB", "CUR", "CURIFSUB", "USR", "SPC", "USERDEF1", "USERDEF2",
];

fn int(record: &Record, field: &str) -> i64 {
    record.get(field).map_or(0, Field::as_int)
}

fn string(record: &Record, field: &str) -> String {
    record.get(field).map(Field::as_string).unwrap_or_default()
}

fn truthy(record: &Record, field: &str) -> bool {
    record.get(field).is_some_and(Field::is_truthy)
}

/// `GeneralUtility::intExplode(',', $list)`.
fn int_explode(list: &str) -> Vec<i64> {
    list.split(',').map(crate::php::string_to_int).collect()
}

/// `TypoScriptService::explodeConfigurationForOptionSplit()`.
pub(crate) fn explode_option_split(
    configuration: &TypoScriptArray,
    split_count: usize,
) -> Vec<TypoScriptArray> {
    let mut result = vec![TypoScriptArray::new(); split_count];
    if split_count == 0 {
        return result;
    }
    for (key, value) in configuration {
        if let ArrayValue::Array(nested) = value {
            for (index, item) in explode_option_split(nested, split_count)
                .into_iter()
                .enumerate()
            {
                result[index].insert(key.clone(), ArrayValue::Array(item));
            }
        }
    }
    for (key, value) in configuration {
        let ArrayValue::Value(value) = value else {
            continue;
        };
        if !value.contains("|*|") && !value.contains("||") {
            for entry in &mut result {
                entry.insert(key.clone(), ArrayValue::Value(value.clone()));
            }
            continue;
        }
        let split = crate::utility::explode_option_split(&[("value", Some(value))], split_count);
        for (entry, item) in result.iter_mut().zip(split) {
            entry.insert(
                key.clone(),
                ArrayValue::Value(item.get("value").cloned().unwrap_or_default()),
            );
        }
    }
    result
}

/// A menu (`AbstractMenuContentObject` with `TextMenuContentObject`).
#[derive(Clone)]
pub(crate) struct Menu {
    menu_number: i64,
    entry_level: i64,
    excluded_doktypes: Vec<i64>,
    always_active_pid_list: Vec<i64>,
    mp_array: Vec<String>,
    conf: TypoScriptArray,
    include_not_in_menu: bool,
    mconf: TypoScriptArray,
    id: i64,
    next_active: String,
    menu_arr: Vec<Record>,
    result: Vec<TypoScriptArray>,
    rl_uid_register: Option<Vec<String>>,
    alternative_menu_temp_array: Vec<Record>,
    disable_group_access_check: bool,
    /// `$this->I['val']` of the item being linked.
    item_configuration: TypoScriptArray,
}

impl Menu {
    pub(crate) fn new() -> Self {
        Self {
            menu_number: 1,
            entry_level: 0,
            excluded_doktypes: vec![DOKTYPE_BE_USER_SECTION, DOKTYPE_SYSFOLDER],
            always_active_pid_list: Vec::new(),
            mp_array: Vec::new(),
            conf: TypoScriptArray::new(),
            include_not_in_menu: false,
            mconf: TypoScriptArray::new(),
            id: 0,
            next_active: String::new(),
            menu_arr: Vec::new(),
            result: Vec::new(),
            rl_uid_register: None,
            alternative_menu_temp_array: Vec::new(),
            disable_group_access_check: false,
            item_configuration: TypoScriptArray::new(),
        }
    }

    /// `start()`.
    pub(crate) fn start(
        &mut self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        id: i64,
        conf: &TypoScriptArray,
        menu_number: i64,
        suffix: &str,
    ) -> Result<bool, Error> {
        self.conf = conf.clone();
        self.menu_number = menu_number;
        self.mconf = conf_array(conf, &format!("{menu_number}{suffix}."))
            .cloned()
            .unwrap_or_default();
        if !conf_truthy(conf, &format!("{menu_number}{suffix}")) {
            return Ok(false);
        }
        let local_root_line: Vec<crate::Array> = renderer
            .request
            .page
            .local_root_line
            .values()
            .map(|page| page.as_array().cloned().unwrap_or_default())
            .collect();
        let always_active = renderer
            .std_wrap_value("alwaysActivePIDlist", &self.conf, Value::from(""))?
            .to_php_string();
        self.conf.insert(
            "alwaysActivePIDlist".into(),
            ArrayValue::Value(always_active.clone()),
        );
        if !typo3_core::php::trim(&always_active).is_empty() {
            self.always_active_pid_list = int_explode(&always_active);
        }
        self.include_not_in_menu = renderer
            .std_wrap_value("includeNotInMenu", &self.conf, Value::Bool(false))?
            .truthy();
        if conf_truthy(&self.conf, "excludeDoktypes") {
            self.excluded_doktypes = int_explode(&conf_string(&self.conf, "excludeDoktypes"));
        }
        let entry_level = renderer
            .std_wrap_value("entryLevel", &self.conf, Value::from(""))?
            .to_int();
        self.entry_level = get_key(entry_level, local_root_line.len());
        let field =
            |page: &crate::Array, name: &str| page.get(name).cloned().unwrap_or(Value::Null);
        if id != 0 {
            self.id = id;
        } else {
            self.id = local_root_line
                .get(self.entry_level as usize)
                .map_or(0, |page| field(page, "uid").to_int());
            for (level, page) in local_root_line.iter().enumerate() {
                if field(page, "_MP_PARAM").truthy() && field(page, "_MOUNT_OL").truthy() {
                    self.mp_array.push(field(page, "_MP_PARAM").to_php_string());
                }
                if level as i64 >= self.entry_level {
                    break;
                }
                if field(page, "_MP_PARAM").truthy() && !field(page, "_MOUNT_OL").truthy() {
                    self.mp_array.push(field(page, "_MP_PARAM").to_php_string());
                }
            }
        }
        if self.id <= 0 {
            return Ok(false);
        }
        let pages = services.page_repository();
        if let MountPointInfo::Mount(mount) = pages
            .get_mount_point_info(self.id, None)
            .map_err(page_error)?
        {
            self.mp_array.push(mount.mp_var.clone());
            self.id = mount.mount_pid;
        }
        if self.rl_uid_register.is_none() {
            let mut register = Vec::new();
            let mut mp: Vec<String> = Vec::new();
            for page in &local_root_line {
                if field(page, "_MP_PARAM").truthy() && field(page, "_MOUNT_OL").truthy() {
                    mp.push(field(page, "_MP_PARAM").to_php_string());
                }
                register.push(format!(
                    "ITEM:{}{}",
                    field(page, "uid").to_php_string(),
                    if mp.is_empty() {
                        String::new()
                    } else {
                        format!(":{}", mp.join(","))
                    }
                ));
                if field(page, "_MP_PARAM").truthy() && !field(page, "_MOUNT_OL").truthy() {
                    mp.push(field(page, "_MP_PARAM").to_php_string());
                }
            }
            self.rl_uid_register = Some(register);
        }
        let mut directory_level = 0;
        if conf_string(&self.conf, "special") == "directory" {
            let special = conf_array(&self.conf, "special.")
                .cloned()
                .unwrap_or_default();
            let mut value = renderer.std_wrap_value("value", &special, Value::Null)?;
            if value == Value::from("") {
                value = Value::Int(renderer.request.page.id);
            }
            let list = value.to_php_string();
            directory_level = local_root_line
                .iter()
                .position(|page| {
                    crate::utility::in_list(&list, &field(page, "uid").to_php_string())
                })
                .unwrap_or(0) as i64;
        }
        let start_level = if directory_level != 0 {
            directory_level
        } else {
            self.entry_level
        };
        let current_level = start_level + self.menu_number;
        match local_root_line.get(current_level as usize) {
            Some(page) => {
                let mut next = self.mp_array.clone();
                if next.is_empty()
                    && !field(page, "_MOUNT_OL").truthy()
                    && current_level > 0
                    && let Some(parent) = local_root_line.get(current_level as usize - 1)
                    && parent.contains_key("_MP_PARAM")
                {
                    next.push(field(parent, "_MP_PARAM").to_php_string());
                }
                if field(page, "_MOUNT_OL").truthy() {
                    next.push(field(page, "_MP_PARAM").to_php_string());
                }
                let uid = page
                    .get("uid")
                    .map_or("0".to_string(), Value::to_php_string);
                self.next_active = if next.is_empty() {
                    uid
                } else {
                    format!("{uid}:{}", next.join(","))
                };
            }
            None => self.next_active = String::new(),
        }
        Ok(true)
    }

    /// `makeMenu()`.
    pub(crate) fn make_menu(
        &mut self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
    ) -> Result<(), Error> {
        if self.id == 0 {
            return Ok(());
        }
        if conf_truthy(&self.mconf, "showAccessRestrictedPages") {
            self.disable_group_access_check = true;
        }
        let mut items = self.prepare_menu_items(renderer, services)?;
        let either = |key: &str| -> Value {
            let local = conf_value(&self.mconf, key);
            if local.truthy() {
                local
            } else {
                let global = conf_value(&self.conf, key);
                if global.is_null() {
                    Value::Int(0)
                } else {
                    global
                }
            }
        };
        let mut min_items = either("minItems").to_int();
        let mut max_items = either("maxItems").to_int();
        let mut begin = renderer.calc(&either("begin").to_php_string())?;
        let configuration = |key: &str| {
            conf_array(&self.mconf, key)
                .or_else(|| conf_array(&self.conf, key))
                .cloned()
        };
        if let Some(properties) = configuration("minItems.") {
            min_items =
                Value::from(renderer.std_wrap_internal(min_items.to_string(), Some(&properties))?)
                    .to_int();
        }
        if let Some(properties) = configuration("maxItems.") {
            max_items =
                Value::from(renderer.std_wrap_internal(max_items.to_string(), Some(&properties))?)
                    .to_int();
        }
        if let Some(properties) = configuration("begin.") {
            begin = Value::from(renderer.std_wrap_internal(begin.to_string(), Some(&properties))?)
                .to_int();
        }
        for item in &mut items {
            let spacer = truthy(item, "isSpacer")
                || int(item, "doktype") == DOKTYPE_SPACER
                || string(item, "ITEM_STATE") == "SPC";
            item.insert("isSpacer".into(), Field::Bool(spacer));
        }
        let items = self.remove_inaccessible_pages(renderer, services, items)?;
        self.menu_arr = Vec::new();
        let mut counted = 0;
        for item in items {
            counted += 1;
            if begin <= counted {
                self.menu_arr.push(item);
                if max_items != 0 && self.menu_arr.len() as i64 >= max_items {
                    break;
                }
            }
        }
        while (self.menu_arr.len() as i64) < min_items {
            let mut filler = Record::new();
            filler.insert("title".into(), Field::Text("...".into()));
            filler.insert("uid".into(), Field::Int(renderer.request.page.id));
            self.menu_arr.push(filler);
        }
        if conf_truthy(&self.mconf, "itemArrayProcFunc") {
            return Err(Error::unsupported("menu itemArrayProcFunc"));
        }
        renderer.request.register_stack.current_mut().insert(
            "count_menuItems".into(),
            Value::Int(self.menu_arr.len() as i64),
        );
        self.generate(renderer, services)?;
        if conf_truthy(&self.mconf, "showAccessRestrictedPages") {
            self.disable_group_access_check = false;
        }
        Ok(())
    }

    /// `generate()` with `processItemStates()`.
    fn generate(
        &mut self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
    ) -> Result<(), Error> {
        let count = self.menu_arr.len();
        if count == 0 {
            self.result = Vec::new();
            return Ok(());
        }
        let no = conf_array(&self.mconf, "NO.").cloned().unwrap_or_default();
        let mut configurations = explode_option_split(&no, count);
        for state in CUSTOM_ITEM_STATES {
            if !conf_truthy(&self.mconf, state) {
                continue;
            }
            let mut custom: Option<Vec<TypoScriptArray>> = None;
            for key in 0..count {
                if self.is_item_state(renderer, services, state, key)? {
                    let custom = custom.get_or_insert_with(|| {
                        explode_option_split(
                            &conf_array(&self.mconf, &format!("{state}."))
                                .cloned()
                                .unwrap_or_default(),
                            count,
                        )
                    });
                    configurations[key] = custom[key].clone();
                }
            }
        }
        self.result = configurations;
        Ok(())
    }

    /// `removeInaccessiblePages()` with `filterMenuPages()`.
    fn remove_inaccessible_pages(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        pages: Vec<Record>,
    ) -> Result<Vec<Record>, Error> {
        let banned = self.banned_uids(renderer)?;
        let repository = services.page_repository();
        let mut filtered = Vec::new();
        for page in &pages {
            let spacer = int(page, "doktype") == DOKTYPE_SPACER || truthy(page, "isSpacer");
            let mut page = page.clone();
            if self.filter_menu_page(services, &repository, &mut page, &banned, spacer)? {
                filtered.push(page);
            }
        }
        let event = services.context.events.dispatch(|| FilterMenuItemsEvent {
            all_menu_items: pages,
            filtered_menu_items: filtered.clone(),
            menu_configuration: self.mconf.clone(),
            item_configuration: self.conf.clone(),
            banned_menu_items: banned,
            excluded_doktypes: self.excluded_doktypes.clone(),
            site: services.site.clone(),
            context: services.context.clone(),
            current_page: services.page.page_record.clone(),
        });
        let event = event.map_err(listener_error)?;
        Ok(event.map_or(filtered, |event| event.filtered_menu_items))
    }

    /// `filterMenuPages()`.
    fn filter_menu_page(
        &self,
        services: &Services,
        repository: &PageRepository<'_>,
        page: &mut Record,
        banned: &[i64],
        spacer: bool,
    ) -> Result<bool, Error> {
        if truthy(page, "_SAFE") {
            return Ok(true);
        }
        if !conf_truthy(&self.mconf, "SPC") && spacer {
            return Ok(false);
        }
        if self.excluded_doktypes.contains(&int(page, "doktype")) {
            return Ok(false);
        }
        if int(page, "_LOCALIZED_UID") > 0 && banned.contains(&int(page, "_LOCALIZED_UID")) {
            return Ok(false);
        }
        if banned.contains(&int(page, "uid")) {
            return Ok(false);
        }
        if truthy(page, "nav_hide") && !self.include_not_in_menu {
            return Ok(false);
        }
        if !repository.is_page_suitable_for_language(page, &services.context.language) {
            return Ok(false);
        }
        let language = &services.context.language;
        let hides_untranslated = || {
            let is_flagged = int(page, "l18n_cfg") & 2 != 0;
            services.globals.hide_pages_if_not_translated_by_default ^ is_flagged
        };
        if language.id > 0
            && conf_truthy(&self.conf, "protectLvar")
            && (conf_string(&self.conf, "protectLvar") == "all" || hides_untranslated())
        {
            let uid = PageInput::Uid(int(page, "uid"));
            let translation = repository.get_page_overlay(uid, Some(language));
            if translation.map_err(page_error)?.is_empty() {
                let default = Field::Text("0".into());
                page.insert("_REQUESTED_OVERLAY_LANGUAGE".into(), default);
            }
        }
        Ok(true)
    }

    /// `prepareMenuItems()`.
    fn prepare_menu_items(
        &mut self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
    ) -> Result<Vec<Record>, Error> {
        let sorting =
            typo3_core::php::trim(&conf_string(&self.mconf, "alternativeSortingField")).to_string();
        let sorting = if sorting.is_empty() || sorting == "0" {
            "sorting".to_string()
        } else {
            sorting
        };
        let mut additional_where = renderer
            .std_wrap_value("additionalWhere", &self.mconf, Value::from(""))?
            .to_php_string();
        additional_where.push_str(&self.doktype_exclude_where());
        let special = conf_string(&self.conf, "special");
        let items = if self.menu_number == 1 && Value::from(special.as_str()).truthy() {
            let special_conf = conf_array(&self.conf, "special.")
                .cloned()
                .unwrap_or_default();
            let value = renderer
                .std_wrap_value("value", &special_conf, Value::Null)?
                .to_php_string();
            let items = match special.as_str() {
                "language" => self.items_for_language_menu(renderer, services, &value)?,
                "directory" => {
                    self.items_for_directory_menu(renderer, services, &value, &sorting)?
                }
                "list" => self.items_for_list_menu(services, &value)?,
                "updated" => self.items_for_updated_menu(renderer, services, &value)?,
                "keywords" => self.items_for_keywords_menu(renderer, services, &value)?,
                "rootline" => self.items_for_rootline_menu(renderer, services)?,
                "browse" => self.items_for_browse_menu(
                    renderer,
                    services,
                    &value,
                    &sorting,
                    &additional_where,
                )?,
                "categories" => crate::menu::categories::collect_pages(
                    renderer,
                    services,
                    &value,
                    &special_conf,
                    self,
                )?,
                "userfunction" => return Err(Error::unsupported("HMENU special = userfunction")),
                _ => Vec::new(),
            };
            if conf_truthy(&self.mconf, "sectionIndex") {
                let mut sections: IndexMap<String, Record> = IndexMap::new();
                for page in &items {
                    for (key, section) in
                        self.section_index(renderer, services, &sorting, int(page, "uid"))?
                    {
                        sections.entry(key).or_insert(section);
                    }
                }
                sections.into_values().collect()
            } else {
                items
            }
        } else if !self.alternative_menu_temp_array.is_empty() {
            self.alternative_menu_temp_array.clone()
        } else if conf_truthy(&self.mconf, "sectionIndex") {
            self.section_index(renderer, services, &sorting, 0)?
                .into_values()
                .collect()
        } else {
            let decision = services
                .menu_cache
                .borrow()
                .get(&self.submenu_decision_key(self.id))
                .copied();
            if decision.is_none_or(|has| has) {
                services
                    .page_repository()
                    .get_menu(
                        &[self.id],
                        "*",
                        &sorting,
                        &additional_where,
                        true,
                        self.disable_group_access_check,
                    )
                    .map_err(page_error)?
                    .into_values()
                    .collect()
            } else {
                Vec::new()
            }
        };
        Ok(items)
    }

    /// `prepareMenuItemsForLanguageMenu()`.
    fn items_for_language_menu(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        value: &str,
    ) -> Result<Vec<Record>, Error> {
        let page_record = &services.page.page_record;
        let current = match page_record.get("_TRANSLATION_SOURCE") {
            Some(Field::Page(source)) => page_to_array_with_system(source),
            _ => page_record.clone(),
        };
        let site = services
            .site
            .as_ref()
            .ok_or_else(|| Error::type_error("getLanguages() on null"))?;
        let languages: IndexMap<i64, typo3_site::SiteLanguage> = site
            .enabled_languages()
            .map(|language| (language.language_id, language.clone()))
            .collect();
        let items: Vec<i64> = if value == "auto" {
            languages.keys().copied().collect()
        } else {
            int_explode(value)
        };
        renderer.request.register_stack.current_mut().insert(
            "languages_HMENU".into(),
            Value::from(
                items
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            ),
        );
        let current_language = services.context.language.id;
        let l18n_cfg = int(&current, "l18n_cfg");
        let hide_if_not_translated =
            services.globals.hide_pages_if_not_translated_by_default ^ (l18n_cfg & 2 != 0);
        let hidden_in_default = l18n_cfg & 1 != 0;
        let special = conf_array(&self.conf, "special.")
            .cloned()
            .unwrap_or_default();
        let mut menu_items = Vec::new();
        for language_id in items {
            let translation = if language_id != 0 {
                let Some(language) = languages.get(&language_id) else {
                    continue;
                };
                let aspect = typo3_routing::language_aspect(language);
                let repository = services.page_repository_for_language(aspect.clone());
                let overlay = repository
                    .get_page_overlay(
                        typo3_page::PageInput::Record(current.clone()),
                        Some(&aspect),
                    )
                    .map_err(page_error)?;
                if !overlay.is_empty() && !overlay.contains_key("_LOCALIZED_UID") {
                    Record::new()
                } else {
                    overlay
                }
            } else {
                Record::new()
            };
            let unavailable =
                (hide_if_not_translated && language_id != 0 && translation.is_empty())
                    || (hidden_in_default && (language_id == 0 || translation.is_empty()))
                    || (!conf_truthy(&special, "normalWhenNoLanguage")
                        && language_id != 0
                        && translation.is_empty());
            let state = match (unavailable, current_language == language_id) {
                (true, true) => "USERDEF2",
                (true, false) => "USERDEF1",
                (false, true) => "ACT",
                (false, false) => "NO",
            };
            let mut item = current.clone();
            for (key, value) in translation {
                item.insert(key, value);
            }
            item.insert(
                "_REQUESTED_OVERLAY_LANGUAGE".into(),
                Field::Int(language_id),
            );
            item.insert("ITEM_STATE".into(), Field::Text(state.into()));
            let add_query_string = match self.conf.get("addQueryString") {
                Some(ArrayValue::Value(value)) => Field::Text(value.clone()),
                Some(ArrayValue::Array(_)) => Field::Text("Array".into()),
                None => Field::Bool(false),
            };
            item.insert("_ADD_GETVARS".into(), add_query_string);
            item.insert("_SAFE".into(), Field::Bool(true));
            menu_items.push(item);
        }
        Ok(menu_items)
    }

    /// `prepareMenuItemsForDirectoryMenu()`.
    fn items_for_directory_menu(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        value: &str,
        sorting: &str,
    ) -> Result<Vec<Record>, Error> {
        let value = if value.is_empty() {
            renderer.request.page.id.to_string()
        } else {
            value.to_string()
        };
        self.check_mount_point_maps(renderer)?;
        let repository = services.page_repository();
        let mut items = Vec::new();
        for mut id in int_explode(&value) {
            let mut mp = String::new();
            if let MountPointInfo::Mount(mount) = repository
                .get_mount_point_info(id, None)
                .map_err(page_error)?
            {
                mp = mount.mp_var.clone();
                id = mount.mount_pid;
            }
            if !self.is_root_line_accessible(services, id)? {
                continue;
            }
            let subpages = repository
                .get_menu(
                    &[id],
                    "*",
                    sorting,
                    "",
                    true,
                    self.disable_group_access_check,
                )
                .map_err(page_error)?;
            for (_, mut row) in subpages {
                if !mp.is_empty() {
                    let own = string(&row, "_MP_PARAM");
                    row.insert(
                        "_MP_PARAM".into(),
                        Field::Text(if own.is_empty() || own == "0" {
                            mp.clone()
                        } else {
                            format!("{mp},{own}")
                        }),
                    );
                }
                items.push(row);
            }
        }
        Ok(items)
    }

    /// `getMountPointParameterFromRootPointMaps()` is only empty without `MP_defaults` and
    /// `MP_mapRootPoints`.
    fn check_mount_point_maps(&self, renderer: &ContentObjectRenderer<'_>) -> Result<(), Error> {
        let config = &renderer.request.config;
        if conf_truthy(config, "MP_defaults") || conf_truthy(config, "MP_mapRootPoints") {
            return Err(Error::unsupported(
                "config.MP_defaults and config.MP_mapRootPoints",
            ));
        }
        Ok(())
    }

    /// `isRootLineAccessible()`.
    fn is_root_line_accessible(&self, services: &Services, page_id: i64) -> Result<bool, Error> {
        let root_line = typo3_page::RootlineUtility::new(
            page_id,
            "",
            &services.connection,
            &services.tca,
            services.context.clone(),
            services.globals,
        )
        .and_then(|utility| utility.get());
        let root_line = match root_line {
            Ok(root_line) => root_line,
            Err(error) if matches!(error.code, 1343464101 | 1721913589) => return Ok(true),
            Err(error) => return Err(page_error(error)),
        };
        let repository = services.page_repository();
        for mut page in root_line {
            if self.disable_group_access_check {
                page.shift_remove("fe_group");
            }
            if !repository.access_granted_for_page_in_root_line(&page) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `prepareMenuItemsForListMenu()`.
    fn items_for_list_menu(&self, services: &Services, value: &str) -> Result<Vec<Record>, Error> {
        let value = if value.is_empty() {
            self.id.to_string()
        } else {
            value.to_string()
        };
        let ids = int_explode(&value);
        let disable = conf_truthy(&self.mconf, "showAccessRestrictedPages");
        let repository = services.page_repository();
        let records = repository
            .get_menu_for_pages(&ids, "*", "sorting", "", true, disable)
            .map_err(page_error)?;
        // array_replace(array_flip(array_intersect($pageIds, array_keys($records))), $records)
        let mut ordered: IndexMap<i64, Option<Record>> = IndexMap::new();
        for id in &ids {
            if records.contains_key(id) && !ordered.contains_key(id) {
                ordered.insert(*id, None);
            }
        }
        for (id, record) in records {
            ordered.insert(id, Some(record));
        }
        let mut items = Vec::new();
        for (_, row) in ordered {
            let Some(mut row) = row else {
                continue;
            };
            let page_id = int(&row, "uid");
            if let MountPointInfo::Mount(mount) = repository
                .get_mount_point_info(page_id, Some(&row))
                .map_err(page_error)?
                && mount.overlay.is_truthy()
            {
                let mounted = repository
                    .get_page(mount.mount_pid, disable)
                    .map_err(page_error)?;
                if mounted.is_empty() {
                    continue;
                }
                row = mounted;
                row.insert("_MP_PARAM".into(), Field::Text(mount.mp_var.clone()));
            }
            items.push(row);
        }
        Ok(items)
    }

    /// `prepareMenuItemsForUpdatedMenu()`.
    fn items_for_updated_menu(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        value: &str,
    ) -> Result<Vec<Record>, Error> {
        let value = if value.is_empty() {
            renderer.request.page.id.to_string()
        } else {
            value.to_string()
        };
        let special = conf_array(&self.conf, "special.")
            .cloned()
            .unwrap_or_default();
        let depth = match special.get("depth") {
            Some(ArrayValue::Value(depth)) if crate::utility::str_is_integer(depth) => {
                crate::php::string_to_int(depth).clamp(1, 20)
            }
            _ => 20,
        };
        let mut limit = crate::php::string_to_int(&conf_string(&special, "limit")).clamp(0, 100);
        let max_age = renderer.calc(&conf_string(&special, "maxAge"))?;
        if limit == 0 {
            limit = 10;
        }
        let begin_at_level =
            crate::php::string_to_int(&conf_string(&special, "beginAtLevel")).clamp(0, 100);
        let repository = services.page_repository();
        let mut page_ids = Vec::new();
        for id in int_explode(&value) {
            if begin_at_level == 0 {
                page_ids.push(id);
            }
            page_ids.extend(
                repository
                    .get_descendant_page_ids_recursive(
                        id,
                        depth - 1 + begin_at_level,
                        begin_at_level - 1,
                        &[],
                        false,
                    )
                    .map_err(page_error)?,
            );
        }
        let sort_field = mode_field(&conf_string(&special, "mode"));
        let connection = &services.connection;
        let mut extra = String::new();
        if !self.include_not_in_menu {
            extra.push_str(" AND pages.nav_hide=0");
        }
        extra.push_str(&self.doktype_exclude_where());
        if conf_truthy(&special, "excludeNoSearchPages") {
            extra.push_str(&format!(
                " AND {}={}",
                connection.quote_identifier("pages.no_search"),
                connection.quote("0")
            ));
        }
        if max_age > 0 {
            extra.push_str(&format!(
                " AND {}>{}",
                connection.quote_identifier(sort_field),
                connection.quote(&(services.globals.sim_access_time - max_age).to_string())
            ));
        }
        let extra = format!(
            "{}>={}{extra}",
            connection.quote_identifier(sort_field),
            connection.quote("0")
        );
        let alternative = conf_string(&self.mconf, "alternativeSortingField");
        let sorting = if alternative.is_empty() || alternative == "0" {
            format!("{sort_field} DESC")
        } else {
            alternative
        };
        let records = repository
            .get_menu_for_pages(
                &page_ids,
                "*",
                &sorting,
                &extra,
                true,
                self.disable_group_access_check,
            )
            .map_err(page_error)?;
        Ok(records.into_values().take(limit as usize).collect())
    }

    /// `prepareMenuItemsForKeywordsMenu()`.
    fn items_for_keywords_menu(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        value: &str,
    ) -> Result<Vec<Record>, Error> {
        let special = conf_array(&self.conf, "special.")
            .cloned()
            .unwrap_or_default();
        let mut special_value = int_explode(value).first().copied().unwrap_or(0);
        if special_value == 0 {
            special_value = renderer.request.page.id;
        }
        let repository = services.page_repository();
        let keywords =
            if conf_truthy(&special, "setKeywords") || conf_truthy(&special, "setKeywords.") {
                renderer
                    .std_wrap_value("setKeywords", &special, Value::from(""))?
                    .to_php_string()
            } else {
                let page = repository
                    .get_page(special_value, false)
                    .map_err(page_error)?;
                let source = conf_array(&special, "keywordsField.")
                    .map(|c| conf_string(c, "sourceField"))
                    .filter(|s| !s.is_empty() && s != "0")
                    .unwrap_or_else(|| "keywords".to_string());
                typo3_core::php::trim(&renderer.keywords(&string(&page, &source))).to_string()
            };
        let sort_field = mode_field(&conf_string(&special, "mode"));
        let depth = match special.get("depth") {
            Some(ArrayValue::Value(depth)) if crate::utility::str_is_integer(depth) => {
                crate::php::string_to_int(depth).clamp(0, 20)
            }
            _ => 20,
        };
        let limit = crate::php::string_to_int(&conf_string(&special, "limit")).clamp(0, 100);
        let entry_level = renderer
            .std_wrap_value("entryLevel", &special, Value::from(""))?
            .to_int();
        let local_root_line = &renderer.request.page.local_root_line;
        let level = get_key(entry_level, local_root_line.len());
        let start = local_root_line
            .get(&level.to_string())
            .and_then(Value::as_array)
            .and_then(|page| page.get("uid"))
            .map_or(0, Value::to_int);
        let field = conf_string(&special, "keywordsField");
        let field = if Value::from(field.as_str()).truthy() {
            typo3_core::php::trim(&field)
                .split(' ')
                .next()
                .unwrap_or("")
                .to_string()
        } else {
            "keywords".to_string()
        };
        let mut items = Vec::new();
        if !Value::from(keywords.as_str()).truthy() || start == 0 {
            return Ok(items);
        }
        let begin = crate::php::string_to_int(&conf_string(&special, "beginAtLevel")).clamp(0, 100);
        let mut ids = vec![start];
        ids.extend(
            repository
                .get_descendant_page_ids_recursive(start, depth - 1 + begin, begin - 1, &[], false)
                .map_err(page_error)?,
        );
        let connection = &services.connection;
        let quote = |identifier: &str| connection.quote_identifier(identifier);
        let mut conditions = vec![
            format!(
                "{} IN ({})",
                quote("uid"),
                ids.iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            format!("{} <> {special_value}", quote("uid")),
        ];
        let words: Vec<String> = typo3_core::php::trim_explode(",", &keywords, true)
            .into_iter()
            .map(|word| {
                let escaped = word
                    .replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_");
                let pattern = connection.quote(&format!("%{escaped}%"));
                connection.expr().like(&field, pattern)
            })
            .collect();
        if !words.is_empty() {
            conditions.push(format!("({})", words.join(" OR ")));
        }
        if !self.excluded_doktypes.is_empty() {
            conditions.push(format!(
                "{} NOT IN ({})",
                quote("pages.doktype"),
                self.excluded_doktypes
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !self.include_not_in_menu {
            conditions.push(format!("{} = 0", quote("pages.nav_hide")));
        }
        if conf_truthy(&special, "excludeNoSearchPages") {
            conditions.push(format!("{} = 0", quote("pages.no_search")));
        }
        let restrictions = repository.frontend_restrictions();
        let mut query =
            typo3_database::QueryBuilder::new(&services.connection, &services.tca, restrictions);
        query.select(&["*"]).from("pages", None);
        for condition in conditions {
            query.and_where(condition);
        }
        if limit > 0 {
            query.set_max_results(limit as u64);
        }
        let alternative = conf_string(&self.mconf, "alternativeSortingField");
        if alternative.is_empty() || alternative == "0" {
            query.order_by(sort_field, typo3_database::Order::Desc);
        } else {
            query.order_by(&alternative, typo3_database::Order::Asc);
        }
        for row in query.fetch_all().map_err(crate::services::database_error)? {
            let mut row = Some(typo3_page::from_row(row));
            repository
                .version_ol("pages", &mut row, true, false)
                .map_err(page_error)?;
            if let Some(row) = row {
                let overlay = repository
                    .get_page_overlay(typo3_page::PageInput::Record(row), None)
                    .map_err(page_error)?;
                items.push(overlay);
            }
        }
        Ok(items)
    }

    /// `prepareMenuItemsForRootlineMenu()`.
    fn items_for_rootline_menu(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
    ) -> Result<Vec<Record>, Error> {
        let special = conf_array(&self.conf, "special.")
            .cloned()
            .unwrap_or_default();
        let range = renderer
            .std_wrap_value("range", &special, Value::from(""))?
            .to_php_string();
        let parts: Vec<&str> = range.split('|').collect();
        let begin = crate::php::string_to_int(parts[0]);
        let end = match parts.get(1) {
            Some(end) if crate::utility::str_is_integer(end) => crate::php::string_to_int(end),
            _ => -1,
        };
        let local_root_line: Vec<crate::Array> = renderer
            .request
            .page
            .local_root_line
            .values()
            .map(|page| page.as_array().cloned().unwrap_or_default())
            .collect();
        let begin_key = get_key(begin, local_root_line.len());
        let mut end_key = get_key(end, local_root_line.len());
        if end_key < begin_key {
            end_key = begin_key;
        }
        let repository = services.page_repository();
        let targets = conf_array(&special, "targets.")
            .cloned()
            .unwrap_or_default();
        let mut mp: Vec<String> = Vec::new();
        let mut items: IndexMap<i64, Record> = IndexMap::new();
        for (key, page) in local_root_line.iter().enumerate() {
            let key = key as i64;
            let field = |name: &str| page.get(name).cloned().unwrap_or(Value::Null);
            if field("_MP_PARAM").truthy() && field("_MOUNT_OL").truthy() {
                mp.push(field("_MP_PARAM").to_php_string());
            }
            if key >= begin_key && key <= end_key {
                let mut record = repository
                    .get_page(field("uid").to_int(), false)
                    .map_err(page_error)?;
                if !record.is_empty() {
                    if !truthy(&record, "target") {
                        record.insert(
                            "target".into(),
                            Field::Text(conf_string(&targets, &key.to_string())),
                        );
                        record.insert("_MP_PARAM".into(), Field::Text(mp.join(",")));
                    }
                    items.insert(key, record);
                }
            }
            if field("_MP_PARAM").truthy() && !field("_MOUNT_OL").truthy() {
                mp.push(field("_MP_PARAM").to_php_string());
            }
        }
        let mut items: Vec<Record> = items.into_values().collect();
        if conf_truthy(&special, "reverseOrder") {
            items.reverse();
        }
        Ok(items)
    }

    /// `prepareMenuItemsForBrowseMenu()`.
    fn items_for_browse_menu(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        value: &str,
        sorting: &str,
        additional_where: &str,
    ) -> Result<Vec<Record>, Error> {
        let special = conf_array(&self.conf, "special.")
            .cloned()
            .unwrap_or_default();
        let mut special_value = int_explode(value).first().copied().unwrap_or(0);
        if special_value == 0 {
            special_value = renderer
                .request
                .page
                .page_record
                .get("uid")
                .map_or(0, Value::to_int);
        }
        let root_uid = renderer
            .request
            .page
            .local_root_line
            .get("0")
            .and_then(Value::as_array)
            .and_then(|page| page.get("uid"))
            .map(Value::to_int);
        let mut items = Vec::new();
        if Some(special_value) == root_uid {
            return Ok(items);
        }
        let repository = services.page_repository();
        let disable = self.disable_group_access_check;
        let mut records: IndexMap<&str, Record> = IndexMap::new();
        let pid = repository
            .get_page(special_value, disable)
            .map_err(page_error)?
            .get("pid")
            .map(Field::as_int);
        if let Some(pid) = pid.filter(|pid| *pid != 0) {
            records.insert("up", repository.get_page(pid, disable).map_err(page_error)?);
        }
        let up_pid = records.get("up").map_or(0, |up| int(up, "pid"));
        if up_pid != 0 && pid != root_uid {
            records.insert(
                "index",
                repository.get_page(up_pid, false).map_err(page_error)?,
            );
        }
        let mut where_ = additional_where.to_string();
        if !self.include_not_in_menu {
            where_.push_str(" AND pages.nav_hide=0");
        }
        where_.push_str(&self.doktype_exclude_where());
        if conf_truthy(&special, "excludeNoSearchPages") {
            where_.push_str(" AND pages.no_search=0");
        }
        let menu_of = |this: &Self,
                       renderer: &mut ContentObjectRenderer<'_>,
                       id: i64|
         -> Result<Vec<Record>, Error> {
            let pages = repository
                .get_menu(&[id], "*", sorting, &where_, true, disable)
                .map_err(page_error)?
                .into_values()
                .collect();
            this.remove_inaccessible_pages(renderer, services, pages)
        };
        let siblings = match pid.filter(|pid| *pid != 0) {
            Some(pid) => menu_of(self, renderer, pid)?,
            None => Vec::new(),
        };
        let mut next_active = false;
        let mut last: Option<usize> = None;
        for (index, page) in siblings.iter().enumerate() {
            if next_active {
                records.insert("next", page.clone());
                next_active = false;
            }
            if int(page, "uid") == special_value {
                if let Some(last) = last {
                    records.insert("prev", siblings[last].clone());
                }
                next_active = true;
            }
            last = Some(index);
        }
        if let Some(first) = siblings.first() {
            records.insert("first", first.clone());
        }
        if let Some(last) = siblings.last() {
            records.insert("last", last.clone());
        }
        if let Some(index) = records
            .get("index")
            .map(|index| int(index, "uid"))
            .filter(|uid| *uid != 0)
        {
            let sections = menu_of(self, renderer, index)?;
            let mut next_active = false;
            let mut last: Option<usize> = None;
            for (position, section) in sections.iter().enumerate() {
                if next_active {
                    let pages = menu_of(self, renderer, int(section, "uid"))?;
                    if let (Some(first), Some(last_page)) = (pages.first(), pages.last()) {
                        records.insert("nextsection", first.clone());
                        records.insert("nextsection_last", last_page.clone());
                        next_active = false;
                    }
                }
                if Some(int(section, "uid")) == pid {
                    if let Some(last) = last {
                        let pages = menu_of(self, renderer, int(&sections[last], "uid"))?;
                        if let (Some(first), Some(last_page)) = (pages.first(), pages.last()) {
                            records.insert("prevsection", first.clone());
                            records.insert("prevsection_last", last_page.clone());
                        }
                    }
                    next_active = true;
                }
                last = Some(position);
            }
        }
        let items_conf = conf_array(&special, "items.").cloned().unwrap_or_default();
        if conf_truthy(&items_conf, "prevnextToSection") {
            if !records.contains_key("prev")
                && let Some(page) = records.get("prevsection_last").cloned()
            {
                records.insert("prev", page);
            }
            if !records.contains_key("next")
                && let Some(page) = records.get("nextsection").cloned()
            {
                records.insert("next", page);
            }
        }
        let list = match special.get("items") {
            Some(ArrayValue::Value(items)) => items.clone(),
            _ => "index|up|next|prev".to_string(),
        };
        let mut owned: IndexMap<String, Record> = records
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect();
        for item in list.split('|') {
            let item = typo3_core::php::trim(item).to_ascii_lowercase();
            let item_conf = conf_array(&special, &format!("{item}."))
                .cloned()
                .unwrap_or_default();
            let uid = crate::php::string_to_int(&conf_string(&item_conf, "uid"));
            if uid != 0 {
                owned.insert(
                    item.clone(),
                    repository.get_page(uid, disable).map_err(page_error)?,
                );
            }
            let Some(mut record) = owned.get(&item).cloned() else {
                continue;
            };
            record.insert("ITEM_STATE".into(), Field::Text(item.clone()));
            if conf_truthy(&item_conf, "target") {
                record.insert(
                    "target".into(),
                    Field::Text(conf_string(&item_conf, "target")),
                );
            }
            if let Some(fields) = conf_array(&item_conf, "fields.") {
                for (key, value) in fields {
                    if let ArrayValue::Value(value) = value {
                        record.insert(key.clone(), Field::Text(value.clone()));
                    }
                }
            }
            items.push(record);
        }
        Ok(items)
    }

    /// `sectionIndex()`.
    fn section_index(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        sorting: &str,
        pid: i64,
    ) -> Result<IndexMap<String, Record>, Error> {
        let pid = if pid != 0 { pid } else { self.id };
        let repository = services.page_repository();
        let base = repository.get_page(pid, false).map_err(page_error)?;
        let mut result = IndexMap::new();
        if base.is_empty() {
            return Ok(result);
        }
        let section_conf = conf_array(&self.mconf, "sectionIndex.")
            .cloned()
            .unwrap_or_default();
        let use_col_pos = renderer
            .std_wrap_value("useColPos", &section_conf, Value::Int(0))?
            .to_int();
        let mut select = TypoScriptArray::new();
        select.insert("pidInList".into(), ArrayValue::Value(pid.to_string()));
        select.insert("orderBy".into(), ArrayValue::Value(sorting.to_string()));
        select.insert(
            "languageField".into(),
            ArrayValue::Value("sys_language_uid".into()),
        );
        let where_ = if use_col_pos >= 0 {
            format!(
                "{} = {use_col_pos}",
                services.connection.quote_identifier("colPos")
            )
        } else {
            String::new()
        };
        select.insert("where".into(), ArrayValue::Value(where_));
        if truthy(&base, "content_from_pid") {
            select.insert(
                "pidInList".into(),
                ArrayValue::Value(string(&base, "content_from_pid")),
            );
        }
        let rows = renderer.exec_get_query(services, "tt_content", &select)?;
        let aspect = &services.context.language;
        let section_type = conf_string(&section_conf, "type");
        for row in rows {
            let mut row = Some(row);
            repository
                .version_ol("tt_content", &mut row, false, false)
                .map_err(page_error)?;
            let Some(mut row) = row else {
                continue;
            };
            if aspect.do_overlays() && int(&base, "sys_language_uid") > 0 {
                let language = int(&base, "sys_language_uid");
                let overlay = LanguageAspect {
                    id: language,
                    content_id: Some(language),
                    overlay_type: aspect.overlay_type,
                    ..LanguageAspect::default()
                };
                match repository
                    .get_language_overlay("tt_content", row, Some(&overlay))
                    .map_err(page_error)?
                {
                    Some(overlaid) => row = overlaid,
                    None => continue,
                }
            }
            if section_type != "all" {
                let include = int(&row, "sectionIndex") >= 1;
                let header_check = section_type == "header";
                let valid_header = (int(&row, "header_layout") != 100
                    || conf_truthy(&section_conf, "includeHiddenHeaders"))
                    && !typo3_core::php::trim(&string(&row, "header")).is_empty();
                if !include || (header_check && !valid_header) {
                    continue;
                }
            }
            let uid = string(&row, "uid");
            let mut section = base.clone();
            let take = |name: &str| row.get(name).cloned().unwrap_or(Field::Text(String::new()));
            section.insert("title".into(), take("header"));
            section.insert("nav_title".into(), take("header"));
            section.insert("nav_hide".into(), Field::Int(0));
            for name in [
                "subtitle",
                "starttime",
                "endtime",
                "fe_group",
                "media",
                "header_layout",
                "bodytext",
                "image",
            ] {
                let source = if name == "subtitle" {
                    "subheader"
                } else {
                    name
                };
                section.insert(name.into(), take(source));
            }
            section.insert(
                "sectionIndex_uid".into(),
                row.get("uid").cloned().unwrap_or(Field::Null),
            );
            result.insert(uid, section);
        }
        Ok(result)
    }

    fn doktype_exclude_where(&self) -> String {
        if self.excluded_doktypes.is_empty() {
            return String::new();
        }
        format!(
            " AND pages.doktype NOT IN ({})",
            self.excluded_doktypes
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        )
    }

    /// `getBannedUids()`.
    fn banned_uids(&self, renderer: &mut ContentObjectRenderer<'_>) -> Result<Vec<i64>, Error> {
        let list = renderer
            .std_wrap_value("excludeUidList", &self.conf, Value::from(""))?
            .to_php_string();
        if typo3_core::php::trim(&list).is_empty() {
            return Ok(Vec::new());
        }
        let current = renderer
            .request
            .page
            .page_record
            .get("uid")
            .map(Value::to_php_string)
            .unwrap_or_default();
        Ok(int_explode(&list.replace("current", &current)))
    }

    fn submenu_decision_key(&self, uid: i64) -> String {
        format!(
            "menucontentobject-is-submenu-decision-{uid}-{}",
            i64::from(self.include_not_in_menu)
        )
    }

    /// `getMPvar()`.
    fn mp_var(&self, services: &Services, key: usize) -> String {
        if !services.globals.enable_mount_pids {
            return String::new();
        }
        let mut list = self.mp_array.clone();
        if let Some(param) = self.menu_arr.get(key).map(|item| string(item, "_MP_PARAM"))
            && Value::from(param.as_str()).truthy()
        {
            list.push(param);
        }
        list.join(",")
    }

    /// `isNext()`.
    fn is_next(&self, uid: i64, mp_var: &str) -> bool {
        if self.always_active_pid_list.contains(&uid) {
            return true;
        }
        let test = if mp_var.is_empty() {
            uid.to_string()
        } else {
            format!("{uid}:{mp_var}")
        };
        uid != 0 && test == self.next_active
    }

    fn register(&self) -> &[String] {
        self.rl_uid_register.as_deref().unwrap_or(&[])
    }

    /// `isActive()`.
    fn is_active(&self, services: &Services, page: &Record, mp_var: &str) -> bool {
        let uid = int(page, "uid");
        if self.always_active_pid_list.contains(&uid) {
            return true;
        }
        let test = |uid: i64| {
            if mp_var.is_empty() {
                format!("ITEM:{uid}")
            } else {
                format!("ITEM:{uid}:{mp_var}")
            }
        };
        if uid != 0 && self.register().contains(&test(uid)) {
            return true;
        }
        let repository = services.page_repository();
        match repository.resolve_shortcut_page(page, self.disable_group_access_check) {
            Ok(resolved) if resolved.contains_key("_SHORTCUT_ORIGINAL_PAGE_UID") => {
                let shortcut = int(&resolved, "uid");
                self.always_active_pid_list.contains(&shortcut)
                    || self.register().contains(&test(shortcut))
            }
            _ => false,
        }
    }

    /// `isCurrent()`.
    fn is_current(&self, services: &Services, page: &Record, mp_var: &str) -> bool {
        let test = |uid: String| {
            if mp_var.is_empty() {
                format!("ITEM:{uid}")
            } else {
                format!("ITEM:{uid}:{mp_var}")
            }
        };
        let last = self.register().last();
        let uid = page
            .get("uid")
            .map(Field::as_string)
            .unwrap_or_else(|| "0".into());
        if truthy(page, "uid") && last == Some(&test(uid)) {
            return true;
        }
        let repository = services.page_repository();
        match repository.resolve_shortcut_page(page, false) {
            Ok(resolved) if resolved.contains_key("_SHORTCUT_ORIGINAL_PAGE_UID") => {
                last == Some(&test(int(&resolved, "uid").to_string()))
            }
            _ => false,
        }
    }

    /// `isSubMenu()`.
    fn is_sub_menu(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        uid: i64,
    ) -> Result<bool, Error> {
        let key = self.submenu_decision_key(uid);
        if let Some(decision) = services.menu_cache.borrow().get(&key) {
            return Ok(*decision);
        }
        let repository = services.page_repository();
        let mut uid = uid;
        if let MountPointInfo::Mount(mount) = repository
            .get_mount_point_info(uid, None)
            .map_err(page_error)?
        {
            uid = mount.mount_pid;
        }
        let same_level: Vec<i64> = self.menu_arr.iter().map(|item| int(item, "uid")).collect();
        let next_level = repository
            .get_menu(
                &same_level,
                "*",
                "sorting",
                "",
                true,
                self.disable_group_access_check,
            )
            .map_err(page_error)?;
        let banned = self.banned_uids(renderer)?;
        let language = services.context.language.id;
        let mut has = false;
        for page in next_level.values() {
            let parent = page
                .get("_MOUNT_POINT_ORIGINAL_PAGE_PID")
                .map_or_else(|| int(page, "pid"), Field::as_int);
            if parent != uid {
                continue;
            }
            if self.excluded_doktypes.contains(&int(page, "doktype")) {
                continue;
            }
            if truthy(page, "nav_hide") && !self.include_not_in_menu {
                continue;
            }
            let l18n_cfg = int(page, "l18n_cfg");
            if language == 0 && l18n_cfg & 1 != 0 {
                continue;
            }
            let hide =
                services.globals.hide_pages_if_not_translated_by_default ^ (l18n_cfg & 2 != 0);
            if hide && language > 0 && !page.contains_key("_LOCALIZED_UID") {
                continue;
            }
            if page.contains_key("_LOCALIZED_UID") && banned.contains(&int(page, "_LOCALIZED_UID"))
            {
                continue;
            }
            if banned.contains(&int(page, "uid")) {
                continue;
            }
            has = true;
            break;
        }
        services.menu_cache.borrow_mut().insert(key, has);
        Ok(has)
    }

    /// `isItemState()`.
    fn is_item_state(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        kind: &str,
        key: usize,
    ) -> Result<bool, Error> {
        let item = &self.menu_arr[key];
        let state = string(item, "ITEM_STATE");
        if Value::from(state.as_str()).truthy() {
            return Ok(state == kind);
        }
        let mp_var = self.mp_var(services, key);
        Ok(match kind {
            "SPC" => truthy(item, "isSpacer"),
            "IFSUB" => self.is_sub_menu(renderer, services, int(item, "uid"))?,
            "ACT" => self.is_active(services, item, &mp_var),
            "ACTIFSUB" => {
                self.is_active(services, item, &mp_var)
                    && self.is_sub_menu(renderer, services, int(item, "uid"))?
            }
            "CUR" => self.is_current(services, item, &mp_var),
            "CURIFSUB" => {
                self.is_current(services, item, &mp_var)
                    && self.is_sub_menu(renderer, services, int(item, "uid"))?
            }
            "USR" => truthy(item, "fe_group"),
            _ => false,
        })
    }

    /// `link()`: the link of a menu item, `None` when it cannot be linked.
    fn link(
        &mut self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        key: usize,
        alternative_target: &str,
        type_override: &str,
    ) -> Result<Option<LinkResult>, Error> {
        let mp_var = self.mp_var(services, key);
        let item = self.menu_arr[key].clone();
        let override_id = match conf_string(&self.mconf, "overrideId") {
            id if matches!(id.as_str(), "" | "0") => string(&item, "overrideId"),
            id => id,
        };
        let mp_params = match mp_var.as_str() {
            "" | "0" => String::new(),
            _ if !matches!(override_id.as_str(), "" | "0") => String::new(),
            mp_var => format!("&MP={}", crate::php::rawurlencode(mp_var)),
        };
        let override_id = Some(crate::php::string_to_int(&override_id)).filter(|id| *id > 0);
        let main_target = if alternative_target.is_empty() || alternative_target == "0" {
            renderer
                .std_wrap_value("target", &self.mconf, Value::from(""))?
                .to_php_string()
        } else {
            alternative_target.to_string()
        };
        let add_params = format!(
            "{}{}{mp_params}",
            conf_string(&self.mconf, "addParams"),
            conf_string(&self.item_configuration, "additionalParams")
        );
        let config = match conf_truthy(&self.mconf, "showAccessRestrictedPages") {
            true => self.config_for_restricted_pages(&renderer.request.config),
            false => renderer.request.config.clone(),
        };
        let config = std::mem::replace(&mut renderer.request.config, config);
        let result = self.menu_type_link(
            renderer,
            &item,
            &main_target,
            &add_params,
            type_override,
            override_id,
        );
        renderer.request.config = config;
        let result = match result {
            Ok(result) => Some(result),
            Err(LinkError::Unable { .. }) => None,
            Err(LinkError::Error(error)) => return Err(error),
        };
        if !truthy(&item, "_OVERRIDE_HREF") {
            return Ok(result);
        }
        let result = result.unwrap_or_else(|| LinkResult::new("", ""));
        let result = result.with_attribute("href", Some(&string(&item, "_OVERRIDE_HREF")));
        Ok(Some(match truthy(&item, "_OVERRIDE_TARGET") {
            true => result.with_attribute("target", Some(&string(&item, "_OVERRIDE_TARGET"))),
            false => result,
        }))
    }

    /// The options of the page for links to restricted pages, replaced by those of `showAccessRestrictedPages`.
    fn config_for_restricted_pages(&self, config: &TypoScriptArray) -> TypoScriptArray {
        const NAME: &str = "typolinkLinkAccessRestrictedPages";
        let mut config = config.clone();
        let option = |name: &str| {
            let options = conf_array(&self.mconf, "showAccessRestrictedPages.");
            ArrayValue::Value(options.map(|o| conf_string(o, name)).unwrap_or_default())
        };
        let page = conf_string(&self.mconf, "showAccessRestrictedPages");
        config.insert(NAME.into(), ArrayValue::Value(page));
        config.insert(format!("{NAME}_addParams"), option("addParams"));
        let attributes = format!("{NAME}.");
        let mut options = conf_array(&config, &attributes)
            .cloned()
            .unwrap_or_default();
        options.insert("ATagParams".into(), option("ATagParams"));
        config.insert(attributes, ArrayValue::Array(options));
        config
    }

    /// `menuTypoLink()`.
    fn menu_type_link(
        &self,
        renderer: &mut ContentObjectRenderer<'_>,
        page: &Record,
        target: &str,
        add_params: &str,
        type_override: &str,
        override_id: Option<i64>,
    ) -> Result<LinkResult, LinkError> {
        let mut conf = TypoScriptArray::new();
        let mut parameter = override_id.unwrap_or_else(|| int(page, "uid")).to_string();
        if crate::utility::str_is_integer(type_override) {
            parameter = format!("{parameter},{}", crate::php::string_to_int(type_override));
        }
        conf.insert("parameter".into(), ArrayValue::Value(parameter));
        if !add_params.is_empty() && add_params != "0" {
            conf.insert(
                "additionalParams".into(),
                ArrayValue::Value(add_params.to_string()),
            );
        }
        if truthy(page, "_ADD_GETVARS") {
            conf.insert(
                "addQueryString".into(),
                ArrayValue::Value(string(page, "_ADD_GETVARS")),
            );
            conf.insert(
                "addQueryString.".into(),
                ArrayValue::Array(
                    conf_array(&self.conf, "addQueryString.")
                        .cloned()
                        .unwrap_or_default(),
                ),
            );
        }
        if let Some(Field::Text(_)) = page.get("_REQUESTED_OVERLAY_LANGUAGE") {
            // What `protectLvar` sets does not fit into the record of the page the link gets
            let message = "TYPO3\\CMS\\Core\\Domain\\Record\\ComputedProperties::__construct(): Argument #3 ($requestedOverlayLanguageId) must be of type ?int, string given";
            return Err(Error::type_error(message).into());
        }
        if page.contains_key("_REQUESTED_OVERLAY_LANGUAGE") {
            conf.insert(
                "language".into(),
                ArrayValue::Value(string(page, "_REQUESTED_OVERLAY_LANGUAGE")),
            );
        }
        if !target.is_empty() && target != "0" {
            conf.insert("target".into(), ArrayValue::Value(target.to_string()));
        }
        if self.item_configuration.contains_key("ATagParams")
            || self.item_configuration.contains_key("ATagParams.")
        {
            conf.insert(
                "ATagParams".into(),
                ArrayValue::Value(conf_string(&self.item_configuration, "ATagParams")),
            );
            conf.insert(
                "ATagParams.".into(),
                ArrayValue::Array(
                    conf_array(&self.item_configuration, "ATagParams.")
                        .cloned()
                        .unwrap_or_default(),
                ),
            );
        }
        if truthy(page, "sectionIndex_uid") {
            conf.insert(
                "section".into(),
                ArrayValue::Value(string(page, "sectionIndex_uid")),
            );
        }
        let backup = std::mem::replace(&mut renderer.data, record_to_array(page));
        renderer.link_page = Some(page.clone());
        let result = renderer.create_link("|", &conf);
        renderer.link_page = None;
        renderer.data = backup;
        result
    }

    /// `getMenuItems()`.
    pub(crate) fn menu_items(
        &mut self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
    ) -> Result<Vec<MenuItem>, Error> {
        let language_menu =
            self.menu_number == 1 && conf_string(&self.conf, "special") == "language";
        let mut items = Vec::new();
        for key in 0..self.menu_arr.len() {
            let item = self.menu_arr[key].clone();
            let spacer = truthy(&item, "isSpacer");
            self.item_configuration = self.result.get(key).cloned().unwrap_or_default();
            let link = if spacer {
                None
            } else {
                let alternative = conf_string(&self.item_configuration, "altTarget");
                let force_type = conf_string(&self.mconf, "forceTypeValue");
                self.link(renderer, services, key, &alternative, &force_type)?
            };
            let mp_var = self.mp_var(services, key);
            let title = page_title(&string(&item, "title"), &string(&item, "nav_title"));
            let has_subpages = if language_menu {
                None
            } else {
                Some(self.is_sub_menu(renderer, services, int(&item, "uid"))?)
            };
            if conf_truthy(&self.mconf, "IProcFunc") {
                return Err(Error::unsupported("menu IProcFunc"));
            }
            let children = self.sub_menu_items(renderer, services, int(&item, "uid"), key)?;
            items.push(MenuItem {
                active: self.is_active(services, &item, &mp_var),
                current: self.is_current(services, &item, &mp_var),
                data: item,
                title,
                link: link.as_ref().map(|l| l.url.clone()).unwrap_or_default(),
                target: link.as_ref().map(|l| l.target.clone()).unwrap_or_default(),
                spacer,
                has_subpages,
                children,
            });
        }
        Ok(items)
    }

    /// `getSubMenuItems()`.
    fn sub_menu_items(
        &mut self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        uid: i64,
        key: usize,
    ) -> Result<Vec<MenuItem>, Error> {
        let alternative = self.sub_menu_array(key)?;
        let menu_type = conf_string(&self.conf, &(self.menu_number + 1).to_string());
        let expand_all = renderer.std_wrap_value("expAll", &self.mconf, Value::from(""))?;
        self.mconf.insert(
            "expAll".into(),
            ArrayValue::Value(expand_all.to_php_string()),
        );
        if conf_truthy(&self.mconf, "sectionIndex") {
            return Ok(Vec::new());
        }
        let mp_var = self.mp_var(services, key);
        if !(expand_all.truthy() || self.is_next(uid, &mp_var) || !alternative.is_empty()) {
            return Ok(Vec::new());
        }
        if menu_type != "TMENU" {
            return Ok(Vec::new());
        }
        let mut submenu = self.submenu(key, alternative);
        if submenu.start(
            renderer,
            services,
            uid,
            &self.conf,
            self.menu_number + 1,
            "",
        )? {
            submenu.make_menu(renderer, services)?;
            return submenu.menu_items(renderer, services);
        }
        Ok(Vec::new())
    }

    /// `_SUB_MENU` of an item.
    fn sub_menu_array(&self, key: usize) -> Result<Vec<Record>, Error> {
        match self
            .menu_arr
            .get(key)
            .and_then(|item| item.get("_SUB_MENU"))
        {
            Some(Field::Array(items)) if !items.is_empty() => {
                Err(Error::unsupported("menu items with _SUB_MENU"))
            }
            _ => Ok(Vec::new()),
        }
    }

    /// A submenu of an item, sharing the root line register.
    fn submenu(&self, key: usize, alternative: Vec<Record>) -> Menu {
        let mut submenu = Menu::new();
        submenu.entry_level = self.entry_level + 1;
        submenu.rl_uid_register = self.rl_uid_register.clone();
        submenu.mp_array = self.mp_array.clone();
        if let Some(param) = self.menu_arr.get(key).map(|item| string(item, "_MP_PARAM"))
            && Value::from(param.as_str()).truthy()
        {
            submenu.mp_array.push(param);
        }
        submenu.alternative_menu_temp_array = alternative;
        submenu
    }

    /// `TextMenuContentObject::writeMenu()`.
    pub(crate) fn write_menu(
        &mut self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
    ) -> Result<String, Error> {
        if self.result.is_empty() {
            return Ok(String::new());
        }
        let mut sub_suffix_conf = TypoScriptArray::new();
        if let Some(ArrayValue::Value(value)) = self.mconf.get("submenuObjSuffixes") {
            sub_suffix_conf.insert("sOSuffix".into(), ArrayValue::Value(value.clone()));
        }
        let suffixes = explode_option_split(&sub_suffix_conf, self.result.len());
        let spacer_rendering = conf_truthy(&self.mconf, "SPC");
        let mut content = Vec::new();
        for key in 0..self.result.len() {
            {
                let register = renderer.request.register_stack.current_mut();
                for name in ["count_HMENU_MENUOBJ", "count_MENUOBJ"] {
                    let count = register.get(name).map_or(0, Value::to_int) + 1;
                    register.insert(name.into(), Value::Int(count));
                }
            }
            let item = self.menu_arr[key].clone();
            let mut val = self.result[key].clone();
            let mut item_renderer = ContentObjectRenderer::new(&mut *renderer.request);
            item_renderer.start(record_to_array(&item), "pages");
            let mut title_conf = TypoScriptArray::new();
            title_conf.insert(
                "title".into(),
                ArrayValue::Value(page_title(
                    &string(&item, "title"),
                    &string(&item, "nav_title"),
                )),
            );
            if let Some(properties) = conf_array(&val, "stdWrap.") {
                title_conf.insert("title.".into(), ArrayValue::Array(properties.clone()));
            } else {
                title_conf.insert("title.".into(), ArrayValue::Array(TypoScriptArray::new()));
            }
            let title = item_renderer
                .std_wrap_value("title", &title_conf, Value::from(""))?
                .to_php_string();
            let uid = int(&item, "uid");
            let spacer = truthy(&item, "isSpacer");
            let additional = item_renderer
                .std_wrap_value("additionalParams", &val, Value::from(""))?
                .to_php_string();
            val.insert("additionalParams".into(), ArrayValue::Value(additional));
            drop(item_renderer);
            self.item_configuration = val.clone();
            let alternative = conf_string(&val, "altTarget");
            let force_type = conf_string(&self.mconf, "forceTypeValue");
            let mut link = self.link(renderer, services, key, &alternative, &force_type)?;
            if link.is_none() {
                val.insert("doNotLinkIt".into(), ArrayValue::Value("1".into()));
            }
            let mut item_renderer = ContentObjectRenderer::new(&mut *renderer.request);
            item_renderer.start(record_to_array(&item), "pages");
            let title_attribute = item_renderer
                .std_wrap_value("ATagTitle", &val, Value::from(""))?
                .to_php_string();
            if let Some(result) = link.as_mut()
                && !title_attribute.is_empty()
            {
                *result = result
                    .clone()
                    .with_attribute("title", Some(&title_attribute));
            }
            let do_not_link = item_renderer
                .std_wrap_value("doNotLinkIt", &val, Value::from(""))?
                .truthy();
            let (a1, a2) = match (&link, spacer || do_not_link) {
                (Some(result), false) => (
                    format!(
                        "<a {}>",
                        crate::utility::implode_attributes(
                            &result.attributes().into_iter().collect()
                        )
                    ),
                    "</a>".to_string(),
                ),
                _ => (String::new(), String::new()),
            };
            let link_wrap = conf_string(&val, "linkWrap");
            let link_wrap_parts: Vec<String> = link_wrap.split('|').map(str::to_string).collect();
            let (before_parts, after_parts) = if conf_truthy(&val, "ATagBeforeWrap") {
                (link_wrap_parts, vec![String::new(), String::new()])
            } else {
                (vec![String::new(), String::new()], link_wrap_parts)
            };
            let std_wrap2_parts: Vec<String> =
                if conf_truthy(&val, "stdWrap2") || val.contains_key("stdWrap2.") {
                    let wrapped = match conf_array(&val, "stdWrap2.") {
                        Some(properties) => item_renderer
                            .std_wrap_internal("|".into(), Some(properties))?
                            .unwrap_or_default(),
                        None => "|".into(),
                    };
                    let mut separator = match val.get("stdWrap2") {
                        Some(ArrayValue::Value(value)) => value.clone(),
                        _ => "|".into(),
                    };
                    if separator.is_empty() {
                        separator = "|".into();
                    }
                    wrapped
                        .split(separator.as_str())
                        .map(str::to_string)
                        .collect()
                } else {
                    vec![String::new(), String::new()]
                };
            let part =
                |parts: &[String], index: usize| parts.get(index).cloned().unwrap_or_default();
            let mut parts = String::new();
            parts.push_str(&before_after(&mut item_renderer, &val, "before")?);
            parts.push_str(&part(&std_wrap2_parts, 0));
            let do_not_show_link = item_renderer
                .std_wrap_value("doNotShowLink", &val, Value::from(""))?
                .truthy();
            if !do_not_show_link {
                parts.push_str(&part(&after_parts, 0));
                parts.push_str(&a1);
                parts.push_str(&part(&before_parts, 0));
                parts.push_str(&title);
                parts.push_str(&part(&before_parts, 1));
                parts.push_str(&a2);
                parts.push_str(&part(&after_parts, 1));
            }
            parts.push_str(&part(&std_wrap2_parts, 1));
            parts.push_str(&before_after(&mut item_renderer, &val, "after")?);
            let all_wrap = item_renderer.std_wrap_value("allWrap", &val, Value::from(""))?;
            let mut the_item = item_renderer
                .wrap(Value::from(parts), &all_wrap, "|")?
                .to_php_string();
            if conf_truthy(&val, "subst_elementUid") {
                the_item = the_item.replace("{elementUid}", &uid.to_string());
            }
            if let Some(properties) = conf_array(&val, "allStdWrap.") {
                the_item = item_renderer
                    .std_wrap_internal(the_item, Some(properties))?
                    .unwrap_or_default();
            }
            let wrap_item_and_sub =
                item_renderer.std_wrap_value("wrapItemAndSub", &val, Value::from(""))?;
            drop(item_renderer);
            if !spacer || spacer_rendering {
                let suffix = suffixes
                    .get(key)
                    .map(|entry| conf_string(entry, "sOSuffix"))
                    .unwrap_or_default();
                the_item.push_str(&self.sub_menu(renderer, services, uid, &suffix, key)?);
            }
            let mut item_renderer = ContentObjectRenderer::new(&mut *renderer.request);
            item_renderer.start(record_to_array(&item), "pages");
            content.push(if wrap_item_and_sub.truthy() {
                item_renderer
                    .wrap(Value::from(the_item), &wrap_item_and_sub, "|")?
                    .to_php_string()
            } else {
                the_item
            });
        }
        let last = self.menu_arr.last().cloned().unwrap_or_default();
        let mut item_renderer = ContentObjectRenderer::new(&mut *renderer.request);
        item_renderer.start(record_to_array(&last), "pages");
        let mut content = content.join("");
        if let Some(properties) = conf_array(&self.mconf, "stdWrap.") {
            content = item_renderer
                .std_wrap_internal(content, Some(properties))?
                .unwrap_or_default();
        }
        Ok(item_renderer
            .wrap(Value::from(content), &conf_value(&self.mconf, "wrap"), "|")?
            .to_php_string())
    }

    /// `subMenu()`.
    fn sub_menu(
        &mut self,
        renderer: &mut ContentObjectRenderer<'_>,
        services: &Services,
        uid: i64,
        suffix: &str,
        key: usize,
    ) -> Result<String, Error> {
        let alternative = self.sub_menu_array(key)?;
        let menu_type = conf_string(&self.conf, &format!("{}{suffix}", self.menu_number + 1));
        let expand_all = renderer.std_wrap_value("expAll", &self.mconf, Value::from(""))?;
        self.mconf.insert(
            "expAll".into(),
            ArrayValue::Value(expand_all.to_php_string()),
        );
        let mp_var = self.mp_var(services, key);
        let expands = expand_all.truthy() || self.is_next(uid, &mp_var) || !alternative.is_empty();
        if !expands || conf_truthy(&self.mconf, "sectionIndex") {
            return Ok(String::new());
        }
        if menu_type != "TMENU" {
            if menu_type.is_empty() {
                return Ok(String::new());
            }
            return Err(Error::unsupported(format!("the menu type {menu_type}")));
        }
        let mut submenu = self.submenu(key, alternative);
        if submenu.start(
            renderer,
            services,
            uid,
            &self.conf,
            self.menu_number + 1,
            suffix,
        )? {
            submenu.make_menu(renderer, services)?;
            let mut register = renderer.request.register_stack.current().clone();
            register.insert("count_MENUOBJ".into(), Value::Int(0));
            renderer.request.register_stack.push(register);
            let content = submenu.write_menu(renderer, services);
            renderer.request.register_stack.pop();
            renderer.request.register_stack.current_mut().insert(
                "count_menuItems".into(),
                Value::Int(self.menu_arr.len() as i64),
            );
            return content;
        }
        Ok(String::new())
    }
}

/// `getBeforeAfter()`.
fn before_after(
    renderer: &mut ContentObjectRenderer<'_>,
    val: &TypoScriptArray,
    prefix: &str,
) -> Result<String, Error> {
    let processed = renderer.std_wrap_value(prefix, val, Value::from(""))?;
    let wrap_key = format!("{prefix}Wrap");
    if val.contains_key(&wrap_key) {
        return Ok(renderer
            .wrap(processed, &conf_value(val, &wrap_key), "|")?
            .to_php_string());
    }
    Ok(processed.to_php_string())
}

/// `getPageTitle()`.
fn page_title(title: &str, nav_title: &str) -> String {
    if typo3_core::php::trim(nav_title).is_empty() {
        title.to_string()
    } else {
        nav_title.to_string()
    }
}

/// `getMode()`.
fn mode_field(mode: &str) -> &'static str {
    match mode {
        "starttime" => "starttime",
        "lastUpdated" | "manual" => "lastUpdated",
        "tstamp" => "tstamp",
        "crdate" => "crdate",
        _ => "SYS_LASTCHANGED",
    }
}

/// `ContentObjectRenderer::getKey()`.
pub(crate) fn get_key(key: i64, count: usize) -> i64 {
    let key = if key < 0 { count as i64 + key } else { key };
    key.max(0)
}

/// `Page::toArray(true)` of a page created from an array: the record with an empty `_system`.
fn page_to_array_with_system(page: &Record) -> Record {
    let mut result = Record::new();
    result.insert("uid".into(), Field::Int(int(page, "uid")));
    result.insert("pid".into(), Field::Int(int(page, "pid")));
    for (key, value) in page {
        if !matches!(
            key.as_str(),
            "_language"
                | "_LOCALIZED_UID"
                | "_REQUESTED_OVERLAY_LANGUAGE"
                | "_MP_PARAM"
                | "_ORIG_uid"
                | "_ORIG_pid"
                | "_SHORTCUT_ORIGINAL_PAGE_UID"
                | "_MOUNT_POINT_ORIGINAL_PAGE_PID"
                | "_TRANSLATION_SOURCE"
        ) {
            result.insert(key.clone(), value.clone());
        }
    }
    result.insert("_system".into(), Field::Array(Record::new()));
    for (key, value) in page {
        if matches!(
            key.as_str(),
            "_language"
                | "_LOCALIZED_UID"
                | "_REQUESTED_OVERLAY_LANGUAGE"
                | "_MP_PARAM"
                | "_ORIG_uid"
                | "_ORIG_pid"
                | "_SHORTCUT_ORIGINAL_PAGE_UID"
                | "_MOUNT_POINT_ORIGINAL_PAGE_PID"
                | "_TRANSLATION_SOURCE"
        ) && !result.contains_key(key)
        {
            result.insert(key.clone(), value.clone());
        }
    }
    result
}

/// An item of `getMenuItems()`.
pub(crate) struct MenuItem {
    pub data: Record,
    pub title: String,
    pub link: String,
    pub target: String,
    pub active: bool,
    pub current: bool,
    pub spacer: bool,
    pub has_subpages: Option<bool>,
    pub children: Vec<MenuItem>,
}

impl MenuItem {
    /// The array `getMenuItems()` returns for the item.
    pub(crate) fn to_php(&self) -> typo3_php::Array {
        let mut array = typo3_php::Array::new();
        array.insert(
            "data",
            typo3_php::Value::Array(crate::bridge::php_array(&record_to_array(&self.data))),
        );
        array.insert("title", self.title.as_str());
        array.insert("link", self.link.as_str());
        array.insert("target", self.target.as_str());
        array.insert("active", i64::from(self.active));
        array.insert("current", i64::from(self.current));
        array.insert("spacer", i64::from(self.spacer));
        if let Some(has) = self.has_subpages {
            array.insert("hasSubpages", i64::from(has));
        }
        if !self.children.is_empty() {
            array.insert(
                "children",
                typo3_php::Value::Array(
                    self.children
                        .iter()
                        .map(|child| typo3_php::Value::Array(child.to_php()))
                        .collect(),
                ),
            );
        }
        array
    }
}

impl ContentObjectRenderer<'_> {
    /// `HierarchicalMenuContentObject::render()`.
    pub(crate) fn render_hmenu(&mut self, conf: &TypoScriptArray) -> Result<String, Error> {
        if let Some(condition) = conf_array(conf, "if.").filter(|c| !c.is_empty())
            && !self.check_if(condition)?
        {
            return Ok(String::new());
        }
        let mut content = String::new();
        let menu_type = conf_string(conf, "1");
        if menu_type == "TMENU" {
            let services = self.services()?;
            {
                let register = self.request.register_stack.current_mut();
                let count = register.get("count_HMENU").map_or(0, Value::to_int) + 1;
                register.insert("count_HMENU".into(), Value::Int(count));
                register.insert("count_HMENU_MENUOBJ".into(), Value::Int(0));
                register.insert("count_MENUOBJ".into(), Value::Int(0));
            }
            let mut menu = Menu::new();
            menu.start(self, &services, 0, conf, 1, "")?;
            menu.make_menu(self, &services)?;
            content.push_str(&menu.write_menu(self, &services)?);
        } else if !menu_type.is_empty() {
            return Err(Error::unsupported(format!("the menu type {menu_type}")));
        }
        let wrap = self.std_wrap_value("wrap", conf, Value::from(""))?;
        let mut content = Value::String(content);
        if wrap.truthy() {
            content = self.wrap(content, &wrap, "|")?;
        }
        if let Some(properties) = conf.get("stdWrap.") {
            let properties = match properties {
                ArrayValue::Array(properties) => Some(properties),
                ArrayValue::Value(_) => None,
            };
            return Ok(self
                .std_wrap_internal(content.to_php_string(), properties)?
                .unwrap_or_default());
        }
        Ok(content.to_php_string())
    }
}

pub(crate) mod categories;
