//! `Service\UserInformationService`: the permissions of a user or group with their groups.

use typo3_authentication::BackendUser;
use typo3_backend_utility::Context;
use typo3_backend_utility::php::{get_int, get_string, in_list, trim_explode};
use typo3_backend_utility::processed_value::label_for_field_value;
use typo3_backend_utility::record::get_record;
use typo3_extbase::mvc::ModuleHost;
use typo3_extbase::{Extbase, Result};
use typo3_fluid_typo3::icon::IconSize;
use typo3_fluid_typo3::php::{compare, to_int, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::backend_error;

fn record(utility: &Context<'_>, table: &str, uid: i64) -> Result<Option<Array>> {
    get_record(utility, table, &Value::Int(uid), "*", "", true).map_err(backend_error)
}

/// `getUserInformation()`: empty for unknown and deleted users.
pub(crate) fn user_information(
    extbase: &Extbase,
    host: &dyn ModuleHost,
    uid: i64,
) -> Result<Array> {
    let utility = host.utility();
    let Some(row) = record(&utility, "be_users", uid)? else {
        return Ok(Array::new());
    };
    let mut user = BackendUser::new(&utility.auth);
    user.user = Some(row);
    user.fetch_group_data(&utility.auth)?;
    convert(extbase, host, &utility, &mut user)
}

/// `getGroupInformation()`: that of a user with only this group.
pub(crate) fn group_information(
    extbase: &Extbase,
    host: &dyn ModuleHost,
    uid: i64,
) -> Result<Array> {
    let utility = host.utility();
    let Some(group) = record(&utility, "be_groups", uid)? else {
        return Ok(Array::new());
    };
    let dummy: Array = [
        ("uid", Value::Int(i64::MAX)),
        ("options", 3.into()),
        ("admin", 1.into()),
        ("workspace_id", 0.into()),
        ("realName", "fakeUser".into()),
        ("email", "fake.user@typo3.org".into()),
        ("TSconfig", "".into()),
        ("category_perms", "".into()),
        ("usergroup", uid.into()),
    ]
    .into_iter()
    .collect();
    let mut user = BackendUser::new(&utility.auth);
    user.user = Some(dummy);
    user.fetch_group_data(&utility.auth)?;
    let mut data = convert(extbase, host, &utility, &mut user)?;
    data.insert("group", group);
    Ok(data)
}

/// `trimExplode()` with `asort()`.
fn sorted(list: &str) -> Vec<i64> {
    let mut items: Vec<Value> = trim_explode(",", list, true)
        .into_iter()
        .map(Value::from)
        .collect();
    items.sort_by(|a, b| compare(a, b).cmp(&0));
    items.iter().map(to_int).collect()
}

/// `convert()`.
fn convert(
    extbase: &Extbase,
    host: &dyn ModuleHost,
    utility: &Context<'_>,
    user: &mut BackendUser,
) -> Result<Array> {
    let row = user.user.clone().unwrap_or_default();
    let list = |kind: &str| user.group_data.get(kind).unwrap_or_default().to_owned();
    let mut data = Array::new();
    data.insert("user", row.clone());
    data.insert("groups", groups(utility, user, &row)?);
    data.insert("modules", Array::new());

    let languages = site_languages(extbase)?;
    for language in sorted(&list("allowed_languages")) {
        if let Some(information) = languages.get(&language.into()) {
            data.set_at(&["languages", &language.to_string()], information.clone());
        }
    }

    let mut tables = Array::new();
    let mut all = Array::new();
    for kind in ["tables_select", "tables_modify"] {
        let mut titles = Array::new();
        for table in trim_explode(",", &list(kind), true) {
            if let Some(schema) = utility.schema(&table) {
                let title = schema.title();
                let title = if title.is_empty() {
                    table.clone()
                } else {
                    title
                };
                titles.insert(table.as_str(), title.as_str());
                all.insert(table.as_str(), title);
            }
        }
        tables.insert(kind, titles);
    }
    tables.insert("all", all);
    data.insert("tables", tables);

    for (kind, table, name) in [
        ("webmounts", "pages", "dbMounts"),
        ("filemounts", "sys_filemounts", "fileMounts"),
    ] {
        let mut mounts = Array::new();
        for mount in sorted(&list(kind)) {
            if let Some(record) = record(utility, table, mount)? {
                mounts.push(Value::Array(record));
            }
        }
        if !mounts.is_empty() {
            data.insert(name, mounts);
        }
    }

    let modules: Array = trim_explode(",", &list("modules"), true)
        .iter()
        .filter_map(|module| host.module(module))
        .collect();
    data.insert("modules", modules);

    let mut categories = Array::new();
    for category in category_mount_points(user, &row) {
        if let Some(record) = record(utility, "sys_category", category)? {
            categories.insert(category, record);
        }
    }
    if !categories.is_empty() {
        data.insert("categories", categories);
    }

    let items = field_items(utility, "be_groups", "file_permissions");
    let permissions = trim_explode(",", &list("file_permissions"), true);
    let granted: Array = items
        .into_iter()
        .filter(|item| {
            let value = item.at(&["value"]).and_then(Value::as_str);
            value.is_some_and(|value| permissions.iter().any(|permission| permission == value))
        })
        .map(Value::Array)
        .collect();
    if !granted.is_empty() {
        data.insert("fileFolderPermissions", granted);
    }

    data.insert("tsconfig", user.ts_config(&utility.auth)?);

    let list = |kind: &str| user.group_data.get(kind).unwrap_or_default().to_owned();
    let mut fields = Array::new();
    for item in trim_explode(",", &list("non_exclude_fields"), true) {
        let mut parts = item.split(':');
        let (table, field) = (parts.next().unwrap_or_default(), parts.next());
        let field = field.filter(|field| !field.is_empty() && *field != "0");
        if let (Some(field), Some(schema)) = (field, utility.schema(table)) {
            fields.set_at(&[table, "label"], schema.title());
            if let Some(definition) = schema.field(field) {
                fields.set_at(&[table, "fields", field], definition.label.as_str());
            }
        }
    }
    data.insert("non_exclude_fields", fields);

    let mut page_types = Array::new();
    let allowed = list("pagetypes_select");
    let type_field = utility
        .schema("pages")
        .and_then(|schema| schema.type_field())
        .unwrap_or_default();
    for item in field_items(utility, "pages", &type_field) {
        let part = |name: &str| item.at(&[name]).filter(|part| !part.is_null()).cloned();
        let value = part("value").unwrap_or_else(|| "".into());
        if value.as_str() == Some("--div--") || !in_list(&allowed, &value_to_string(&value)?) {
            continue;
        }
        let page_type: Array = [
            ("label", part("label").unwrap_or_else(|| "".into())),
            ("value", value),
            (
                "icon",
                part("icon").unwrap_or_else(|| "apps-pagetree-page-default".into()),
            ),
        ]
        .into_iter()
        .collect();
        page_types.push(Value::Array(page_type));
    }
    if !page_types.is_empty() {
        data.insert("pageTypes", page_types);
    }

    let mut content_types = Array::new();
    for item in trim_explode(",", &list("explicit_allowdeny"), true) {
        let parts: Vec<&str> = item.split(':').collect();
        let [table, field, value] = parts[..] else {
            continue;
        };
        content_types.push(content_type(extbase, utility, table, field, value)?);
    }
    if !content_types.is_empty() {
        data.insert("pageContentTypes", content_types);
    }
    Ok(data)
}

fn groups(utility: &Context<'_>, user: &BackendUser, row: &Array) -> Result<Array> {
    let direct = trim_explode(",", &get_string(row, "usergroup"), true);
    let inherit = &user.user_groups_uid;
    let mut diff = Array::new();
    for (index, group) in (0..).zip(inherit) {
        if !direct.contains(&group.to_string()) {
            diff.insert(typo3_php::Key::Int(index), *group);
        }
    }
    let mut all = Array::new();
    let diff_uids: Vec<i64> = diff.values().map(to_int).collect();
    let direct_uids: Vec<i64> = direct
        .iter()
        .map(|group| to_int(&group.as_str().into()))
        .collect();
    for (kind, uids) in [
        ("inherit", inherit),
        ("direct", &direct_uids),
        ("diff", &diff_uids),
    ] {
        for uid in uids {
            if let Some(group) = record(utility, "be_groups", *uid)? {
                let uid = get_int(&group, "uid").to_string();
                all.set_at(&[&uid, "row"], group);
                all.set_at(&[&uid, kind], 1);
            }
        }
    }
    let mut groups = Array::new();
    groups.insert("inherit", inherit.iter().copied().collect::<Array>());
    groups.insert("direct", direct.into_iter().collect::<Array>());
    groups.insert("diff", diff);
    if !all.is_empty() {
        groups.insert("all", all);
    }
    Ok(groups)
}

/// `BackendUserAuthentication::getCategoryMountPoints()`.
fn category_mount_points(user: &BackendUser, row: &Array) -> Vec<i64> {
    let lists = user.user_groups.values().chain([row]);
    let mut mounts: Vec<i64> = Vec::new();
    for list in lists.map(|record| get_string(record, "category_perms")) {
        for category in typo3_backend_utility::php::int_explode(&list, true) {
            if !mounts.contains(&category) {
                mounts.push(category);
            }
        }
    }
    mounts
}

/// The `items` of a field.
fn field_items(utility: &Context<'_>, table: &str, field: &str) -> Vec<Array> {
    let schema = utility.schema(table);
    let field = schema.as_ref().and_then(|schema| schema.field(field));
    let items = field.and_then(|field| field.configuration.array_at(&["items"]));
    let items = items.into_iter().flat_map(|items| items.values());
    items
        .filter_map(|item| match item {
            Value::Array(item) => Some(item.clone()),
            _ => None,
        })
        .collect()
}

/// An allowed record type like "tt_content:CType:text".
fn content_type(
    extbase: &Extbase,
    utility: &Context<'_>,
    table: &str,
    field: &str,
    value: &str,
) -> Result<Value> {
    let label = label_for_field_value(utility, table, field, value, &Array::new(), &Array::new())
        .map_err(backend_error)?;
    let icon = if label.is_empty() || label == "0" {
        "install-check-extables".to_owned()
    } else {
        let row = [(field, value)].into_iter().collect();
        let fluid = extbase.services().fluid();
        let icons = &fluid.services().icon_factory;
        let icon = icons.get_icon_for_record(table, &row, IconSize::Small)?;
        icon.identifier().to_owned()
    };
    let content_type: Array = [
        ("icon", icon),
        ("label", label),
        ("shortType", value.to_owned()),
        ("longType", format!("{table}:{field}:{value}")),
    ]
    .into_iter()
    .collect();
    Ok(content_type.into())
}

/// `getAllSiteLanguages()`: title and flag by language id.
fn site_languages(extbase: &Extbase) -> Result<Array> {
    let mut languages = Array::new();
    for site in extbase.services().sites()?.sites.values() {
        for language in site.languages.values() {
            let id = language.language_id.to_string();
            let (title, flag) = (&language.title, &language.flag_identifier);
            let known = languages.array_at(&[&id]).cloned();
            let Some(known) = known else {
                languages.set_at(&[&id, "title"], title.as_str());
                languages.set_at(&[&id, "flagIconIdentifier"], flag.as_str());
                continue;
            };
            let part = |name: &str| known.at(&[name]).map_or(Ok(String::new()), value_to_string);
            let titles = part("title")?;
            if !titles.contains(title.as_str()) {
                languages.set_at(&[&id, "title"], format!("{titles}, {title}"));
            }
            if part("flagIconIdentifier")? != *flag {
                languages.set_at(&[&id, "flagIconIdentifier"], "flags-multiple");
            }
        }
    }
    Ok(languages)
}
