//! `ViewHelperResolver`: namespace identifiers to PHP namespaces to ViewHelper classes, with
//! a registry standing in for PHP's class loading.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_php::pcre;

use crate::component::ComponentDefinitionProvider;
use crate::error::{Exception, PARSER_EXCEPTION, Result, UNRESOLVABLE_VIEW_HELPER_EXCEPTION};
use crate::view_helper::ViewHelper;

/// Creates a fresh ViewHelper instance (`new $className()`).
pub type ViewHelperFactory = Rc<dyn Fn() -> Rc<dyn ViewHelper>>;

/// Creates a resolver delegate such as a component collection.
pub type DelegateFactory = Rc<dyn Fn() -> Rc<dyn ResolverDelegate>>;

/// `ViewHelperResolverDelegateInterface`.
pub trait ResolverDelegate {
    /// The class name of the ViewHelper (or component adapter) for a name such as `format.raw`.
    fn resolve_view_helper_class_name(&self, name: &[u8]) -> Result<String>;

    /// `getNamespace()`.
    fn namespace(&self) -> String;

    /// The component interface, for delegates that are component collections.
    fn as_component_provider(&self) -> Option<&dyn ComponentDefinitionProvider> {
        None
    }

    fn as_any(&self) -> &dyn Any;
}

type RegisteredViewHelper = (String, ViewHelperFactory);

/// The classes PHP could load: ViewHelpers and resolver delegates by class name.
/// Lookups ignore ASCII case like PHP's class table.
#[derive(Default)]
pub struct ViewHelperRegistry {
    view_helpers: RefCell<HashMap<String, RegisteredViewHelper>>,
    delegates: RefCell<HashMap<String, DelegateFactory>>,
}

impl ViewHelperRegistry {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    /// A registry with all ViewHelpers of the standalone engine.
    pub fn standalone() -> Rc<Self> {
        let registry = Self::new();
        crate::view_helpers::register_standalone(&registry);
        registry
    }

    /// Registers a ViewHelper class.
    pub fn register(&self, class: &str, factory: impl Fn() -> Rc<dyn ViewHelper> + 'static) {
        self.view_helpers.borrow_mut().insert(
            class.trim_start_matches('\\').to_ascii_lowercase(),
            (class.trim_start_matches('\\').to_owned(), Rc::new(factory)),
        );
    }

    /// Registers a resolver delegate class, usable as a namespace (`{namespace x=Class}`).
    pub fn register_delegate(
        &self,
        class: &str,
        factory: impl Fn() -> Rc<dyn ResolverDelegate> + 'static,
    ) {
        self.delegates.borrow_mut().insert(
            class.trim_start_matches('\\').to_ascii_lowercase(),
            Rc::new(factory),
        );
    }

    /// `class_exists()` for ViewHelper classes.
    pub fn has(&self, class: &str) -> bool {
        self.view_helpers
            .borrow()
            .contains_key(&class.trim_start_matches('\\').to_ascii_lowercase())
    }

    pub fn create(&self, class: &str) -> Option<Rc<dyn ViewHelper>> {
        let factory = self
            .view_helpers
            .borrow()
            .get(&class.trim_start_matches('\\').to_ascii_lowercase())
            .map(|(_, f)| f.clone())?;
        Some(factory())
    }

    fn delegate(&self, class: &str) -> Option<Rc<dyn ResolverDelegate>> {
        let factory = self
            .delegates
            .borrow()
            .get(&class.trim_start_matches('\\').to_ascii_lowercase())
            .cloned()?;
        Some(factory())
    }
}

/// `ViewHelperCollection`: resolves `format.raw` to `<namespace>\Format\RawViewHelper`.
pub struct ViewHelperCollection {
    namespace: String,
    registry: Rc<ViewHelperRegistry>,
}

impl ViewHelperCollection {
    pub fn new(namespace: &str, registry: Rc<ViewHelperRegistry>) -> Self {
        Self {
            namespace: namespace.trim_end_matches('\\').to_owned(),
            registry,
        }
    }
}

