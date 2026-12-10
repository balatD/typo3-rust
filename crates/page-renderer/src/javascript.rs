//! `JavaScriptModuleInstruction`, `JavaScriptItems`, `JavaScriptRenderer` and `ImportMap`.

use std::path::Path;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_core::PackageManager as CorePackageManager;
use typo3_core::path::get_file_abs_file_name;
use typo3_php::array::{array_merge, array_merge_recursive};
use typo3_php::format::{
    JSON_FORCE_OBJECT, JSON_HEX_AMP, JSON_HEX_APOS, JSON_HEX_QUOT, JSON_HEX_TAG,
    JSON_UNESCAPED_SLASHES, json_encode,
};
use typo3_php::{Array, Key, Value};

use crate::csp::{ConsumableNonce, Directive};
use crate::error::{Error, Result};
use crate::resource::{APP_PACKAGE_KEY, SystemResources, UriGenerationOptions};
use crate::util::{
    filter_recursive_keys, hmac_sha1_hex, implode_attributes, isset, merge_recursive_with_overrule,
    to_string,
};

pub const FLAG_LOAD_IMPORTMAP: i64 = 2;
pub const FLAG_USE_TOP_WINDOW: i64 = 16;

/// `JavaScriptModuleInstruction`.
#[derive(Debug, Clone)]
pub struct JavaScriptModuleInstruction {
    pub name: String,
    pub export_name: Option<String>,
    pub flags: i64,
    pub items: Vec<Array>,
}

impl JavaScriptModuleInstruction {
    /// `create()`: loads the import map of the module.
    pub fn create(name: &str, export_name: Option<&str>) -> Self {
        Self {
            name: name.into(),
            export_name: export_name.map(Into::into),
            flags: FLAG_LOAD_IMPORTMAP,
            items: Vec::new(),
        }
    }

    pub fn new(name: &str, flags: i64) -> Self {
        Self {
            name: name.into(),
            export_name: None,
            flags,
            items: Vec::new(),
        }
    }

    pub fn add_flags(&mut self, flags: &[i64]) -> &mut Self {
        for flag in flags {
            self.flags |= flag;
        }
        self
    }

    pub fn assign(&mut self, assignments: Array) -> &mut Self {
        self.items.push(
            [
                ("type", Value::from("assign")),
                ("assignments", Value::Array(assignments)),
            ]
            .into_iter()
            .collect(),
        );
        self
    }

    pub fn invoke(&mut self, method: Option<&str>, args: Vec<Value>) -> &mut Self {
        let args: Array = args.into_iter().collect();
        self.items.push(
            [
                ("type", Value::from("invoke")),
                ("method", Value::from(method)),
                ("args", Value::Array(args)),
            ]
            .into_iter()
            .collect(),
        );
        self
    }

    pub fn instance(&mut self, args: Vec<Value>) -> &mut Self {
        let args: Array = args.into_iter().collect();
        self.items.push(
            [
                ("type", Value::from("instance")),
                ("args", Value::Array(args)),
            ]
            .into_iter()
            .collect(),
        );
        self
    }

    fn shall_load_import_map(&self) -> bool {
        self.flags & FLAG_LOAD_IMPORTMAP == FLAG_LOAD_IMPORTMAP
    }

    /// `getState()`/`jsonSerialize()`.
    pub fn state(&self) -> Array {
        let items: Array = self.items.iter().cloned().map(Value::Array).collect();
        [
            ("name", Value::from(self.name.as_str())),
            ("exportName", Value::from(self.export_name.clone())),
            ("flags", Value::Int(self.flags)),
            ("items", Value::Array(items)),
        ]
        .into_iter()
        .collect()
    }
}

/// The import maps of all packages as `computeImportMaps()` (or the "assets" cache) provides
/// them: package key => configuration with resolved, cache-busted "imports".
pub type ImportMaps = Rc<Vec<(String, Array)>>;

/// Computes the cache busting suffix of `computeImportMaps()`: the EXEC_TIME in Development
/// context, else an HMAC of the project path and the versions of packages with import maps.
pub fn import_map_bust(
    resources: &SystemResources,
    encryption_key: &[u8],
    development_exec_time: Option<i64>,
) -> String {
    if let Some(exec_time) = development_exec_time {
        return exec_time.to_string();
    }
    let versions: Vec<String> = import_map_packages(resources)
        .map(|package| format!("{}:{}", package.key, package.version))
        .collect();
    let mut key = encryption_key.to_vec();
    key.extend_from_slice(b"TYPO3\\CMS\\Core\\Page\\ImportMap");
    hmac_sha1_hex(
        &key,
        format!(
            "{}{}",
            resources.environment.project_path,
            versions.join("|")
        )
        .as_bytes(),
    )
}

