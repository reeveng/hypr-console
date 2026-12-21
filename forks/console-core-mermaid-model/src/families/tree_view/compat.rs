//! Pure Mermaid-compatible JSON projection of declared TreeView data.

use super::{TreeViewDiagramModel, TreeViewNode};
use crate::json::ManagedJson;
use crate::presentation::compat::{CompatJsonMetadata, CompatProjectionError};
use crate::{OperationControl, OperationControlResult};
use serde_json::{Map, Value, json};

pub fn project(
    model: &TreeViewDiagramModel,
    meta: &CompatJsonMetadata<'_>,
) -> Result<Value, CompatProjectionError> {
    project_controlled(model, meta, &OperationControl::new())
        .expect("a private projection control cannot be cancelled")
}

pub fn project_controlled(
    model: &TreeViewDiagramModel,
    meta: &CompatJsonMetadata<'_>,
    control: &OperationControl,
) -> OperationControlResult<Result<Value, CompatProjectionError>> {
    control.checkpoint()?;
    let root = project_node_controlled(&model.root, control)?;
    let mut nodes = Vec::new();
    let mut pending = vec![&model.root];

    while let Some(node) = pending.pop() {
        control.checkpoint()?;
        nodes.push(flat_node_to_value(node));

        for child in node.children.iter().rev() {
            control.checkpoint()?;
            pending.push(child);
        }
    }

    let mut out = Map::new();
    out.insert(
        "type".to_owned(),
        Value::String(meta.diagram_type.to_owned()),
    );
    out.insert("title".to_owned(), json!(&model.title));
    out.insert("accTitle".to_owned(), json!(&model.acc_title));
    out.insert("accDescr".to_owned(), json!(&model.acc_descr));
    out.insert("root".to_owned(), root.into_unmanaged_value());
    out.insert("nodes".to_owned(), Value::Array(nodes));
    let out_2 = ManagedJson::from_value(Value::Object(out));
    control.checkpoint()?;
    Ok(Ok(out_2.into_unmanaged_value()))
}

fn project_node_controlled(
    root: &TreeViewNode,
    control: &OperationControl,
) -> OperationControlResult<ManagedJson> {
    struct Frame<'a> {
        node: &'a TreeViewNode,
        next: usize,
        children: Vec<ManagedJson>,
    }

    let mut stack = vec![Frame {
        node: root,
        next: 0,
        children: Vec::new(),
    }];
    loop {
        control.checkpoint()?;
        let frame = stack.last_mut().expect("root projection frame exists");

        match frame.node.children.get(frame.next) {
            Some(child) => {
                match (1, &mut frame.next) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

                stack.push(Frame {
                    node: child,
                    next: 0,
                    children: Vec::new(),
                });
                continue;
            },
            ::core::option::Option::None => {},
        }

        let frame_2 = stack.pop().expect("completed frame exists");
        let mut fields = flat_node_fields(frame_2.node);
        fields.insert(
            "children".to_owned(),
            Value::Array(
                frame_2
                    .children
                    .into_iter()
                    .map(ManagedJson::into_unmanaged_value)
                    .collect(),
            ),
        );
        let value = ManagedJson::from_value(Value::Object(fields));

        match stack.last_mut() {
            Some(parent) => {
                parent.children.push(value);
            },
            ::core::option::Option::None => {
                control.checkpoint()?;
                return Ok(value);
            },
        }
    }
}

#[must_use]
fn flat_node_to_value(node: &TreeViewNode) -> Value {
    Value::Object(flat_node_fields(node))
}

#[must_use]
fn flat_node_fields(node: &TreeViewNode) -> Map<String, Value> {
    let mut value = Map::new();
    value.insert("id".to_owned(), json!(node.id));
    value.insert("level".to_owned(), json!(node.level));
    value.insert("name".to_owned(), json!(node.name));
    value.insert("nodeType".to_owned(), json!(node.node_type));

    match &node.css_class {
        Some(css_class) => {
            value.insert("cssClass".to_owned(), json!(css_class));
        },
        ::core::option::Option::None => {},
    }

    match &node.icon {
        Some(icon) => {
            value.insert("icon".to_owned(), json!(icon));
        },
        ::core::option::Option::None => {},
    }

    match &node.description {
        Some(description) => {
            value.insert("description".to_owned(), json!(description));
        },
        ::core::option::Option::None => {},
    }

    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MermaidConfig;

    #[test]
    fn nested_and_flat_projections_keep_each_occurrence_and_optional_fields() {
        let child = TreeViewNode {
            id: 1,
            level: 0,
            name: "leaf".to_owned(),
            css_class: Some("accent".to_owned()),
            icon: Some("file".to_owned()),
            description: Some("description".to_owned()),
            ..TreeViewNode::default()
        };
        let model = TreeViewDiagramModel {
            root: TreeViewNode {
                children: vec![child.clone(), child],
                ..TreeViewNode::default()
            },
            ..TreeViewDiagramModel::default()
        };
        let config = MermaidConfig::empty_object();
        let metadata = CompatJsonMetadata {
            diagram_type: "treeView",
            config: &config,
            authored_config: &config,
            title: None,
        };
        let value = project(&model, &metadata).unwrap();
        assert_eq!(value["root"], serde_json::to_value(&model.root).unwrap());
        assert_eq!(value["nodes"].as_array().unwrap().len(), 3);
        assert_eq!(value["nodes"][1], value["nodes"][2]);
        assert!(value["nodes"][1].get("children").is_none());
        assert_eq!(value["nodes"][1]["cssClass"], "accent");
    }

    #[test]
    fn cancellation_releases_a_completed_nested_child_and_preserves_the_model() {
        let mut chain = TreeViewNode::default();
        for _ in 0..64 {
            chain = TreeViewNode {
                children: vec![chain],
                ..TreeViewNode::default()
            };
        }
        let model = TreeViewDiagramModel {
            root: TreeViewNode {
                children: vec![chain, TreeViewNode::default()],
                ..TreeViewNode::default()
            },
            ..TreeViewDiagramModel::default()
        };
        let config = MermaidConfig::empty_object();
        let metadata = CompatJsonMetadata {
            diagram_type: "treeView",
            config: &config,
            authored_config: &config,
            title: None,
        };
        let control = OperationControl::new();

        control.cancel_after_checkpoints(132);
        assert!(project_controlled(&model, &metadata, &control).is_err());
        let value = ManagedJson::from_value(project(&model, &metadata).unwrap());
        assert_eq!(value.as_value()["nodes"].as_array().unwrap().len(), 67);
    }
}
