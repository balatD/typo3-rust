//! The hooks of the DataHandler.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use typo3_backend::event::{AfterHistoryRollbackFinishedEvent, BeforeHistoryRollbackStartEvent};
use typo3_datahandler::log::{action, error};
use typo3_datahandler::php::{array_merge, get, int, is_integer_string, key_string, string};
use typo3_datahandler::{DataHandlerHook, Error, HookContext};
use typo3_extbase::{Extension, hook_services};
use typo3_fluid_typo3::messaging::Severity;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Key, Value};

use crate::change_item::{self, SlugRedirectChangeItem};
use crate::permission::{PermissionGuard, record};
use crate::slug::{self, CORRELATION_ID_IDENTIFIER};
use crate::{TABLE, cache, class, integrity, short_url};

type Result<T> = std::result::Result<T, Error>;

/// The update signal with the notifications for the browser.
pub(crate) const SLUG_CHANGED: &str = "redirects:slugChanged";

pub(crate) fn register(extension: Extension) -> Extension {
    let slug_update = SlugUpdate::default();
    let (disabled, enabled) = (
        slug_update.is_disabled.clone(),
        slug_update.is_disabled.clone(),
    );
    extension
        // A rollback writes the old slug, for which nothing else may change
        .listen_to_core(move |_: &mut BeforeHistoryRollbackStartEvent, _| {
            disabled.set(true);
            Ok(())
        })
        .listen_to_core(move |_: &mut AfterHistoryRollbackFinishedEvent, _| {
            enabled.set(false);
            Ok(())
        })
        .data_handler_hook(class!("Hooks\\DataHandlerSlugUpdateHook"), slug_update)
        .data_handler_hook(class!("Hooks\\HandleNewQrCodeRecord"), NewQrCode)
        .data_handler_hook(class!("Hooks\\HandleNewShortUrlRecord"), NewShortUrl)
        .data_handler_hook(
            class!("Hooks\\DataHandlerPermissionGuardHook"),
            PermissionGuardHook,
        )
        .data_handler_hook(
            class!("Hooks\\DataHandlerShadowedRedirectHook"),
            ShadowedRedirects,
        )
        .data_handler_hook(class!("Hooks\\DataHandlerCacheFlushingHook"), CacheFlushing)
}

/// `MathUtility::canBeInterpretedAsInteger($id)`: whether the record exists.
fn is_uid(id: &Value) -> bool {
    is_integer_string(&string(id))
}

/// What both types have in common that need no decision of the editor.
fn set_defaults(fields: &mut Array) {
    for (name, value) in [
        ("keep_query_parameters", 1),
        ("protected", 1),
        ("is_regexp", 0),
        ("disabled", 0),
    ] {
        fields.insert(name, value);
    }
}

fn is_type(fields: &Array, redirect_type: &str) -> bool {
    get(fields, "redirect_type").and_then(Value::as_str) == Some(redirect_type)
}

/// Creates redirects and updates the slugs of subpages when the slug of a page changes.
#[derive(Default)]
struct SlugUpdate {
    /// `$persistedChangedItems`: the pages of the running request as they were.
    items: RefCell<HashMap<i64, SlugRedirectChangeItem>>,
    /// `$notifications` with the id of the request, which reports all of them at once.
    notifications: RefCell<(String, Array)>,
    is_disabled: Rc<Cell<bool>>,
}

/// `isNestedHookInvocation()`: the service itself changes slugs.
fn is_nested(context: &HookContext) -> bool {
    let aspects = context.state.correlation_id.aspects();
    aspects
        .iter()
        .any(|aspect| aspect == CORRELATION_ID_IDENTIFIER)
}

impl DataHandlerHook for SlugUpdate {
    fn pre_process_field_array(
        &self,
        fields: &mut Array,
        table: &str,
        id: &Value,
        context: &mut HookContext,
    ) -> Result<bool> {
        if self.is_disabled.get() {
            return Ok(true);
        }
        if table == TABLE && !is_uid(id) {
            let user = context.user.user_field("uid");
            fields.insert("createdby", user.cloned().unwrap_or(Value::Null));
            return Ok(true);
        }
        if table != "pages" || is_nested(context) || !is_uid(id) {
            return Ok(true);
        }
        let page = int(id);
        self.items.borrow_mut().remove(&page);
        if !get(fields, "slug").is_some_and(Value::to_bool) {
            return Ok(true);
        }
        let extbase = hook_services(context)?;
        let record = record(&extbase, "pages", page, &["*"], true)?;
        if !context.has_permission_to_update_page(&record.unwrap_or_default())? {
            return Ok(true);
        }
        if let Some(item) = change_item::create(&extbase, page, None)? {
            self.items.borrow_mut().insert(page, item);
        }
        Ok(true)
    }