fn import_map_packages(
    resources: &SystemResources,
) -> impl Iterator<Item = &crate::resource::Package> {
    resources
        .packages
        .iter()
        .filter(|package| package.key != APP_PACKAGE_KEY && package.javascript_modules.is_some())
}

/// `ImportMap::computeImportMaps()`. Recursive folders are walked in byte order of the file
/// names, where PHP follows the unsorted `readdir()` order.
pub fn compute_import_maps(
    resources: &SystemResources,
    bust: Option<&str>,
) -> Vec<(String, Array)> {
    let core_packages = CorePackageManager {
        active: resources
            .packages
            .iter()
            .filter(|package| package.key != APP_PACKAGE_KEY)
            .map(|package| typo3_core::Package {
                key: package.key.clone(),
                composer_name: package.composer_name.clone(),
                path: package.path.clone(),
            })
            .collect(),
    };
    import_map_packages(resources)
        .map(|package| {
            let mut configuration = package.javascript_modules.clone().unwrap_or_default();
            let imports = match configuration.get(&Key::from("imports")) {
                Some(Value::Array(imports)) => imports.clone(),
                _ => Array::new(),
            };
            configuration.insert(
                "imports",
                resolve_paths(resources, &core_packages, &imports, bust),
            );
            (package.key.clone(), configuration)
        })
        .collect()
}

fn resolve_paths(
    resources: &SystemResources,
    packages: &CorePackageManager,
    imports: &Array,
    bust: Option<&str>,
) -> Array {
    let mut result = imports.clone();
    let mut recursive = Vec::new();
    for (specifier, address) in imports.iter() {
        if let Value::String(text) = address
            && text.starts_with(b"VIRTUAL:")
        {
            continue;
        }
        let specifier_text = crate::util::key_string(specifier);
        let identifier = if specifier_text.ends_with('/') {
            let (identifier, exclude) = match address {
                Value::Array(config) => (
                    config
                        .get(&Key::from("path"))
                        .map(to_string)
                        .unwrap_or_default(),
                    match config.get(&Key::from("exclude")) {
                        Some(Value::Array(exclude)) => exclude.values().map(to_string).collect(),
                        _ => Vec::new(),
                    },
                ),
                other => (to_string(other), Vec::new()),
            };
            if let Some(bust) = bust {
                recursive.push(resolve_recursive_import_map(
                    resources,
                    packages,
                    &specifier_text,
                    &identifier,
                    &exclude,
                    bust,
                ));
            }
            identifier
        } else {
            let identifier = to_string(address);
            match bust {
                Some(bust) => format!("{identifier}?bust={bust}"),
                None => identifier,
            }
        };
        result.insert(specifier.clone(), identifier);
    }
    let recursive: Vec<&Array> = recursive.iter().collect();
    for (key, value) in array_merge(&recursive).iter() {
        if result.get(key).is_none() {
            result.insert(key.clone(), value.clone());
        }
    }
    result
}

fn resolve_recursive_import_map(
    resources: &SystemResources,
    packages: &CorePackageManager,
    prefix: &str,
    identifier: &str,
    exclude: &[String],
    bust: &str,
) -> Array {
    let environment = &resources.environment;
    let absolute = get_file_abs_file_name(environment, packages, identifier);
    if absolute.is_empty() || !environment.is_dir(&absolute) {
        return Array::new();
    }
    let exclude: Vec<String> = exclude
        .iter()
        .map(|path| get_file_abs_file_name(environment, packages, path))
        .collect();
    let mut files = Vec::new();
    let root = absolute.strip_suffix('/').unwrap_or(&absolute);
    walk(&environment.real_path(&absolute), root, &mut files);
    let mut map = Array::new();
    for file in files {
        let Some(relative) = file.strip_prefix(absolute.as_str()) else {
            continue;
        };
        if relative.len() <= 3 || !relative.ends_with(".js") || relative.contains('\n') {
            continue;
        }
        if exclude
            .iter()
            .any(|excluded| file.starts_with(excluded.as_str()))
        {
            continue;
        }
        map.insert(
            format!("{prefix}{relative}"),
            format!("{identifier}{relative}?bust={bust}"),
        );
    }
    map
}

