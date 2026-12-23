//! `Generic\Session`: the identity map of the persisted objects.

use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use typo3_page::{FallbackEntry, LanguageAspect, OverlayType};

use crate::domain_object::DomainObject;

#[derive(Default)]
pub(super) struct Session {
    /// By `spl_object_id()`.
    objects: IndexMap<usize, (Rc<DomainObject>, String)>,
    /// By class and identifier.
    identifiers: HashMap<(String, String), Rc<DomainObject>>,
    /// Objects that are no longer registered; they live until the end of the request, because
    /// the extension may still use them.
    retired: Vec<Rc<DomainObject>>,
}

pub(super) fn object_id(object: &Rc<DomainObject>) -> usize {
    Rc::as_ptr(object).cast::<()>() as usize
}

fn key(class: &str, identifier: &str) -> (String, String) {
    (class.to_ascii_lowercase(), identifier.to_owned())
}

impl Session {
    pub fn has_object(&self, object: &Rc<DomainObject>) -> bool {
        self.objects.contains_key(&object_id(object))
    }

    pub fn object(&self, identifier: &str, class: &str) -> Option<Rc<DomainObject>> {
        self.identifiers.get(&key(class, identifier)).cloned()
    }

    pub fn identifier(&self, object: &Rc<DomainObject>) -> Option<&str> {
        let (_, identifier) = self.objects.get(&object_id(object))?;
        Some(identifier)
    }

    pub fn register(&mut self, object: &Rc<DomainObject>, identifier: String) {
        self.identifiers.insert(
            key(object.schema().class_name(), &identifier),
            object.clone(),
        );
        self.objects
            .insert(object_id(object), (object.clone(), identifier));
    }

    pub fn unregister(&mut self, object: &Rc<DomainObject>) {
        if let Some((object, identifier)) = self.objects.shift_remove(&object_id(object)) {
            self.identifiers
                .remove(&key(object.schema().class_name(), &identifier));
            self.retired.push(object);
        }
    }

    /// `destroy()`.
    pub fn destroy(&mut self) {
        self.identifiers.clear();
        self.retired
            .extend(self.objects.drain(..).map(|(_, (object, _))| object));
    }

    /// All objects of the request, which no longer know them afterwards.
    pub fn take_objects(&mut self) -> Vec<Rc<DomainObject>> {
        self.destroy();
        std::mem::take(&mut self.retired)
    }
}

/// `buildIdentifier()`: the uid (with the localized one) in a language.
pub(super) fn build_identifier(base: &str, language: &LanguageAspect) -> String {
    let overlay = match language.overlay_type {
        OverlayType::Off => "off",
        OverlayType::Mixed => "mixed",
        OverlayType::On => "on",
        OverlayType::OnWithFloating => "includeFloating",
    };
    let chain: Vec<String> = language
        .fallback_chain
        .iter()
        .map(|entry| match entry {
            FallbackEntry::Language(id) => id.to_string(),
            FallbackEntry::Other(marker) => marker.clone(),
        })
        .collect();
    format!(
        "{base}@{}-{overlay}-{}",
        language.content_id(),
        chain.join(",")
    )
}

/// `getBaseIdentifier()`.
pub(super) fn base_identifier(identifier: &str) -> &str {
    identifier
        .split_once('@')
        .map_or(identifier, |(base, _)| base)
}
