//! The `core:` ViewHelpers (`TYPO3\CMS\Core\ViewHelpers`).

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Exception, Invocation, ViewHelper};
use typo3_page_renderer::UriGenerationOptions;
use typo3_php::Value;

use super::{arg, arg_default, arg_opt_string, arg_required, class, request, services, string};
use crate::Result;
use crate::icon::{IconSize, IconState};

/// `IconSize::from()`: a `ValueError` for unknown sizes.
pub(crate) fn icon_size(value: &Value) -> Result<IconSize> {
    let text = string(value)?;
    IconSize::try_from(&text).ok_or_else(|| {
        Exception::new(
            "ValueError",
            format!(
                "\"{text}\" is not a valid backing value for enum TYPO3\\CMS\\Core\\Imaging\\IconSize"
            ),
            0,
        )
    })
}

/// `core:icon`.
#[derive(Default)]
pub struct Icon;

impl ViewHelper for Icon {
    class!("TYPO3\\CMS\\Core\\ViewHelpers\\IconViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(
            arguments,
            "identifier",
            "string",
            "Identifier of the icon as registered in the Icon Registry.",
        )?;
        arg_default(
            arguments,
            "size",
            "string",
            "Desired size of the icon. All values of the IconSize enum are allowed, these are: \"small\", \"default\", \"medium\", \"large\" and \"mega\".",
            "small",
        )?;
        arg(
            arguments,
            "overlay",
            "string",
            "Identifier of an overlay icon as registered in the Icon Registry.",
        )?;
        arg_default(
            arguments,
            "state",
            "string",
            "Sets the state of the icon. All values of the Icons.states enum are allowed, these are: \"default\" and \"disabled\".",
            "default",
        )?;
        arg(
            arguments,
            "alternativeMarkupIdentifier",
            "string",
            "Alternative icon identifier. Takes precedence over the identifier if supported by the IconProvider.",
        )?;
        arg(arguments, "title", "string", "Title for the icon")
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let identifier = string(&this.argument("identifier"))?;
        let size = icon_size(&this.argument("size"))?;
        let overlay = arg_opt_string(this, "overlay")?;
        let state = IconState::try_from(&string(&this.argument("state"))?);
        let alternative = arg_opt_string(this, "alternativeMarkupIdentifier")?;
        let icon = services
            .icon_factory
            .get_icon(&identifier, size, overlay.as_deref(), state)?;
        let title = this.argument("title");
        if title.to_bool() {
            icon.set_title(Some(&string(&title)?));
        }
        Ok(Value::from(icon.render(alternative.as_deref())?))
    }
}

/// `core:iconForRecord`.
#[derive(Default)]
pub struct IconForRecord;

impl ViewHelper for IconForRecord {
    class!("TYPO3\\CMS\\Core\\ViewHelpers\\IconForRecordViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "table",
            "string",
            "the table for the record icon, not evaluated for record objects",
        )?;
        arg(
            arguments,
            "row",
            "array|TYPO3\\CMS\\Core\\Domain\\RecordInterface",
            "the record row or record object",
        )?;
        arg(
            arguments,
            "record",
            "array|TYPO3\\CMS\\Core\\Domain\\RecordInterface",
            "the record object or record row, interchangeable with \"row\"",
        )?;
        arg_default(arguments, "size", "string", "the icon size", "small")?;
        arg(
            arguments,
            "alternativeMarkupIdentifier",
            "string",
            "alternative markup identifier",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let row = this.argument("row");
        let record = this.argument("record");
        if !row.is_null() && !record.is_null() {
            return Err(Exception::invalid_argument_value(
                "The arguments \"row\" and \"record\" of <core:iconForRecord> are interchangeable, only one of them can be given.",
                1788361133,
            ));
        }
        let record = if record.is_null() { row } else { record };
        if record.is_null() {
            return Err(Exception::invalid_argument_value(
                "<core:iconForRecord> requires either the argument \"row\" or \"record\" to be given.",
                1788361134,
            ));
        }
        let size = icon_size(&this.argument("size"))?;
        let alternative = arg_opt_string(this, "alternativeMarkupIdentifier")?;
        let Value::Array(row) = record else {
            return Err(crate::unsupported("record objects (RecordInterface)"));
        };
        let table = match this.argument("table") {
            Value::String(table) if !table.is_empty() => {
                String::from_utf8_lossy(&table).into_owned()
            }
            _ => {
                return Err(Exception::invalid_argument_value(
                    "<core:iconForRecord> requires the argument \"table\" when a record row array is given.",
                    1788361135,
                ));
            }
        };
        let services = services(this)?;
        let icon = services
            .icon_factory
            .get_icon_for_record(&table, &row, size)?;
        Ok(Value::from(icon.render(alternative.as_deref())?))
    }
}

/// `core:iconForResource`.
#[derive(Default)]
pub struct IconForResource;

impl ViewHelper for IconForResource {
    class!("TYPO3\\CMS\\Core\\ViewHelpers\\IconForResourceViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg_required(
            arguments,
            "resource",
            "TYPO3\\CMS\\Core\\Resource\\ResourceInterface",
            "Resource",
        )?;
        arg_default(arguments, "size", "string", "The icon size", "small")?;
        arg(arguments, "overlay", "string", "Overlay identifier")?;
        arg_default(
            arguments,
            "options",
            "array",
            "An associative array with additional options",
            typo3_php::Array::new(),
        )?;
        arg(
            arguments,
            "alternativeMarkupIdentifier",
            "string",
            "Alternative markup identifier",
        )
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        match this.argument("resource") {
            Value::Object(object)
                if object.instance_of("TYPO3\\CMS\\Core\\Resource\\ResourceInterface") =>
            {
                Err(crate::unsupported("icons of FAL resources"))
            }
            _ => Ok(Value::from("")),
        }
    }
}

/// `core:normalizedUrl`.
#[derive(Default)]
pub struct NormalizedUrl;

impl ViewHelper for NormalizedUrl {
    class!("TYPO3\\CMS\\Core\\ViewHelpers\\NormalizedUrlViewHelper");

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        arg(
            arguments,
            "pathOrUrl",
            "string",
            "Absolute path to file using EXT: syntax or URL.",
        )
    }

    fn content_argument_name(&self) -> Option<&str> {
        Some("pathOrUrl")
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let services = services(this)?;
        let path = string(&this.render_children()?)?;
        let resource = services
            .resources
            .create_public_resource(&path)
            .map_err(crate::resource_error)?;
        let request = request(this).map(|request| request.resource_request());
        let uri = services
            .resources
            .generate_uri(
                &resource,
                request.as_ref(),
                &UriGenerationOptions {
                    absolute_uri: true,
                    ..UriGenerationOptions::default()
                },
            )
            .map_err(crate::resource_error)?;
        Ok(Value::from(uri))
    }
}
