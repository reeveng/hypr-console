//! Owned node root order prepared once and shared with hierarchy emission.

use console_core_iteration::reject::*;
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply};
use super::hierarchy::{
    FlowchartDomCandidateBuckets, FlowchartEffectiveParentIndex, flowchart_dom_order_for_root,
    flowchart_elk_dom_order,
};
use super::*;

#[derive(Clone, Copy)]
pub(crate) enum FlowchartNodeLayoutView<'a> {
    Flowchart(&'a FlowchartLayout),
    Swimlane(&'a crate::model::SwimlaneLayout),
}

#[derive(Clone, Copy)]
pub(super) enum NodeGeometry<'a> {
    Flowchart(&'a LayoutNode),
    Swimlane(&'a crate::model::SwimlaneNodeLayout),
}

impl NodeGeometry<'_> {
    #[must_use]
    pub(super) fn position(self) -> (f64, f64) {
        match self {
            Self::Flowchart(n) => (n.x, n.y),
            Self::Swimlane(n) => (n.x, n.y),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ClusterGeometry<'a> {
    Flowchart(&'a LayoutCluster),
    Swimlane(
        &'a crate::model::SwimlaneLaneLayout,
        crate::model::SwimlaneDirection,
    ),
}

impl<'a> ClusterGeometry<'a> {
    #[must_use]
    pub(super) fn top_left(self) -> (f64, f64) {
        match self {
            Self::Flowchart(c) => (c.x - c.width / 2.0, c.y - c.height / 2.0),
            Self::Swimlane(c, dir) => {
                let geometry = super::swimlane::swimlane_terminal_geometry(c, dir);
                (c.x - geometry.width / 2.0, c.y - geometry.height / 2.0)
            }
        }
    }

    #[must_use]
    pub(super) fn direction(self) -> &'a str {
        match self {
            Self::Flowchart(c) => &c.effective_dir,
            Self::Swimlane(_, dir) => dir.as_str(),
        }
    }
}

pub(super) struct FlowchartNodeInventoryInput<'a> {
    pub(super) nodes_by_id: FixedMap<&'a str, Option<&'a crate::flowchart::FlowNode>>,
    pub(super) subgraphs_by_id: FixedMap<&'a str, &'a crate::flowchart::FlowSubgraph>,
    pub(super) subgraph_indices_by_id: FixedMap<&'a str, usize>,
    pub(super) recursive_clusters: FixedSet<&'a str>,
    pub(super) parent: FixedMap<&'a str, &'a str>,
    pub(super) layout_nodes_by_id: FixedMap<&'a str, NodeGeometry<'a>>,
    pub(super) layout_clusters_by_id: FixedMap<&'a str, ClusterGeometry<'a>>,
    pub(super) dom_node_order_by_root:
        std::borrow::Cow<'a, std::collections::HashMap<String, Vec<String>>>,
    pub(super) node_dom_index: FixedMap<&'a str, usize>,
    pub(super) uses_elk_adapter_dom: bool,
    subgraph_ids_with_children: FixedSet<&'a str>,
    pub(super) work_meter: &'a crate::resources::OperationWorkMeter,
}

impl<'a> FlowchartNodeInventoryInput<'a> {
    #[must_use]
    fn prepare(
        model: &'a crate::flowchart::FlowchartModel,
        render_context: &'a crate::flowchart::FlowchartRenderContext,
        layout: FlowchartNodeLayoutView<'a>,
        helper_ids: &'a std::collections::BTreeSet<String>,
        work_meter: &'a crate::resources::OperationWorkMeter,
    ) -> Self {
        let mut nodes_by_id = model
            .nodes
            .iter()
            .map(|node| (node.id.as_str(), Some(node)))
            .collect::<FixedMap<_, _>>();

        for id in helper_ids {
            nodes_by_id.entry(id.as_str()).or_insert(None);
        }

        let mut subgraphs_by_id = FixedMap::default();
        let mut subgraph_indices_by_id = FixedMap::default();
        let mut subgraph_ids_with_children = FixedSet::default();
        let mut parent = FixedMap::default();

        for (index, subgraph) in model.subgraphs.iter().enumerate() {
            let id = subgraph.id.as_str();

            if let std::collections::hash_map::Entry::Vacant(entry) = subgraphs_by_id.entry(id) {
                entry.insert(subgraph);
                subgraph_indices_by_id.insert(id, index);
            }

            if !subgraph.nodes.is_empty()
                && !render_context.is_subgraph_collapsed(id)
                && render_context.collapsed_replacement(id).is_none()
            {
                subgraph_ids_with_children.insert(id);
            }
        }

        for subgraph in model.subgraphs.iter().rev() {
            for child in &subgraph.nodes {
                parent.insert(child.as_str(), subgraph.id.as_str());
            }
        }

        for id in helper_ids {
            if let Some((base, _)) = id.split_once("---")
                && let Some(owner) = parent.get(base).copied()
            {
                parent.insert(id, owner);
            }
        }

        let (
            layout_nodes_by_id,
            layout_clusters_by_id,
            dom_node_order_by_root,
            recursive_clusters,
            uses_elk_adapter_dom,
        ) = match layout {
            FlowchartNodeLayoutView::Flowchart(layout_2) => (
                layout_2
                    .nodes
                    .iter()
                    .map(|node| (node.id.as_str(), NodeGeometry::Flowchart(node)))
                    .collect(),
                layout_2
                    .clusters
                    .iter()
                    .map(|cluster| (cluster.id.as_str(), ClusterGeometry::Flowchart(cluster)))
                    .collect(),
                std::borrow::Cow::Borrowed(&layout_2.dom_node_order_by_root),
                layout_2
                    .dom_node_order_by_root
                    .keys()
                    .reject(|id| id.is_empty())
                    .map(String::as_str)
                    .collect(),
                layout_2.uses_elk_adapter_dom,
            ),
            FlowchartNodeLayoutView::Swimlane(layout_3) => {
                let order = model
                    .nodes
                    .iter()
                    .map(|node| node.id.clone())
                    .chain(
                        layout_3
                            .nodes
                            .iter()
                            .reject(|node| !node.is_edge_label)
                            .map(|node| node.id.clone()),
                    )
                    .collect();
                (
                    layout_3
                        .nodes
                        .iter()
                        .reject(|node| node.is_edge_label)
                        .map(|node| (node.id.as_str(), NodeGeometry::Swimlane(node)))
                        .collect(),
                    layout_3
                        .lanes
                        .iter()
                        .map(|lane| {
                            (
                                lane.id.as_str(),
                                ClusterGeometry::Swimlane(lane, layout_3.direction),
                            )
                        })
                        .collect(),
                    std::borrow::Cow::Owned(std::collections::HashMap::from([(
                        String::new(),
                        order,
                    )])),
                    FixedSet::default(),
                    false,
                )
            }
        };
        let mut node_dom_index = super::hierarchy::flowchart_node_dom_indices(model);

        for node in &model.nodes {
            if let Some(index) = render_context.node_dom_index(&node.id) {
                node_dom_index.insert(&node.id, index);
            }
        }

        Self {
            nodes_by_id,
            subgraphs_by_id,
            subgraph_indices_by_id,
            recursive_clusters,
            parent,
            layout_nodes_by_id,
            layout_clusters_by_id,
            dom_node_order_by_root,
            node_dom_index,
            uses_elk_adapter_dom,
            subgraph_ids_with_children,
            work_meter,
        }
    }

    #[must_use]
    pub(super) fn subgraph_has_children(&self, id: &str) -> bool {
        self.subgraph_ids_with_children.contains(id)
    }
}

#[derive(Debug)]
pub(crate) struct FlowchartNodeRootSchedule {
    top: Vec<String>,
    nested: Vec<(String, Vec<String>)>,
    effective_parents: FlowchartEffectiveParentIndex,
}

#[derive(Debug)]
pub(crate) struct FlowchartPreparedNodes {
    schedule: FlowchartNodeRootSchedule,
    terminals: FixedMap<String, super::node_style::PreparedNodeTerminal>,
    cluster_ids: Vec<String>,
    clusters: FixedMap<String, FlowchartPreparedCluster>,
    _cluster_retained_reservation: crate::resources::PreparedTextRetainedReservation,
}

#[derive(Debug)]
pub(super) struct FlowchartPreparedCluster {
    pub(super) theme: crate::flowchart::FlowchartClusterThemeStyle,
    pub(super) compiled: FlowchartCompiledStyles,
    pub(super) structural_sources: super::node_style::FlowchartClusterStructuralSources,
    pub(super) rect_style: String,
    pub(super) fill: String,
    pub(super) stroke: String,
    pub(super) typed_fill: Option<String>,
    pub(super) typed_stroke_width: Option<f32>,
    pub(super) fill_precedence: crate::flowchart::FlowchartFacetPrecedence,
    pub(super) stroke_precedence: crate::flowchart::FlowchartFacetPrecedence,
    pub(super) stroke_width_precedence: crate::flowchart::FlowchartFacetPrecedence,
    pub(super) title_text_style: std::sync::Arc<crate::flowchart::FlowchartNodeSourceTypography>,
}

impl FlowchartPreparedNodes {
    #[allow(
        clippy::too_many_arguments,
        reason = "Node terminals bind existing layout and label artifacts to the operation theme"
    )]
    pub(crate) fn prepare(
        model: &crate::flowchart::FlowchartModel,
        render_context: &crate::flowchart::FlowchartRenderContext,
        layout: FlowchartNodeLayoutView<'_>,
        svg_labels: &crate::flowchart::FlowchartSvgLabelSidecar,
        theme: Option<&crate::diagram_theme::ResolvedDiagramTheme>,
        config: &merman_model::presentation::PresentationConfig,
        prepared_theme: &crate::flowchart::FlowchartPreparedTheme,
        render_config: &super::render_config::FlowchartRenderConfig,
        work: &std::sync::Arc<crate::resources::OperationWorkMeter>,
    ) -> crate::Result<Self> {
        let swimlane = matches!(layout, FlowchartNodeLayoutView::Swimlane(_));
        let typography = svg_labels.base_typography().map_or_else(
            || {
                crate::flowchart::FlowchartBaseTypographyPlan::resolve(theme, config)
                    .render_styles(config.as_value())
            },
            |plan| plan.render_styles(config.as_value()),
        );
        let source_base = if crate::flowchart::FlowchartConfigView::new(config.as_value())
            .node_wrap_mode()
            == crate::text::WrapMode::HtmlLike
        {
            &typography.html_label_text_style
        } else {
            &typography.text_style
        };
        let label_typography = svg_labels.label_typography();
        let (owners, uses_elk) = match layout {
            FlowchartNodeLayoutView::Flowchart(layout_2) => {
                (&layout_2.edge_owners, layout_2.uses_elk_adapter_dom)
            }
            FlowchartNodeLayoutView::Swimlane(layout_3) => (&layout_3.edge_owners, false),
        };
        let helper_ids =
            super::render_input::flowchart_helper_node_ids(model, render_context, owners, uses_elk);
        let input =
            FlowchartNodeInventoryInput::prepare(model, render_context, layout, &helper_ids, work);
        let schedule = FlowchartNodeRootSchedule::prepare(&input)?;
        let ordinals = super::svg_emit::flowchart_node_theme_ordinals(
            &model.nodes,
            &model.subgraphs,
            render_context,
            uses_elk,
        );
        let render_model = crate::flowchart::FlowchartRenderModelRef::new(model, render_context);
        let selection_inputs = super::node_style::NodeSelectionInputs::new(
            &prepared_theme.compatibility,
            render_config,
        );
        let mut terminals = FixedMap::default();

        for id in schedule
            .top
            .iter()
            .chain(schedule.nested.iter().flat_map(|(_, order)| order.iter()))
        {
            work.checkpoint(merman_model::OperationPhase::Layout)?;
            work.charge(1)?;

            if !input.layout_nodes_by_id.contains_key(id.as_str()) {
                continue;
            }

            let (source_styles, terminal_shape, label_source) = if let Some(subgraph) =
                input.subgraphs_by_id.get(id.as_str())
                && (render_context.is_subgraph_collapsed(id) || !input.subgraph_has_children(id))
            {
                let index = {
                    let optional_index = input.subgraph_indices_by_id.get(id.as_str()).copied();

                    match optional_index {
                        Some(matched_index) => matched_index,
                        ::core::option::Option::None => continue,
                    }
                };

                let shape = if render_context.is_subgraph_collapsed(id) {
                    "collapsedGroup"
                } else {
                    "squareRect"
                };
                (
                    render_model.effective_subgraph_css(index, subgraph),
                    Some(shape),
                    (
                        render_model.subgraph_title_for_render(index, subgraph),
                        subgraph.label_type.as_deref().unwrap_or("text"),
                    ),
                )
            } else if let Some(node) = input.nodes_by_id.get(id.as_str()) {
                (
                    node.map_or((&[][..], &[][..]), |node_2| {
                        (node_2.classes.as_slice(), node_2.styles.as_slice())
                    }),
                    node.as_ref().map(|node_3| {

                        node_3.layout_shape.as_deref().unwrap_or("squareRect")
                    }),
                    node.map_or((id.as_str(), "text"), |node_4| {
                        (
                            render_model
                                .node_label_for_render(node_4)
                                .unwrap_or(node_4.id.as_str()),
                            node_4.label_type.as_deref().unwrap_or("text"),
                        )
                    }),
                )
            } else {
                continue;
            };
            let label_dom = (
                prepared_theme.compatibility.html_labels,
                crate::flowchart::FlowchartLabelDom::node(
                    terminal_shape.unwrap_or("squareRect"),
                    label_source.0,
                    label_source.1,
                    render_config.node_html_labels,
                    prepared_theme.compatibility.look.is_hand_drawn(),
                ),
            );
            let structural = crate::flowchart::FlowchartStructuralLabelTypography::prepare(
                &model.class_defs,
                label_dom.0,
                label_dom.1,
                |units| work.charge(units).map_err(Into::into),
            )?;
            let source_text_style = match svg_labels
                .node_owner(id, swimlane)
                .and_then(|owner| svg_labels.node_source_style(owner))
                .cloned()
            {
                Some(style) => style,
                None => {
                    let parent = label_typography.node_source_parent_style(
                        source_base,
                        &model.class_defs,
                        (source_styles.0, source_styles.1, true),
                        &structural,
                    );
                    let mut style =
                        crate::flowchart::flowchart_effective_text_style_for_node_classes(
                            parent.as_ref(),
                            &model.class_defs,
                            source_styles.0,
                            source_styles.1,
                        );
                    structural.apply_to_content(&mut style);
                    let flowchart_node_source_typography = crate::flowchart::FlowchartNodeSourceTypography::from_style(
                        style.into_owned(),
                        work,
                    )?;

                    std::sync::Arc::new(
                        flowchart_node_source_typography,
                    )
                }
            };
            let occurrence_inputs =
                if model.keyword == "agentflow-beta" && render_context.is_subgraph_collapsed(id) {
                    selection_inputs.for_collapsed_agentflow()
                } else {
                    selection_inputs
                };
            let terminal = super::node_style::PreparedNodeTerminal::prepare(
                &model.class_defs,
                source_styles,
                terminal_shape,
                &structural,
                source_text_style,
                ordinals.get(id.as_str()).copied(),
                theme,
                &occurrence_inputs,
                work,
            )?;

            if terminals.insert(id.clone(), terminal).is_some() {
                return Err(crate::Error::InvalidModel {
                    message: format!("Flowchart emits themed node `{id}` more than once"),
                });
            }
        }

        let cluster_ids = prepared_cluster_ids(model, layout, &input, &schedule)?;
        let render_model_2 = crate::flowchart::FlowchartRenderModelRef::new(model, render_context);
        let class_styles = FlowchartPreparedClassStyles::prepare(
            &model.class_defs,
            cluster_ids.iter().flat_map(|id| {
                match input
                    .subgraphs_by_id
                    .get(id.as_str())
                    .zip(input.subgraph_indices_by_id.get(id.as_str()))
                    .map(|(subgraph, index)| {
                        render_model_2.effective_subgraph_css(*index, subgraph).0
                    }) {
                    ::core::option::Option::Some(option_value) => option_value,
                    ::core::option::Option::None => &[],
                }
                    .iter()
                    .map(String::as_str)
            }),
            Some(work),
        )?;
        let mut clusters = FixedMap::default();
        let mut cluster_retained_bytes = cluster_ids.iter().fold(0usize, |bytes, id| {
            bytes
                .within_limits_add(std::mem::size_of::<FlowchartPreparedCluster>())
                .within_limits_add(std::mem::size_of::<String>().wrapping_mul(2))
                .within_limits_add(id.len().within_limits_multiply(2))
        });
        let mut remaining = cluster_ids
            .iter()
            .map(String::as_str)
            .collect::<FixedSet<_>>();
        let top_lane_ids = match layout {
            FlowchartNodeLayoutView::Swimlane(layout_4) => layout_4
                .lanes
                .iter()
                .reject(|lane| lane.parent_id.is_some())
                .map(|lane| lane.id.as_str())
                .collect::<FixedSet<_>>(),
            FlowchartNodeLayoutView::Flowchart(_) => FixedSet::default(),
        };
        let lane_ids = match layout {
            FlowchartNodeLayoutView::Swimlane(layout_5) => layout_5
                .lanes
                .iter()
                .map(|lane| lane.id.as_str())
                .collect::<Vec<_>>(),
            FlowchartNodeLayoutView::Flowchart(_) => Vec::new(),
        };
        let mut ordinal = 1usize;

        for id in model
            .subgraphs
            .iter()
            .map(|subgraph| subgraph.id.as_str())
            .chain(lane_ids)
        {
            work.charge(1)?;

            if !remaining.remove(id) {
                continue;
            }

            let styles = input
                .subgraphs_by_id
                .get(id)
                .zip(input.subgraph_indices_by_id.get(id))
                .map(|(subgraph, index)| render_model_2.effective_subgraph_css(*index, subgraph));

            let (classes, inline_styles): (&[String], &[String]) = match styles {
                Some(subgraph_styles) => subgraph_styles,
                None => (&[], &[]),
            };

            let compiled = flowchart_compile_prepared_styles(
                &class_styles,
                classes,
                inline_styles,
                &[],
                Some(work),
            )?;
            let structural_sources = if swimlane {
                super::node_style::FlowchartClusterStructuralSources::absent()
            } else {
                super::node_style::FlowchartClusterStructuralSources::prepare(
                    &model.class_defs,
                    prepared_theme.compatibility.html_labels,
                    crate::flowchart::FlowchartLabelDom::cluster(
                        input
                            .subgraphs_by_id
                            .get(id)
                            .zip(input.subgraph_indices_by_id.get(id))
                            .map_or("", |(subgraph, index)| {
                                render_model_2.subgraph_title_for_render(*index, subgraph)
                            }),
                        input
                            .subgraphs_by_id
                            .get(id)
                            .and_then(|subgraph| subgraph.label_type.as_deref())
                            .unwrap_or("text"),
                        render_config.edge_html_labels,
                    ),
                    prepared_theme.compatibility.look.is_hand_drawn(),
                    work,
                )?
            };
            let theme_2 =
                crate::flowchart::FlowchartClusterThemeStyle::resolve(theme, Some(ordinal), work)?;
            ordinal = ordinal
                .checked_add(1)
                .ok_or_else(|| work.arithmetic_overflow())?;
            let fill_precedence = crate::flowchart::FlowchartFacetPrecedence::new(
                compiled.source_fill_status().merge(structural_sources.fill),
                render_config.cluster_fill_config_override,
            );
            let stroke_precedence = crate::flowchart::FlowchartFacetPrecedence::new(
                compiled
                    .source_stroke_status()
                    .merge(structural_sources.stroke),
                render_config.cluster_stroke_config_override,
            );
            let stroke_width_precedence = crate::flowchart::FlowchartFacetPrecedence::new(
                compiled
                    .source_stroke_width_status()
                    .merge(structural_sources.stroke_width),
                false,
            );
            let typed_fill = theme_2.fill_value(fill_precedence, true).map(str::to_owned);
            let fill = (model.keyword == "agentflow-beta")
                .then_some(compiled.fill.as_deref())
                .flatten()
                .or(typed_fill.as_deref())
                .unwrap_or(&render_config.cluster_fill_color)
                .to_owned();
            let stroke = theme_2
                .stroke_value(stroke_precedence, true)
                .unwrap_or(&render_config.cluster_stroke_color)
                .to_owned();
            let typed_stroke_width = theme_2.stroke_width_value(stroke_width_precedence);
            let mut rect_style = compiled.node_style.trim().to_owned();
            theme_2.append_inline_style(
                &mut rect_style,
                fill_precedence,
                stroke_precedence,
                stroke_width_precedence,
            );
            let lane = top_lane_ids.contains(id);
            let owner = if lane {
                svg_labels.swimlane_group_title_owner(id)
            } else {
                svg_labels.subgraph_title_owner(id)
            };
            let title_text_style = match owner
                .and_then(|owner_2| svg_labels.node_source_style(owner_2))
                .cloned()
            {
                Some(style) => style,
                None => {
                    let base = if !lane && render_config.edge_html_labels {
                        &render_config.html_label_text_style
                    } else {
                        &render_config.text_style
                    };
                    let style = crate::flowchart::flowchart_effective_text_style_for_classes(
                        base,
                        &model.class_defs,
                        classes,
                        inline_styles,
                    )
                    .into_owned();
                    std::sync::Arc::new(
                        { let checked_value = crate::flowchart::FlowchartNodeSourceTypography::from_style(style, work)?; checked_value },
                    )
                }
            };
            cluster_retained_bytes = cluster_retained_bytes
                .within_limits_add(rect_style.len())
                .within_limits_add(fill.len())
                .within_limits_add(stroke.len())
                .within_limits_add(typed_fill.as_ref().map_or(0, String::len));
            clusters.insert(
                id.to_owned(),
                FlowchartPreparedCluster {
                    theme: theme_2,
                    compiled,
                    structural_sources,
                    rect_style,
                    fill,
                    stroke,
                    typed_fill,
                    typed_stroke_width,
                    fill_precedence,
                    stroke_precedence,
                    stroke_width_precedence,
                    title_text_style,
                },
            );
        }

        if !remaining.is_empty() {
            return Err(crate::Error::InvalidModel {
                message: <::std::string::String as ::core::convert::From<&::core::primitive::str>>::from("Flowchart hierarchy emits clusters outside the semantic inventory"),
            });
        }

        Ok(Self {
            schedule,
            terminals,
            cluster_ids,
            clusters,
            _cluster_retained_reservation: { let checked_value_2 = work
                .reserve_prepared_text_retained_bytes(cluster_retained_bytes)?; checked_value_2 },
        })
    }

    #[must_use]
    pub(super) fn schedule(&self) -> &FlowchartNodeRootSchedule {
        &self.schedule
    }

    #[must_use]
    pub(super) fn node(&self, id: &str) -> Option<&super::node_style::PreparedNodeTerminal> {
        self.terminals.get(id)
    }

    #[must_use]
    pub(super) fn cluster_ids(&self) -> impl Iterator<Item = &str> {
        self.cluster_ids.iter().map(String::as_str)
    }

    pub(super) fn cluster(&self, id: &str) -> crate::Result<&FlowchartPreparedCluster> {
        self.clusters
            .get(id)
            .ok_or_else(|| crate::Error::InvalidModel {
                message: format!("missing prepared Flowchart cluster `{id}`"),
            })
    }
}

