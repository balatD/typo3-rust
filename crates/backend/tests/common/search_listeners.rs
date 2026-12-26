//! `crates/backend/oracle/Extensions/rust_oracle_search` in Rust.

use typo3_backend::event::{
    BeforeLiveSearchFormIsBuiltEvent, BeforeRecordDownloadIsExecutedEvent,
    BeforeRecordDownloadPresetsAreDisplayedEvent, BeforeSearchInDatabaseRecordProviderEvent,
    DownloadPreset, InvestigateMutationsEvent, ModifyConstraintsForLiveSearchEvent,
    ModifyQueryForLiveSearchEvent, ModifyResultItemInLiveSearchEvent, ResultItemAction,
    SearchDemand,
};
use typo3_core::CoreEvent;
use typo3_csp::{Mutation, Policy, Source, Suggestion};
use typo3_extbase::{Error, Extension, Result};
use typo3_frontend::ServerRequest;
use typo3_frontend::event::{PolicyMutatedEvent, PolicyPreparedEvent};
use typo3_php::array::ArrayPath;
use typo3_php::{Key, Value};

fn asks_for(request: &ServerRequest, parameter: &str) -> bool {
    request.uri.query.contains(parameter)
}

fn media(host: &str) -> Mutation {
    Mutation::extend("media-src", vec![Source::parse(host).expect("a host")])
}

fn change_policy(event: &mut PolicyMutatedEvent) -> Result<()> {
    let suffix = match event.request {
        None => ".report",
        Some(_) => "",
    };
    let scope = event.scope.replace([':', '_', '*'], "-");
    event
        .current_policy
        .mutate(&[media(&format!("{scope}{suffix}.example.org"))]);
    if event
        .request
        .as_ref()
        .is_some_and(|request| asks_for(request, "policy=none"))
    {
        event.current_policy = Policy::default();
    }
    Ok(())
}

fn change_nonce(event: &mut PolicyPreparedEvent) -> Result<()> {
    if asks_for(&event.request, "nonce=0") {
        event.behavior.use_nonce = Some(false);
    } else if asks_for(&event.request, "nonce=1") && event.response.is_none() {
        event.behavior.use_nonce = Some(true);
    }
    Ok(())
}

fn suggest(event: &mut InvestigateMutationsEvent) -> Result<()> {
    let directive = event.report.detail("effective-directive");
    if directive.is_ok_and(|directive| ["media-src", "font-src"].contains(&&*directive)) {
        let suggestion = Suggestion {
            mutations: vec![media("https://suggested.example.org")],
            identifier: "listener".into(),
            priority: Some(5),
            label: Some("From a <b>listener</b>".into()),
        };
        event.mutation_suggestions.insert(0, suggestion);
    }
    Ok(())
}

fn change_presets(event: &mut BeforeRecordDownloadPresetsAreDisplayedEvent) -> Result<()> {
    if event.database_table == "tt_content" {
        event
            .presets
            .retain(|preset| preset.identifier != "removed");
        let label = format!("Listener {}", event.id);
        let preset = DownloadPreset::new(&label, &["uid", "header"], "listener");
        event.presets.push(preset);
    }
    Ok(())
}

fn change_download(event: &mut BeforeRecordDownloadIsExecutedEvent) -> Result<()> {
    if event.filename == format!("fail.{}", event.format) {
        return Err(Error::new(
            "RuntimeException",
            1733400003,
            "No download for you",
        ));
    }
    event.header_row.insert("added", "Added");
    let header = Key::from("header");
    event
        .records
        .retain(|record| record.get(&header).and_then(Value::as_str) != Some("=1+1"));
    let added = format!(
        "{} {} {} {} {}",
        event.table,
        event.id,
        event.columns_to_render.len(),
        i64::from(event.hide_translations),
        event.mod_ts_config.iter().count()
    );
    for record in &mut event.records {
        record.insert("added", added.as_str());
    }
    Ok(())
}

fn change_search_form(event: &mut BeforeLiveSearchFormIsBuiltEvent) -> Result<()> {
    event.hints = vec![format!("Hint for {}", event.search_demand.query)];
    event.additional_view_data.insert("hint", "Never seen");
    if event.search_demand.page_id == 60 {
        event.search_demand = SearchDemand::new("From the listener");
    }
    Ok(())
}

fn change_record_search(event: &mut BeforeSearchInDatabaseRecordProviderEvent) -> Result<()> {
    match event.search_demand.query.as_str() {
        "outside" => event.search_page_ids = vec![66],
        "nowhere" => event.search_page_ids = Vec::new(),
        "fewer" => event.search_page_ids.retain(|page| *page != 60),
        "ignored" => event.ignored_tables.push("tt_content".into()),
        _ => return Ok(()),
    }
    event.search_demand = SearchDemand::new("needle");
    Ok(())
}

fn change_search_constraints(event: &mut ModifyConstraintsForLiveSearchEvent) -> Result<()> {
    if event.search_demand.query == "needle" {
        let uid = match event.table_name.as_str() {
            "tt_content" => 1002,
            "pages" => 70,
            _ => 0,
        };
        event.constraints.push(format!("uid = {uid}"));
    }
    Ok(())
}

fn change_search_query(event: &mut ModifyQueryForLiveSearchEvent) -> Result<()> {
    let uid = match event.table_name.as_str() {
        "tt_content" => 315,
        "pages" => 69,
        _ => 0,
    };
    let condition = format!("uid <> {uid} OR uid IS NULL");
    event.conditions.push(condition);
    Ok(())
}

fn change_search_result(event: &mut ModifyResultItemInLiveSearchEvent) -> Result<()> {
    let item = &mut event.result_item;
    let uid = match item.internal_data.at(&["row", "uid"]) {
        Some(Value::Int(uid)) => *uid,
        _ => 0,
    };
    let provider = item.provider.rsplit('\\').next().unwrap_or_default();
    item.type_label = match uid {
        0 => format!("{provider} -"),
        uid => format!("{provider} {uid}"),
    };
    let default = item.default_action.as_ref();
    let default = default.map_or(String::new(), |action| action.identifier.clone());
    item.properties.insert("Default", default);
    item.actions.push(ResultItemAction {
        identifier: "listener".into(),
        label: "Listener".into(),
        icon: None,
        url: "/listener".into(),
    });
    item.extra_data.insert("listener", true);
    if uid == 1002 {
        item.item_title = "Changed".into();
        item.language = None;
        item.thumbnail_url = Some("/thumbnail.png".into());
        item.actions.clear();
        item.default_action = None;
    }
    Ok(())
}

pub fn extension() -> Extension {
    fn on<E: CoreEvent>(extension: Extension, listener: fn(&mut E) -> Result<()>) -> Extension {
        extension
            .core_event_listener(E::CLASS, move |event: &mut E, _| listener(event))
            .expect("the class of the event")
    }
    let extension = Extension::new("rust_oracle_search");
    let extension = on(extension, change_policy);
    let extension = on(extension, change_nonce);
    let extension = on(extension, suggest);
    let extension = on(extension, change_presets);
    let extension = on(extension, change_download);
    let extension = on(extension, change_search_form);
    let extension = on(extension, change_record_search);
    let extension = on(extension, change_search_constraints);
    let extension = on(extension, change_search_query);
    on(extension, change_search_result)
}