/// `implode('\\', array_map('ucfirst', explode('.', $name)))`.
pub(crate) fn class_path(name: &[u8]) -> String {
    name.split(|&c| c == b'.')
        .map(|part| String::from_utf8_lossy(&typo3_php::string::ucfirst(part)).into_owned())
        .collect::<Vec<_>>()
        .join("\\")
}

impl ResolverDelegate for ViewHelperCollection {
    fn resolve_view_helper_class_name(&self, name: &[u8]) -> Result<String> {
        let class = format!("{}\\{}ViewHelper", self.namespace, class_path(name));
        if !self.registry.has(&class) {
            return Err(Exception::new(
                UNRESOLVABLE_VIEW_HELPER_EXCEPTION,
                format!(
                    "Based on your spelling, the system would load the class \"{class}\", however this class does not exist."
                ),
                1746975989,
            ));
        }
        Ok(class)
    }

    fn namespace(&self) -> String {
        self.namespace.clone()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The PHP namespaces of one identifier; `None` marks an ignored identifier, `None` entries
/// come from merging an ignore into a list.
pub type NamespaceList = Option<Vec<Option<String>>>;

/// Resolved class names by namespace identifier and ViewHelper name.
type ResolvedNames = HashMap<(Vec<u8>, Vec<u8>), String>;

/// `ViewHelperResolver` (and, with `structure_only`, `TemplateStructureViewHelperResolver`).
pub struct ViewHelperResolver {
    registry: Rc<ViewHelperRegistry>,
    resolved: RefCell<ResolvedNames>,
    delegates: RefCell<HashMap<String, Rc<dyn ResolverDelegate>>>,
    namespaces: RefCell<IndexMap<String, NamespaceList>>,
    local_namespaces: RefCell<IndexMap<String, NamespaceList>>,
    structure_only: bool,
}

const STRUCTURE_VIEW_HELPERS: [&[u8]; 5] =
    [b"layout", b"section", b"argument", b"slot", b"constant"];

/// The placeholder for all non-structural ViewHelpers when reading component definitions.
pub const PLACEHOLDER_CLASS: &str =
    "TYPO3Fluid\\Fluid\\Core\\ViewHelper\\TemplateStructurePlaceholderViewHelper";

fn merge_namespace(
    existing: &mut IndexMap<String, NamespaceList>,
    identifier: &str,
    add: NamespaceList,
    as_list: bool,
) {
    match existing.get_mut(identifier) {
        None | Some(None) => {
            existing.insert(identifier.to_owned(), add);
        }
        Some(Some(list)) => match add {
            Some(add) if as_list => {
                for namespace in add {
                    if !list.contains(&namespace) {
                        list.push(namespace);
                    }
                }
            }
            Some(add) => {
                for namespace in add {
                    if !list.contains(&namespace) {
                        list.push(namespace);
                    }
                }
            }
            None => {
                if !list.iter().any(|n| n.is_none()) {
                    list.push(None);
                }
            }
        },
    }
}

impl ViewHelperResolver {
    /// A resolver with the `f` namespace of the standalone ViewHelpers.
    pub fn new(registry: Rc<ViewHelperRegistry>) -> Self {
        let mut namespaces = IndexMap::new();
        namespaces.insert(
            "f".to_owned(),
            Some(vec![Some("TYPO3Fluid\\Fluid\\ViewHelpers".to_owned())]),
        );
        Self {
            registry,
            resolved: RefCell::new(HashMap::new()),
            delegates: RefCell::new(HashMap::new()),
            namespaces: RefCell::new(namespaces),
            local_namespaces: RefCell::new(IndexMap::new()),
            structure_only: false,
        }
    }

    /// `TemplateStructureViewHelperResolver`: only structural `f:` ViewHelpers are real.
    pub fn template_structure(registry: Rc<ViewHelperRegistry>) -> Self {
        Self {
            structure_only: true,
            ..Self::new(registry)
        }
    }

    pub fn registry(&self) -> &Rc<ViewHelperRegistry> {
        &self.registry
    }

    /// `getNamespaces()`: global namespaces merged with those declared in the template.
    pub fn get_namespaces(&self) -> IndexMap<String, NamespaceList> {
        let mut merged = self.namespaces.borrow().clone();
        for (identifier, namespaces) in self.local_namespaces.borrow().iter() {
            merge_namespace(&mut merged, identifier, namespaces.clone(), true);
        }
        merged
    }

    /// `addNamespace()` with one PHP namespace (or `None` to ignore the identifier).
    pub fn add_namespace(&self, identifier: &str, namespace: Option<&str>) {
        let add = namespace.map(|n| vec![Some(n.to_owned())]);
        merge_namespace(&mut self.namespaces.borrow_mut(), identifier, add, false);
    }

    /// `addNamespace()` with several PHP namespaces.
    pub fn add_namespaces(&self, identifier: &str, namespaces: &[&str]) {
        let add = Some(namespaces.iter().map(|n| Some((*n).to_owned())).collect());
        merge_namespace(&mut self.namespaces.borrow_mut(), identifier, add, true);
    }

    /// `addNamespace()` with a delegate instance (a component collection, for example).
    pub fn add_namespace_delegate(&self, identifier: &str, delegate: Rc<dyn ResolverDelegate>) {
        let namespace = delegate.namespace();
        self.delegates
            .borrow_mut()
            .insert(namespace.clone(), delegate);
        self.add_namespace(identifier, Some(&namespace));
    }

    /// `setNamespaces()`.
    pub fn set_namespaces(&self, namespaces: IndexMap<String, NamespaceList>) {
        *self.namespaces.borrow_mut() = namespaces;
    }

    /// `addLocalNamespace()`, for namespaces a template declares.
    pub fn add_local_namespace(&self, identifier: &str, namespace: Option<&str>) {
        let mut local = self.local_namespaces.borrow_mut();
        match namespace {
            None => {
                local.insert(identifier.to_owned(), None);
            }
            Some(namespace) => {
                let entry = local
                    .entry(identifier.to_owned())
                    .or_insert_with(|| Some(Vec::new()));
                match entry {
                    Some(list) => list.push(Some(namespace.to_owned())),
                    None => *entry = Some(vec![Some(namespace.to_owned())]),
                }
            }
        }
    }

    pub fn local_namespaces(&self) -> IndexMap<String, NamespaceList> {
        self.local_namespaces.borrow().clone()
    }

    /// `getScopedCopy()`: a clone without the template's local namespaces.
    pub fn get_scoped_copy(&self) -> Rc<ViewHelperResolver> {
        Rc::new(ViewHelperResolver {
            registry: self.registry.clone(),
            resolved: RefCell::new(self.resolved.borrow().clone()),
            delegates: RefCell::new(self.delegates.borrow().clone()),
            namespaces: RefCell::new(self.namespaces.borrow().clone()),
            local_namespaces: RefCell::new(IndexMap::new()),
            structure_only: self.structure_only,
        })
    }

    fn identifier(namespace: &[u8]) -> String {
        String::from_utf8_lossy(namespace).into_owned()
    }

    /// `isNamespaceValid()`.
    pub fn is_namespace_valid(&self, namespace: &[u8]) -> bool {
        if self.structure_only {
            return namespace == b"f";
        }
        matches!(
            self.get_namespaces().get(&Self::identifier(namespace)),
            Some(Some(_))
        )
    }

    /// `isNamespaceIgnored()`, including wildcard identifiers such as `foo*`.
    pub fn is_namespace_ignored(&self, namespace: &[u8]) -> bool {
        if self.structure_only {
            return namespace != b"f";
        }
        let namespaces = self.get_namespaces();
        if let Some(list) = namespaces.get(&Self::identifier(namespace)) {
            return list.is_none();
        }
        for existing in namespaces.keys() {
            if !existing.contains('*') {
                continue;
            }
            let pattern = format!(
                "/{}/",
                existing.replace('.', "\\.").replace('*', "[a-zA-Z0-9\\.]*")
            );
            if matches!(pcre::preg_match(pattern.as_bytes(), namespace), Ok(Some(_))) {
                return true;
            }
        }
        false
    }

    fn is_structural(&self, namespace: &[u8], name: &[u8]) -> bool {
        namespace == b"f" && STRUCTURE_VIEW_HELPERS.contains(&name)
    }

    /// `resolveViewHelperClassName()` (cached per identifier and name).
    pub fn resolve_view_helper_class_name(&self, namespace: &[u8], name: &[u8]) -> Result<String> {
        if self.structure_only && !self.is_structural(namespace, name) {
            return Ok(PLACEHOLDER_CLASS.to_owned());
        }
        let key = (namespace.to_vec(), name.to_vec());
        if let Some(class) = self.resolved.borrow().get(&key) {
            return Ok(class.clone());
        }
        let class = self
            .resolve_view_helper_name(namespace, name)
            .map_err(|error| {
                Exception::new(
                    PARSER_EXCEPTION,
                    format!(
                        "The ViewHelper \"<{}:{}>\" could not be resolved.\n{}",
                        String::from_utf8_lossy(namespace),
                        String::from_utf8_lossy(name),
                        error.message
                    ),
                    1407060572,
                )
            })?;
        self.resolved.borrow_mut().insert(key, class.clone());
        Ok(class)
    }

    fn namespace_list(&self, namespace: &[u8]) -> Vec<String> {
        match self.get_namespaces().get(&Self::identifier(namespace)) {
            Some(Some(list)) => list.iter().rev().flatten().cloned().collect(),
            _ => Vec::new(),
        }
    }

    fn resolve_view_helper_name(&self, namespace: &[u8], name: &[u8]) -> Result<String> {
        let mut last = None;
        for php_namespace in self.namespace_list(namespace) {
            let delegate = self.get_resolver_delegate(&php_namespace);
            match delegate.resolve_view_helper_class_name(name) {
                Ok(class) => return Ok(class),
                Err(error) if error.is_a(UNRESOLVABLE_VIEW_HELPER_EXCEPTION) => last = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(last.unwrap_or_else(|| {
            Exception::new(
                UNRESOLVABLE_VIEW_HELPER_EXCEPTION,
                "No suitable resolvers were registered for this namespace.",
                1747658963,
            )
        }))
    }

    /// `getResponsibleDelegate()`.
    pub fn get_responsible_delegate(
        &self,
        namespace: &[u8],
        name: &[u8],
    ) -> Option<Rc<dyn ResolverDelegate>> {
        if self.structure_only && !self.is_structural(namespace, name) {
            return None;
        }
        for php_namespace in self.namespace_list(namespace) {
            let delegate = self.get_resolver_delegate(&php_namespace);
            if delegate.resolve_view_helper_class_name(name).is_ok() {
                return Some(delegate);
            }
        }
        None
    }

    /// `createViewHelperInstanceFromClassName()`.
    pub fn create_view_helper_instance_from_class_name(
        &self,
        class: &str,
    ) -> Result<Rc<dyn ViewHelper>> {
        self.registry
            .create(class)
            .ok_or_else(|| Exception::new("Error", format!("Class \"{class}\" not found"), 0))
    }

    /// `getResolverDelegate()`: a registered delegate class or a `ViewHelperCollection`.
    pub fn get_resolver_delegate(&self, class: &str) -> Rc<dyn ResolverDelegate> {
        if let Some(delegate) = self.delegates.borrow().get(class) {
            return delegate.clone();
        }
        let delegate = self
            .registry
            .delegate(class)
            .unwrap_or_else(|| Rc::new(ViewHelperCollection::new(class, self.registry.clone())));
        self.delegates
            .borrow_mut()
            .insert(class.to_owned(), delegate.clone());
        delegate
    }
}