/// The leaves of `RecursiveDirectoryIterator`, as virtual path names below `path`.
fn walk(real: &Path, path: &str, files: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(real) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(|entry| entry.ok()).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let virtual_path = format!("{path}/{name}");
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            walk(&entry.path(), &virtual_path, files);
        } else {
            files.push(virtual_path);
        }
    }
}

/// `ImportMap`: which packages' import maps are rendered.
#[derive(Debug, Clone)]
pub struct ImportMap {
    maps: ImportMaps,
    extensions_to_load: IndexMap<String, bool>,
    /// Resolutions of `VIRTUAL:` names (`ResolveVirtualJavaScriptImportEvent`); names
    /// without one are dropped.
    virtual_imports: IndexMap<String, String>,
}

impl ImportMap {
    pub fn new(maps: ImportMaps) -> Self {
        Self {
            maps,
            extensions_to_load: IndexMap::new(),
            virtual_imports: IndexMap::new(),
        }
    }

    /// Sets the resolutions of `VIRTUAL:` names, as listeners of
    /// `ResolveVirtualJavaScriptImportEvent` provide them.
    pub fn set_virtual_imports(&mut self, resolutions: IndexMap<String, String>) {
        self.virtual_imports = resolutions;
    }

    fn package_map(&self, package: &str) -> Option<&Array> {
        self.maps
            .iter()
            .find(|(key, _)| key == package)
            .map(|(_, map)| map)
    }

    /// `includeAllImports()`, discloses all installed extensions.
    pub fn include_all_imports(&mut self) {
        self.extensions_to_load.insert("*".into(), true);
    }

    pub fn include_tagged_imports(&mut self, tag: &str) {
        if self.extensions_to_load.contains_key("*") {
            return;
        }
        let tagged: Vec<String> = self
            .maps
            .iter()
            .filter(|(_, config)| match config.get(&Key::from("tags")) {
                Some(Value::Array(tags)) => tags.values().any(|value| value.as_str() == Some(tag)),
                _ => false,
            })
            .map(|(package, _)| package.clone())
            .collect();
        for package in tagged {
            self.load_dependency(&package);
        }
    }

    pub fn include_imports_for(
        &mut self,
        resources: &SystemResources,
        specifier: &str,
    ) -> Result<()> {
        if !self.extensions_to_load.contains_key("*") {
            self.resolve_import(resources, specifier, true, "/")?;
        }
        Ok(())
    }

    fn load_dependency(&mut self, package: &str) {
        if self.extensions_to_load.contains_key(package) {
            return;
        }
        self.extensions_to_load.insert(package.into(), true);
        let dependencies: Vec<String> = match self
            .package_map(package)
            .and_then(|map| map.get(&Key::from("dependencies")))
        {
            Some(Value::Array(dependencies)) => dependencies.values().map(to_string).collect(),
            _ => Vec::new(),
        };
        for dependency in dependencies {
            self.load_dependency(&dependency);
        }
    }

    /// `resolveImport()`: the URL of a module specifier, `None` if no import map has it.
    pub fn resolve_import(
        &mut self,
        resources: &SystemResources,
        specifier: &str,
        load: bool,
        uri_prefix: &str,
    ) -> Result<Option<String>> {
        let maps = self.maps.clone();
        for (package, config) in maps.iter().rev() {
            let imports = match config.get(&Key::from("imports")) {
                Some(Value::Array(imports)) => imports.clone(),
                _ => Array::new(),
            };
            if isset(&imports, &Key::from(specifier)) {
                if load {
                    self.load_dependency(package);
                }
                let identifier =
                    to_string(imports.get(&Key::from(specifier)).unwrap_or(&Value::Null));
                return resource_uri(resources, &identifier, uri_prefix).map(Some);
            }
            let parts: Vec<&str> = specifier.split('/').collect();
            for i in 1..parts.len() {
                let prefix = format!("{}/", parts[..i].join("/"));
                if isset(&imports, &Key::from(prefix.as_str())) {
                    if load {
                        self.load_dependency(package);
                    }
                    let identifier = format!(
                        "{}{}",
                        to_string(
                            imports
                                .get(&Key::from(prefix.as_str()))
                                .unwrap_or(&Value::Null)
                        ),
                        parts[i..].join("/")
                    );
                    return resource_uri(resources, &identifier, uri_prefix).map(Some);
                }
            }
        }
        Ok(None)
    }

