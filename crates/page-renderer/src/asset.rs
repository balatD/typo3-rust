//! `AssetCollector` (what `f:asset.*` and extensions register) and `AssetRenderer`.

use indexmap::IndexMap;
use typo3_php::{Array, Key, Value};

use crate::csp::{
    ConsumableNonce, Directive, DirectiveHashCollection, fetch_resource_hash,
    resolve_resource_value,
};
use crate::error::Result;
use crate::resource::{Request, SystemResources, UriGenerationOptions};
use crate::util::{
    has_protocol_and_scheme, implode_attributes, merge_recursive_with_overrule, to_string,
};

/// A collected asset.
#[derive(Debug, Clone)]
pub struct Asset {
    pub source: String,
    pub attributes: Array,
    pub options: Array,
}

/// `AssetCollector`; cloning it is `getState()`.
#[derive(Debug, Clone, Default)]
pub struct AssetCollector {
    java_scripts: IndexMap<String, Asset>,
    inline_java_scripts: IndexMap<String, Asset>,
    java_script_modules: IndexMap<String, ()>,
    style_sheets: IndexMap<String, Asset>,
    inline_style_sheets: IndexMap<String, Asset>,
    media: IndexMap<String, Array>,
}

fn add(
    assets: &mut IndexMap<String, Asset>,
    identifier: &str,
    source: &str,
    attributes: &Array,
    options: &Array,
) {
    let (mut existing_attributes, mut existing_options) = assets
        .get(identifier)
        .map(|asset| (asset.attributes.clone(), asset.options.clone()))
        .unwrap_or_default();
    merge_recursive_with_overrule(&mut existing_attributes, attributes);
    merge_recursive_with_overrule(&mut existing_options, options);
    assets.insert(
        identifier.into(),
        Asset {
            source: source.into(),
            attributes: existing_attributes,
            options: existing_options,
        },
    );
}

/// `filterAssetsPriority()`: `$priority === ($asset['options']['priority'] ?? false)`.
fn filter_priority(
    assets: &IndexMap<String, Asset>,
    priority: Option<bool>,
) -> Vec<(String, Asset)> {
    assets
        .iter()
        .filter(|(_, asset)| match priority {
            None => true,
            Some(priority) => match asset.options.get(&Key::from("priority")) {
                None | Some(Value::Null) => !priority,
                Some(Value::Bool(value)) => *value == priority,
                Some(_) => false,
            },
        })
        .map(|(identifier, asset)| (identifier.clone(), asset.clone()))
        .collect()
}

