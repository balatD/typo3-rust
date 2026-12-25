//! Compares `PageRepository` and `RootlineUtility` with upstream results recorded on a real
//! instance by `Build/Scripts/rustFunctionalOracle.sh crates/page/oracle/PageOracleTest.php`.
//!
//! Values are compared in the oracle's encoding of PHP values: arrays as `{"a": [[key,
//! value], ...]}` (key order and key types included), `Page` objects as their properties
//! plus special properties, exceptions as `{"exception": code}`.

use indexmap::IndexMap;
use serde_json::{Value as Json, json};
use typo3_core::Tca;
use typo3_database::{Connection, Restriction, Restrictions, Row, Value};
use typo3_page::{
    Context, DateTimeAspect, Error, FallbackEntry, Field, Globals, LanguageAspect, MountPointInfo,
    OverlayType, PageInput, PageRepository, Record, RootlineUtility, UserAspect, VisibilityAspect,
    WorkspaceAspect, WorkspaceVersion,
};

const SPECIAL_PAGE_PROPERTIES: [&str; 9] = [
    "_language",
    "_LOCALIZED_UID",
    "_REQUESTED_OVERLAY_LANGUAGE",
    "_MP_PARAM",
    "_ORIG_uid",
    "_ORIG_pid",
    "_SHORTCUT_ORIGINAL_PAGE_UID",
    "_MOUNT_POINT_ORIGINAL_PAGE_PID",
    "_TRANSLATION_SOURCE",
];

fn database(environment: &Json, scenario: &Json) -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    for statement in environment["schema"].as_array().unwrap() {
        connection
            .execute_batch(statement.as_str().unwrap())
            .unwrap();
    }
    for (table, rows) in scenario["database"].as_object().unwrap() {
        for row in rows.as_array().unwrap() {
            let row: Row = row
                .as_object()
                .unwrap()
                .iter()
                .map(|(column, value)| {
                    let value = match value {
                        Json::Null => Value::Null,
                        Json::Number(n) if n.is_i64() => Value::Int(n.as_i64().unwrap()),
                        Json::Number(n) => Value::Float(n.as_f64().unwrap()),
                        Json::String(s) => Value::Text(s.clone()),
                        other => panic!("unexpected column value {other}"),
                    };
                    (column.clone(), value)
                })
                .collect();
            connection.insert(table, &row).unwrap();
        }
    }
    connection
}

fn language(spec: &Json) -> LanguageAspect {
    LanguageAspect {
        id: spec["id"].as_i64().unwrap(),
        content_id: spec["contentId"].as_i64(),
        overlay_type: OverlayType::from_name(spec["overlayType"].as_str().unwrap()).unwrap(),
        fallback_chain: spec["fallbackChain"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| match entry {
                Json::Number(n) => FallbackEntry::Language(n.as_i64().unwrap()),
                other => FallbackEntry::Other(other.as_str().unwrap().to_string()),
            })
            .collect(),
    }
}