    /// `render()`: the `<script type="importmap">` of the loaded packages.
    pub fn render(
        &self,
        resources: &SystemResources,
        uri_prefix: &str,
        nonce: Option<&mut ConsumableNonce>,
    ) -> Result<String> {
        if self.extensions_to_load.is_empty() || self.maps.is_empty() {
            return Ok(String::new());
        }
        let import_map = self.compose(resources, uri_prefix)?;
        let flags = JSON_FORCE_OBJECT
            | JSON_UNESCAPED_SLASHES
            | JSON_HEX_AMP
            | JSON_HEX_APOS
            | JSON_HEX_QUOT
            | JSON_HEX_TAG;
        let json = json_encode(&Value::Array(import_map), flags)
            .ok_or_else(|| Error::new("JsonException", 0, "Malformed UTF-8"))?;
        let mut attributes: Array = [("type", "importmap")].into_iter().collect();
        if let Some(nonce) = nonce {
            attributes.insert("nonce", nonce.consume_inline(Directive::ScriptSrcElem));
        }
        Ok(format!(
            "<script {}>{}</script>\n",
            implode_attributes(&attributes, true, false),
            String::from_utf8_lossy(&json)
        ))
    }

    fn compose(&self, resources: &SystemResources, uri_prefix: &str) -> Result<Array> {
        let all = self.extensions_to_load.contains_key("*");
        let mut import_map = Array::new();
        for (package, config) in self.maps.iter() {
            if all || self.extensions_to_load.contains_key(package) {
                merge_recursive_with_overrule(&mut import_map, config);
            }
        }
        import_map.remove(&Key::from("dependencies"));
        import_map.remove(&Key::from("tags"));
        if let Some(Value::Array(imports)) = import_map.get(&Key::from("imports")).cloned() {
            let mut resolved = imports.clone();
            for (specifier, identifier) in imports.iter() {
                let identifier = to_string(identifier);
                if let Some(name) = identifier.strip_prefix("VIRTUAL:") {
                    match self.virtual_imports.get(name) {
                        Some(resolution) => {
                            resolved.insert(specifier.clone(), resolution.as_str());
                        }
                        None => {
                            resolved.remove(specifier);
                        }
                    }
                } else {
                    resolved.insert(
                        specifier.clone(),
                        resource_uri(resources, &identifier, uri_prefix)?,
                    );
                }
            }
            import_map.insert("imports", resolved);
        }
        Ok(import_map)
    }

    /// `getState()`: the loaded packages.
    pub fn state(&self) -> IndexMap<String, bool> {
        self.extensions_to_load.clone()
    }

    pub fn update_state(&mut self, state: IndexMap<String, bool>) {
        self.extensions_to_load = state;
    }
}

/// `PathUtility::getSystemResourceUri()` without cache busting.
fn resource_uri(resources: &SystemResources, identifier: &str, uri_prefix: &str) -> Result<String> {
    let resource = resources.create_public_resource(identifier)?;
    let options = UriGenerationOptions {
        uri_prefix: Some(uri_prefix.into()),
        absolute_uri: false,
        cache_busting: false,
    };
    resources.generate_uri(&resource, None, &options)
}

const JSON_FLAGS: u32 = JSON_HEX_AMP | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_HEX_TAG;

fn json(value: &Value) -> String {
    json_encode(value, JSON_FLAGS)
        .map(|json| String::from_utf8_lossy(&json).into_owned())
        .unwrap_or_default()
}

fn script_element(attributes: &Array, text: &str) -> String {
    if attributes.is_empty() {
        return String::new();
    }
    let attributes = implode_attributes(attributes, true, false);
    format!(
        "<script{}{attributes}>{text}</script>",
        if attributes.is_empty() { "" } else { " " }
    )
}

/// `JavaScriptRenderer`: global assignments and JavaScript module instructions.
#[derive(Debug, Clone)]
pub struct JavaScriptRenderer {
    handler_resource: String,
    global_assignments: Vec<Array>,
    instructions: Vec<JavaScriptModuleInstruction>,
    import_map: ImportMap,
    flags: i64,
    instructions_with_items: usize,
}

impl JavaScriptRenderer {
    /// `JavaScriptRenderer::create()` with a fresh import map.
    pub fn new(maps: ImportMaps) -> Self {
        Self {
            handler_resource: "EXT:core/Resources/Public/JavaScript/java-script-item-handler.js"
                .into(),
            global_assignments: Vec::new(),
            instructions: Vec::new(),
            import_map: ImportMap::new(maps),
            flags: 0,
            instructions_with_items: 0,
        }
    }

    pub fn import_map_mut(&mut self) -> &mut ImportMap {
        &mut self.import_map
    }

    pub fn add_global_assignment(&mut self, payload: Array) {
        if !payload.is_empty() {
            self.global_assignments.push(payload);
        }
    }

