//! `Routing\PageArguments`.

use typo3_site::value::{Array, Value};

use crate::php::{array_diff_key_recursive, array_replace_recursive, natural_key_sort_recursive};

/// The routing result for a page: page id, type and the arguments, split into static and
/// dynamic (cHash relevant) ones.
#[derive(Debug, Clone, PartialEq)]
pub struct PageArguments {
    page_id: i64,
    page_type: String,
    dirty: bool,
    arguments: Array,
    static_arguments: Array,
    dynamic_arguments: Array,
    route_arguments: Array,
    query_arguments: Array,
}

/// `$a === $b` of arrays: same pairs in the same order with the same types.
pub(crate) fn identical(a: &Array, b: &Array) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|((ka, va), (kb, vb))| {
            ka == kb
                && match (va, vb) {
                    (Value::Array(va), Value::Array(vb)) => identical(va, vb),
                    (va, vb) => va == vb,
                }
        })
}

/// `clean()`: drops empty arrays, recursively.
fn clean(array: &Array) -> Array {
    let mut result = Array::new();
    for (key, value) in array.iter() {
        match value {
            Value::Array(nested) => {
                let nested = if nested.is_empty() {
                    nested.clone()
                } else {
                    clean(nested)
                };
                if !nested.is_empty() {
                    result.insert(key.clone(), Value::Array(nested));
                }
            }
            value => result.insert(key.clone(), value.clone()),
        }
    }
    result
}

fn sort(array: &Array) -> Array {
    natural_key_sort_recursive(&clean(array))
}

impl PageArguments {
    pub fn new(
        page_id: i64,
        page_type: String,
        route_arguments: &Array,
        static_arguments: &Array,
        remaining: &Array,
    ) -> Self {
        let route_arguments = sort(route_arguments);
        let mut arguments = Self {
            page_id,
            page_type,
            dirty: false,
            arguments: route_arguments.clone(),
            static_arguments: sort(static_arguments),
            dynamic_arguments: Array::new(),
            route_arguments,
            query_arguments: Array::new(),
        };
        arguments.update_dynamic_arguments();
        if !remaining.is_empty() {
            arguments.update_query_arguments(remaining);
        }
        arguments
    }

    fn update_query_arguments(&mut self, query_arguments: &Array) {
        let query_arguments = sort(query_arguments);
        if identical(&self.query_arguments, &query_arguments) {
            return;
        }
        let additional = array_diff_key_recursive(&query_arguments, &self.route_arguments);
        self.dirty = self.dirty || !identical(&additional, &query_arguments);
        self.query_arguments = query_arguments;
        self.arguments = array_replace_recursive(&self.arguments, &additional);
        self.update_dynamic_arguments();
    }

    fn update_dynamic_arguments(&mut self) {
        self.dynamic_arguments = array_diff_key_recursive(&self.arguments, &self.static_arguments);
    }

    pub fn page_id(&self) -> i64 {
        self.page_id
    }

    pub fn page_type(&self) -> &str {
        &self.page_type
    }

    /// `areDirty()`: query arguments would override route arguments.
    pub fn are_dirty(&self) -> bool {
        self.dirty
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.arguments.get(name).filter(|value| !value.is_null())
    }

    pub fn arguments(&self) -> &Array {
        &self.arguments
    }

    pub fn static_arguments(&self) -> &Array {
        &self.static_arguments
    }

    pub fn dynamic_arguments(&self) -> &Array {
        &self.dynamic_arguments
    }

    pub fn route_arguments(&self) -> &Array {
        &self.route_arguments
    }

    pub fn query_arguments(&self) -> &Array {
        &self.query_arguments
    }
}
