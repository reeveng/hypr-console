use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsAdd;
use crate::json::{
    clone_value_nonrecursive, clone_value_nonrecursive_with_control, drop_value_nonrecursive,
};
use crate::{OperationControl, OperationControlResult};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::fmt;
use std::io::Write;
use std::ops::Deref;

#[derive(Default)]
pub struct ManagedJson {
    value: Value,
}

impl ManagedJson {
    #[must_use]
    pub fn from_value(value: Value) -> Self {
        Self { value }
    }

    #[must_use]
    pub fn as_value(&self) -> &Value {
        &self.value
    }

    pub fn as_value_mut(&mut self) -> &mut Value {
        &mut self.value
    }

    #[must_use]
    pub fn into_unmanaged_value(mut self) -> Value {
        std::mem::take(&mut self.value)
    }

    pub fn clone_controlled(&self, control: &OperationControl) -> OperationControlResult<Self> {
        clone_value_nonrecursive_with_control(&self.value, control).map(Self::from_value)
    }

    pub fn write_json(&self, writer: impl Write) -> serde_json::Result<()> {
        self.write_json_controlled(writer, &OperationControl::new())
            .expect("a private operation control cannot be cancelled")
    }

    pub fn write_json_controlled(
        &self,
        writer: impl Write,
        control: &OperationControl,
    ) -> OperationControlResult<serde_json::Result<()>> {
        self.write_with_formatter(writer, control, serde_json::ser::CompactFormatter)
    }

    pub fn write_json_pretty(&self, writer: impl Write) -> serde_json::Result<()> {
        self.write_json_pretty_controlled(writer, &OperationControl::new())
            .expect("a private operation control cannot be cancelled")
    }

    pub fn write_json_pretty_controlled(
        &self,
        writer: impl Write,
        control: &OperationControl,
    ) -> OperationControlResult<serde_json::Result<()>> {
        self.write_with_formatter(writer, control, serde_json::ser::PrettyFormatter::new())
    }

    fn write_with_formatter(
        &self,
        mut writer: impl Write,
        control: &OperationControl,
        mut formatter: impl serde_json::ser::Formatter,
    ) -> OperationControlResult<serde_json::Result<()>> {
        enum Task<'a> {
            Value(&'a Value),
            Key(&'a str),
            ArrayItems(std::slice::Iter<'a, Value>, bool),
            ObjectEntries(serde_json::map::Iter<'a>, bool),
            ArrayValue(bool),
            ArrayValueEnd,
            ArrayEnd,
            ObjectKey(bool),
            ObjectValue,
            ObjectValueEnd,
            ObjectEnd,
        }

        let mut stack = vec![Task::Value(&self.value)];
        let mut steps = 0usize;

        while let Some(task) = stack.pop() {
            match {
                ::core::primitive::bool::then_some(steps.is_multiple_of(64), ())
            } {
                ::core::option::Option::Some(()) => {
                    control.checkpoint()?;
                },
                ::core::option::Option::None => {},
            }

            steps = steps.within_limits_add(1);
            let result = match task {
                Task::ArrayItems(mut items, first) => {
                    match items.next() {
                        Some(item) => {
                            stack.push(Task::ArrayItems(items, false));
                            stack.push(Task::ArrayValueEnd);
                            stack.push(Task::Value(item));
                            stack.push(Task::ArrayValue(first));
                        },
                        ::core::option::Option::None => {},
                    }

                    Ok(())
                }
                Task::ObjectEntries(mut entries, first) => {
                    match entries.next() {
                        Some((key, value)) => {
                            stack.push(Task::ObjectEntries(entries, false));
                            stack.push(Task::ObjectValueEnd);
                            stack.push(Task::Value(value));
                            stack.push(Task::ObjectValue);
                            stack.push(Task::Key(key));
                            stack.push(Task::ObjectKey(first));
                        },
                        ::core::option::Option::None => {},
                    }

                    Ok(())
                }
                Task::ArrayValue(first) => formatter
                    .begin_array_value(&mut writer, first)
                    .map_err(serde_json::Error::io),
                Task::ArrayValueEnd => formatter
                    .end_array_value(&mut writer)
                    .map_err(serde_json::Error::io),
                Task::ArrayEnd => formatter
                    .end_array(&mut writer)
                    .map_err(serde_json::Error::io),
                Task::ObjectKey(first) => formatter
                    .begin_object_key(&mut writer, first)
                    .map_err(serde_json::Error::io),
                Task::ObjectValue => formatter
                    .begin_object_value(&mut writer)
                    .map_err(serde_json::Error::io),
                Task::ObjectValueEnd => formatter
                    .end_object_value(&mut writer)
                    .map_err(serde_json::Error::io),
                Task::ObjectEnd => formatter
                    .end_object(&mut writer)
                    .map_err(serde_json::Error::io),
                Task::Key(key) => serde_json::to_writer(&mut writer, key),
                Task::Value(Value::Array(items)) => {
                    stack.push(Task::ArrayEnd);
                    stack.push(Task::ArrayItems(items.iter(), true));
                    formatter
                        .begin_array(&mut writer)
                        .map_err(serde_json::Error::io)
                }
                Task::Value(Value::Object(entries)) => {
                    stack.push(Task::ObjectEnd);
                    stack.push(Task::ObjectEntries(entries.iter(), true));
                    formatter
                        .begin_object(&mut writer)
                        .map_err(serde_json::Error::io)
                }
                Task::Value(scalar) => serde_json::to_writer(&mut writer, scalar),
            };

            match result {
                Err(error) => {
                    match control.observed_cancellation() {
                        Some(cancelled) => {
                            return Err(cancelled);
                        },
                        ::core::option::Option::None => {},
                    }

                    return Ok(Err(error));
                },
                ::core::result::Result::Ok(_) => {},
            }
        }

        control.checkpoint()?;
        Ok(Ok(()))
    }
}

impl From<Value> for ManagedJson {
    fn from(value: Value) -> Self {
        Self::from_value(value)
    }
}

impl From<&Value> for ManagedJson {
    fn from(value: &Value) -> Self {
        Self::from_value(clone_value_nonrecursive(value))
    }
}

impl Deref for ManagedJson {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        self.as_value()
    }
}

impl AsRef<Value> for ManagedJson {
    fn as_ref(&self) -> &Value {
        self.as_value()
    }
}

impl Clone for ManagedJson {
    fn clone(&self) -> Self {
        Self::from(&self.value)
    }
}

impl Drop for ManagedJson {
    fn drop(&mut self) {
        drop_value_nonrecursive(std::mem::take(&mut self.value));
    }
}

#[must_use]
fn equal_values(left: &Value, right: &Value) -> bool {
    let mut stack = vec![(left, right)];

    while let Some((left_2, right_2)) = stack.pop() {
        match (left_2, right_2) {
            (Value::Array(left_3), Value::Array(right_3)) if left_3.len() == right_3.len() => {
                stack.extend(left_3.iter().zip(right_3));
            }
            (Value::Object(left_4), Value::Object(right_4)) if left_4.len() == right_4.len() => {
                for (key, value) in left_4 {
                    let other = {
                        let optional_other = right_4.get(key);

                        match optional_other {
                            Some(matched_other) => matched_other,
                            ::core::option::Option::None => return false,
                        }
                    };

                    stack.push((value, other));
                }
            }
            (Value::Null, Value::Null) => {}
            (Value::Bool(left_5), Value::Bool(right_5)) if left_5 == right_5 => {}
            (Value::Number(left_6), Value::Number(right_6)) if left_6 == right_6 => {}
            (Value::String(left_7), Value::String(right_7)) if left_7 == right_7 => {}
            _ => return false,
        }
    }

    true
}

impl PartialEq for ManagedJson {
    fn eq(&self, other: &Self) -> bool {
        equal_values(&self.value, &other.value)
    }
}

impl Eq for ManagedJson {}

impl PartialEq<Value> for ManagedJson {
    fn eq(&self, other: &Value) -> bool {
        equal_values(&self.value, other)
    }
}

impl PartialEq<ManagedJson> for Value {
    fn eq(&self, other: &ManagedJson) -> bool {
        equal_values(self, &other.value)
    }
}

impl fmt::Debug for ManagedJson {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut bytes = Vec::new();
        self.write_json(&mut bytes).map_err(|_| fmt::Error)?;
        let map_err = std::str::from_utf8(&bytes).map_err(|_| fmt::Error)?;

        formatter.write_str(map_err)
    }
}

impl Serialize for ManagedJson {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut stack = vec![(&self.value, 0usize)];

