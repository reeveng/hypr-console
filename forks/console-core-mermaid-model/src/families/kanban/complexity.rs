use console_core_iteration::reject::*;
use console_core_arithmetic::WithinLimitsAdd;
use super::KanbanDiagramModel;
#[cfg(feature = "presentation-data")]
use super::KanbanDiagramRenderModel;
use crate::resources::{ModelComplexity, json_value_complexity};

#[must_use]
pub fn model_complexity_from_kanban_semantic(model: &KanbanDiagramModel) -> ModelComplexity {
    let mut complexity = ModelComplexity::new(
        model.nodes.len(),
        0,
        kanban_nesting_depth(
            model
                .nodes
                .iter()
                .map(|node| (node.id.as_str(), node.parent_id.as_deref())),
        ),
    );

    for node in &model.nodes {
        for text in [
            Some(node.id.as_str()),
            Some(node.label.as_str()),
            node.parent_id.as_deref(),
            node.ticket.as_deref(),
            node.priority.as_deref(),
            node.assigned.as_deref(),
            node.icon.as_deref(),
            node.css_classes.as_deref(),
            node.shape.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            complexity.text_bytes = complexity.text_bytes.within_limits_add(text.len());
        }

        match &node.metadata {
            Some(metadata) => {
                let metadata_2 = json_value_complexity(metadata.as_value(), 0);
                complexity.items = complexity.items.within_limits_add(metadata_2.items);
                complexity.text_bytes = complexity.text_bytes.within_limits_add(metadata_2.text_bytes);
                complexity.nesting_depth = complexity.nesting_depth.max(metadata_2.nesting_depth);
            },
            ::core::option::Option::None => {},
        }
    }

    complexity
}

#[cfg(feature = "presentation-data")]
#[must_use]
pub fn model_complexity_from_kanban(model: &KanbanDiagramRenderModel) -> ModelComplexity {
    let text_bytes = model.nodes.iter().fold(0usize, |total, node| {
        [
            Some(node.id.as_str()),
            Some(node.label.as_str()),
            node.parent_id.as_deref(),
            node.ticket.as_deref(),
            node.priority.as_deref(),
            node.assigned.as_deref(),
            node.icon.as_deref(),
        ]
        .into_iter()
        .flatten()
        .fold(total, |subtotal, value| {
            subtotal.within_limits_add(value.len())
        })
    });
    let nesting_depth = kanban_nesting_depth(
        model
            .nodes
            .iter()
            .map(|node| (node.id.as_str(), node.parent_id.as_deref())),
    );
    ModelComplexity::new(model.nodes.len(), text_bytes, nesting_depth)
}

#[must_use]
fn kanban_nesting_depth<'a>(
    nodes: impl Iterator<Item = (&'a str, Option<&'a str>)> + Clone,
) -> usize {
    let indices = nodes
        .clone()
        .enumerate()
        .map(|(index, (id, _))| (id, index))
        .collect::<std::collections::HashMap<_, _>>();
    let parents = nodes
        .map(|(_, parent)| parent.and_then(|parent_2| indices.get(parent_2).copied()))
        .collect::<Vec<_>>();
    let mut depths = vec![0usize; parents.len()];
    let mut completed = vec![false; parents.len()];

    for start in 0..parents.len() {
        match {
            ::core::primitive::bool::then_some(completed[start], ())
        } {
            ::core::option::Option::Some(()) => {
                continue;
            },
            ::core::option::Option::None => {},
        }

        let mut path = Vec::new();
        let mut positions = std::collections::HashMap::new();
        let mut cursor = Some(start);

        'inner_while_2: while let Some(index) = cursor {
            match {
                ::core::primitive::bool::then_some(completed[index] || positions.contains_key(&index), ())
            } {
                ::core::option::Option::Some(()) => {
                    break 'inner_while_2;
                },
                ::core::option::Option::None => {},
            }

            positions.insert(index, path.len());
            path.push(index);
            cursor = parents[index];
        }

        let mut depth = match cursor
            .reject(|index| !completed[*index])
            .map(|index| depths[index]) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => 0,
        };

        for index in path.into_iter().rev() {
            depth = depth.within_limits_add(1);
            depths[index] = depth;
            completed[index] = true;
        }
    }

    match depths.into_iter().max() {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0,
    }
}