fn prepared_cluster_ids(
    model: &crate::flowchart::FlowchartModel,
    layout: FlowchartNodeLayoutView<'_>,
    input: &FlowchartNodeInventoryInput<'_>,
    schedule: &FlowchartNodeRootSchedule,
) -> crate::Result<Vec<String>> {
    let mut ids = Vec::new();
    let scheduled_roots = schedule
        .nested
        .iter()
        .map(|(id, _)| id.as_str())
        .collect::<FixedSet<_>>();

    if input.uses_elk_adapter_dom {
        ids.extend(
            input
                .dom_node_order_by_root
                .get("")
                .into_iter()
                .flatten()
                .reject(|id| {
                    !input.subgraphs_by_id.contains_key(id.as_str())
                        || !input.layout_clusters_by_id.contains_key(id.as_str())
                })
                .cloned(),
        );

        if ids.is_empty() {
            let mut seen = FixedSet::default();
            ids.extend(
                model
                    .subgraphs
                    .iter()
                    .reject(|subgraph| {
                        !seen.insert(subgraph.id.as_str())
                            || !input
                                .layout_clusters_by_id
                                .contains_key(subgraph.id.as_str())
                    })
                    .map(|subgraph| subgraph.id.clone()),
            );
        }
    } else if let FlowchartNodeLayoutView::Swimlane(layout_2) = layout {
        ids.extend(layout_2.lanes.iter().map(|lane| lane.id.clone()));
    } else {
        for id in input.subgraphs_by_id.keys().copied() {
            if !input.subgraph_has_children(id) || !input.layout_clusters_by_id.contains_key(id) {
                continue;
            }

            let root = if input.recursive_clusters.contains(id) {
                Some(id)
            } else {
                schedule.effective_parents.parent(id)
            };

            if root.is_none_or(|root_2| scheduled_roots.contains(root_2)) {
                ids.push(id.to_owned());
            }
        }
    }

    let mut seen = FixedSet::default();

    for id in &ids {
        input.work_meter.charge(1)?;

        if !seen.insert(id.as_str()) {
            return Err(crate::Error::InvalidModel {
                message: format!("Flowchart hierarchy emits cluster `{id}` more than once"),
            });
        }
    }

    Ok(ids)
}

