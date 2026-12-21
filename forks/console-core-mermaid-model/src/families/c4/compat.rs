//! Pure Mermaid-compatible JSON projection of declared family data.

use super::C4DiagramModel;
use crate::presentation::compat::{CompatJsonMetadata, CompatProjectionError};
use serde_json::{Map, Value, json};

pub fn project(
    model: &C4DiagramModel,
    meta: &CompatJsonMetadata<'_>,
) -> Result<Value, CompatProjectionError> {
    let mut out = Map::with_capacity(11);
    out.insert(
        "type".to_string(),
        Value::String(meta.diagram_type.to_string()),
    );
    out.insert("c4Type".to_string(), Value::String(model.c4_type.clone()));
    out.insert("title".to_string(), json!(&model.title));
    out.insert("accTitle".to_string(), json!(&model.acc_title));
    out.insert("accDescr".to_string(), json!(&model.acc_descr));
    out.insert("wrap".to_string(), Value::Bool(model.wrap));
    out.insert("layout".to_string(), json!(&model.layout));
    out.insert("shapes".to_string(), json!(&model.shapes));
    let mut boundaries = json!(&model.boundaries);

    match boundaries.as_array_mut() {
        Some(boundaries_2) => {
            for boundary in boundaries_2 {
                let boundary_2 = {
                    let optional_boundary = boundary.as_object_mut();

                    match optional_boundary {
                        Some(matched_boundary) => matched_boundary,
                        ::core::option::Option::None => continue,
                    }
                };

                match {
                    ::core::primitive::bool::then_some(boundary_2.get("alias").and_then(Value::as_str) == Some("global"), ())
                } {
                    ::core::option::Option::Some(()) => {
                        boundary_2.entry("tags".to_string()).or_insert(Value::Null);
                        boundary_2.entry("link".to_string()).or_insert(Value::Null);
                    },
                    ::core::option::Option::None => {},
                }
            }
        },
        ::core::option::Option::None => {},
    }

    out.insert("boundaries".to_string(), boundaries);
    out.insert("rels".to_string(), json!(&model.rels));
    out.insert(
        "config".to_string(),
        crate::json::clone_value_nonrecursive(meta.config.as_value()),
    );
    Ok(Value::Object(out))
}
