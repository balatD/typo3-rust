//! `zend_sort()` (`Zend/zend_sort.c`) and the stable `sort()`/`ksort()` built on it. The exact
//! algorithm matters for comparisons that are not transitive, e.g. `9 < 10 < "1a" < 9`.

use crate::compare::compare;
use crate::{Array, Key, Value, Warnings};

type Compare<'a, T> = dyn FnMut(&T, &T) -> i32 + 'a;

fn sort_3<T>(items: &mut [T], a: usize, b: usize, c: usize, cmp: &mut Compare<T>) {
    if cmp(&items[a], &items[b]) <= 0 {
        if cmp(&items[b], &items[c]) <= 0 {
            return;
        }
        items.swap(b, c);
        if cmp(&items[a], &items[b]) > 0 {
            items.swap(a, b);
        }
        return;
    }
    if cmp(&items[c], &items[b]) <= 0 {
        items.swap(a, c);
        return;
    }
    items.swap(a, b);
    if cmp(&items[b], &items[c]) > 0 {
        items.swap(b, c);
    }
}

fn sort_4<T>(items: &mut [T], a: usize, b: usize, c: usize, d: usize, cmp: &mut Compare<T>) {
    sort_3(items, a, b, c, cmp);
    if cmp(&items[c], &items[d]) > 0 {
        items.swap(c, d);
        if cmp(&items[b], &items[c]) > 0 {
            items.swap(b, c);
            if cmp(&items[a], &items[b]) > 0 {
                items.swap(a, b);
            }
        }
    }
}

fn sort_5<T>(
    items: &mut [T],
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    cmp: &mut Compare<T>,
) {
    sort_4(items, a, b, c, d, cmp);
    if cmp(&items[d], &items[e]) > 0 {
        items.swap(d, e);
        if cmp(&items[c], &items[d]) > 0 {
            items.swap(c, d);
            if cmp(&items[b], &items[c]) > 0 {
                items.swap(b, c);
                if cmp(&items[a], &items[b]) > 0 {
                    items.swap(a, b);
                }
            }
        }
    }
}

fn move_down<T>(items: &mut [T], from: usize, to: usize) {
    let mut k = from;
    while k > to {
        items.swap(k, k - 1);
        k -= 1;
    }
}

/// `zend_insert_sort()`.
fn insert_sort<T>(items: &mut [T], cmp: &mut Compare<T>) {
    let n = items.len();
    match n {
        0 | 1 => {}
        2 => {
            if cmp(&items[0], &items[1]) > 0 {
                items.swap(0, 1);
            }
        }
        3 => sort_3(items, 0, 1, 2, cmp),
        4 => sort_4(items, 0, 1, 2, 3, cmp),
        5 => sort_5(items, 0, 1, 2, 3, 4, cmp),
        _ => {
            for i in 1..6 {
                let mut j = i - 1;
                if cmp(&items[j], &items[i]) <= 0 {
                    continue;
                }
                while j != 0 {
                    j -= 1;
                    if cmp(&items[j], &items[i]) <= 0 {
                        j += 1;
                        break;
                    }
                }
                move_down(items, i, j);
            }
            for i in 6..n {
                let mut j = i - 1;
                if cmp(&items[j], &items[i]) <= 0 {
                    continue;
                }
                loop {
                    j -= 2;
                    if cmp(&items[j], &items[i]) <= 0 {
                        j += 1;
                        if cmp(&items[j], &items[i]) <= 0 {
                            j += 1;
                        }
                        break;
                    }
                    if j == 0 {
                        break;
                    }
                    if j == 1 {
                        j -= 1;
                        if cmp(&items[i], &items[j]) > 0 {
                            j += 1;
                        }
                        break;
                    }
                }
                move_down(items, i, j);
            }
        }
    }
}

/// `zend_sort()`: insertion sort up to 16 elements, otherwise quicksort.
pub fn zend_sort<T>(items: &mut [T], cmp: &mut Compare<T>) {
    let mut base = 0;
    let mut n = items.len();
    loop {
        let slice = &mut items[base..base + n];
        if n <= 16 {
            insert_sort(slice, cmp);
            return;
        }
        let end = n;
        let offset = n >> 1;
        let pivot = offset;
        if n >> 10 != 0 {
            let delta = offset >> 1;
            sort_5(slice, 0, delta, pivot, pivot + delta, end - 1, cmp);
        } else {
            sort_3(slice, 0, pivot, end - 1, cmp);
        }
        slice.swap(1, pivot);
        let pivot = 1;
        let mut i = pivot + 1;
        let mut j = end - 1;
        'partition: loop {
            while cmp(&slice[pivot], &slice[i]) > 0 {
                i += 1;
                if i == j {
                    break 'partition;
                }
            }
            j -= 1;
            if j == i {
                break;
            }
            while cmp(&slice[j], &slice[pivot]) > 0 {
                j -= 1;
                if j == i {
                    break 'partition;
                }
            }
            slice.swap(i, j);
            i += 1;
            if i == j {
                break;
            }
        }
        slice.swap(pivot, i - 1);
        if i - 1 < end - i {
            zend_sort(&mut slice[..i - 1], cmp);
            base += i;
            n = end - i;
        } else {
            zend_sort(&mut slice[i..], cmp);
            n = i - 1;
        }
    }
}

/// Sorts with a comparison made stable by the original positions, like PHP 8's sort functions.
pub fn stable_sort<T: Clone>(items: &[T], cmp: &mut dyn FnMut(&T, &T) -> i32) -> Vec<T> {
    let mut indexed: Vec<(usize, T)> = items.iter().cloned().enumerate().collect();
    zend_sort(
        &mut indexed,
        &mut |a: &(usize, T), b: &(usize, T)| match cmp(&a.1, &b.1) {
            0 => {
                if a.0 < b.0 {
                    -1
                } else {
                    1
                }
            }
            result => result,
        },
    );
    indexed.into_iter().map(|(_, item)| item).collect()
}

/// `sort($values)` with `SORT_REGULAR`.
pub fn sort(values: &[Value]) -> Vec<Value> {
    stable_sort(values, &mut |a, b| {
        compare(a, b, &mut Warnings(&mut Vec::new()))
    })
}

/// `php_array_key_compare_unstable_i()`, the key comparison of `ksort()`.
pub fn compare_keys(a: &Key, b: &Key) -> i32 {
    match (a, b) {
        (Key::Int(a), Key::Int(b)) => {
            if a > b {
                1
            } else {
                -1
            }
        }
        _ => compare(&a.to_value(), &b.to_value(), &mut Warnings(&mut Vec::new())),
    }
}

/// `ksort($array)` with `SORT_REGULAR`.
pub fn ksort(array: &Array) -> Array {
    let entries: Vec<(Key, Value)> = array
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    stable_sort(&entries, &mut |a, b| compare_keys(&a.0, &b.0))
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_like_php() {
        let values: Vec<Value> = vec![10.into(), 9.into(), "1a".into(), "b".into()];
        let sorted = sort(&values);
        assert_eq!(format!("{sorted:?}"), r#"["1a", 9, 10, "b"]"#);
        let many: Vec<Value> = (0..40).rev().map(Value::from).collect();
        let sorted = sort(&many);
        assert!(
            sorted
                .iter()
                .enumerate()
                .all(|(i, v)| matches!(v, Value::Int(n) if *n == i as i64))
        );
    }
}
