//! `formvh:gridColumnClassAutoConfiguration`.

use std::any::Any;
use std::collections::HashMap;

use typo3_fluid::view_helper::ArgumentDefinitions;
use typo3_fluid::{Invocation, Result, ViewHelper};
use typo3_fluid_typo3::php::{to_int, value_to_string};
use typo3_php::array::ArrayPath;
use typo3_php::{Key, Value};

use super::render::target;
use super::{ROOT_RENDERABLE, required};
use crate::class;
use crate::translation_frontend::Target;

pub(super) struct GridColumnClassAutoConfiguration;

const CONFIGURATION: &str = "gridColumnClassAutoConfiguration";

/// What the columns of a row need in a view port.
#[derive(Default)]
struct ViewPort {
    /// The columns without a width of their own.
    elements: i64,
    used: i64,
    /// The width of the column that is rendered.
    own: Option<i64>,
}

impl ViewHelper for GridColumnClassAutoConfiguration {
    fn class_name(&self) -> &str {
        class!("ViewHelpers\\GridColumnClassAutoConfigurationViewHelper")
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn initialize_arguments(&self, arguments: &mut ArgumentDefinitions) -> Result<()> {
        required(arguments, "element", ROOT_RENDERABLE)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        let missing = || typo3_fluid_typo3::unsupported("a grid column outside of a grid row");
        let Target::Renderable(element) = target(this, "element")? else {
            return Err(missing());
        };
        if !element.is_enabled() {
            return Ok("".into());
        }
        let row = element.parent().ok_or_else(missing)?;
        let properties = row.properties();
        let Some(configuration) = properties.array_at(&[CONFIGURATION]) else {
            return Ok("".into());
        };
        if configuration.is_empty() {
            return Ok("".into());
        }
        let grid_size = configuration.at(&["gridSize"]).map_or(0, to_int);
        let Some(view_ports) = configuration.array_at(&["viewPorts"]) else {
            return Ok("".into());
        };
        let mut sizes: HashMap<&Key, ViewPort> = HashMap::new();
        for child in row.elements().iter().filter(|child| child.is_enabled()) {
            let properties = child.properties();
            for name in view_ports.keys() {
                let columns = properties
                    .array_at(&[CONFIGURATION, "viewPorts"])
                    .and_then(|view_ports| view_ports.get(name));
                let columns = match columns {
                    Some(Value::Array(view_port)) => {
                        view_port.at(&["numbersOfColumnsToUse"]).map_or(0, to_int)
                    }
                    _ => 0,
                };
                let size = sizes.entry(name).or_default();
                if columns <= 0 {
                    size.elements += 1;
                    continue;
                }
                size.used += columns;
                if child.identifier() == element.identifier() {
                    size.own = Some(columns.min(grid_size));
                }
            }
        }
        let mut classes = Vec::new();
        for (name, view_port) in view_ports.iter() {
            let size = sizes.remove(name).unwrap_or_default();
            let columns = size.own.unwrap_or_else(|| {
                let rest = Some(grid_size - size.used).filter(|rest| *rest >= 1);
                rest.unwrap_or(grid_size).div_euclid(size.elements.max(1))
            });
            let pattern = match view_port {
                Value::Array(view_port) => view_port.at(&["classPattern"]),
                _ => None,
            };
            let pattern = pattern.map_or(Ok(String::new()), value_to_string)?;
            classes.push(pattern.replace("{@numbersOfColumnsToUse}", &columns.to_string()));
        }
        Ok(classes.join(" ").into())
    }
}
