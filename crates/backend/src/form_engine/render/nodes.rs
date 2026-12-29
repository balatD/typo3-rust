//! The nodes extensions register in `SYS/formEngine/nodeRegistry`
//! (`NodeFactory::getAdditionalNodeTypesFromConfiguration()`).

use std::collections::HashMap;

use typo3_extbase::form_node::{FormHost, FormNodeContext, NodeResult};
use typo3_page_renderer::JavaScriptModuleInstruction;
use typo3_php::{Array, Key, Value};

use super::{Attributes, ControlResult};
use crate::Error;
use crate::extbase::{from_extbase_error, to_extbase_error};
use crate::form_engine::{FormData, FormEngine, unique_id};
use crate::php::{to_int, to_string};

/// The class of the node with the highest priority by its name.
pub(crate) type NodeTypes = HashMap<String, String>;

fn node_types(registry: &Array) -> Result<NodeTypes, Error> {
    let exception =
        |code, message| Error::exception("TYPO3\\CMS\\Backend\\Form\\Exception", code, message);
    let mut types: HashMap<String, (i64, String)> = HashMap::new();
    let mut registered = Vec::new();
    for entry in registry.values() {
        let part = |name: &str| match entry {
            Value::Array(entry) => entry.get(&Key::from(name)).filter(|value| !value.is_null()),
            _ => None,
        };
        let (Some(name), Some(class), Some(priority)) =
            (part("nodeName"), part("class"), part("priority"))
        else {
            return Err(exception(
                1432207533,
                "Key class, nodeName or priority missing for an entry in $GLOBALS['TYPO3_CONF_VARS']['SYS']['formEngine']['nodeRegistry']".to_string(),
            ));
        };
        let (name, class, priority) = (to_string(name), to_string(class), to_int(priority));
        if !(0..=100).contains(&priority) {
            return Err(exception(
                1432223531,
                format!(
                    "Priority of element {name} with class {class} is {priority}, but must between 0 and 100"
                ),
            ));
        }
        if registered.contains(&(name.clone(), priority)) {
            return Err(exception(
                1432223893,
                format!(
                    "Element {name} already has an override registered with priority {priority}"
                ),
            ));
        }
        registered.push((name.clone(), priority));
        if types
            .get(&name)
            .is_none_or(|(highest, _)| priority > *highest)
        {
            types.insert(name, (priority, class));
        }
    }
    let types = types.into_iter();
    Ok(types.map(|(name, (_, class))| (name, class)).collect())
}

impl FormEngine<'_, '_, '_> {
    /// The class an extension registers for a render type.
    pub(super) fn registered_node(&self, render_type: &str) -> Result<Option<String>, Error> {
        if let Some(types) = self.node_types.get() {
            return Ok(types.get(render_type).cloned());
        }
        let types = match self.sys(&["formEngine", "nodeRegistry"]) {
            Some(Value::Array(registry)) => node_types(registry)?,
            _ => NodeTypes::new(),
        };
        Ok(self
            .node_types
            .get_or_init(|| types)
            .get(render_type)
            .cloned())
    }

    pub(super) fn node_of_extension(
        &self,
        data: &FormData,
        class: &str,
    ) -> Result<NodeResult, Error> {
        let registry = &self.shell.scope.instance.extbase().registry;
        let node = registry.form_node(class).map_err(from_extbase_error)?;
        let form = Host { engine: self, data };
        crate::extbase::with_module_host(self.shell, |extbase, host| {
            node(&FormNodeContext {
                data: &data.data,
                extbase,
                host,
                form: &form,
            })
        })
    }
}

impl FormEngine<'_, '_, '_> {
    pub(super) fn control_of_extension(
        &self,
        data: &FormData,
        class: &str,
    ) -> Result<Option<ControlResult>, Error> {
        let registry = &self.shell.scope.instance.extbase().registry;
        let render = registry.field_control(class).map_err(from_extbase_error)?;
        let form = Host { engine: self, data };
        let control = crate::extbase::with_module_host(self.shell, |extbase, host| {
            render(&FormNodeContext {
                data: &data.data,
                extbase,
                host,
                form: &form,
            })
        })?;
        Ok(control.map(|control| {
            let mut link_attributes = Attributes::default();
            for (name, value) in control.link_attributes {
                link_attributes.set(&name, value);
            }
            ControlResult {
                icon_identifier: control.icon_identifier,
                title: control.title,
                link_attributes,
                result: NodeResult {
                    java_script_modules: control.java_script_modules,
                    ..NodeResult::default()
                },
            }
        }))
    }

    /// `resolveJavaScriptEvaluation()` for those of a list that extensions have registered.
    pub(super) fn evaluation_scripts(&self, evaluations: &[String], result: &mut NodeResult) {
        let extensions = self.shell.scope.instance.extbase();
        let registered = &extensions.data_handler_hooks.evaluations;
        for class in evaluations {
            if registered.iter().any(|(known, _)| known == class)
                && let Some((module, export)) = extensions.registry.evaluation_script(class)
            {
                let mut module = JavaScriptModuleInstruction::create(module, Some(export));
                let class = Value::from(class.as_str());
                module.invoke(Some("registerCustomEvaluation"), vec![class]);
                result.module(module);
            }
        }
    }
}

/// FormEngine for the node of an extension.
struct Host<'n, 'h, 's, 'a> {
    engine: &'n FormEngine<'h, 's, 'a>,
    data: &'n FormData,
}

impl Host<'_, '_, '_, '_> {
    fn form_data(&self, data: &Array) -> FormData {
        FormData {
            data: data.clone(),
            site: self.data.site.clone(),
        }
    }
}

impl FormHost for Host<'_, '_, '_, '_> {
    fn render(&self, data: &Array) -> typo3_extbase::Result<NodeResult> {
        let result = self.engine.render(&self.form_data(data));
        result.map_err(to_extbase_error)
    }

    fn expansion(
        &self,
        data: &Array,
        kind: &str,
        defaults: Array,
    ) -> typo3_extbase::Result<NodeResult> {
        let data = self.form_data(data);
        let result = self.engine.render_expansion(&data, kind, defaults);
        result.map_err(to_extbase_error)
    }

    fn label(&self, data: &Array, for_id: &str) -> typo3_extbase::Result<String> {
        let label = self.engine.render_label(&self.form_data(data), for_id);
        label.map_err(to_extbase_error)
    }

    fn fieldset(&self, data: &Array, inner_html: &str) -> typo3_extbase::Result<String> {
        let data = self.form_data(data);
        let html = self.engine.wrap_with_fieldset_and_legend(&data, inner_html);
        html.map_err(to_extbase_error)
    }

    fn icon_html(&self, icon: &str, title: &str) -> typo3_extbase::Result<String> {
        let html = self.engine.select_icon_html(icon, title);
        html.map_err(to_extbase_error)
    }

    fn unique_id(&self, prefix: &str) -> String {
        unique_id(prefix)
    }

    fn date(&self, timestamp: i64) -> typo3_extbase::Result<Value> {
        let date = super::datetime::from_timestamp(timestamp, &self.engine.timezone());
        date.map_err(to_extbase_error)
    }
}