impl AssetCollector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_java_script(
        &mut self,
        identifier: &str,
        source: &str,
        attributes: &Array,
        options: &Array,
    ) {
        add(
            &mut self.java_scripts,
            identifier,
            source,
            attributes,
            options,
        );
    }

    pub fn add_java_script_module(&mut self, identifier: &str) {
        self.java_script_modules.insert(identifier.into(), ());
    }

    pub fn add_inline_java_script(
        &mut self,
        identifier: &str,
        source: &str,
        attributes: &Array,
        options: &Array,
    ) {
        add(
            &mut self.inline_java_scripts,
            identifier,
            source,
            attributes,
            options,
        );
    }

    pub fn add_style_sheet(
        &mut self,
        identifier: &str,
        source: &str,
        attributes: &Array,
        options: &Array,
    ) {
        add(
            &mut self.style_sheets,
            identifier,
            source,
            attributes,
            options,
        );
    }

    pub fn add_inline_style_sheet(
        &mut self,
        identifier: &str,
        source: &str,
        attributes: &Array,
        options: &Array,
    ) {
        add(
            &mut self.inline_style_sheets,
            identifier,
            source,
            attributes,
            options,
        );
    }

    /// `addMedia()`; only scalar information is kept.
    pub fn add_media(&mut self, file_name: &str, information: &Array) {
        let scalars: Array = information
            .iter()
            .filter(|(_, value)| {
                matches!(
                    value,
                    Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_)
                )
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let mut existing = self.media.get(file_name).cloned().unwrap_or_default();
        merge_recursive_with_overrule(&mut existing, &scalars);
        self.media.insert(file_name.into(), existing);
    }

    pub fn remove_java_script(&mut self, identifier: &str) {
        self.java_scripts.shift_remove(identifier);
    }

    pub fn remove_inline_java_script(&mut self, identifier: &str) {
        self.inline_java_scripts.shift_remove(identifier);
    }

    pub fn remove_style_sheet(&mut self, identifier: &str) {
        self.style_sheets.shift_remove(identifier);
    }

    pub fn remove_inline_style_sheet(&mut self, identifier: &str) {
        self.inline_style_sheets.shift_remove(identifier);
    }

    pub fn remove_media(&mut self, file_name: &str) {
        self.media.shift_remove(file_name);
    }

    pub fn media(&self) -> &IndexMap<String, Array> {
        &self.media
    }

    /// `getJavaScripts($priority)`; `None` returns all.
    pub fn java_scripts(&self, priority: Option<bool>) -> Vec<(String, Asset)> {
        filter_priority(&self.java_scripts, priority)
    }

    pub fn inline_java_scripts(&self, priority: Option<bool>) -> Vec<(String, Asset)> {
        filter_priority(&self.inline_java_scripts, priority)
    }

    pub fn java_script_modules(&self) -> Vec<String> {
        self.java_script_modules.keys().cloned().collect()
    }

    pub fn style_sheets(&self, priority: Option<bool>) -> Vec<(String, Asset)> {
        filter_priority(&self.style_sheets, priority)
    }

    pub fn inline_style_sheets(&self, priority: Option<bool>) -> Vec<(String, Asset)> {
        filter_priority(&self.inline_style_sheets, priority)
    }

    pub fn has_java_script(&self, identifier: &str) -> bool {
        self.java_scripts.contains_key(identifier)
    }

    pub fn has_inline_java_script(&self, identifier: &str) -> bool {
        self.inline_java_scripts.contains_key(identifier)
    }

    pub fn has_style_sheet(&self, identifier: &str) -> bool {
        self.style_sheets.contains_key(identifier)
    }

    pub fn has_inline_style_sheet(&self, identifier: &str) -> bool {
        self.inline_style_sheets.contains_key(identifier)
    }

    pub fn has_media(&self, file_name: &str) -> bool {
        self.media.contains_key(file_name)
    }
}

fn option_enabled(asset: &Asset, name: &str) -> bool {
    asset
        .options
        .get(&Key::from(name))
        .is_some_and(Value::to_bool)
}

fn use_csp(asset: &Asset) -> bool {
    option_enabled(asset, "csp") || option_enabled(asset, "useNonce")
}

/// `AssetRenderer` over the collected assets. The before-rendering events have no core
/// listeners and are not dispatched.
pub struct AssetRenderer<'a> {
    pub collector: &'a AssetCollector,
    pub resources: &'a SystemResources,
    /// The request upstream takes from `$GLOBALS['TYPO3_REQUEST']`.
    pub request: Option<&'a Request>,
    pub hashes: &'a mut DirectiveHashCollection,
}

