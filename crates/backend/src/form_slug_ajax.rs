//! `FormSlugAjaxController` of `typo3/cms-backend` (AJAX route `record_slug_suggest`): the
//! suggestion for the URL segment of a record and its preview path.

use typo3_authentication::security::HashAlgo;
use typo3_datahandler::context::Ctx;
use typo3_datahandler::slug::{RecordState, SlugHelper};
use typo3_frontend::Response;
use typo3_page::{Field, Globals, Record};
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};
use typo3_routing::{PageRouter, RouteTarget, UriType};

use crate::Error;
use crate::application::{BackendRequest, Scope};
use crate::data_handler::{data_handler_error, with_environment};
use crate::form_engine::string_of;
use crate::php::{key_string, path, to_int, to_string};
use crate::shell::Shell;

/// `suggestAction()`.
pub(crate) fn suggest_action(
    scope: &Scope<'_>,
    request: &BackendRequest,
) -> Result<Response, Error> {
    let body = request.body.clone().unwrap_or_default();
    check_request(scope, &body)?;
    if (scope.user.borrow().as_ref()).is_some_and(|user| user.workspace != 0) {
        return Err(Error::unsupported("slug suggestions in workspaces"));
    }
    let shell = Shell::new(scope, request)?;
    let utility = shell.utility();
    let values = match body.get(&Key::from("values")) {
        None | Some(Value::Null) => Array::new(),
        Some(Value::Array(values)) => values.clone(),
        Some(value) => [value.clone()].into_iter().collect(),
    };
    let int = |name: &str| body.get(&Key::from(name)).map_or(0, to_int);
    let table = string_of(&body, "tableName");
    let field = string_of(&body, "fieldName");
    let (pid, record_id, language_id) = (int("pageId"), int("recordId"), int("language"));

    let schema = utility.schema(&table);
    let tca = (schema.as_ref()).map_or_else(Array::new, |schema| schema.definition().clone());
    let mut config = tca.array_at(&["columns", &field, "config"]).cloned();
    let row = typo3_backend_utility::record::get_record_wsol(&utility, &table, record_id, "*")?
        .unwrap_or_default();
    let mut record_type = Some(string_of(&body, "recordType"));
    if tca
        .at(&["types", record_type.as_deref().unwrap_or_default()])
        .is_none_or(Value::is_null)
    {
        record_type = schema
            .as_ref()
            .and_then(|schema| schema.record_type_of(&row));
    }
    if let Some(record_type) = &record_type
        && let Some(overrides) =
            tca.array_at(&["types", record_type, "columnsOverrides", &field, "config"])
    {
        config = Some(typo3_datahandler::php::merge_recursive_with_overrule(
            &config.unwrap_or_default(),
            overrides,
        ));
    }
    let config = config.filter(|config| !config.is_empty()).ok_or_else(|| {
        let message =
            format!("No valid field configuration for table {table} field name {field} found.");
        Error::exception("RuntimeException", 1535379534, message)
    })?;

    let mut record = values.clone();
    let isset = |record: &Array, name: &str| {
        record
            .get(&Key::from(name))
            .is_some_and(|value| !value.is_null())
    };
    if !isset(&record, "uid") {
        record.insert("uid", record_id);
    }
    record.insert("pid", pid);
    if let Some(language_field) = schema.as_ref().and_then(|schema| schema.language_field()) {
        record.insert(language_field.as_str(), language_id);
    }
    if table == "pages" && !path(&record, &["is_siteroot"]).is_some_and(Value::to_bool) {
        let is_site_root = path(&row, &["is_siteroot"]).filter(|value| !value.is_null());
        record.insert(
            "is_siteroot",
            is_site_root.cloned().unwrap_or(Value::Bool(false)),
        );
    }

    let evaluations =
        typo3_backend_utility::php::trim_explode(",", &string_of(&config, "eval"), true);
    let mode = string_of(&body, "mode");
    let manual = path(&values, &["manual"]).cloned();
    let mut has_conflicts = false;
    let proposal = with_environment(&shell, |environment, user| {
        let ctx = Ctx::new(environment, user);
        let slug = SlugHelper::new(&ctx, &table, &field, &config, 0);
        let mut proposal = match mode.as_str() {
            "auto" => slug.generate(&record, pid).map_err(data_handler_error)?,
            "recreate" => slug
                .generate(&record, int("parentPageId"))
                .map_err(data_handler_error)?,
            "manual" => slug.sanitize(&manual.as_ref().map(to_string).unwrap_or_default()),
            _ => {
                return Err(Error::exception(
                    "RuntimeException",
                    1535835666,
                    "mode must be either \"auto\", \"recreate\" or \"manual\"",
                ));
            }
        };
        let uid = Value::Int(record_id);
        let state = RecordState::from_array(&ctx, &table, &record, Some(pid), Some(&uid));
        for evaluation in ["unique", "uniqueInSite", "uniqueInPid"] {
            if !evaluations.iter().any(|name| name == evaluation) {
                continue;
            }
            // the slug itself when no other record has it
            let unique = match evaluation {
                "unique" => slug.build_slug_for_unique_in_table(&proposal, &state),
                "uniqueInSite" => slug.build_slug_for_unique_in_site(&proposal, &state),
                _ => slug.build_slug_for_unique_in_pid(&proposal, &state),
            }
            .map_err(data_handler_error)?;
            has_conflicts |= unique != proposal;
            proposal = unique;
        }
        Ok(proposal)
    })?;

    let preview_path = if table == "pages" {
        preview_path(scope, &proposal, pid, language_id, &row, values)?
    } else {
        format!("/{}", proposal.trim_start_matches('/'))
    };
    let mut json = Array::new();
    json.insert("hasConflicts", has_conflicts);
    json.insert(
        "manual",
        manual
            .filter(|value| !value.is_null())
            .unwrap_or_else(|| Value::from("")),
    );
    json.insert("proposal", proposal.as_str());
    json.insert("previewPath", preview_path.as_str());
    Ok(crate::tree::json_response(&Value::Array(json)))
}

