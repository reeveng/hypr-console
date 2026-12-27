//! Iterative JSON value ownership used by configuration and explicit projections.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
mod managed;
pub use managed::ManagedJson;

use crate::{OperationControl, OperationControlResult};
use serde_json::Number;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::mem::size_of;

#[must_use]
pub fn number_value(value: f64) -> Value {
    match {
        ::core::primitive::bool::then_some(value.is_finite()
        && ::core::matches!(::core::primitive::f64::classify(value.fract()), ::core::num::FpCategory::Zero)
        && value >= i64::MIN as f64
        && value < i64::MAX as f64, ())
    } {
        ::core::option::Option::Some(()) => {
            Value::Number(Number::from(value as i64))
        },
        ::core::option::Option::None => {
            match (Number::from_f64(value)
                .map(Value::Number), Value::Null) {
                (::core::option::Option::Some(present), alternate) => { ::core::mem::drop(alternate); present },
                (::core::option::Option::None, alternate) => alternate,
            }
        },
    }
}

#[must_use]
pub fn clone_value_nonrecursive(value: &Value) -> Value {
    let control = OperationControl::new();
    clone_value_nonrecursive_with_control(value, &control)
        .expect("a private operation control cannot be cancelled")
}

pub fn clone_value_nonrecursive_with_control(
    value: &Value,
    control: &OperationControl,
) -> OperationControlResult<Value> {
    clone_value_nonrecursive_controlled(value, usize::MAX, usize::MAX, control)
        .map(|value_2| value_2.expect("unbounded config cloning cannot exceed its budget"))
}

pub fn clone_value_nonrecursive_controlled(
    value: &Value,
    max_retained_bytes: usize,
    max_nesting_depth: usize,
    control: &OperationControl,
) -> OperationControlResult<Option<Value>> {
    let mut cloned: HashMap<*const Value, Value> = HashMap::new();
    let mut stack = vec![(value, false, 0usize)];
    let mut retained_bytes = 0usize;
    let mut visited_nodes = 0usize;

    while let Some((current, visited, depth)) = stack.pop() {
        if visited_nodes.is_multiple_of(64)
            && let Err(cancelled) = control.checkpoint()
        {
            drop_cloned_values(cloned);
            return Err(cancelled);
        }

        visited_nodes = visited_nodes.within_limits_add(1);
        let current_ptr = std::ptr::from_ref(current);

        match ::core::primitive::bool::then_some(visited, ()) {
            ::core::option::Option::Some(()) => {
                retained_bytes = retained_bytes.within_limits_add(value_clone_weight(current));

                match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(retained_bytes), &::core::convert::identity(max_retained_bytes)); _explicit_ordering } {
                    ::core::cmp::Ordering::Greater => {
                        drop_cloned_values(cloned);
                        return Ok(None);
                    },
                    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {},
                }

                let value_4 = match current {
                    Value::Null => Value::Null,
                    Value::Bool(v) => Value::Bool(*v),
                    Value::Number(v) => Value::Number(v.clone()),
                    Value::String(v) => Value::String(v.clone()),
                    Value::Array(items) => {
                        let mut out = Vec::with_capacity(items.len());

                        for (index, item) in items.iter().enumerate() {
                            if index.is_multiple_of(64)
                                && let Err(cancelled) = control.checkpoint()
                            {
                                drop_value_nonrecursive(Value::Array(out));
                                drop_cloned_values(cloned);
                                return Err(cancelled);
                            }

                            {
                                match cloned.remove(&std::ptr::from_ref(item)) {
                                    Some(value_2) => {
                                        out.push(value_2);
                                    },
                                    ::core::option::Option::None => {},
                                };
                            }
                        }

                        Value::Array(out)
                    }
                    Value::Object(entries) => {
                        let mut out = Map::new();

                        for (index, (key, child)) in entries.iter().enumerate() {
                            if index.is_multiple_of(64)
                                && let Err(cancelled) = control.checkpoint()
                            {
                                drop_value_nonrecursive(Value::Object(out));
                                drop_cloned_values(cloned);
                                return Err(cancelled);
                            }

                            {
                                match cloned.remove(&std::ptr::from_ref(child)) {
                                    Some(value_3) => {
                                        out.insert(key.clone(), value_3);
                                    },
                                    ::core::option::Option::None => {},
                                };
                            }
                        }

                        Value::Object(out)
                    }
                };
                cloned.insert(current_ptr, value_4);
            },
            ::core::option::Option::None => {
                let has_children = matches!(current, Value::Array(items) if !items.is_empty())
                    || matches!(current, Value::Object(entries) if !entries.is_empty());

                match {
                    ::core::primitive::bool::then_some(has_children && depth >= max_nesting_depth, ())
                } {
                    ::core::option::Option::Some(()) => {
                        drop_cloned_values(cloned);
                        return Ok(None);
                    },
                    ::core::option::Option::None => {},
                }

                let structural_weight = value_structural_weight(current);
                retained_bytes = retained_bytes.within_limits_add(structural_weight);

                match { let _explicit_ordering = ::core::cmp::Ord::cmp(&::core::convert::identity(retained_bytes), &::core::convert::identity(max_retained_bytes)); _explicit_ordering } {
                    ::core::cmp::Ordering::Greater => {
                        drop_cloned_values(cloned);
                        return Ok(None);
                    },
                    ::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal => {},
                }

                stack.push((current, true, depth));

                match current {
                    Value::Array(items) => {
                        for item in items.iter().rev() {
                            stack.push((item, false, depth.within_limits_add(1)));
                        }
                    }
                    Value::Object(entries) => {
                        for child in entries.values().rev() {
                            stack.push((child, false, depth.within_limits_add(1)));
                        }
                    }
                    Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
                }
            },
        }
    }

    match control.checkpoint() {
        Err(cancelled) => {
            drop_cloned_values(cloned);
            return Err(cancelled);
        },
        ::core::result::Result::Ok(_) => {},
    }

    Ok(Some(
        match (cloned
            .remove(&std::ptr::from_ref(value)), Value::Null) {
            (::core::option::Option::Some(present), alternate) => { ::core::mem::drop(alternate); present },
            (::core::option::Option::None, alternate) => alternate,
        },
    ))
}