fn context(spec: &Json) -> (Context, Globals) {
    let visibility = &spec["visibility"];
    let flag = |name: &str| visibility[name].as_bool().unwrap();
    let context = Context {
        date: DateTimeAspect {
            timestamp: spec["date"].as_i64().unwrap(),
        },
        visibility: VisibilityAspect {
            include_hidden_pages: flag("includeHiddenPages"),
            include_hidden_content: flag("includeHiddenContent"),
            include_deleted_records: flag("includeDeletedRecords"),
            include_scheduled_records: flag("includeScheduledRecords"),
        },
        workspace: WorkspaceAspect {
            id: spec["workspace"].as_i64().unwrap(),
        },
        language: language(&spec["language"]),
        frontend_user: UserAspect {
            group_ids: spec["groupIds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| id.as_i64().unwrap())
                .collect(),
        },
        events: Default::default(),
    };
    let globals = Globals {
        sim_exec_time: spec["simExecTime"].as_i64().unwrap(),
        sim_access_time: spec["simAccessTime"].as_i64().unwrap(),
        enable_mount_pids: spec["enableMountPids"].as_bool().unwrap(),
        hide_pages_if_not_translated_by_default: spec["hidePagesIfNotTranslatedByDefault"]
            .as_bool()
            .unwrap(),
    };
    (context, globals)
}

/// The key/value pairs of a recorded PHP array.
fn pairs(value: &Json) -> &Vec<Json> {
    value["a"].as_array().unwrap()
}

fn key_string(key: &Json) -> String {
    match key {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn field(value: &Json) -> Field {
    match value {
        Json::Null => Field::Null,
        Json::Bool(b) => Field::Bool(*b),
        Json::Number(n) if n.is_i64() => Field::Int(n.as_i64().unwrap()),
        Json::Number(n) => Field::Float(n.as_f64().unwrap()),
        Json::String(s) => Field::Text(s.clone()),
        Json::Object(object) if object.contains_key("a") => Field::Array(record(value)),
        Json::Object(object) if object.contains_key("page") => {
            let mut page = Record::new();
            for pair in object["page"]
                .as_array()
                .unwrap()
                .iter()
                .chain(object["special"].as_array().unwrap())
            {
                page.insert(key_string(&pair[0]), field(&pair[1]));
            }
            Field::Page(Box::new(page))
        }
        other => panic!("cannot decode {other}"),
    }
}

fn record(value: &Json) -> Record {
    pairs(value)
        .iter()
        .map(|pair| (key_string(&pair[0]), field(&pair[1])))
        .collect()
}

/// A PHP value cast with `(int)`, or each element of an array.
fn ints(value: &Json) -> Vec<i64> {
    match value {
        Json::Object(_) => pairs(value)
            .iter()
            .map(|pair| field(&pair[1]).as_int())
            .collect(),
        other => vec![field(other).as_int()],
    }
}

fn int(value: &Json) -> i64 {
    field(value).as_int()
}

fn string(value: &Json) -> String {
    field(value).as_string()
}

fn boolean(value: Option<&Json>, default: bool) -> bool {
    value.map_or(default, |value| field(value).is_truthy())
}

/// `int|LanguageAspect|null` language arguments.
fn language_argument(value: &Json) -> Option<LanguageAspect> {
    match value {
        Json::Null => None,
        Json::Object(object) if object.contains_key("language") => {
            Some(language(&object["language"]))
        }
        other => Some(LanguageAspect::new(int(other))),
    }
}

fn restriction(name: &str, arguments: &[Json], globals: &Globals) -> Restriction {
    let access_time = |arguments: &[Json]| match arguments.first().map(int) {
        Some(time) if time != 0 => time,
        _ => globals.sim_access_time,
    };
    let names = |value: Option<&Json>| -> Vec<String> {
        value.map_or_else(Vec::new, |value| {
            value
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_str().unwrap().to_string())
                .collect()
        })
    };
    let numbers = |value: Option<&Json>| -> Vec<i64> {
        match value {
            Some(Json::Array(values)) => values.iter().map(int).collect(),
            Some(value) => vec![int(value)],
            None => Vec::new(),
        }
    };
    match name {
        "Deleted" => Restriction::Deleted,
        "Hidden" => Restriction::Hidden,
        "StartTime" => Restriction::StartTime {
            access_time: access_time(arguments),
        },
        "EndTime" => Restriction::EndTime {
            access_time: access_time(arguments),
        },
        "FrontendGroup" => Restriction::FrontendGroup {
            group_ids: numbers(arguments.first()),
        },
        "Workspace" => Restriction::Workspace {
            workspace_id: arguments.first().map_or(0, int),
            include_all_versioned_records: boolean(arguments.get(1), false),
        },
        "RootLevel" => Restriction::RootLevel {
            table_names: names(arguments.first()),
        },
        "PageIdList" => Restriction::PageIdList {
            table_names: names(arguments.first()),
            page_ids: numbers(arguments.get(1)),
        },
        "DocumentTypeExclusion" => Restriction::DocumentTypeExclusion {
            doktypes: numbers(arguments.first()),
        },
        other => panic!("unknown restriction {other}"),
    }
}

fn restrictions(spec: &Json, repository: &PageRepository, globals: &Globals) -> Restrictions {
    let mut restrictions = match spec["container"].as_str().unwrap() {
        "frontend" => repository.frontend_restrictions(),
        "default" => Restrictions::default_container(globals.sim_access_time),
        _ => Restrictions::default(),
    };
    for name in spec["remove"].as_array().into_iter().flatten() {
        restrictions.remove(&restriction(name.as_str().unwrap(), &[], globals));
    }
    for added in spec["add"].as_array().into_iter().flatten() {
        let arguments = added[1].as_array().unwrap();
        restrictions.add(restriction(added[0].as_str().unwrap(), arguments, globals));
    }
    restrictions
}

fn encode(field: &Field) -> Json {
    match field {
        Field::Null => Json::Null,
        Field::Bool(b) => json!(b),
        Field::Int(i) => json!(i),
        Field::Float(f) => json!(f),
        Field::Text(s) => json!(s),
        Field::Array(record) => encode_record(record),
        Field::Page(record) => {
            // Page::toArray(): uid and pid as int first, then the other regular properties.
            let mut properties = vec![
                json!(["uid", record.get("uid").map_or(0, Field::as_int)]),
                json!(["pid", record.get("pid").map_or(0, Field::as_int)]),
            ];
            let mut special = Vec::new();
            for (key, value) in record.iter() {
                if !SPECIAL_PAGE_PROPERTIES.contains(&key.as_str()) && key != "uid" && key != "pid"
                {
                    properties.push(json!([key, encode(value)]));
                }
            }
            for name in SPECIAL_PAGE_PROPERTIES {
                if let Some(value) = record.get(name) {
                    special.push(json!([name, encode(value)]));
                }
            }
            json!({ "page": properties, "special": special })
        }
    }
}

fn encode_record(record: &Record) -> Json {
    json!({ "a": record.iter().map(|(key, value)| json!([key, encode(value)])).collect::<Vec<_>>() })
}

fn encode_keyed(records: &IndexMap<i64, Record>) -> Json {
    json!({ "a": records.iter().map(|(key, record)| json!([key, encode_record(record)])).collect::<Vec<_>>() })
}

fn encode_list(ids: &[i64]) -> Json {
    json!({ "a": ids.iter().enumerate().map(|(key, id)| json!([key, id])).collect::<Vec<_>>() })
}

fn encode_optional(record: Option<Record>) -> Json {
    record.as_ref().map_or(Json::Null, encode_record)
}

fn encode_mount_point_info(info: &MountPointInfo) -> Json {
    match info {
        MountPointInfo::None => json!(false),
        MountPointInfo::Broken => json!(-1),
        MountPointInfo::Mount(mount) => json!({ "a": [
            ["mount_pid", mount.mount_pid],
            ["overlay", encode(&mount.overlay)],
            ["MPvar", mount.mp_var],
            ["mount_point_rec", encode_record(&mount.mount_point_rec)],
            ["mount_pid_rec", encode_record(&mount.mount_pid_rec)],
        ]}),
    }
}

fn encode_workspace_version(version: &WorkspaceVersion) -> Json {
    match version {
        WorkspaceVersion::NotVersioned => json!(false),
        WorkspaceVersion::Version(record) => encode_record(record),
        WorkspaceVersion::LiveAccessible => json!(1),
        WorkspaceVersion::VersionInaccessible => json!(-1),
        WorkspaceVersion::LiveInaccessible => json!(-2),
    }
}

fn pages_input(value: &Json) -> IndexMap<i64, PageInput> {
    pairs(value)
        .iter()
        .map(|pair| {
            let page = match &pair[1] {
                Json::Object(_) => PageInput::Record(record(&pair[1])),
                other => PageInput::Uid(int(other)),
            };
            (pair[0].as_i64().unwrap(), page)
        })
        .collect()
}

fn call(
    method: &str,
    args: &[Json],
    spec: &Json,
    connection: &Connection,
    tca: &Tca,
) -> Result<Json, Error> {
    let (context, globals) = context(spec);
    let repository = PageRepository::new(connection, tca, context.clone(), globals);
    let arg = |index: usize| args.get(index).unwrap_or(&Json::Null);
    let text_or = |index: usize, default: &str| args.get(index).map_or(default.to_string(), string);
    Ok(match method {
        "rootline" => {
            let rootline = RootlineUtility::new(
                int(arg(0)),
                &string(arg(1)),
                connection,
                tca,
                context,
                globals,
            )?
            .get()?;
            let last = rootline.len();
            json!({ "a": rootline.iter().enumerate().map(|(i, record)| json!([last - 1 - i, encode_record(record)])).collect::<Vec<_>>() })
        }
        "getPage" => encode_record(&repository.get_page(int(arg(0)), boolean(args.get(1), false))?),
        "getPage_noCheck" => encode_record(&repository.get_page_no_check(int(arg(0)))?),
        "getMountPointInfo" => {
            encode_mount_point_info(&repository.get_mount_point_info(int(arg(0)), None)?)
        }
        "getMenu" | "getMenuForPages" => {
            let ids = ints(arg(0));
            let fields = text_or(1, "*");
            let sort = text_or(2, "sorting");
            let where_clause = text_or(3, "");
            let check_shortcuts = boolean(args.get(4), true);
            let disable = boolean(args.get(5), false);
            let menu = if method == "getMenu" {
                repository.get_menu(
                    &ids,
                    &fields,
                    &sort,
                    &where_clause,
                    check_shortcuts,
                    disable,
                )?
            } else {
                repository.get_menu_for_pages(
                    &ids,
                    &fields,
                    &sort,
                    &where_clause,
                    check_shortcuts,
                    disable,
                )?
            };
            encode_keyed(&menu)
        }
        "getPageOverlay" => {
            let input = match arg(0) {
                Json::Object(_) => PageInput::Record(record(arg(0))),
                other => PageInput::Uid(int(other)),
            };
            encode_record(&repository.get_page_overlay(input, language_argument(arg(1)).as_ref())?)
        }
        "getPagesOverlay" => encode_keyed(
            &repository
                .get_pages_overlay(pages_input(arg(0)), language_argument(arg(1)).as_ref())?,
        ),
        "getPageIdsRecursive" => {
            let ids = repository.get_page_ids_recursive(&ints(arg(0)), int(arg(1)))?;
            json!({ "a": ids.iter().map(|(key, id)| json!([key, id])).collect::<Vec<_>>() })
        }
        "getDescendantPageIdsRecursive" => {
            encode_list(&repository.get_descendant_page_ids_recursive(
                int(arg(0)),
                int(arg(1)),
                int(arg(2)),
                &ints(arg(3)),
                boolean(args.get(4), false),
            )?)
        }
        "getRawRecord" => {
            let fields: Vec<String> = pairs(arg(2)).iter().map(|pair| string(&pair[1])).collect();
            let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
            encode_optional(repository.get_raw_record(&string(arg(0)), int(arg(1)), &fields)?)
        }
        "getLanguageOverlay" => encode_optional(repository.get_language_overlay(
            &string(arg(0)),
            record(arg(1)),
            language_argument(arg(2)).as_ref(),
        )?),
        "checkRecord" => encode_optional(repository.check_record(
            &string(arg(0)),
            int(arg(1)),
            boolean(args.get(2), false),
        )?),
        "getDefaultConstraints" => {
            let entries = pairs(arg(1));
            let list = entries
                .iter()
                .enumerate()
                .all(|(i, pair)| pair[0] == json!(i));
            let ignore: Vec<(String, bool)> = entries
                .iter()
                .filter(|pair| !pair[1].is_null())
                .map(|pair| {
                    if list {
                        (string(&pair[1]), true)
                    } else {
                        (key_string(&pair[0]), field(&pair[1]).is_truthy())
                    }
                })
                .collect();
            let ignore: Vec<(&str, bool)> = ignore
                .iter()
                .map(|(key, value)| (key.as_str(), *value))
                .collect();
            let alias = arg(2).as_str();
            let constraints = repository.get_default_constraints(&string(arg(0)), &ignore, alias);
            json!({ "a": constraints.iter().map(|(key, sql)| json!([key, sql])).collect::<Vec<_>>() })
        }
        "getMultipleGroupsWhereClause" => {
            json!(repository.get_multiple_groups_where_clause(&string(arg(0))))
        }
        "filterAccessiblePageIds" => {
            let container = match arg(1) {
                Json::Null => None,
                spec => Some(restrictions(&spec["restrictions"], &repository, &globals)),
            };
            encode_list(&repository.filter_accessible_page_ids(&ints(arg(0)), container)?)
        }
        "versionOL" => {
            let mut row = Some(record(arg(1)));
            repository.version_ol(
                &string(arg(0)),
                &mut row,
                boolean(args.get(2), false),
                boolean(args.get(3), false),
            )?;
            row.as_ref().map_or(json!(false), encode_record)
        }
        "getWorkspaceVersionOfRecord" => {
            encode_workspace_version(&repository.get_workspace_version_of_record(
                &string(arg(0)),
                &record(arg(1)),
                boolean(args.get(2), false),
            )?)
        }
        "checkIfPageIsHidden" => json!(
            repository.check_if_page_is_hidden(int(arg(0)), &language_argument(arg(1)).unwrap())?
        ),
        "isPageSuitableForLanguage" => {
            json!(repository.is_page_suitable_for_language(
                &record(arg(0)),
                &language_argument(arg(1)).unwrap()
            ))
        }
        "resolveShortcutPage" => encode_record(
            &repository.resolve_shortcut_page(&record(arg(0)), boolean(args.get(1), false))?,
        ),
        "resolveLinkPage" => encode_record(
            &repository.resolve_link_page(&record(arg(0)), boolean(args.get(1), false))?,
        ),
        "resolveReferencedPageRecord" => {
            encode_record(&repository.resolve_referenced_page_record(
                &record(arg(0)),
                pairs(arg(1)).iter().map(|pair| field(&pair[1])).collect(),
                int(arg(2)),
                boolean(args.get(3), false),
            )?)
        }
        other => panic!("unknown method {other}"),
    })
}

fn first_difference(expected: &Json, actual: &Json, path: &str) -> Option<String> {
    match (expected, actual) {
        (Json::Array(e), Json::Array(a)) => {
            for (index, (e, a)) in e.iter().zip(a).enumerate() {
                let key = match e {
                    Json::Array(pair) if pair.len() == 2 => key_string(&pair[0]),
                    _ => index.to_string(),
                };
                if let Some(difference) = first_difference(e, a, &format!("{path}/{key}")) {
                    return Some(difference);
                }
            }
            (e.len() != a.len()).then(|| {
                let keys = |v: &Vec<Json>| {
                    v.iter()
                        .map(|p| p.get(0).map_or(String::new(), key_string))
                        .collect::<Vec<_>>()
                        .join(",")
                };
                format!("{path}: expected keys [{}], actual [{}]", keys(e), keys(a))
            })
        }
        (Json::Object(e), Json::Object(a)) if e.keys().eq(a.keys()) => e
            .iter()
            .find_map(|(key, e)| first_difference(e, &a[key], &format!("{path}/{key}"))),
        _ if expected != actual => {
            let short = |v: &Json| {
                let text = v.to_string();
                if text.len() > 300 {
                    format!("{}...", &text[..300])
                } else {
                    text
                }
            };
            Some(format!(
                "{path}: expected {}, actual {}",
                short(expected),
                short(actual)
            ))
        }
        _ => None,
    }
}

#[test]
fn matches_upstream_php() {
    let oracle: Json = serde_json::from_str(include_str!("fixtures/page-oracle.json")).unwrap();
    let environment = &oracle["environment"];
    let mut failures = Vec::new();
    let mut total = 0;
    for (name, scenario) in oracle["scenarios"].as_object().unwrap() {
        // Scenarios with changed TCA record their own.
        let tca = scenario.get("tca").unwrap_or(&environment["tca"]);
        let tca = Tca::new(tca.as_object().unwrap().clone());
        let connection = database(environment, scenario);
        let columns: Vec<Json> = connection
            .table_column_names("pages")
            .unwrap()
            .into_iter()
            .map(Json::String)
            .collect();
        assert_eq!(
            &Json::Array(columns),
            &environment["pagesColumns"],
            "{name}: pages columns"
        );
        for (index, recorded) in scenario["calls"].as_array().unwrap().iter().enumerate() {
            total += 1;
            let method = recorded["method"].as_str().unwrap();
            let args = recorded["args"].as_array().unwrap();
            let actual = match call(method, args, &recorded["context"], &connection, &tca) {
                Ok(result) => result,
                Err(error) => json!({ "exception": error.code }),
            };
            if let Some(difference) = first_difference(&recorded["result"], &actual, "") {
                let arguments = Json::Array(args.clone()).to_string();
                let arguments = if arguments.len() > 120 {
                    format!("{}...", &arguments[..120])
                } else {
                    arguments
                };
                failures.push(format!(
                    "{name} #{index} {method}({arguments}): {difference}\n    context {}",
                    recorded["context"]
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {total} calls differ from upstream:\n{}",
        failures.len(),
        failures.join("\n")
    );
    eprintln!("{total} calls match upstream");
}