impl FlowchartNodeRootSchedule {
    pub(super) fn prepare(ctx: &FlowchartNodeInventoryInput<'_>) -> crate::Result<Self> {
        let effective_parents = FlowchartEffectiveParentIndex::prepare(
            &ctx.parent,
            |id| ctx.subgraphs_by_id.contains_key(id) && !ctx.recursive_clusters.contains(id),
            ctx.work_meter,
        )?;
        let (top, nested) = {
            let mut candidates = FlowchartDomCandidateBuckets::prepare(ctx, &effective_parents)?;

            if ctx.uses_elk_adapter_dom {
                let top = flowchart_elk_dom_order(ctx, candidates.take(None))?;
                (top.into_iter().map(str::to_owned).collect(), Vec::new())
            } else {
                ctx.work_meter
                    .checkpoint(merman_model::OperationPhase::Layout)?;
                ctx.work_meter.charge(1)?;
                let top = flowchart_dom_order_for_root(ctx, None, candidates.take(None))?;
                let mut pending = Vec::new();
                let push_roots = |order: &[&str], pending_2: &mut Vec<String>| {
                    pending_2.extend(
                        order
                            .iter()
                            .rev()
                            .reject(|id| {
                                !ctx.subgraphs_by_id.contains_key(**id)
                                    || !ctx.subgraph_has_children(id)
                                    || !ctx.recursive_clusters.contains(**id)
                            })
                            .map(|id| (*id).to_owned()),
                    );
                };
                push_roots(&top, &mut pending);
                let mut nested = Vec::new();
                let mut visited = FixedSet::default();

                while let Some(root) = pending.pop() {
                    ctx.work_meter
                        .checkpoint(merman_model::OperationPhase::Layout)?;
                    ctx.work_meter.charge(1)?;
                    let root_id = ctx
                        .recursive_clusters
                        .get(root.as_str())
                        .copied()
                        .ok_or_else(|| crate::Error::InvalidModel {
                            message: format!("missing prepared Flowchart recursive root `{root}`"),
                        })?;

                    if !visited.insert(root_id) {
                        return Err(crate::Error::InvalidModel {
                            message: format!(
                                "Flowchart hierarchy visits extracted root `{root}` more than once"
                            ),
                        });
                    }

                    let order = flowchart_dom_order_for_root(
                        ctx,
                        Some(root_id),
                        candidates.take(Some(root_id)),
                    )?;
                    push_roots(&order, &mut pending);
                    nested.push((root, order.into_iter().map(str::to_owned).collect()));
                }

                (top.into_iter().map(str::to_owned).collect(), nested)
            }
        };
        Ok(Self {
            top,
            nested,
            effective_parents,
        })
    }

