//! Pure statistics over selected canonical family data.

use console_core_iteration::reject::*;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use super::ModelComplexity;
#[cfg(all(feature = "diagram-class", feature = "presentation-data"))]
use crate::families::class::ClassDiagram;
#[cfg(feature = "diagram-class")]
use crate::families::class::ClassTopologyView;
#[cfg(any(
    feature = "diagram-flowchart",
    feature = "diagram-swimlane",
    feature = "diagram-agentflow"
))]
use crate::families::flowchart::FlowchartModel;
#[cfg(feature = "diagram-zenuml")]
use crate::families::zenuml::{ZenumlDiagramModel, ZenumlStatementKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(any(
    feature = "diagram-flowchart",
    feature = "diagram-swimlane",
    feature = "diagram-agentflow"
))]
pub struct FlowchartComplexity {
    pub nodes: usize,
    pub edges: usize,
    pub subgraphs: usize,
    pub label_bytes: usize,
    pub subgraph_depth: usize,
}

#[cfg(any(
    feature = "diagram-flowchart",
    feature = "diagram-swimlane",
    feature = "diagram-agentflow"
))]
impl FlowchartComplexity {
    #[must_use]
    pub fn from_model(model: &FlowchartModel) -> Self {
        let mut complexity = Self::without_depth(model);
        complexity.subgraph_depth =
            flowchart_subgraph_depth_with_control(model, None).unwrap_or(usize::MAX);
        complexity
    }

    #[must_use]
    pub(super) fn without_depth(model: &FlowchartModel) -> Self {
        Self {
            nodes: model.nodes.len().within_limits_add(model.subgraphs.len()),
            edges: model.edges.len(),
            subgraphs: model.subgraphs.len(),
            label_bytes: flowchart_text_bytes(model),
            subgraph_depth: 0,
        }
    }

