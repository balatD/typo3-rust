//! `TYPO3\CMS\Core\Service\DependencyOrderingService::orderByDependencies()`.

use indexmap::IndexMap;
use typo3_php::sort::{compare_keys, sort};
use typo3_php::{Array, Key, Value, Warnings};

use crate::error::{Error, Result};

/// The identifiers a "before"/"after" relation lists; anything but an array counts as none.
fn relation(dependency: &Value, name: &str) -> Result<Vec<Key>> {
    match dependency {
        Value::Array(array) => match array.get(&Key::from(name)) {
            Some(Value::Array(ids)) => ids.values().map(array_key).collect(),
            _ => Ok(Vec::new()),
        },
        // `$dependency['before'] = []` autovivifies null and false.
        Value::Null | Value::Bool(false) => Ok(Vec::new()),
        Value::String(_) => Err(Error::new(
            "TypeError",
            0,
            "Cannot access offset of type string on string",
        )),
        _ => Err(Error::new(
            "Error",
            0,
            "Cannot use a scalar value as an array",
        )),
    }
}

fn array_key(value: &Value) -> Result<Key> {
    typo3_php::php::array_key(value, &mut Warnings(&mut Vec::new()))
        .map_err(|_| Error::new("TypeError", 0, "Illegal offset type"))
}

type Graph = IndexMap<Key, IndexMap<Key, bool>>;

fn incoming_edge_count(graph: &Graph, identifier: &Key) -> usize {
    graph
        .values()
        .filter(|row| row.get(identifier).copied().unwrap_or(false))
        .count()
}

/// `buildDependencyGraph()` (without the package manager's "after-resilient" relation).
fn build_graph(items: &Array) -> Result<Graph> {
    let mut prepared: IndexMap<Key, (Vec<Key>, Vec<Key>)> = IndexMap::new();
    for (id, dependency) in items.iter() {
        let before = relation(dependency, "before")?;
        let after = relation(dependency, "after")?;
        for depending in before.iter().chain(after.iter()) {
            if !crate::util::isset(items, depending) && !prepared.contains_key(depending) {
                prepared.insert(depending.clone(), (Vec::new(), Vec::new()));
            }
        }
        prepared.insert(id.clone(), (before, after));
    }
    let values: Vec<Value> = prepared.keys().map(Key::to_value).collect();
    let identifiers: Vec<Key> = sort(&values).iter().map(array_key).collect::<Result<_>>()?;
    let row: IndexMap<Key, bool> = identifiers.iter().map(|id| (id.clone(), false)).collect();
    let mut graph: Graph = identifiers
        .iter()
        .map(|id| (id.clone(), row.clone()))
        .collect();
    for id in &identifiers {
        let (before, after) = &prepared[id];
        for before_id in before {
            graph[before_id].insert(id.clone(), true);
        }
        for after_id in after {
            graph[id].insert(after_id.clone(), true);
        }
    }
    Ok(graph)
}

/// `calculateOrder()`.
fn calculate_order(mut graph: Graph) -> Result<Vec<Key>> {
    let count_edges = |graph: &Graph, id: &Key| {
        graph
            .get(id)
            .map_or(0, |row| row.values().filter(|edge| **edge).count())
    };
    let mut roots: IndexMap<Key, usize> = graph
        .keys()
        .filter(|id| incoming_edge_count(&graph, id) == 0)
        .map(|id| (id.clone(), count_edges(&graph, id)))
        .collect();
    let mut sorted = Vec::new();
    while !roots.is_empty() {
        let mut keys: Vec<Key> = roots.keys().cloned().collect();
        typo3_php::sort::zend_sort(&mut keys, &mut |a: &Key, b: &Key| compare_keys(a, b));
        roots = keys
            .into_iter()
            .map(|key| {
                let count = roots[&key];
                (key, count)
            })
            .collect();
        let mut minimum = usize::MAX;
        let mut current = Key::Int(0);
        for (id, count) in &roots {
            if *count <= minimum {
                minimum = *count;
                current = id.clone();
            }
        }
        roots.shift_remove(&current);
        sorted.push(current.clone());
        let depending: Vec<Key> = graph
            .get(&current)
            .map(|row| {
                row.iter()
                    .filter(|(_, edge)| **edge)
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for depending_id in depending {
            graph[&current].insert(depending_id.clone(), false);
            if incoming_edge_count(&graph, &depending_id) == 0 {
                let count = count_edges(&graph, &depending_id);
                roots.insert(depending_id, count);
            }
        }
    }
    let cycles: Vec<String> = graph
        .iter()
        .flat_map(|(from, row)| {
            row.iter().filter(|(_, edge)| **edge).map(move |(to, _)| {
                format!(
                    "{}->{}",
                    crate::util::key_string(from),
                    crate::util::key_string(to)
                )
            })
        })
        .collect();
    if !cycles.is_empty() {
        return Err(Error::new(
            "UnexpectedValueException",
            1381960494,
            format!(
                "Your dependencies have cycles. That will not work out. Cycles found: {}",
                cycles.join(", ")
            ),
        ));
    }
    sorted.reverse();
    Ok(sorted)
}

/// Orders the items (identifier => configuration with "before"/"after" lists) and returns
/// the identifiers of the items in order.
pub fn order_by_dependencies(items: &Array) -> Result<Vec<Key>> {
    let order = calculate_order(build_graph(items)?)?;
    Ok(order
        .into_iter()
        .filter(|id| crate::util::isset(items, id))
        .collect())
}
