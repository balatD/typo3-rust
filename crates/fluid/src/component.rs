//! Fluid components: template-based ViewHelpers from a component collection.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use typo3_php::{Array, Key, Value, string};

use crate::context::RenderingContext;
use crate::error::{Exception, Result, UNRESOLVABLE_VIEW_HELPER_EXCEPTION};
use crate::node::{Node, NodeRef, ViewHelperNode, evaluate, evaluate_child_nodes};
use crate::php;
use crate::resolver::{ResolverDelegate, ViewHelperRegistry, ViewHelperResolver};
use crate::template_paths::TemplatePaths;
use crate::view::TemplateView;
use crate::view_helper::{
    ArgumentDefinitions, ContainerValue, Invocation, ViewHelper, ViewHelperVariableContainer,
};
use crate::view_helpers::structure::{SLOT_VIEW_HELPER, SlotClosure};

/// The class every component node resolves to.
pub const ADAPTER_CLASS: &str = "TYPO3Fluid\\Fluid\\Core\\Component\\ComponentAdapter";

/// `ComponentDefinition`.
pub struct ComponentDefinition {
    pub name: Vec<u8>,
    pub argument_definitions: Rc<ArgumentDefinitions>,
    pub additional_arguments_allowed: bool,
    pub available_slots: Vec<String>,
}

/// `ComponentDefinitionProviderInterface` with the renderer of `getComponentRenderer()`.
pub trait ComponentDefinitionProvider {
    fn component_definition(&self, name: &[u8]) -> Result<Rc<ComponentDefinition>>;

    fn render_component(
        &self,
        name: &[u8],
        arguments: Array,
        slots: Vec<(Key, SlotClosure)>,
        parent: &RenderingContext,
    ) -> Result<Value>;
}

/// A component collection (`AbstractComponentCollection` subclasses): where the component
/// templates live and how names map to them.
pub trait ComponentCollection {
    /// `static::class`, the namespace templates refer to.
    fn class_name(&self) -> &str;

    fn template_paths(&self) -> Rc<TemplatePaths>;

    /// `resolveTemplateName()`: `atom.button` becomes `Atom/Button/Button`.
    fn resolve_template_name(&self, name: &[u8]) -> String {
        let mut fragments: Vec<String> = name
            .split(|&c| c == b'.')
            .map(|part| String::from_utf8_lossy(&string::ucfirst(part)).into_owned())
            .collect();
        let last = fragments.pop().unwrap_or_default();
        let path = fragments.join("/");
        if path.is_empty() {
            format!("{last}/{last}")
        } else {
            format!("{path}/{last}/{last}")
        }
    }

    fn additional_variables(&self, name: &[u8]) -> Array {
        let _ = name;
        Array::new()
    }

    fn additional_arguments_allowed(&self, name: &[u8]) -> bool {
        let _ = name;
        false
    }
}

thread_local! {
    static STRUCTURE_REGISTRY: Rc<ViewHelperRegistry> = ViewHelperRegistry::standalone();
}

/// A component collection as resolver delegate, with its definition cache.
pub struct ComponentCollectionDelegate {
    collection: Rc<dyn ComponentCollection>,
    definitions: RefCell<HashMap<Vec<u8>, Rc<ComponentDefinition>>>,
}

impl ComponentCollectionDelegate {
    pub fn new(collection: Rc<dyn ComponentCollection>) -> Self {
        Self {
            collection,
            definitions: RefCell::new(HashMap::new()),
        }
    }

    pub fn collection(&self) -> &Rc<dyn ComponentCollection> {
        &self.collection
    }
}