    #[must_use]
    pub fn as_model_complexity(self) -> ModelComplexity {
        ModelComplexity::new(
            self.nodes.within_limits_add(self.edges),
            self.label_bytes,
            self.subgraph_depth,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(feature = "diagram-class")]
pub struct ClassComplexity {
    pub nodes: usize,
    pub edges: usize,
    pub namespaces: usize,
    pub label_bytes: usize,
    pub namespace_depth: usize,
}

#[cfg(feature = "diagram-class")]
impl ClassComplexity {
    #[cfg(feature = "presentation-data")]
    #[must_use]
    pub fn from_model(model: &ClassDiagram) -> Self {
        Self::from_view(&model.topology_view())
    }

    #[must_use]
    pub fn from_view(model: &ClassTopologyView<'_>) -> Self {
        let class_label_bytes = model
            .classes()
            .map(|(_, node)| {
                node.id
                    .len()
                    .within_limits_add(node.label.len())
                    .within_limits_add(node.text.len())
                    .within_limits_add(node.type_param.len())
                    .within_limits_add(node.css_classes.len())
                    .within_limits_add(match node.tooltip.as_deref().map(str::len) {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0,
                    })
                    .within_limits_add(match node.link.as_deref().map(str::len) {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0,
                    })
                    .within_limits_add(
                        node.members
                            .iter()
                            .chain(node.methods.iter())
                            .map(|member| {
                                member
                                    .display_text
                                    .len()
                                    .within_limits_add(member.id.len())
                                    .within_limits_add(member.parameters.len())
                                    .within_limits_add(member.return_type.len())
                            })
                            .sum::<usize>(),
                    )
                    .within_limits_add(node.annotations.iter().map(String::len).sum::<usize>())
                    .within_limits_add(node.styles.iter().map(String::len).sum::<usize>())
            })
            .sum::<usize>();
        let relation_label_bytes = model
            .relations()
            .map(|rel| {
                rel.id
                    .len()
                    .within_limits_add(rel.id1.len())
                    .within_limits_add(rel.id2.len())
                    .within_limits_add(rel.title.len())
                    .within_limits_add(rel.relation_title_1.as_deref().map_or(0, str::len))
                    .within_limits_add(rel.relation_title_2.as_deref().map_or(0, str::len))
            })
            .sum::<usize>();
        let note_label_bytes = model
            .notes()
            .map(|note| {
                note.id
                    .len()
                    .within_limits_add(note.text.len())
                    .within_limits_add(match note.class_id.as_deref().map(str::len) {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0,
                    })
            })
            .sum::<usize>();
        let interface_label_bytes = model
            .interfaces()
            .map(|iface| {
                iface
                    .id
                    .len()
                    .within_limits_add(iface.label.len())
                    .within_limits_add(iface.class_id.len())
            })
            .sum::<usize>();
        let namespace_label_bytes = model
            .namespaces()
            .map(|(_, namespace)| {
                namespace
                    .id
                    .len()
                    .within_limits_add(namespace.label.len())
                    .within_limits_add(match namespace.parent.as_deref().map(str::len) {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0,
                    })
            })
            .sum::<usize>();

        Self {
            label_bytes: class_label_bytes
                .within_limits_add(relation_label_bytes)
                .within_limits_add(note_label_bytes)
                .within_limits_add(interface_label_bytes)
                .within_limits_add(namespace_label_bytes),
            ..Self::topology_from_view(model)
        }
    }

    #[cfg(feature = "presentation-data")]
    #[must_use]
    pub fn topology_from_model(model: &ClassDiagram) -> Self {
        Self::topology_from_view(&model.topology_view())
    }

    #[must_use]
    pub fn topology_from_view(model: &ClassTopologyView<'_>) -> Self {
        let mut complexity = Self::topology_without_depth(model);
        complexity.namespace_depth = class_namespace_depth(model.effective_namespaces());
        complexity
    }

    #[must_use]
    pub(super) fn topology_without_depth(model: &ClassTopologyView<'_>) -> Self {
        Self {
            nodes: model
                .classes()
                .len()
                .within_limits_add(model.notes().len())
                .within_limits_add(model.interfaces().len())
                .within_limits_add(model.namespaces().len()),
            edges: model
                .relations()
                .len()
                .within_limits_add(model.notes().reject(|note| note.class_id.is_none()).count()),
            namespaces: model.namespaces().len(),
            label_bytes: 0,
            namespace_depth: 0,
        }
    }

    #[must_use]
    pub fn as_model_complexity(self) -> ModelComplexity {
        ModelComplexity::new(
            self.nodes.within_limits_add(self.edges),
            self.label_bytes,
            self.namespace_depth,
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(feature = "diagram-zenuml")]
pub struct ZenumlComplexity {
    pub participants: usize,
    pub groups: usize,
    pub statements: usize,
    pub fragments: usize,
    pub label_bytes: usize,
    pub nesting_depth: usize,
}

#[cfg(feature = "diagram-zenuml")]
impl ZenumlComplexity {
    #[must_use]
    pub fn from_model(model: &ZenumlDiagramModel) -> Self {
        let common_label_bytes = [model.title.as_deref(), model.starter.as_deref()]
            .into_iter()
            .flatten()
            .fold(0usize, |total, value| total.within_limits_add(value.len()));
        let participant_label_bytes =
            model
                .participants
                .iter()
                .fold(0usize, |total, participant| {
                    [
                        Some(participant.name.as_str()),
                        participant.label.as_deref(),
                        participant.participant_type.as_deref(),
                        participant.stereotype.as_deref(),
                        participant.emoji.as_deref(),
                        participant.width_source.as_deref(),
                        participant.color.as_deref(),
                        participant.group_id.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .fold(total, |subtotal, value| {
                        subtotal.within_limits_add(value.len())
                    })
                });
        let group_label_bytes = model.groups.iter().fold(0usize, |total, group| {
            group.participant_names.iter().fold(
                total.within_limits_add(group.id.as_deref().map_or(0, str::len)),
                |subtotal, name| subtotal.within_limits_add(name.len()),
            )
        });
        let mut complexity = Self {
            participants: model.participants.len(),
            groups: model.groups.len(),
            statements: 0,
            fragments: 0,
            label_bytes: common_label_bytes
                .within_limits_add(participant_label_bytes)
                .within_limits_add(group_label_bytes),
            nesting_depth: 0,
        };
        let mut pending = vec![(model.statements.as_slice(), 0usize)];

        while let Some((statements, nesting_depth)) = pending.pop() {
            complexity.nesting_depth = complexity.nesting_depth.max(nesting_depth);

            for statement in statements {
                complexity.statements = complexity.statements.within_limits_add(1);
                complexity.label_bytes = complexity
                    .label_bytes
                    .within_limits_add(statement.comment.as_deref().map_or(0, str::len));

                match &statement.kind {
                    ZenumlStatementKind::Message {
                        explicit_from,
                        resolved_from,
                        resolved_to,
                        label,
                        assignment,
                        body,
                        ..
                    } => {
                        complexity.label_bytes = complexity
                            .label_bytes
                            .within_limits_add(explicit_from.as_deref().map_or(0, str::len))
                            .within_limits_add(resolved_from.as_deref().map_or(0, str::len))
                            .within_limits_add(resolved_to.as_deref().map_or(0, str::len))
                            .within_limits_add(label.len())
                            .within_limits_add(assignment.as_deref().map_or(0, str::len));
                        pending.push((body, nesting_depth.within_limits_add(1)));
                    }
                    ZenumlStatementKind::Creation {
                        resolved_from,
                        resolved_to,
                        constructor,
                        parameters,
                        assignment,
                        label,
                        body,
                        ..
                    } => {
                        complexity.label_bytes = complexity
                            .label_bytes
                            .within_limits_add(resolved_from.as_deref().map_or(0, str::len))
                            .within_limits_add(resolved_to.len())
                            .within_limits_add(constructor.len())
                            .within_limits_add(parameters.len())
                            .within_limits_add(assignment.as_deref().map_or(0, str::len))
                            .within_limits_add(label.len());
                        pending.push((body, nesting_depth.within_limits_add(1)));
                    }
                    ZenumlStatementKind::Return {
                        explicit_from,
                        resolved_from,
                        explicit_to,
                        resolved_to,
                        label,
                    } => {
                        complexity.label_bytes = complexity
                            .label_bytes
                            .within_limits_add(explicit_from.as_deref().map_or(0, str::len))
                            .within_limits_add(resolved_from.as_deref().map_or(0, str::len))
                            .within_limits_add(explicit_to.as_deref().map_or(0, str::len))
                            .within_limits_add(resolved_to.as_deref().map_or(0, str::len))
                            .within_limits_add(label.len());
                    }
                    ZenumlStatementKind::Fragment {
                        label, sections, ..
                    } => {
                        complexity.fragments = complexity.fragments.within_limits_add(1);
                        complexity.label_bytes = complexity
                            .label_bytes
                            .within_limits_add(label.as_deref().map_or(0, str::len));

                        for section in sections {
                            complexity.label_bytes = complexity
                                .label_bytes
                                .within_limits_add(section.label.as_deref().map_or(0, str::len));
                            pending.push((&section.statements, nesting_depth.within_limits_add(1)));
                        }
                    }
                    ZenumlStatementKind::Reference {
                        participants,
                        label,
                    } => {
                        complexity.label_bytes = participants.iter().fold(
                            complexity.label_bytes.within_limits_add(label.len()),
                            |total, participant| total.within_limits_add(participant.len()),
                        );
                    }
                    ZenumlStatementKind::Divider { label } => {
                        complexity.label_bytes = complexity.label_bytes.within_limits_add(label.len());
                    }
                }
            }
        }

        complexity
    }

    #[must_use]
    pub fn as_model_complexity(self) -> ModelComplexity {
        ModelComplexity::new(
            self.participants
                .within_limits_add(self.groups)
                .within_limits_add(self.statements),
            self.label_bytes,
            self.nesting_depth,
        )
    }
}

#[cfg(any(
    feature = "diagram-flowchart",
    feature = "diagram-swimlane",
    feature = "diagram-agentflow"
))]
#[must_use]
fn flowchart_text_bytes(model: &FlowchartModel) -> usize {
    let mut total = [
        Some(model.keyword.as_str()),
        model.acc_title.as_deref(),
        model.acc_descr.as_deref(),
        model.direction.as_deref(),
    ]
    .into_iter()
    .flatten()
    .fold(0usize, |subtotal, value| {
        subtotal.within_limits_add(value.len())
    });

    for (id, styles) in &model.class_defs {
        total = styles
            .iter()
            .fold(total.within_limits_add(id.len()), |subtotal, value| {
                subtotal.within_limits_add(value.len())
            });
    }

    total = model.vertex_calls.iter().fold(total, |subtotal, value| {
        subtotal.within_limits_add(value.len())
    });

    match &model.edge_defaults {
        Some(defaults) => {
            total = total.within_limits_add(defaults.interpolate.as_deref().map_or(0, str::len));
            total = defaults.style.iter().fold(total, |subtotal, value| {
                subtotal.within_limits_add(value.len())
            });
        },
        ::core::option::Option::None => {},
    }

    for node in &model.nodes {
        for value in [
            Some(node.id.as_str()),
            node.label.as_deref(),
            node.label_type.as_deref(),
            node.layout_shape.as_deref(),
            node.shape.as_deref(),
            node.icon.as_deref(),
            node.form.as_deref(),
            node.pos.as_deref(),
            node.img.as_deref(),
            node.constraint.as_deref(),
            node.link.as_deref(),
            node.link_target.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            total = total.within_limits_add(value.len());
        }

        total = node
            .classes
            .iter()
            .chain(&node.styles)
            .fold(total, |subtotal, value| {
                subtotal.within_limits_add(value.len())
            });
    }

    for edge in &model.edges {
        for value in [
            Some(edge.id.as_str()),
            Some(edge.from.as_str()),
            Some(edge.to.as_str()),
            edge.label.as_deref(),
            edge.label_type.as_deref(),
            edge.edge_type.as_deref(),
            Some(edge.arrow.as_str()),
            edge.stroke.as_deref(),
            edge.interpolate.as_deref(),
            edge.animation.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            total = total.within_limits_add(value.len());
        }

        total = edge
            .classes
            .iter()
            .chain(&edge.style)
            .fold(total, |subtotal, value| {
                subtotal.within_limits_add(value.len())
            });
    }

    for subgraph in &model.subgraphs {
        for value in [
            Some(subgraph.id.as_str()),
            Some(subgraph.title.as_str()),
            subgraph.dir.as_deref(),
            subgraph.label_type.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            total = total.within_limits_add(value.len());
        }

        total = subgraph
            .classes
            .iter()
            .chain(&subgraph.styles)
            .chain(&subgraph.nodes)
            .fold(total, |subtotal, value| {
                subtotal.within_limits_add(value.len())
            });
    }

    total = model
        .dropped_subgraph_members
        .iter()
        .fold(total, |subtotal, member| {
            subtotal
                .within_limits_add(member.node.len())
                .within_limits_add(member.kept_by.len())
                .within_limits_add(member.dropped_from.len())
        });
    total = model.tooltips.iter().fold(total, |subtotal, (id, value)| {
        subtotal
            .within_limits_add(id.len())
            .within_limits_add(value.len())
    });
    total.within_limits_add(model.subgraph_vertex_styles.retained_bytes())
}

#[cfg(all(
    test,
    any(
        feature = "diagram-flowchart",
        feature = "diagram-swimlane",
        feature = "diagram-agentflow"
    )
))]
mod flowchart_tests {
    use super::*;
    use crate::families::flowchart::FlowDroppedSubgraphMember;
    use crate::resources::{InputResourceLimitId, InputResourcePolicy, ResourceProfile};

