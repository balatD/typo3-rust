//! `crates/backend/oracle/Extensions/rust_oracle_listeners` in Rust.

use typo3_authentication::event as authentication;
use typo3_authentication::security::{ReceivedRequestToken, RequestToken};
use typo3_backend::event as backend;
use typo3_core::CoreEvent;
use typo3_datahandler::{AccessListContext, Error as HookError, HookCommand, HookContext};
use typo3_extbase::{CoreServices, Error, Extension, Result};
use typo3_frontend::Response;
use typo3_frontend::event as frontend;
use typo3_mail::event as mail;
use typo3_page::{Field, Record, event as page};
use typo3_php::{Array, Key, Value};
use typo3_resource::event as resource;

fn log(services: &CoreServices, message: String) -> Result<()> {
    let row = [("details".to_string(), message.into())]
        .into_iter()
        .collect();
    services.connection.insert("sys_log", &row)?;
    Ok(())
}

fn fail<T>() -> Result<T> {
    Err(Error::new(
        "RuntimeException",
        1733400001,
        "The listener failed",
    ))
}

fn protect(name: &str) -> Result<()> {
    if name.starts_with("locked") {
        return Err(Error::new(
            "TYPO3\\CMS\\Core\\Resource\\Exception\\InsufficientFileAccessPermissionsException",
            1733400002,
            format!("\"{name}\" is locked"),
        ));
    }
    Ok(())
}

fn title(record: &Record) -> String {
    record
        .get("title")
        .map(Field::as_string)
        .unwrap_or_default()
}

fn text(array: &Array, name: &str) -> String {
    let value = array.get(&Key::from(name)).and_then(Value::as_str);
    value.unwrap_or_default().to_string()
}

fn group(uid: i64, title: &str) -> Array {
    [("uid", Value::Int(uid)), ("title", title.into())]
        .into_iter()
        .collect()
}

fn refused(body: &str) -> Response {
    Response::html(body, 403, &[])
}

/// Registers a listener under the class of its event.
fn on<E: CoreEvent>(
    extension: Extension,
    listener: impl Fn(&mut E, &CoreServices) -> Result<()> + 'static,
) -> Extension {
    extension
        .core_event_listener(E::CLASS, listener)
        .expect("the class of the event")
}

pub fn extension() -> Extension {
    let extension = Extension::new("rust_oracle_listeners");
    files(backend_views(passwords(users(pages(extension))))).data_handler_hook(
        "TYPO3\\CMS\\RustOracleListeners\\DataHandlerHook",
        DataHandlerHook,
    )
}