        while let Some((value, depth)) = stack.pop() {
            match {
                ::core::primitive::bool::then_some(!matches!(value, Value::Array(_) | Value::Object(_)), ())
            } {
                ::core::option::Option::Some(()) => {
                    continue;
                },
                ::core::option::Option::None => {},
            }

            let container_depth = depth.within_limits_add(1);

            match {
                ::core::primitive::bool::then_some(container_depth > 128, ())
            } {
                ::core::option::Option::Some(()) => {
                    return Err(serde::ser::Error::custom(
                        "semantic JSON exceeds generic serde's 128-container depth; use write_json",
                    ));
                },
                ::core::option::Option::None => {},
            }

            match value {
                Value::Array(items) => {
                    stack.extend(
                        items
                            .iter()
                            .reject(|child| !matches!(child, Value::Array(_) | Value::Object(_)))
                            .map(|child| (child, container_depth)),
                    );
                }
                Value::Object(entries) => {
                    stack.extend(
                        entries
                            .values()
                            .reject(|child| !matches!(child, Value::Array(_) | Value::Object(_)))
                            .map(|child| (child, container_depth)),
                    );
                }
                _ => unreachable!("container kind was checked above"),
            }
        }

        self.value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ManagedJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self::from_value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_json_lifecycle_does_not_require_a_presentation_capability() {
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                let mut value = Value::Null;
                for _ in 0..2048 {
                    value = Value::Array(vec![value]);
                }
                let managed = ManagedJson::from_value(value);
                let cloned = managed.clone();
                assert_eq!(managed, cloned);
                assert!(serde_json::to_vec(&managed).is_err());

                let mut bytes = Vec::new();
                managed.write_json(&mut bytes).unwrap();
                assert_eq!(bytes.len(), 4100);
                assert_eq!(&bytes[..3], b"[[[");
                assert_eq!(&bytes[bytes.len() - 3..], b"]]]");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn controlled_export_observes_cancellation_before_writing() {
        let managed = ManagedJson::from_value(serde_json::json!({"items": [1, 2, 3]}));
        let control = OperationControl::new();
        control.cancel();
        let mut bytes = Vec::new();
        let error = managed
            .write_json_controlled(&mut bytes, &control)
            .unwrap_err();
        assert_eq!(error.reason, crate::CancelReason::Requested);
        assert!(bytes.is_empty());
    }
}