impl AssetRenderer<'_> {
    fn web_path(&self, file: &str) -> Result<String> {
        let resource = self.resources.create_public_resource(file)?;
        self.resources
            .generate_uri(&resource, self.request, &UriGenerationOptions::default())
    }

    fn collect_static_hash(&mut self, asset: &Asset, directive: Directive) -> Result<()> {
        if !use_csp(asset) {
            return Ok(());
        }
        let integrity = asset
            .attributes
            .get(&Key::from("integrity"))
            .map(to_string)
            .unwrap_or_default();
        if integrity.is_empty() {
            self.hashes
                .add_resource_hash_for_string(self.resources, directive, &asset.source)
        } else {
            self.hashes.add_generic_hash_value(directive, &integrity);
            Ok(())
        }
    }

    pub fn render_inline_java_script(
        &mut self,
        priority: bool,
        nonce: Option<&mut ConsumableNonce>,
    ) -> String {
        let assets = self.collector.inline_java_scripts(Some(priority));
        self.render(
            assets,
            "<script%attributes%>%source%</script>",
            true,
            Directive::ScriptSrcElem,
            nonce,
        )
    }

    pub fn render_java_script(
        &mut self,
        priority: bool,
        nonce: Option<&mut ConsumableNonce>,
    ) -> Result<String> {
        let mut assets = self.collector.java_scripts(Some(priority));
        for (_, asset) in &mut assets {
            self.collect_static_hash(asset, Directive::ScriptSrcElem)?;
            asset.source = self.web_path(&asset.source)?;
            asset.attributes.insert("src", asset.source.clone());
        }
        Ok(self.render(
            assets,
            "<script%attributes%></script>",
            false,
            Directive::ScriptSrcElem,
            nonce,
        ))
    }

    pub fn render_inline_style_sheets(
        &mut self,
        priority: bool,
        nonce: Option<&mut ConsumableNonce>,
    ) -> String {
        let assets = self.collector.inline_style_sheets(Some(priority));
        self.render(
            assets,
            "<style%attributes%>%source%</style>",
            true,
            Directive::StyleSrcElem,
            nonce,
        )
    }

    pub fn render_style_sheets(
        &mut self,
        priority: bool,
        ending_slash: &str,
        nonce: Option<&mut ConsumableNonce>,
    ) -> Result<String> {
        let mut assets = self.collector.style_sheets(Some(priority));
        for (_, asset) in &mut assets {
            let original = asset.source.clone();
            self.collect_static_hash(asset, Directive::StyleSrcElem)?;
            asset.source = self.web_path(&asset.source)?;
            asset.attributes.insert("href", asset.source.clone());
            let rel = match asset.attributes.get(&Key::from("rel")) {
                None | Some(Value::Null) => Value::from("stylesheet"),
                Some(rel) => rel.clone(),
            };
            asset.attributes.insert("rel", rel);
            if asset
                .attributes
                .get(&Key::from("integrity"))
                .and_then(Value::as_str)
                == Some("auto")
            {
                let hash = match resolve_resource_value(self.resources, &original)? {
                    Some(resource) => {
                        fetch_resource_hash(self.resources, &resource).map(|hash| hash.export())
                    }
                    None => None,
                };
                match hash {
                    Some(hash) => {
                        asset.attributes.insert("integrity", hash);
                        let crossorigin = asset
                            .attributes
                            .get(&Key::from("crossorigin"))
                            .is_some_and(Value::to_bool);
                        if !crossorigin && has_protocol_and_scheme(&original) {
                            asset.attributes.insert("crossorigin", "anonymous");
                        }
                    }
                    None => {
                        asset.attributes.remove(&Key::from("integrity"));
                    }
                }
            }
        }
        Ok(self.render(
            assets,
            &format!("<link%attributes% {ending_slash}>"),
            false,
            Directive::StyleSrcElem,
            nonce,
        ))
    }

    fn render(
        &mut self,
        assets: Vec<(String, Asset)>,
        template: &str,
        inline: bool,
        directive: Directive,
        mut nonce: Option<&mut ConsumableNonce>,
    ) -> String {
        let mut results = Vec::new();
        for (_, asset) in assets {
            let mut attributes = asset.attributes.clone();
            let csp = use_csp(&asset);
            if inline && csp {
                self.hashes.add_inline_hash(directive, &asset.source);
            }
            if let Some(nonce) = nonce.as_deref_mut()
                && csp
            {
                let value = if inline {
                    nonce.consume_inline(directive)
                } else {
                    nonce.consume_static(directive)
                };
                attributes.insert("nonce", value);
            }
            let attributes = if attributes.is_empty() {
                String::new()
            } else {
                format!(" {}", implode_attributes(&attributes, true, false))
            };
            results.push(
                template
                    .replace("%attributes%", &attributes)
                    .replace("%source%", &asset.source),
            );
        }
        results.join("\n")
    }
}