    #[test]
    fn dropped_subgraph_members_count_utf8_bytes_at_the_exact_model_text_limit() {
        let mut model: FlowchartModel = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).unwrap();
        let baseline = FlowchartComplexity::from_model(&model);
        let member = FlowDroppedSubgraphMember {
            node: "节点".to_string(),
            kept_by: "保留".to_string(),
            dropped_from: "丢弃".to_string(),
        };
        model.dropped_subgraph_members = vec![member.clone(), member];
        let expected_bytes = baseline.label_bytes + 2 * "节点保留丢弃".len();
        let policy = InputResourcePolicy::for_profile(ResourceProfile::UnboundedForTrustedInput)
            .with_limit(InputResourceLimitId::MaxModelTextBytes, expected_bytes)
            .unwrap();
        let measured = policy.check_flowchart_complexity(&model).unwrap();
        assert_eq!(measured.label_bytes, expected_bytes);
        let error = policy
            .with_limit(InputResourceLimitId::MaxModelTextBytes, expected_bytes - 1)
            .unwrap()
            .check_flowchart_complexity(&model)
            .unwrap_err();
        assert_eq!(error.limit, "max_model_text_bytes");
        assert_eq!(error.actual, expected_bytes);
        assert_eq!(error.max, expected_bytes - 1);
    }
}

