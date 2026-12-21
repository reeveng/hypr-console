//! Pure Mermaid-compatible JSON projection of declared family data.

use super::{BlockClassDef, BlockDiagramRenderModel, BlockEdge, BlockNode, BlockNodeFieldPresence};
use crate::json::ManagedJson;
use crate::presentation::compat::{CompatJsonMetadata, CompatProjectionError};
use crate::warnings::legacy_warning_messages;
use crate::{OperationControl, OperationControlResult};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

pub fn project(
    model: &BlockDiagramRenderModel,
    meta: &CompatJsonMetadata<'_>,
) -> Result<Value, CompatProjectionError> {
    project_controlled(model, meta, &OperationControl::new())
        .expect("a private projection control cannot be cancelled")
}

pub fn project_controlled(
    model: &BlockDiagramRenderModel,
    meta: &CompatJsonMetadata<'_>,
    control: &OperationControl,
) -> OperationControlResult<Result<Value, CompatProjectionError>> {
    match model.validate_child_relationships() {
        Err(message) => {
            return Ok(Err(CompatProjectionError::invalid_model("block", message)));
        },
        ::core::result::Result::Ok(_) => {},
    }

    let mut blocks = Vec::<ManagedJson>::new();

    match model.root() {
        Some(root) => {
            for &index in &root.children {
                blocks.push({ let checked_value = block_render_node_to_value_controlled(
                    model, index, control,
                )?; checked_value });
            }
        },
        ::core::option::Option::None => {},
    }

    let mut blocks_flat = Vec::<ManagedJson>::with_capacity(model.blocks_flat.len());

    for index in 0..model.blocks_flat.len() {
        control.checkpoint()?;
        blocks_flat.push({ let checked_value_2 = block_render_node_to_value_controlled(
            model, index, control,
        )?; checked_value_2 });
    }

    let edges = model
        .edges
        .iter()
        .enumerate()
        .map(|(index, edge)| block_render_edge_to_value(edge, model.edge_directions(index)))
        .collect::<Vec<_>>();
    let clone_value_nonrecursive_with_control = crate::json::clone_value_nonrecursive_with_control(
        meta.config.as_value(),
        control,
    )?;
    let config = ManagedJson::from(clone_value_nonrecursive_with_control);
    control.checkpoint()?;

    let mut out = Map::new();
    out.insert(
        "type".to_string(),
        Value::String(meta.diagram_type.to_owned()),
    );
    out.insert(
        "blocks".to_string(),
        Value::Array(
            blocks
                .into_iter()
                .map(ManagedJson::into_unmanaged_value)
                .collect(),
        ),
    );
    out.insert("edges".to_string(), Value::Array(edges));
    out.insert(
        "blocksFlat".to_string(),
        Value::Array(
            blocks_flat
                .into_iter()
                .map(ManagedJson::into_unmanaged_value)
                .collect(),
        ),
    );
    out.insert(
        "classes".to_string(),
        block_compat_classes_to_value(&model.class_defs),
    );
    out.insert("warningFacts".to_string(), json!(&model.warning_facts));
    out.insert(
        "warnings".to_string(),
        json!(legacy_warning_messages(&model.warning_facts)),
    );
    out.insert("config".to_string(), config.into_unmanaged_value());
    Ok(Ok(Value::Object(out)))
}

fn block_render_node_to_value_shallow(
    block: &BlockNode,
    color_index: Option<usize>,
    compatibility: BlockNodeFieldPresence,
    children: Vec<Value>,
) -> ::core::result::Result<Value, ::core::convert::Infallible> {
    let mut obj = Map::new();
    obj.insert("id".to_string(), json!(&block.id));
    obj.insert("type".to_string(), json!(&block.block_type));
    obj.insert("label".to_string(), json!(&block.label));
    obj.insert("children".to_string(), Value::Array(children));

    match color_index {
        Some(index) => {
            obj.insert("colorIndex".to_string(), json!(index));
        },
        ::core::option::Option::None => {},
    }

    match block.width {
        Some(v) => {
            obj.insert("width".to_string(), json!(v));
        },
        ::core::option::Option::None => {},
    }

    match block.columns {
        Some(v) => {
            obj.insert("columns".to_string(), json!(v));
        },
        ::core::option::Option::None => {},
    }

    match block.width_in_columns {
        Some(v) => {
            obj.insert("widthInColumns".to_string(), json!(v));
        },
        ::core::option::Option::None => {},
    }

    match {
        ::core::primitive::bool::then_some(compatibility
        .directions
        .is_present(!block.directions.is_empty()), ())
    } {
        ::core::option::Option::Some(()) => {
            obj.insert("directions".to_string(), json!(&block.directions));
        },
        ::core::option::Option::None => {},
    }

    match {
        ::core::primitive::bool::then_some(!block.classes.is_empty(), ())
    } {
        ::core::option::Option::Some(()) => {
            obj.insert("classes".to_string(), json!(&block.classes));
        },
        ::core::option::Option::None => {},
    }

    match {
        ::core::primitive::bool::then_some(compatibility.styles.is_present(!block.styles.is_empty()), ())
    } {
        ::core::option::Option::Some(()) => {
            obj.insert("styles".to_string(), json!(&block.styles));
        },
        ::core::option::Option::None => {},
    }

    ::core::result::Result::Ok(Value::Object(obj))
}

