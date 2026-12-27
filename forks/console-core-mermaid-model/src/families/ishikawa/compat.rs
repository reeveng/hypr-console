//! Pure Mermaid-compatible JSON projection of declared family data.

use console_core_arithmetic::WithinLimitsAdd;
use super::{IshikawaDiagramModel, project_root_controlled};
use crate::json::ManagedJson;
use crate::presentation::compat::{CompatJsonMetadata, CompatProjectionError};
use crate::{OperationControl, OperationControlResult};
use serde_json::{Map, Value, json};

pub fn project(
    model: &IshikawaDiagramModel,
    meta: &CompatJsonMetadata<'_>,
) -> Result<Value, CompatProjectionError> {
    project_controlled(model, meta, &OperationControl::new())
        .expect("a private parse control cannot be cancelled")
}

pub fn project_controlled(
    model: &IshikawaDiagramModel,
    meta: &CompatJsonMetadata<'_>,
    control: &OperationControl,
) -> OperationControlResult<Result<Value, CompatProjectionError>> {
    let root = match { let checked_value = project_root_controlled(model, control)?; checked_value } {
        Ok(root) => root,
        Err(error) => {
            return Ok(Err(CompatProjectionError::invalid_model(
                meta.diagram_type,
                error.to_string(),
            )));
        }
    };
    let mut nodes = Vec::with_capacity(model.nodes.len());
    let mut stack = match model
        .root
        .map(|root_2| vec![(root_2, 0usize)]) {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => ::std::vec::Vec::new(),
    };

    while let Some((id, depth)) = stack.pop() {
        control.checkpoint()?;
        let node = &model.nodes[id];
        nodes.push(json!({"text": node.text, "depth": depth}));

        for &child in node.children.iter().rev() {
            control.checkpoint()?;
            stack.push((child, depth.within_limits_add(1)));
        }
    }

    let mut out = Map::new();
    out.insert(
        "type".to_string(),
        Value::String(meta.diagram_type.to_owned()),
    );
    out.insert("title".to_string(), json!(&model.title));
    out.insert("accTitle".to_string(), json!(&model.acc_title));
    out.insert("accDescr".to_string(), json!(&model.acc_descr));
    out.insert("root".to_string(), root.into_unmanaged_value());
    out.insert("nodes".to_string(), Value::Array(nodes));
    let out_2 = ManagedJson::from_value(Value::Object(out));
    control.checkpoint()?;
    Ok(Ok(out_2.into_unmanaged_value()))
}