    fn after_database_operations(
        &self,
        status: &str,
        table: &str,
        id: &Value,
        fields: &Array,
        context: &mut HookContext,
    ) -> Result<()> {
        let slug = get(fields, "slug").filter(|slug| slug.to_bool());
        let (Some(slug), "pages", "update") = (slug, table, status) else {
            return Ok(());
        };
        if self.is_disabled.get() || is_nested(context) {
            return Ok(());
        }
        let Some(mut item) = self.items.borrow_mut().remove(&int(id)) else {
            return Ok(());
        };
        let original = get(&item.original, "slug").map(string).unwrap_or_default();
        if original.is_empty() || original == string(slug) {
            return Ok(());
        }
        item.changed = Some(array_merge(&item.original, fields));
        let Some(notification) = slug::rebuild_slugs(&item, context)? else {
            return Ok(());
        };
        let host = context.host()?;
        let (request, mut notifications) = self.notifications.take();
        if request != host.request_id() {
            notifications = Array::new();
        }
        notifications.push(notification);
        self.notifications
            .replace((host.request_id(), notifications.clone()));
        let parameter = [("notifications", notifications)].into_iter().collect();
        host.set_update_signal(SLUG_CHANGED, Value::Array(parameter))
    }
}

struct NewQrCode;

impl DataHandlerHook for NewQrCode {
    fn pre_process_field_array(
        &self,
        fields: &mut Array,
        table: &str,
        id: &Value,
        context: &mut HookContext,
    ) -> Result<bool> {
        let has_path = get(fields, "source_path").is_some_and(|path| !path.is_null());
        if table == TABLE && is_type(fields, "qrcode") && !has_path && !is_uid(id) {
            fields.insert("source_path", context.run.unique_id("/_redirect/"));
            set_defaults(fields);
        }
        Ok(true)
    }
}

struct NewShortUrl;

impl DataHandlerHook for NewShortUrl {
    fn pre_process_field_array(
        &self,
        fields: &mut Array,
        table: &str,
        id: &Value,
        context: &mut HookContext,
    ) -> Result<bool> {
        if table != TABLE || is_uid(id) || !is_type(fields, "short_url") {
            return Ok(true);
        }
        set_defaults(fields);
        let path = match get(fields, "source_path") {
            Some(Value::Array(path)) if !path.is_empty() => {
                return Err(Error::unsupported("a list as path of a short URL"));
            }
            Some(path) if path.to_bool() => string(path),
            _ => return Ok(false),
        };
        let path = match path.starts_with('/') {
            true => path,
            false => format!("/{path}"),
        };
        fields.insert("source_path", path.as_str());
        let host = match get(fields, "source_host") {
            None | Some(Value::Null | Value::Array(_)) => {
                let message =
                    "isUniqueShortUrl(): Argument #1 ($sourceHost) must be of type string";
                return Err(Error::exception("TypeError", 0, message));
            }
            Some(host) => string(host),
        };
        if short_url::is_unique(&*hook_services(context)?, &host, &path)? {
            return Ok(true);
        }
        let label = "redirects.modules.short_urls:validation.duplicate_short_url";
        let message = context.run.label(label);
        let severity = Severity::Error.value();
        context
            .host()?
            .enqueue_flash_message("", &message, severity)?;
        Ok(false)
    }
}

/// Refuses redirects whose source host or target the user has no access to.
struct PermissionGuardHook;

impl DataHandlerHook for PermissionGuardHook {
    fn pre_process_field_array(
        &self,
        fields: &mut Array,
        table: &str,
        id: &Value,
        context: &mut HookContext,
    ) -> Result<bool> {
        if table != TABLE {
            return Ok(true);
        }
        let extbase = hook_services(context)?;
        let mut redirect = fields.clone();
        let is_missing = |name: &str| get(fields, name).is_none_or(Value::is_null);
        // A change of other fields is checked with the host and the target the record has
        if is_uid(id) && (is_missing("source_host") || is_missing("target")) {
            let stored = record(&extbase, TABLE, int(id), &["source_host", "target"], true)?;
            for (name, value) in stored.unwrap_or_default().iter() {
                if !redirect.contains_key(name) {
                    redirect.insert(name.clone(), value.clone());
                }
            }
        }
        if PermissionGuard::new(&extbase)?.allows(&redirect)? {
            return Ok(true);
        }
        let error = error::USER_ERROR;
        if is_uid(id) {
            let details = "Attempt to modify sys_redirect record \"%d\" is disallowed";
            let data = Array::from_iter([id.clone()]);
            context.log(TABLE, int(id), action::UPDATE, error, details, data, -1);
        } else {
            let details = "Attempt to create a new sys_redirect record is disallowed";
            context.log(TABLE, 0, action::INSERT, error, details, Array::new(), -1);
        }
        Ok(false)
    }
}