#[cfg(any(
    feature = "diagram-flowchart",
    feature = "diagram-swimlane",
    feature = "diagram-agentflow"
))]
pub(super) fn flowchart_subgraph_depth_with_control(
    model: &FlowchartModel,
    control: Option<&crate::OperationControl>,
) -> crate::OperationControlResult<usize> {
    match control {
        Some(control_2) => {
            control_2.checkpoint()?;
        },
        ::core::option::Option::None => {},
    }

    match {
        ::core::primitive::bool::then_some(model.subgraphs.is_empty(), ())
    } {
        ::core::option::Option::Some(()) => {
            return Ok(0);
        },
        ::core::option::Option::None => {},
    }

    let mut indices = std::collections::HashMap::with_capacity(model.subgraphs.len());

    for (index, subgraph) in model.subgraphs.iter().enumerate() {
        match control {
            Some(control_3) => {
                control_3.checkpoint()?;
            },
            ::core::option::Option::None => {},
        }

        indices.insert(subgraph.id.as_str(), index);
    }

    let mut incoming = vec![0usize; model.subgraphs.len()];

    for subgraph in &model.subgraphs {
        'over_member_2: for member in &subgraph.nodes {
            match control {
                Some(control_4) => {
                    control_4.checkpoint()?;
                },
                ::core::option::Option::None => {},
            }

            let child = {
                let optional_child = indices.get(member.as_str());

                match optional_child {
                    Some(&matched_child) => matched_child,
                    ::core::option::Option::None => continue 'over_member_2,
                }
            };

            incoming[child] = incoming[child].within_limits_add(1);
        }
    }

    let mut queue = std::collections::VecDeque::new();
    let mut depths = vec![1usize; model.subgraphs.len()];

    for (index, incoming_2) in incoming.iter().enumerate() {
        match control {
            Some(control_5) => {
                control_5.checkpoint()?;
            },
            ::core::option::Option::None => {},
        }

        match {
            ::core::primitive::bool::then_some(*incoming_2 == 0, ())
        } {
            ::core::option::Option::Some(()) => {
                queue.push_back(index);
            },
            ::core::option::Option::None => {},
        }
    }

    while let Some(parent) = queue.pop_front() {

        'over_member_2: for member in &model.subgraphs[parent].nodes {
            match control {
                Some(control_6) => {
                    control_6.checkpoint()?;
                },
                ::core::option::Option::None => {},
            }

            let child = {
                let optional_child = indices.get(member.as_str());

                match optional_child {
                    Some(&matched_child) => matched_child,
                    ::core::option::Option::None => continue 'over_member_2,
                }
            };

            depths[child] = depths[child].max(depths[parent].within_limits_add(1));
            incoming[child] = incoming[child].within_limits_subtract(1);

            match {
                ::core::primitive::bool::then_some(incoming[child] == 0, ())
            } {
                ::core::option::Option::Some(()) => {
                    queue.push_back(child);
                },
                ::core::option::Option::None => {},
            }
        }
    }

    Ok(match depths.into_iter().max() {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0,
    })
}