impl ResolverDelegate for ComponentCollectionDelegate {
    fn resolve_view_helper_class_name(&self, name: &[u8]) -> Result<String> {
        let template = self.collection.resolve_template_name(name);
        let paths = self.collection.template_paths();
        if let Err(error) = paths.resolve_template_file_for_controller_and_action_and_format(
            "Default", &template, None, true,
        ) {
            let evaluated = if error.evaluated_template_paths().is_empty() {
                "No paths configured.".to_owned()
            } else {
                format!(
                    "The following file paths were evaluated: \"{}\"",
                    error.evaluated_template_paths().join("\", \"")
                )
            };
            return Err(Exception::new(
                UNRESOLVABLE_VIEW_HELPER_EXCEPTION,
                format!(
                    "The component template \"{template}\" in format \".{}\" could not be found in the configured template paths. {evaluated}",
                    paths.format()
                ),
                1748511297,
            ));
        }
        Ok(ADAPTER_CLASS.to_owned())
    }

    fn namespace(&self) -> String {
        self.collection.class_name().to_owned()
    }

    fn as_component_provider(&self) -> Option<&dyn ComponentDefinitionProvider> {
        Some(self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl ComponentDefinitionProvider for ComponentCollectionDelegate {
    fn component_definition(&self, name: &[u8]) -> Result<Rc<ComponentDefinition>> {
        if let Some(definition) = self.definitions.borrow().get(name) {
            return Ok(definition.clone());
        }
        let template = self.collection.resolve_template_name(name);
        let context = RenderingContext::new(STRUCTURE_REGISTRY.with(Rc::clone));
        context.set_view_helper_resolver(Rc::new(ViewHelperResolver::template_structure(
            STRUCTURE_REGISTRY.with(Rc::clone),
        )));
        let paths = self.collection.template_paths();
        let source = paths.template_source(Some("Default"), Some(&template))?;
        let identifier = paths.template_identifier(Some("Default"), Some(&template))?;
        let original = paths.resolve_template_file_for_controller_and_action_and_format(
            "Default", &template, None, false,
        )?;
        let parsed = context.parse(&source, &identifier, original.as_deref())?;
        let definition = Rc::new(ComponentDefinition {
            name: name.to_vec(),
            argument_definitions: Rc::new(ArgumentDefinitions::from_map(
                parsed.argument_definitions.clone(),
            )),
            additional_arguments_allowed: self.collection.additional_arguments_allowed(name),
            available_slots: parsed.available_slots.clone(),
        });
        self.definitions
            .borrow_mut()
            .insert(name.to_vec(), definition.clone());
        Ok(definition)
    }

    /// `ComponentRenderer::renderComponent()`.
    fn render_component(
        &self,
        name: &[u8],
        arguments: Array,
        slots: Vec<(Key, SlotClosure)>,
        parent: &RenderingContext,
    ) -> Result<Value> {
        let context = parent.php_clone();
        context.set_template_paths(self.collection.template_paths());
        context.set_view_helper_resolver(context.view_helper_resolver().get_scoped_copy());
        context.set_variable_provider(
            context
                .variable_provider()
                .get_scope_copy(Value::Array(arguments)),
        );
        context.set_view_helper_variable_container(Rc::new(ViewHelperVariableContainer::default()));
        context.view_helper_variable_container().add_all(
            SLOT_VIEW_HELPER,
            slots
                .into_iter()
                .map(|(key, slot)| (key, ContainerValue::Any(Rc::new(slot))))
                .collect(),
        );
        let view = TemplateView::new(Some(context));
        view.assign_multiple(&self.collection.additional_variables(name))?;
        let template = self.collection.resolve_template_name(name);
        let output = view.render(Some(&template))?;
        Ok(Value::String(php::to_string(&output)?))
    }
}

/// `ComponentAdapter`: the ViewHelper behind every component node.
#[derive(Default)]
pub struct ComponentAdapter;

fn provider(node: &ViewHelperNode) -> Result<&dyn ComponentDefinitionProvider> {
    node.resolver_delegate()
        .and_then(|delegate| delegate.as_component_provider())
        .ok_or_else(|| {
            Exception::view_helper(
                format!(
                    "Invalid ViewHelper resolver delegate provided to ComponentAdapter for <{}:{}>: {}",
                    String::from_utf8_lossy(node.namespace()),
                    String::from_utf8_lossy(node.name()),
                    node.resolver_delegate().map(|d| d.namespace()).unwrap_or_default()
                ),
                1748773601,
            )
        })
}

fn is_fragment(node: &NodeRef) -> bool {
    matches!(&**node, Node::ViewHelper(vh)
        if vh.view_helper().as_any().is::<crate::view_helpers::structure::Fragment>())
}

impl ViewHelper for ComponentAdapter {
    fn class_name(&self) -> &str {
        ADAPTER_CLASS
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn prepare_arguments(&self, node: &ViewHelperNode) -> Result<Rc<ArgumentDefinitions>> {
        Ok(provider(node)?
            .component_definition(node.name())?
            .argument_definitions
            .clone())
    }

    fn escape_output(&self) -> bool {
        false
    }

    fn escape_children(&self) -> Option<bool> {
        Some(true)
    }

    fn validate_additional_arguments(
        &self,
        node: &ViewHelperNode,
        arguments: &[Key],
    ) -> Result<()> {
        if arguments.is_empty() {
            return Ok(());
        }
        if !provider(node)?
            .component_definition(node.name())?
            .additional_arguments_allowed
        {
            let names: Vec<String> = arguments
                .iter()
                .map(crate::view_helper::key_string)
                .collect();
            return Err(Exception::invalid_argument_value(
                format!(
                    "Invalid arguments supplied to component <{}:{}>: {}",
                    String::from_utf8_lossy(node.namespace()),
                    String::from_utf8_lossy(node.name()),
                    names.join(", ")
                ),
                1748903732,
            ));
        }
        Ok(())
    }

    fn handle_additional_arguments(&self, this: &Invocation, arguments: Array) -> Result<()> {
        let merged = crate::variables::array_merge(&this.arguments(), &arguments);
        for (key, value) in merged.iter() {
            this.set_argument(&crate::view_helper::key_string(key), value.clone());
        }
        Ok(())
    }

    fn initialize_arguments_and_render(&self, this: &Invocation) -> Result<Value> {
        let node = this.node().ok_or_else(|| {
            Exception::new("Error", "Typed property ComponentAdapter::$viewHelperNode must not be accessed before initialization", 0)
        })?;
        let context = this.rendering_context();
        let mut slots: Vec<(Key, SlotClosure)> = Vec::new();
        let children = node.children();
        if !children.is_empty() {
            for fragment in children.iter().filter(|child| is_fragment(child)) {
                let Some(fragment_node) = fragment.as_view_helper() else {
                    continue;
                };
                let name = match fragment_node.arguments().get(&Key::from("name")) {
                    Some(argument) => php::to_string(&evaluate(
                        argument,
                        &RenderingContext::new(ViewHelperRegistry::new()),
                    )?)?,
                    None => b"default".to_vec(),
                };
                let key = Key::from_bytes(&name);
                if slots.iter().any(|(k, _)| *k == key) {
                    return Err(Exception::parser(
                        format!(
                            "Fragment \"{}\" for <{}:{}> is defined multiple times.",
                            String::from_utf8_lossy(&name),
                            String::from_utf8_lossy(node.namespace()),
                            String::from_utf8_lossy(node.name())
                        ),
                        1750865701,
                    ));
                }
                let fragment_children = fragment_node.children();
                let slot_context = context.clone();
                slots.push((
                    key,
                    Rc::new(move || evaluate_child_nodes(&fragment_children, &slot_context)),
                ));
            }
            if slots.is_empty() {
                let slot_context = context.clone();
                let children = children.clone();
                slots.push((
                    Key::from("default"),
                    Rc::new(move || evaluate_child_nodes(&children, &slot_context)),
                ));
            }
        }
        provider(node)?.render_component(node.name(), this.arguments(), slots, &context)
    }

    fn render(&self, this: &Invocation) -> Result<Value> {
        self.initialize_arguments_and_render(this)
    }
}