/// Marks redirects that another one with the same source comes before, and tells the user.
struct ShadowedRedirects;

impl DataHandlerHook for ShadowedRedirects {
    fn after_datamap(&self, context: &mut HookContext) -> Result<()> {
        let redirects = context.state.datamap.array_at(&[TABLE]);
        let ids = redirects.into_iter().flat_map(Array::keys);
        let uids: Vec<i64> = ids
            .map(|id| match is_uid(&id.to_value()) {
                true => int(&id.to_value()),
                false => context.substituted_id(&key_string(id)).unwrap_or(0),
            })
            .filter(|uid| *uid > 0)
            .collect();
        update_shadowed(&uids, context)
    }

    fn after_cmdmap(&self, context: &mut HookContext) -> Result<()> {
        let redirects = context.state.cmdmap.array_at(&[TABLE]);
        let ids = redirects.into_iter().flat_map(Array::keys);
        let uids: Vec<i64> = ids.map(|id| int(&id.to_value())).collect();
        update_shadowed(&uids, context)
    }
}

/// The `source_host` a redirect had before (`oldRecord`) or has after the change (`newRecord`).
fn changed_host(context: &HookContext, uid: i64, record: &str) -> Option<String> {
    let changes = context.history_records.get(&format!("{TABLE}:{uid}"))?;
    let host = changes.at(&[record, "source_host"])?;
    (!host.is_null()).then(|| string(host))
}

fn update_shadowed(uids: &[i64], context: &mut HookContext) -> Result<()> {
    if uids.is_empty() {
        return Ok(());
    }
    let extbase = hook_services(context)?;
    let mut hosts = Vec::new();
    for uid in uids {
        hosts.extend(cache::host_of(&extbase, *uid)?);
    }
    hosts.extend(
        uids.iter()
            .filter_map(|uid| changed_host(context, *uid, "oldRecord")),
    );
    // An empty source host is treated like "*" when matching redirects.
    if hosts.iter().any(|host| host.is_empty() || host == "*") {
        hosts.extend(["".to_string(), "*".to_string()]);
    }
    hosts.sort();
    hosts.dedup();
    let mut reported: Vec<i64> = Vec::new();
    for redirect in integrity::update_shadowed(&extbase, &hosts)? {
        let (uid, by) = (redirect.uid, redirect.shadowed_by.unwrap_or(0));
        if reported.contains(&uid) || !(uids.contains(&uid) || uids.contains(&by)) {
            continue;
        }
        reported.push(uid);
        let label = |name: &str| {
            context
                .run
                .label(&format!("redirects.module_redirect:{name}"))
        };
        let message = label("shadowed_redirect.message");
        let message = typo3_datahandler::php::sprintf(&message, &[uid.into(), by.into()]);
        context.host()?.enqueue_flash_message(
            &label("shadowed_redirect.title"),
            &message.unwrap_or_default(),
            Severity::Warning.value(),
        )?;
    }
    Ok(())
}

struct CacheFlushing;

impl DataHandlerHook for CacheFlushing {
    fn clear_cache_post_process(
        &self,
        table: &str,
        uid: i64,
        context: &mut HookContext,
    ) -> Result<()> {
        let state = &context.state;
        let is_command = state.cmdmap.at(&[TABLE, &uid.to_string()]).is_some();
        if table != TABLE || !(is_command || state.datamap.contains_key(&Key::from(TABLE))) {
            return Ok(());
        }
        let extbase = hook_services(context)?;
        let changes = ["oldRecord", "newRecord"];
        let changes = changes.into_iter();
        let mut hosts: Vec<String> = changes
            .filter_map(|record| changed_host(context, uid, record))
            .collect();
        if hosts.is_empty() && is_command {
            let host = cache::host_of(&extbase, uid)?;
            hosts.extend(host.map(|host| match host.as_str() {
                "" | "0" => "*".to_string(),
                _ => host,
            }));
        }
        if hosts.is_empty() {
            cache::rebuild_all(&extbase)?;
        }
        for host in hosts {
            cache::rebuild_for_host(&*extbase, &host)?;
        }
        Ok(())
    }
}