fn pages(extension: Extension) -> Extension {
    let extension = on(
        extension,
        |event: &mut page::RecordAccessGrantedEvent, _| {
            match title(&event.record).as_str() {
                "Refused section" => event.access_granted = Some(false),
                "Granted section" => event.access_granted = Some(true),
                "Unhidden section" => {
                    event
                        .record
                        .insert("fe_group".into(), Field::Text(String::new()));
                }
                "Broken section" => return fail(),
                _ => {}
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut page::RecordAccessGrantedEvent, _| {
            if title(&event.record) == "Refused section" {
                event.access_granted = Some(true);
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut page::ModifyDefaultConstraintsForDatabaseQueryEvent, _| {
            if event.table == "tt_content" {
                let condition = format!("{}.header <> 'Refused'", event.table_alias);
                event.constraints.insert("oracle".into(), condition);
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut page::BeforePageIsRetrievedEvent, _| {
            match event.page_id {
                110 => event.page_id = 111,
                112 => event.skip_group_access_check = true,
                113 => return fail(),
                _ => {}
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut frontend::BeforePageIsResolvedEvent, _| {
            if event.page_information.id == 114 {
                event.page_information.id = 111;
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut frontend::AfterPageWithRootLineIsResolvedEvent, _| {
            match title(&event.page_information.page_record).as_str() {
                "Response" => event.response = Some(refused("refused after the root line")),
                "Broken page" => return fail(),
                _ => {}
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut frontend::AfterPageAndLanguageIsResolvedEvent, _| {
            if title(&event.page_information.page_record) == "Later response" {
                event.response = Some(refused("refused after the language"));
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut frontend::FilterMenuItemsEvent, _| {
            event
                .filtered_menu_items
                .retain(|page| title(page) != "Not in the menu");
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut frontend::ModifyRecordsAfterFetchingContentEvent, _| {
            event.records.retain(|record| {
                let header = record.get("header").map(|header| header.to_php_string());
                header.as_deref() != Some("Filtered")
            });
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut frontend::BeforePageCacheIdentifierIsHashedEvent, _| {
            let variant = event.request.header_line("X-Variant");
            event
                .page_cache_identifier_parameters
                .insert("variant", variant);
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut frontend::ShouldUseCachedPageDataIfAvailableEvent, _| {
            if !event.request.header_line("X-Fresh").is_empty() {
                event.should_use_cached_page_data = false;
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut frontend::BeforeLoadedPageTsConfigEvent, _| {
            event.ts_config.push(
                "mod.web_list.table.sys_category.hideTable = 1\nmod.web_list.table.backend_layout.hideTable = 1"
                    .into(),
            );
            Ok(())
        },
    );
    on(
        extension,
        |event: &mut frontend::ModifyLoadedPageTsConfigEvent, _| {
            if event
                .root_line
                .last()
                .is_some_and(|page| text(page, "title") == "Storage")
            {
                event.ts_config.push((
                    "oracle".into(),
                    "mod.web_list.table.backend_layout.hideTable = 0".into(),
                ));
            }
            Ok(())
        },
    )
}

fn users(extension: Extension) -> Extension {
    let name = |user: Option<&Array>| user.map(|user| text(user, "username")).unwrap_or_default();
    let extension = on(
        extension,
        |event: &mut authentication::AfterGroupsResolvedEvent, _| {
            match text(&event.user_data, "username").as_str() {
                "ungrouped" => event.groups.clear(),
                "grouped" => {
                    let ids: Vec<_> = event
                        .original_group_ids
                        .iter()
                        .map(i64::to_string)
                        .collect();
                    let title = format!("{} of {}", event.source_database_table, ids.join(","));
                    event.groups.push(group(2, &title));
                }
                "broken groups" => return fail(),
                _ => {}
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        move |event: &mut authentication::ModifyResolvedFrontendGroupsEvent, _| {
            if name(event.user.user.as_ref()) == "demoted" {
                event.groups.clear();
            }
            if event.request.cookies.contains_key("oracle_group") {
                event.groups = vec![group(2, "By cookie")];
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut authentication::BeforeRequestTokenProcessedEvent, _| {
            let query = |name: &str| event.request.query.get(&Key::from(name)).cloned();
            if let Some(kind) = query("oracle_token") {
                let scope = format!("core/user-auth/{}", kind.as_str().unwrap_or_default());
                event.request_token = ReceivedRequestToken::Token(RequestToken::create(&scope, 0));
            }
            if query("oracle_no_token").is_some() {
                event.request_token = ReceivedRequestToken::None;
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        move |event: &mut authentication::AfterUserLoggedInEvent, services| {
            let name = name(event.user.record());
            let kind = if event.user.is_backend() { "BE" } else { "FE" };
            log(services, format!("logged in: {kind} {name}"))?;
            if name == "banned" {
                return fail();
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut authentication::LoginAttemptFailedEvent, services| {
            let kind = if event.user.is_backend() { "BE" } else { "FE" };
            let data = &event.login_data;
            log(
                services,
                format!("login failed: {kind} {} {}", data.uname, data.uident),
            )
        },
    );
    let extension = on(
        extension,
        move |event: &mut authentication::BeforeUserLogoutEvent, _| {
            if name(event.user.record()) == "sticky" {
                event.should_logout = false;
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut authentication::SwitchUserEvent, services| {
            let target = text(&event.target_user, "username");
            let current = text(&event.current_user, "username");
            log(services, format!("switched from {current} to {target}"))?;
            if target == "banned" {
                return fail();
            }
            Ok(())
        },
    );
    on(
        extension,
        |event: &mut authentication::BeforeLoadedUserTsConfigEvent, _| {
            event
                .ts_config
                .push("options.hideModules = web_info".into());
            Ok(())
        },
    )
}

fn passwords(extension: Extension) -> Extension {
    let extension = on(
        extension,
        |event: &mut authentication::MfaVerificationFailedEvent, services| {
            let user = event.user.user.as_ref();
            let name = user.map(|user| text(user, "username")).unwrap_or_default();
            let attempts = event.properties.get(event.provider, "attempts");
            let Some(Value::Int(attempts)) = attempts else {
                return fail();
            };
            log(
                services,
                format!(
                    "second step failed: {name} {} {}{}",
                    event.provider.identifier(),
                    attempts,
                    if event.is_provider_locked() {
                        " locked"
                    } else {
                        ""
                    }
                ),
            )?;
            if name == "broken second step" {
                return fail();
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut backend::PasswordHasBeenResetEvent, services| {
            log(services, format!("password reset: {}", event.user_id))?;
            if event.user_id == 24 {
                return fail();
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut authentication::EnrichPasswordValidationContextDataEvent, services| {
            let data = &mut event.context_data;
            let name = text(&event.user_data, "username");
            let fields: Array = event.user_data.keys().map(|key| key.to_value()).collect();
            let mut detail: Array = [
                Value::from(event.initiating_class.as_str()),
                name.as_str().into(),
                fields.into(),
                data.login_mode.as_str().into(),
                (!data.current_password_hash.is_empty()).into(),
            ]
            .into_iter()
            .collect();
            for field in [
                "newUsername",
                "newUserFirstName",
                "newUserLastName",
                "newUserFullName",
                "currentUsername",
                "currentFullname",
            ] {
                detail.push(text(&data.data, field));
            }
            let detail = typo3_php::format::json_encode(&detail.into(), 0).unwrap();
            let detail = String::from_utf8(detail).unwrap();
            log(services, format!("password context: {detail}"))?;
            match name.as_str() {
                "reuse" => data.current_password_hash.clear(),
                "broken password" => return fail(),
                _ => {}
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut mail::BeforeMailerSentMessageEvent, services| {
            let message = &mut event.message.email;
            let recipient = message.addresses("To")[0].address().to_owned();
            let subject = message.subject().unwrap_or_default();
            log(services, format!("mail to {recipient}: {subject}"))?;
            message.set_text_header("X-Oracle", "listener");
            if recipient == "broken@example.com" {
                return fail();
            }
            Ok(())
        },
    );
    on(
        extension,
        |_: &mut mail::AfterMailerSentMessageEvent, services| log(services, "mail sent".into()),
    )
}

fn backend_views(extension: Extension) -> Extension {
    let extension = on(
        extension,
        |event: &mut backend::ModifyEditFormUserAccessEvent, _| {
            match text(&event.database_row, "header").as_str() {
                "Refused" => event.user_has_access = false,
                "Granted" => event.user_has_access = true,
                "Broken" => return fail(),
                _ => {}
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut backend::ModifyDatabaseQueryForRecordListingEvent, services| {
            if event.table == "tt_content" {
                let refused = services.connection.quote("Refused");
                event.conditions.push(format!("header <> {refused}"));
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut backend::ModifyDatabaseQueryForContentEvent, services| {
            let refused = services.connection.quote("Refused");
            event.conditions.push(format!("header <> {refused}"));
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut backend::AfterPageTreeItemsPreparedEvent, _| {
            event
                .items
                .retain(|item| text(&item.page, "title") != "Refused section");
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut backend::BeforePageTreeIsFilteredEvent, _| {
            match event.search_phrase.as_str() {
                "special" => {
                    event.search_uids.push(2);
                    event.search_parts.push("title = 'Storage'".into());
                }
                "Home" => event.conditions.push("title <> 'Content from Home'".into()),
                _ => {}
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut backend::AfterFileStorageTreeItemsPreparedEvent, _| {
            event.items.retain(|item| item.folder.name() != "secret");
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut backend::ModifyAllowedItemsEvent, _| {
            event.allowed_items.retain(|item| item != "telephone");
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut backend::IsFileSelectableEvent, _| {
            if event.file.name() == "refused.txt" {
                event.is_file_selectable = false;
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut backend::BeforeModuleCreationEvent, _| {
            if event.identifier == "listeners_module" {
                event.configuration.insert("access", "admin");
                event.configuration.insert("path", "/module/changed");
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut backend::SudoModeRequiredEvent, _| {
            let body = typo3_php::array::ArrayPath::at(
                &event.claim,
                &["instruction", "parsedBody", "oracle"],
            );
            if body.and_then(Value::as_str) == Some("trusted") {
                event.verification_required = false;
            }
            Ok(())
        },
    );
    on(
        extension,
        |event: &mut backend::SudoModeVerifyEvent, services| {
            let subjects = match event.claim.get(&Key::from("subjects")) {
                Some(Value::Array(subjects)) => subjects.len(),
                _ => 0,
            };
            let install = if event.use_install_tool_password {
                " install"
            } else {
                ""
            };
            log(services, format!("verify {subjects}{install}"))?;
            if event.password == "second factor" {
                event.verified = true;
            }
            Ok(())
        },
    )
}

fn files(extension: Extension) -> Extension {
    let extension = on(extension, |event: &mut frontend::ModifyFileDumpEvent, _| {
        match event.file.name().as_str() {
            "refused.txt" => event.response = Some(refused("refused")),
            "broken.txt" => return fail(),
            _ => {}
        }
        Ok(())
    });
    let extension = on(
        extension,
        |event: &mut resource::GeneratePublicUrlForResourceEvent, _| {
            if matches!(&event.resource, resource::EventResource::File(file) if file.name() == "signed.txt")
            {
                event.public_url = Some("https://cdn.example.com/signed.txt".into());
            }
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFileAddedEvent, _| {
            protect(&event.file_name)?;
            event.file_name = event.file_name.replace("renamed", "by-listener");
            Ok(())
        },
    );
    let extension = on(
        extension,
        |event: &mut resource::AfterFileAddedEvent, services| {
            let (file, folder) = (event.file.name(), event.folder.identifier());
            log(services, format!("added {file} to {folder}"))
        },
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFileContentsSetEvent, _| {
            protect(&String::from_utf8_lossy(&event.content))
        },
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFileCopiedEvent, _| protect(&event.file.name()),
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFileCreatedEvent, _| protect(&event.file_name),
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFileDeletedEvent, _| protect(&event.file.name()),
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFileMovedEvent, _| protect(&event.target_file_name),
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFileRenamedEvent, _| protect(&event.target_file_name),
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFolderAddedEvent, _| protect(&event.folder_name),
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFolderCopiedEvent, _| protect(event.folder.name()),
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFolderDeletedEvent, _| protect(event.folder.name()),
    );
    let extension = on(
        extension,
        |event: &mut resource::BeforeFolderMovedEvent, _| protect(event.folder.name()),
    );
    on(
        extension,
        |event: &mut resource::BeforeFolderRenamedEvent, _| protect(&event.target_name),
    )
}

struct DataHandlerHook;

fn hook_failed() -> HookError {
    HookError::exception("RuntimeException", 1733400003, "The hook failed")
}

fn log_call(
    connection: &typo3_database::Connection,
    method: &str,
    table: &str,
    message: &str,
) -> std::result::Result<(), HookError> {
    if ["", "tt_content", "sys_category"].contains(&table) {
        let details = format!("{method} {table} {message}").trim_end().to_string();
        let row = [("details".to_string(), details.into())]
            .into_iter()
            .collect();
        connection.insert("sys_log", &row)?;
    }
    Ok(())
}

fn id_of(id: &Value) -> String {
    match typo3_datahandler::php::string(id) {
        id if id.len() > 10 => "NEW".into(),
        id => id,
    }
}

fn keys(array: &Array) -> String {
    let keys: Vec<_> = array
        .keys()
        .map(typo3_datahandler::php::key_string)
        .collect();
    keys.join(",")
}

type HookResult<T = ()> = std::result::Result<T, HookError>;

impl typo3_datahandler::DataHandlerHook for DataHandlerHook {
    fn before_datamap(&self, context: &mut HookContext) -> HookResult {
        let tables = keys(&context.state.datamap);
        log_call(context.connection, "beforeStart", "", &tables)
    }

    fn pre_process_field_array(
        &self,
        fields: &mut Array,
        table: &str,
        id: &Value,
        context: &mut HookContext,
    ) -> HookResult<bool> {
        let header = text(fields, "header");
        let message = format!("{} {header}", id_of(id));
        log_call(context.connection, "preProcessFieldArray", table, &message)?;
        match header.as_str() {
            "broken" => return Err(hook_failed()),
            "changed" => {
                fields.insert("header", "changed by the hook");
            }
            "skipped" => return Ok(false),
            _ => {}
        }
        Ok(true)
    }

    fn check_record_update_access(
        &self,
        table: &str,
        id: i64,
        _: &Array,
        access: Option<bool>,
        context: &mut HookContext,
    ) -> HookResult<Option<bool>> {
        log_call(
            context.connection,
            "checkRecordUpdateAccess",
            table,
            &id.to_string(),
        )?;
        Ok(match (table, id) {
            ("tt_content", 200) => Some(false),
            ("tt_content", 206) => Some(true),
            _ => access,
        })
    }

    fn post_process_field_array(
        &self,
        status: &str,
        table: &str,
        id: &Value,
        fields: &mut Array,
        context: &mut HookContext,
    ) -> HookResult {
        let message = format!("{status} {} {}", id_of(id), keys(fields));
        log_call(context.connection, "postProcessFieldArray", table, &message)?;
        if text(fields, "header") == "completed" {
            fields.insert("subheader", "by the hook");
        }
        Ok(())
    }

    fn after_database_operations(
        &self,
        status: &str,
        table: &str,
        id: &Value,
        fields: &Array,
        context: &mut HookContext,
    ) -> HookResult {
        let string = |name: &str| {
            let value = fields.get(&Key::from(name));
            value
                .map(typo3_datahandler::php::string)
                .unwrap_or_default()
        };
        let uid = context.substituted_id(&typo3_datahandler::php::string(id));
        let message = format!(
            "{status} {} {} {} {}",
            id_of(id),
            uid.unwrap_or(0),
            string("categories"),
            string("assets")
        );
        log_call(
            context.connection,
            "afterDatabaseOperations",
            table,
            &message,
        )
    }

    fn after_datamap(&self, context: &mut HookContext) -> HookResult {
        let errors = context.state.error_log.len().to_string();
        log_call(context.connection, "afterAllOperations", "", &errors)
    }

    fn before_cmdmap(&self, context: &mut HookContext) -> HookResult {
        let tables = keys(&context.state.cmdmap);
        log_call(context.connection, "commands beforeStart", "", &tables)?;
        if let Some(Value::Array(commands)) = context.state.cmdmap.get(&"tt_content".into()) {
            let mut commands = commands.clone();
            commands.remove(&Key::Int(203));
            context.state.cmdmap.insert("tt_content", commands);
        }
        Ok(())
    }

    fn pre_process_command(
        &self,
        command: &HookCommand,
        _: &mut Value,
        context: &mut HookContext,
    ) -> HookResult {
        let update = command.paste_update.map(keys).unwrap_or_default();
        let message = format!("{} {} {update}", command.command, command.id);
        log_call(context.connection, "preProcess", command.table, &message)?;
        if command.id == 205 {
            return Err(hook_failed());
        }
        Ok(())
    }

    fn process_command(
        &self,
        command: &HookCommand,
        _: &mut Value,
        is_processed: &mut bool,
        context: &mut HookContext,
    ) -> HookResult {
        let message = format!("{} {}", command.command, command.id);
        log_call(context.connection, "process", command.table, &message)?;
        if command.id == 201 || command.command == "archive" {
            *is_processed = true;
        }
        Ok(())
    }

    fn delete_record(
        &self,
        table: &str,
        uid: i64,
        record: &Array,
        was_deleted: &mut bool,
        context: &mut HookContext,
    ) -> HookResult {
        let message = format!("{uid} {}", text(record, "header"));
        log_call(context.connection, "deleteAction", table, &message)?;
        if uid == 202 {
            *was_deleted = true;
        }
        Ok(())
    }

    fn post_process_command(
        &self,
        command: &HookCommand,
        _: &Value,
        paste_datamap: &mut Array,
        context: &mut HookContext,
    ) -> HookResult {
        let copies = &context.state.copy_mapping_array;
        let message = format!("{} {} {}", command.command, command.id, keys(copies));
        log_call(context.connection, "postProcess", command.table, &message)?;
        let id = command.id.to_string();
        if let Some(copy) = typo3_datahandler::php::path(copies, &["tt_content", &id]) {
            let copy = typo3_datahandler::php::string(copy);
            let records = typo3_datahandler::php::array_at(paste_datamap, "tt_content");
            let mut records = records.cloned().unwrap_or_default();
            let fields = typo3_datahandler::php::array_at(&records, &copy);
            let mut fields = fields.cloned().unwrap_or_default();
            fields.insert("subheader", "copied");
            records.insert(Key::from(copy.as_str()), fields);
            paste_datamap.insert("tt_content", records);
        }
        Ok(())
    }

    fn after_cmdmap(&self, context: &mut HookContext) -> HookResult {
        let errors = context.state.error_log.len().to_string();
        log_call(context.connection, "afterFinish", "", &errors)
    }

    fn check_modify_access_list(
        &self,
        access_allowed: &mut bool,
        table: &str,
        context: &AccessListContext,
    ) -> HookResult {
        let message = u8::from(*access_allowed).to_string();
        log_call(context.connection, "checkModifyAccessList", table, &message)?;
        let categories =
            typo3_datahandler::php::path(&context.state.datamap, &["sys_category", "1"]);
        if table == "sys_category" && categories.is_some() {
            *access_allowed = false;
        }
        if table == "backend_layout" {
            *access_allowed = true;
        }
        Ok(())
    }
}
