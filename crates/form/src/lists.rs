//! What the lists of records and files offer for forms: `ModifyFormDefinitionRecordActionsEventListener`,
//! `ModifyFormDefinitionRecordListRowEventListener` and `ProcessFileListActionsEventListener`.

use typo3_backend::event::{
    AfterRecordListRowPreparedEvent, BackendUris, ModifyRecordListRecordActionsEvent,
    ModifyRecordListTableActionsEvent, ProcessFileListActionsEvent, RecordAction,
};
use typo3_extbase::{CoreServices, Result};
use typo3_fluid_typo3::php::to_int;
use typo3_page_renderer::util::htmlspecialchars;
use typo3_php::Array;
use typo3_resource::event::EventResource;

use crate::array::isset;
use crate::storage::{FORM_DEFINITION_FILE_EXTENSION, TABLE, has_valid_file_extension};

fn editor_uri(uris: &BackendUris, record: &Array, return_url: &str) -> Result<String> {
    let uid = isset(record, "uid").map_or(0, to_int);
    let parameters = [
        ("formPersistenceIdentifier", uid.to_string()),
        ("returnUrl", return_url.to_owned()),
    ];
    uris.uri("form_editor", &parameters.into_iter().collect())
}

/// Opens the form editor. Deletion does not know what refers to a form, so only the manager has it.
pub(crate) fn modify_record_actions(
    event: &mut ModifyRecordListRecordActionsEvent,
    _: &CoreServices,
) -> Result<()> {
    if event.table != TABLE {
        return Ok(());
    }
    if let Some(edit) = event.primary.get_mut("edit") {
        *edit = RecordAction::Link {
            icon: "actions-open".into(),
            title: "core.mod_web_list:edit".into(),
            href: editor_uri(&event.uris, &event.record, &event.list_url)?,
        };
    }
    event.primary.shift_remove("delete");
    Ok(())
}

pub(crate) fn modify_table_actions(
    event: &mut ModifyRecordListTableActionsEvent,
    _: &CoreServices,
) -> Result<()> {
    if event.table == TABLE {
        event
            .actions
            .retain(|action| action != "edit" && action != "delete");
    }
    Ok(())
}

/// The title links to the form editor.
pub(crate) fn modify_record_row(
    event: &mut AfterRecordListRowPreparedEvent,
    _: &CoreServices,
) -> Result<()> {
    if event.table != TABLE {
        return Ok(());
    }
    let uri = editor_uri(&event.uris, &event.record, &event.list_url)?;
    if let Some(label) = event.data.get_mut("__label") {
        let href = format!("href=\"{}\"", htmlspecialchars(&uri));
        *label = replace_links(label, &href);
    }
    Ok(())
}

/// `preg_replace('/href="[^"]*"/', …)` with a text without references to groups.
fn replace_links(html: &str, href: &str) -> String {
    let mut result = String::new();
    let mut rest = html;
    while let Some((before, link)) = rest.split_once("href=\"") {
        let Some((_, after)) = link.split_once('"') else {
            break;
        };
        result.push_str(before);
        result.push_str(href);
        rest = after;
    }
    result + rest
}

/// Files of forms change only in the form editor.
/// `Hooks\\FormFileProvider`: a form keeps its name and is changed in the form editor only.
pub(crate) fn hidden_context_menu_items(table: &str, identifier: &str) -> &'static [&'static str] {
    match table == "sys_file" && identifier.ends_with(FORM_DEFINITION_FILE_EXTENSION) {
        true => &["edit", "rename"],
        false => &[],
    }
}

pub(crate) fn modify_file_actions(
    event: &mut ProcessFileListActionsEvent,
    _: &CoreServices,
) -> Result<()> {
    if let EventResource::File(file) = &event.resource
        && has_valid_file_extension(&file.combined_identifier())
    {
        let disabled = ["edit", "view", "replace", "rename", "download"];
        event
            .actions
            .retain(|action| !disabled.contains(&action.as_str()));
    }
    Ok(())
}
