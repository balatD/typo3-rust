//! A page in the backend, and a listener that takes part in access decisions.

use typo3_extbase::mvc::{Response, RouteContext};
use typo3_extbase::{CoreServices, Result};
use typo3_php::{Array, Value};
use typo3_server::event::{self, AfterPageWithRootLineIsResolvedEvent, Record};

const TABLE: &str = "tx___name___domain_model_item";

/// The target of the module in `Configuration/Backend/Modules.yaml`. The server has checked the
/// login, the token and the access to the module; access to records is up to the target.
pub fn overview(context: &RouteContext) -> Result<Response> {
    if !context.user()?.check("tables_select", TABLE) {
        return Ok(Response::new("text/plain", "No access to the items").with_status(403));
    }
    let connection = context.extbase.services().connection();
    let sql = format!("SELECT uid, title FROM {TABLE} WHERE deleted = 0 ORDER BY sorting, uid");
    let mut items = Vec::new();
    for row in connection.fetch_all(&sql, &[])? {
        let edit = Array::from_iter([(row["uid"].as_string(), "edit")]);
        let edit = Array::from_iter([(TABLE, edit)]);
        let link = context.uri("record_edit", &Array::from_iter([("edit", edit)]))?;
        items.push(Value::from(Array::from_iter([
            ("title", row["title"].as_string()),
            ("link", link),
        ])));
    }
    let mut view = context.module_view("Overview/Index");
    view.title = "__Name__".into();
    view.variables.insert("items", Array::from_iter(items));
    Ok(context.module_response(view))
}

/// Nobody reads a page that is marked as closed, or a page below it. The response is sent instead of
/// the page, and an error ends the request.
pub fn deny_closed_pages(
    event: &mut AfterPageWithRootLineIsResolvedEvent,
    _: &CoreServices,
) -> Result<()> {
    let is_closed = |page: &Record| {
        let module = page.get("module");
        module.is_some_and(|module| module.as_string() == "__name___closed")
    };
    if event.page_information.root_line.iter().any(is_closed) {
        event.response = Some(event::Response::html("This page is closed.", 403, &[]));
    }
    Ok(())
}