#[must_use]
fn value_structural_weight(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len().within_limits_multiply(size_of::<Value>()),
        Value::Object(entries) => entries.iter().fold(
            entries.len().within_limits_multiply(
                size_of::<String>()
                    .within_limits_add(size_of::<Value>())
                    .within_limits_add(size_of::<usize>().within_limits_multiply(4)),
            ),
            |weight, (key, _)| weight.within_limits_add(key.len()),
        ),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => 0,
    }
}

#[must_use]
fn value_clone_weight(value: &Value) -> usize {
    size_of::<Value>().within_limits_add(match value {
        Value::String(value_2) => value_2.len(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => 0,
    })
}

#[must_use]
pub fn estimated_value_owned_heap_bytes(value: &Value) -> usize {
    let mut retained_bytes = 0usize;
    let mut stack = vec![value];

    while let Some(current) = stack.pop() {
        retained_bytes = retained_bytes
            .within_limits_add(value_structural_weight(current))
            .within_limits_add(value_clone_weight(current));

        match current {
            Value::Array(items) => stack.extend(items),
            Value::Object(entries) => stack.extend(entries.values()),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    retained_bytes
}

fn drop_cloned_values(cloned: HashMap<*const Value, Value>) {
    for value in cloned.into_values() {
        drop_value_nonrecursive(value);
    }
}

pub fn drop_value_nonrecursive(mut value: Value) {
    let mut pending = Vec::new();

    loop {
        let mut next = None;
        let visit = |child| {
            if matches!(child, Value::Array(_) | Value::Object(_))
                && let Some(previous) = next.replace(child)
            {
                pending.push(previous);
            }
        };

        match value {
            Value::Array(items) => items.into_iter().for_each(visit),
            Value::Object(entries) => entries.into_values().for_each(visit),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }

        let child = {
            let optional_child = next.or_else(|| pending.pop());

            match optional_child {
                Some(matched_child) => matched_child,
                ::core::option::Option::None => break,
            }
        };

        value = child;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_projection_keeps_the_rounded_upper_bound_as_a_float() {
        let upper_bound = i64::MAX as f64;
        let projected = number_value(upper_bound);
        assert_eq!(projected.as_f64(), Some(upper_bound));
        assert_ne!(projected, Value::Number(Number::from(i64::MAX)));
        assert_eq!(
            number_value(i64::MIN as f64),
            Value::Number(Number::from(i64::MIN))
        );
        assert_eq!(number_value(-0.0), Value::Number(Number::from(0)));
        assert_eq!(number_value(f64::INFINITY), Value::Null);
    }

    #[test]
    fn mixed_json_disposal_completes_on_a_small_stack() {
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                let mut value = Value::String("leaf".into());
                for depth in 0..10_000 {
                    value = if depth % 2 == 0 {
                        Value::Array(vec![Value::Null, value, Value::String("sibling".into())])
                    } else {
                        Value::Object(Map::from_iter([
                            ("child".into(), value),
                            ("number".into(), Value::Number(Number::from(depth))),
                            ("text".into(), Value::String("sibling".into())),
                        ]))
                    };
                }
                drop_value_nonrecursive(value);
            })
            .expect("spawn small-stack JSON disposal worker")
            .join()
            .expect("dispose deeply nested mixed JSON without recursion");
    }
}