#[cfg(feature = "diagram-class")]
#[must_use]
pub fn class_namespace_depth(
    namespaces: &indexmap::IndexMap<String, crate::families::class::Namespace>,
) -> usize {
    class_namespace_depth_with_control(namespaces, None).unwrap_or(usize::MAX)
}

#[cfg(feature = "diagram-class")]
pub(super) fn class_namespace_depth_with_control(
    namespaces: &indexmap::IndexMap<String, crate::families::class::Namespace>,
    control: Option<&crate::OperationControl>,
) -> crate::OperationControlResult<usize> {
    match control {
        Some(control_2) => {
            control_2.checkpoint()?;
        },
        ::core::option::Option::None => {},
    }

    match {
        ::core::primitive::bool::then_some(namespaces.is_empty(), ())
    } {
        ::core::option::Option::Some(()) => {
            return Ok(0);
        },
        ::core::option::Option::None => {},
    }

    let mut indices = std::collections::HashMap::with_capacity(namespaces.len());

    for (index, id) in namespaces.keys().enumerate() {
        match control {
            Some(control_3) => {
                control_3.checkpoint()?;
            },
            ::core::option::Option::None => {},
        }

        indices.insert(id.as_str(), index);
    }

    let mut parents = Vec::with_capacity(namespaces.len());

    for namespace in namespaces.values() {
        match control {
            Some(control_4) => {
                control_4.checkpoint()?;
            },
            ::core::option::Option::None => {},
        }

        parents.push(
            namespace
                .parent
                .as_deref()
                .and_then(|parent| indices.get(parent).copied()),
        );
    }

    let mut depths = vec![0usize; parents.len()];
    let mut completed = vec![false; parents.len()];

    for start in 0..parents.len() {
        match control {
            Some(control_5) => {
                control_5.checkpoint()?;
            },
            ::core::option::Option::None => {},
        }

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
            match control {
                Some(control_6) => {
                    control_6.checkpoint()?;
                },
                ::core::option::Option::None => {},
            }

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
            match control {
                Some(control_7) => {
                    control_7.checkpoint()?;
                },
                ::core::option::Option::None => {},
            }

            depth = depth.within_limits_add(1);
            depths[index] = depth;
            completed[index] = true;
        }
    }

    Ok(match depths.into_iter().max() {
        ::core::option::Option::Some(option_value) => option_value,
        ::core::option::Option::None => 0,
    })
}