    pub fn add_java_script_module_instruction(
        &mut self,
        resources: &SystemResources,
        instruction: JavaScriptModuleInstruction,
    ) -> Result<()> {
        if instruction.shall_load_import_map() {
            self.import_map
                .include_imports_for(resources, &instruction.name)?;
        }
        self.flags |= instruction.flags;
        if !instruction.items.is_empty() {
            self.instructions_with_items += 1;
        }
        self.instructions.push(instruction);
        Ok(())
    }

    fn is_empty(&self) -> bool {
        self.global_assignments.is_empty() && self.instructions.is_empty()
    }

    /// `renderImportMap()`.
    pub fn render_import_map(
        &mut self,
        resources: &SystemResources,
        uri_prefix: &str,
        nonce: Option<&mut ConsumableNonce>,
    ) -> Result<String> {
        if !self.is_empty() && self.instructions_with_items > 0 {
            self.import_map
                .include_imports_for(resources, "@typo3/core/java-script-item-handler.js")?;
        }
        self.import_map.render(resources, uri_prefix, nonce)
    }

    /// `render()`: global assignments, module script tags and the item handler.
    pub fn render(
        &mut self,
        resources: &SystemResources,
        mut nonce: Option<&mut ConsumableNonce>,
        uri_prefix: &str,
    ) -> Result<String> {
        if self.is_empty() {
            return Ok(String::new());
        }
        let mut modules: IndexMap<String, String> = IndexMap::new();
        let mut dynamic = Vec::new();
        for instruction in self.instructions.clone() {
            let url = self.import_map.resolve_import(resources, &instruction.name, true, uri_prefix)?.ok_or_else(|| {
                Error::new(
                    "InvalidArgumentException",
                    1728220800,
                    format!("JavaScript module \"{}\" could not be resolved. (Missing entry in Configuration/JavaScriptModules.php?).", instruction.name),
                )
            })?;
            if !instruction.items.is_empty() || instruction.flags & FLAG_USE_TOP_WINDOW != 0 {
                let item: Array = [
                    ("type", Value::from("javaScriptModuleInstruction")),
                    ("payload", Value::Array(instruction.state())),
                ]
                .into_iter()
                .collect();
                dynamic.push(Value::Array(item));
            } else {
                modules.insert(instruction.name.clone(), url);
            }
        }
        let mut tags = Vec::new();
        let assignments = merge_global_assignments(&self.global_assignments);
        if !assignments.is_empty() {
            let nonce = nonce
                .as_deref_mut()
                .map(|nonce| nonce.consume_inline(Directive::ScriptSrcElem))
                .unwrap_or_default();
            let attributes: Array = [("nonce", nonce)].into_iter().collect();
            tags.push(script_element(
                &attributes,
                &format!(
                    "Object.assign(globalThis, {})",
                    json(&Value::Array(assignments))
                ),
            ));
        }
        for url in modules.values() {
            let attributes: Array = [
                ("type", "module"),
                ("async", "async"),
                ("src", url.as_str()),
            ]
            .into_iter()
            .collect();
            tags.push(script_element(&attributes, ""));
        }
        if !dynamic.is_empty() {
            let src = resource_uri(resources, &self.handler_resource, uri_prefix)?;
            let nonce = nonce.map(|nonce| nonce.consume()).unwrap_or_default();
            let attributes: Array = [("src", src), ("nonce", nonce), ("async", "async".into())]
                .into_iter()
                .collect();
            let payload: Array = dynamic.into_iter().collect();
            tags.push(script_element(
                &attributes,
                &format!("/* {} */", json(&Value::Array(payload))),
            ));
        }
        Ok(tags.join("\n"))
    }
}

/// `mergeGlobalAssignments()`.
fn merge_global_assignments(assignments: &[Array]) -> Array {
    let mut merged = Array::new();
    for assignment in assignments {
        let mut assignment = assignment.clone();
        if isset(&assignment, &Key::from("window")) {
            let window = crate::util::to_array(assignment.get(&Key::from("window")));
            assignment = array_merge(&[&assignment, &window]);
            assignment.remove(&Key::from("window"));
        }
        merged = array_merge_recursive(&merged, &assignment);
    }
    for denied in ["window", "parent", "globalThis", "document"] {
        merged.remove(&Key::from(denied));
    }
    filter_recursive_keys(
        &merged,
        &|key| !matches!(key, Key::String(name) if matches!(name.as_slice(), b"__proto__" | b"prototype" | b"constructor")),
    )
}