/// `buildPreviewPath()` for pages: the path below the base of the language as the router of the
/// site generates it.
fn preview_path(
    scope: &Scope<'_>,
    slug: &str,
    pid: i64,
    language_id: i64,
    row: &Array,
    mut values: Array,
) -> Result<String, Error> {
    let preview_path = format!("/{}", slug.trim_start_matches('/'));
    values.remove(&Key::from("manual"));
    let mut page = to_record(row);
    page.extend(to_record(&values));
    page.insert("slug".into(), Field::from(preview_path.as_str()));
    if page.get("pid").is_none_or(|pid| *pid == Field::Null) {
        page.insert("pid".into(), Field::Int(pid));
    }
    let int = |name: &str| path(row, &[name]).map_or(0, to_int);
    let (mut uid, parent) = (int("uid"), int("l10n_parent"));
    page.insert("l10n_parent".into(), Field::Int(parent));
    if parent > 0 {
        page.insert("_LOCALIZED_UID".into(), Field::Int(uid));
        uid = parent;
    }
    page.insert("uid".into(), Field::Int(uid));

    let context = crate::extbase::context(scope);
    let environment = routing_environment(scope, &context);
    let Ok(Some(site)) = environment.site_by_page_id(if uid != 0 { uid } else { pid }, "") else {
        return Ok(preview_path);
    };
    let language = if language_id > 0 {
        site.language_by_id(language_id).ok()
    } else {
        site.default_language()
    };
    let Some(language) = language else {
        return Ok(preview_path);
    };
    if limits_to_pages_by_expression(site) {
        return Err(Error::unsupported(
            "slug suggestions with expressions in limitToPages",
        ));
    }
    page.insert("sys_language_uid".into(), Field::Int(language.language_id));
    let uri = PageRouter::new(environment, site, context.clone()).and_then(|router| {
        router.generate_uri(
            &RouteTarget::Record(page),
            &typo3_site::Array::new(),
            Some(language),
            "",
            UriType::AbsolutePath,
        )
    });
    let Ok(uri) = uri else {
        return Ok(preview_path);
    };
    let base_path = language.base.path.trim_end_matches('/');
    let path = uri.path.strip_prefix(base_path).unwrap_or(&uri.path);
    let path = typo3_routing::php::rawurldecode(path.as_bytes());
    Ok(format!(
        "/{}",
        String::from_utf8_lossy(&path).trim_start_matches('/')
    ))
}

/// What the router of a site reads, with the settings of the request.
pub(crate) fn routing_environment<'a>(
    scope: &'a Scope<'_>,
    context: &'a typo3_page::Context,
) -> typo3_routing::Environment<'a> {
    let instance = scope.instance;
    let flag = |name: &str| path(&instance.frontend, &[name]).is_some_and(Value::to_bool);
    typo3_routing::Environment {
        connection: &instance.connection,
        tca: &instance.tca,
        sites: instance.sites(),
        context,
        globals: Globals {
            sim_exec_time: scope.globals.exec_time,
            sim_access_time: scope.globals.access_time(),
            enable_mount_pids: flag("enable_mount_pids"),
            hide_pages_if_not_translated_by_default: flag("hidePagesIfNotTranslatedByDefault"),
        },
        configuration: &instance.routing,
        limit_to_pages: None,
    }
}

/// Whether a route enhancer has an expression in `limitToPages`.
pub(crate) fn limits_to_pages_by_expression(site: &typo3_site::Site) -> bool {
    let Some(typo3_site::Value::Array(enhancers)) = site.configuration.get("routeEnhancers") else {
        return false;
    };
    enhancers.values().any(|enhancer| {
        enhancer
            .as_array()
            .and_then(|enhancer| enhancer.get("limitToPages"))
            .and_then(typo3_site::Value::as_array)
            .is_some_and(|pages| {
                pages
                    .values()
                    .any(|page| matches!(page, typo3_site::Value::String(_)))
            })
    })
}

fn to_record(row: &Array) -> Record {
    row.iter()
        .map(|(key, value)| {
            let field = match value {
                Value::Null | Value::Object(_) => Field::Null,
                Value::Bool(value) => Field::Bool(*value),
                Value::Int(value) => Field::Int(*value),
                Value::Float(value) => Field::Float(*value),
                Value::String(_) => Field::Text(to_string(value)),
                Value::Array(array) => Field::Array(to_record(array)),
            };
            (key_string(key), field)
        })
        .collect()
}

/// `checkRequest()`.
fn check_request(scope: &Scope<'_>, body: &Array) -> Result<(), Error> {
    let input: String = [
        "tableName",
        "pageId",
        "recordId",
        "language",
        "fieldName",
        "command",
        "parentPageId",
        "recordType",
    ]
    .iter()
    .map(|name| string_of(body, name))
    .collect();
    let expected = scope.backend.hash.hmac(
        &input,
        "TYPO3\\CMS\\Backend\\Controller\\FormSlugAjaxController",
        HashAlgo::Sha1,
    );
    if expected != string_of(body, "signature") {
        return Err(Error::exception(
            "InvalidArgumentException",
            1535137045,
            "HMAC could not be verified",
        ));
    }
    Ok(())
}