#[cfg(feature = "diagram-mindmap")]
use crate::families::mindmap::MindmapDiagramModel;
#[cfg(all(feature = "diagram-mindmap", feature = "presentation-data"))]
use crate::families::mindmap::MindmapDiagramRenderModel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(feature = "diagram-mindmap")]
pub struct MindmapComplexity {
    pub nodes: usize,
    pub edges: usize,
    pub label_bytes: usize,
    pub nesting_depth: usize,
}

#[cfg(feature = "diagram-mindmap")]
impl MindmapComplexity {
    #[must_use]
    pub fn from_semantic_model(model: &MindmapDiagramModel) -> Self {
        Self {
            nodes: model.nodes.len(),
            edges: model.nodes.iter().fold(0usize, |count, node| {
                count.within_limits_add(node.children.len())
            }),
            label_bytes: model.nodes.iter().fold(0usize, |count, node| {
                [
                    Some(node.node_id.as_str()),
                    Some(node.descr.as_str()),
                    node.class.as_deref(),
                    node.icon.as_deref(),
                ]
                .into_iter()
                .flatten()
                .fold(count, |count_2, text| count_2.within_limits_add(text.len()))
            }),
            nesting_depth: match model
                .nodes
                .iter()
                .flat_map(|node| match usize::try_from(node.level) { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_outside_integer_range) => ::core::option::Option::None })
                .max() {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => 0,
            },
        }
    }

    #[cfg(feature = "presentation-data")]
    #[must_use]
    pub fn from_model(model: &MindmapDiagramRenderModel) -> Self {
        let node_label_bytes = model.nodes.iter().fold(0usize, |total, node| {
            let strings = [
                node.id.as_str(),
                node.dom_id.as_str(),
                node.label.as_str(),
                node.label_type.as_str(),
                node.shape.as_str(),
                node.css_classes.as_str(),
                node.look.as_str(),
                node.node_id.as_str(),
            ];
            let total_2 = strings.into_iter().fold(total, |subtotal, value| {
                subtotal.within_limits_add(value.len())
            });
            let total_3 = node.css_styles.iter().fold(total_2, |subtotal, value| {
                subtotal.within_limits_add(value.len())
            });
            total_3.within_limits_add(node.icon.as_deref().map_or(0, str::len))
        });
        let edge_label_bytes = model.edges.iter().fold(0usize, |total, edge| {
            [
                edge.id.as_str(),
                edge.start.as_str(),
                edge.end.as_str(),
                edge.edge_type.as_str(),
                edge.curve.as_str(),
                edge.thickness.as_str(),
                edge.look.as_str(),
                edge.classes.as_str(),
            ]
            .into_iter()
            .fold(total, |subtotal, value| {
                subtotal.within_limits_add(value.len())
            })
        });

        Self {
            nodes: model.nodes.len(),
            edges: model.edges.len(),
            label_bytes: node_label_bytes.within_limits_add(edge_label_bytes),
            nesting_depth: match model
                .nodes
                .iter()
                .flat_map(|node| match usize::try_from(node.level) { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_outside_integer_range) => ::core::option::Option::None })
                .max() {
                ::core::option::Option::Some(option_value) => option_value,
                ::core::option::Option::None => 0,
            },
        }
    }

    #[must_use]
    pub fn as_model_complexity(self) -> ModelComplexity {
        ModelComplexity::new(
            self.nodes.within_limits_add(self.edges),
            self.label_bytes,
            self.nesting_depth,
        )
    }
}