fn block_render_node_to_value_controlled(
    model: &BlockDiagramRenderModel,
    index: usize,
    control: &OperationControl,
) -> OperationControlResult<ManagedJson> {
    struct Frame {
        index: usize,
        next: usize,
        children: Vec<ManagedJson>,
    }

    let mut stack = vec![Frame {
        index,
        next: 0,
        children: Vec::new(),
    }];
    let mut steps = 0usize;

    loop {
        match {
            ::core::primitive::bool::then_some(steps.is_multiple_of(128), ())
        } {
            ::core::option::Option::Some(()) => {
                control.checkpoint()?;
            },
            ::core::option::Option::None => {},
        }

        steps = steps.wrapping_add(1);

        let frame = {
            let optional_frame = stack.last_mut();

            match optional_frame {
                Some(matched_frame) => matched_frame,
                ::core::option::Option::None => return Ok(Value::Null.into()),
            }
        };

        let block = &model.blocks_flat[frame.index];

        match block.children.get(frame.next) {
            Some(&child) => {
                match (1, &mut frame.next) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                stack.push(Frame {
                    index: child,
                    next: 0,
                    children: Vec::new(),
                });
                continue;
            },
            ::core::option::Option::None => {},
        }

        let frame_2 = {
            let optional_frame = stack.pop();

            match optional_frame {
                Some(matched_frame) => matched_frame,
                ::core::option::Option::None => return Ok(Value::Null.into()),
            }
        };


        let children = frame_2
            .children
            .into_iter()
            .map(ManagedJson::into_unmanaged_value)
            .collect();
        let color_index = model
            .visuals
            .color_indices
            .get(frame_2.index)
            .copied()
            .flatten();
        let compatibility = model.node_field_presence(frame_2.index);
        let ::core::result::Result::Ok(value) = block_render_node_to_value_shallow(block, color_index, compatibility, children);
        let value_2 = ManagedJson::from(value);

        match stack.last_mut() {
            Some(parent) => {
                parent.children.push(value_2);
            },
            ::core::option::Option::None => {
                return Ok(value_2);
            },
        }
    }
}

#[must_use]
fn block_render_edge_to_value(edge: &BlockEdge, directions: Option<&[String]>) -> Value {
    let mut obj = Map::new();
    obj.insert("id".to_string(), json!(&edge.id));
    obj.insert("type".to_string(), json!("edge"));
    obj.insert("label".to_string(), json!(&edge.label));
    obj.insert("children".to_string(), json!([]));
    obj.insert("start".to_string(), json!(&edge.start));
    obj.insert("end".to_string(), json!(&edge.end));

    match &edge.arrow_type_end {
        Some(value) => {
            obj.insert("arrowTypeEnd".to_string(), json!(value));
        },
        ::core::option::Option::None => {},
    }

    match &edge.arrow_type_start {
        Some(value) => {
            obj.insert("arrowTypeStart".to_string(), json!(value));
        },
        ::core::option::Option::None => {},
    }

    match directions {
        Some(directions) => {
            obj.insert("directions".to_string(), json!(directions));
        },
        ::core::option::Option::None => {},
    }

    Value::Object(obj)
}

#[must_use]
fn block_compat_classes_to_value(classes: &IndexMap<String, BlockClassDef>) -> Value {
    let mut obj = Map::new();

    for (k, v) in classes {
        obj.insert(
            k.clone(),
            json!({
                "id": v.id,
                "styles": v.styles,
                "textStyles": v.text_styles,
            }),
        );
    }

    Value::Object(obj)
}