    #[must_use]
    pub(super) fn top(&self) -> &[String] {
        &self.top
    }

    #[must_use]
    pub(super) fn nested(&self) -> &[(String, Vec<String>)] {
        &self.nested
    }

    #[must_use]
    pub(super) fn effective_parents(&self) -> &FlowchartEffectiveParentIndex {
        &self.effective_parents
    }
}

#[cfg(all(test, feature = "diagram-flowchart"))]
mod source_typography_tests {
    use super::*;

    #[test]
    fn cluster_terminal_uses_first_source_owner_and_releases_retained_paint() {
        use crate::resources::{OperationWorkMeter, RenderResourcePolicy};
        let parsed = merman_core::MermaidEngine::new()
            .parse_diagram_for_render_model_sync(
                "---\nconfig:\n  layout: dagre\n  htmlLabels: false\n---\nflowchart LR\nclassDef first fill:#112233,font-size:19px\nclassDef last fill:#aabbcc,font-size:27px\nsubgraph Shared[First]\nA\nend\nclass Shared first\nsubgraph Shared[Last]\nB\nend\n",
                merman_core::ParseOptions::default(),
            )
            .unwrap()
            .unwrap().into_presentation();
        let render_context = parsed
            .render_context()
            .flowchart_render_context()
            .unwrap()
            .clone();
        let (metadata, semantic, _) = parsed.into_parts();
        let merman_model::presentation::RenderSemanticModel::Flowchart(model) = semantic else {
            panic!("Flowchart model");
        };
        assert_eq!(model.subgraphs.len(), 1);
        assert_eq!(model.subgraphs[0].title, "First");
        assert_eq!(
            render_context
                .effective_subgraph_css(0, &model.subgraphs[0])
                .0,
            ["first"]
        );
        let work = std::sync::Arc::new(OperationWorkMeter::new(
            RenderResourcePolicy::unbounded_for_trusted_input(),
        ));
        let edge_style = crate::svg::FlowchartEdgeStylePlan::prepare_for_model(
            &model,
            &metadata.effective_config,
            false,
            &work,
        )
        .unwrap();
        let mut layout = crate::flowchart::layout_flowchart_typed_with_render_labels_and_svg_label_sidecar_and_work_meter(
            &model, &render_context, &metadata.effective_config,
            &crate::text::DeterministicTextMeasurer::default(), None, None, &edge_style, work.clone(),
        ).unwrap();
        let theme = crate::flowchart::FlowchartPreparedTheme::resolve(
            None,
            &metadata.effective_config,
            false,
            &work,
        )
        .unwrap();
        let sidecar = crate::flowchart::FlowchartSvgLabelSidecar::default();
        let render_config = super::render_config::prepare_flowchart_render_config(
            &model,
            &metadata.effective_config,
            &theme.compatibility,
            layout.uses_elk_adapter_dom,
            sidecar.base_typography(),
            sidecar.edge_label_padding(),
        );
        let before = work.prepared_text_retained_bytes();
        let prepared = FlowchartPreparedNodes::prepare(
            &model,
            &render_context,
            FlowchartNodeLayoutView::Flowchart(&layout),
            &sidecar,
            None,
            &metadata.effective_config,
            &theme,
            &render_config,
            &work,
        )
        .unwrap();
        assert_eq!(prepared.cluster_ids().collect::<Vec<_>>(), ["Shared"]);
        let terminal = prepared.cluster("Shared").unwrap();
        assert!(terminal.compiled.node_style.contains("#112233"));
        assert!(!terminal.compiled.node_style.contains("#aabbcc"));
        assert_eq!(terminal.title_text_style.font_size, 19.0);
        assert!(prepared._cluster_retained_reservation.retained_bytes() > 0);
        assert!(work.prepared_text_retained_bytes() > before);
        drop(prepared);
        assert_eq!(work.prepared_text_retained_bytes(), before);

        layout.uses_elk_adapter_dom = true;
        layout
            .dom_node_order_by_root
            .insert(String::new(), vec!["Shared".into(), "Shared".into()]);
        let helpers = std::collections::BTreeSet::new();
        let input = FlowchartNodeInventoryInput::prepare(
            &model,
            &render_context,
            FlowchartNodeLayoutView::Flowchart(&layout),
            &helpers,
            &work,
        );
        let schedule = FlowchartNodeRootSchedule::prepare(&input).unwrap();
        let error = prepared_cluster_ids(
            &model,
            FlowchartNodeLayoutView::Flowchart(&layout),
            &input,
            &schedule,
        )
        .unwrap_err();
        assert!(
            matches!(error, crate::Error::InvalidModel { message } if message.contains("cluster `Shared` more than once"))
        );
    }

