//! `rd:targetPageRecord`: the page a redirect leads to.

use std::any::Any;

use typo3_authentication::php::to_int;
use typo3_extbase::Error;
use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{ArgumentDefinition, Exception, Invocation, Result, ViewHelper};
use typo3_fluid_typo3::Services;
use typo3_fluid_typo3::php::value_to_string;
use typo3_fluid_typo3::resource::files_of;
use typo3_php::array::ArrayPath;
use typo3_php::{Array, Value};

use crate::class;
use crate::permission::{find_record, is_unknown_link};

pub(crate) struct TargetPageRecord;

impl ViewHelper for TargetPageRecord {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\TargetPageRecordViewHelper")
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        let target = ArgumentDefinition::new("target", "string", "The target of the redirect.");
        arguments.register(target.required())?;
        Ok(())
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let target = match this.argument("target") {
            Value::Null => String::new(),
            target => value_to_string(&target)?,
        };
        let page = match target.starts_with("t3://page") {
            true => page(this, &target).map_err(Exception::from)?,
            false => None,
        };
        Ok(Value::Array(page.unwrap_or_default()))
    }
}

fn page(this: &Invocation, target: &str) -> typo3_extbase::Result<Option<Array>> {
    let context = this.rendering_context();
    let links = typo3_extbase::link_service(files_of(&context)?);
    let link = links.resolve_by_string_representation(target.as_bytes());
    let link = match link.map_err(Error::from) {
        Ok(link) => link,
        Err(error) if is_unknown_link(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    let page = link.at(&["pageuid"]).map_or(0, to_int);
    let services = Services::of(&context)?;
    let Some(connection) = services.connection.as_ref().filter(|_| page != 0) else {
        return Ok(None);
    };
    find_record(connection, &services.tca, "pages", page, &["*"], true)
}