    #[test]
    fn disabled_svg_label_preparation_still_enforces_retained_font_limit() {
        use crate::resources::{OperationWorkMeter, RenderResourcePolicy, ResourceLimitId};
        let parsed = merman_core::MermaidEngine::new()
            .parse_diagram_for_render_model_sync(
                "flowchart LR\nA[Label]\nstyle A font-family:CallerFont,font-size:23px",
                merman_core::ParseOptions::default(),
            )
            .unwrap()
            .unwrap()
            .into_presentation();
        let render_context = parsed
            .render_context()
            .flowchart_render_context()
            .unwrap()
            .clone();
        let (metadata, semantic, _) = parsed.into_parts();
        let merman_model::presentation::RenderSemanticModel::Flowchart(model) = semantic else {
            panic!("Flowchart model");
        };
        let measurer = crate::text::DeterministicTextMeasurer::default();
        let layout_work = std::sync::Arc::new(OperationWorkMeter::new(
            RenderResourcePolicy::unbounded_for_trusted_input(),
        ));
        let edge_style = crate::svg::FlowchartEdgeStylePlan::prepare_for_model(
            &model,
            &metadata.effective_config,
            false,
            &layout_work,
        )
        .unwrap();
        let layout = crate::flowchart::layout_flowchart_typed_with_render_labels_and_svg_label_sidecar_and_work_meter(
            &model,
            &render_context,
            &metadata.effective_config,
            &measurer,
            None,
            None,
            &edge_style,
            layout_work,
        )
        .unwrap();
        let work = std::sync::Arc::new(OperationWorkMeter::new(
            RenderResourcePolicy::unbounded_for_trusted_input()
                .with_limit(ResourceLimitId::MaxPreparedTextRetainedBytes, 1)
                .unwrap(),
        ));
        let theme = crate::flowchart::FlowchartPreparedTheme::resolve(
            None,
            &metadata.effective_config,
            false,
            &work,
        )
        .unwrap();
        let sidecar = crate::flowchart::FlowchartSvgLabelSidecar::default();
        let render_config = super::render_config::prepare_flowchart_render_config(
            &model,
            &metadata.effective_config,
            &theme.compatibility,
            layout.uses_elk_adapter_dom,
            sidecar.base_typography(),
            sidecar.edge_label_padding(),
        );
        let result = FlowchartPreparedNodes::prepare(
            &model,
            &render_context,
            FlowchartNodeLayoutView::Flowchart(&layout),
            &sidecar,
            None,
            &metadata.effective_config,
            &theme,
            &render_config,
            &work,
        );
        assert!(
            matches!(result, Err(crate::Error::ResourceLimitExceeded(ref error))
            if error.limit == "max_prepared_text_retained_bytes")
        );
        assert_eq!(work.prepared_text_retained_bytes(), 0);
    }
}
