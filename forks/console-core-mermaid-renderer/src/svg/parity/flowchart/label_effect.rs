//! Text-only filter plans share measured paint bounds with the viewport and label writers.

use console_core_iteration::reject::*;
use console_core_perfect_hash::collections::{FixedMap, FixedSet};

use super::*;
use crate::diagram_theme::{
    EffectOutsets, MaterializedShadowEffect, SvgShadowEffect, ThemeResourcePolicy, ThemeTarget,
};
use crate::flowchart::{FlowchartShape, FlowchartSvgLabelOwner};

#[derive(Debug)]
pub(super) struct PreparedLabelEffect {
    effect: SvgShadowEffect,
    shadow: MaterializedShadowEffect,

    translation: (f64, f64),
    absolute_translation: (f64, f64),
}

impl PreparedLabelEffect {
    pub(super) fn open(
        &self,
        out: &mut impl crate::svg::parity::SvgOutput,
        id: &str,
        translation: (f64, f64),
    ) -> bool {
        if !self.matches_translation(translation) {
            return false;
        }

        let reference = crate::svg::parity::shadow::write_theme_shadow_application(
            out,
            id,
            &self.effect,
            self.shadow.region(),
        );
        let _ = write!(out, r#"<g filter="{}">"#, escape_attr(&reference));
        true
    }

    #[must_use]
    pub(super) fn matches_translation(&self, translation: (f64, f64)) -> bool {
        self.translation == translation
    }

    pub(super) fn html_reference(
        &self,
        out: &mut impl crate::svg::parity::SvgOutput,
        id: &str,
    ) -> String {
        crate::svg::parity::shadow::write_theme_shadow_application(
            out,
            id,
            &self.effect,
            self.shadow.region(),
        )
    }

    pub(super) fn record(&self, ctx: &FlowchartRenderCtx<'_>, id: &str) {
        ctx.effect_evidence
            .record_application(&self.effect, id, self.shadow.region());
    }

    pub(super) fn close(
        &self,
        out: &mut impl crate::svg::parity::SvgOutput,
        ctx: &FlowchartRenderCtx<'_>,
        id: &str,
    ) {
        out.push_str("</g>");
        self.record(ctx, id);
    }
}

#[derive(Debug, Default)]
pub(super) struct FlowchartLabelEffects {
    nodes: FixedMap<String, PreparedLabelEffect>,

    cleared_html_nodes: FixedSet<String>,
    cleared_html_edges: FixedSet<crate::flowchart::FlowchartEdgeKey>,
    edges: FixedMap<crate::flowchart::FlowchartEdgeKey, PreparedLabelEffect>,
}

impl FlowchartLabelEffects {
    pub(super) fn prepare(
        ctx: &FlowchartRenderCtx<'_>,
        hierarchy: &FlowchartHierarchyPlan<'_>,
        render_edges: &[super::render_input::FlowchartRenderEdge<'_>],
        edge_cache: &FixedMap<crate::flowchart::FlowchartEdgeKey, FlowchartEdgePathCacheEntry>,
        resources: &ThemeResourcePolicy,
    ) -> crate::Result<Self> {
        let mut plan = Self::default();

        let sidecar = match ctx.svg_label_sidecar {
            Some(matched_sidecar) => matched_sidecar,
            ::core::option::Option::None => return Ok(plan),
        };



        let look = ctx.compatibility.look;

        if ctx.swimlane_direction.is_some()
            || (look.as_str() != "classic" && !super::supports_neo_effects(ctx))
        {
            return Ok(plan);
        }

        if !ctx.effect_eligibility.label {
            return Ok(plan);
        }

        let weights = sidecar.label_typography();

        if super::style::label_shadow_structural_styles_are_bounded(
            ctx.class_defs,
            &[
                "root",
                "nodes",
                "node",
                "label",
                "nodeLabel",
                "text-outer-tspan",
                "row",
            ],
        ) {
            for id in hierarchy.rendered_node_ids() {
                let info = {
                    let optional_info = super::render::node::helpers::resolve_node_render_info(ctx, id);

                    match optional_info {
                        Some(matched_info) => matched_info,
                        ::core::option::Option::None => continue,
                    }
                };



                if info.label_type == "markdown"
                    || !matches!(
                        { let checked_value = FlowchartShape::resolve(info.shape)?; checked_value },
                        FlowchartShape::Process
                            | FlowchartShape::RoundedRectangle
                            | FlowchartShape::Diamond
                            | FlowchartShape::Circle
                            | FlowchartShape::DoubleCircle
                    )
                {
                    continue;
                }

                let node = {
                    let optional_node = ctx.layout_nodes_by_id.get(id);

                    match optional_node {
                        Some(matched_node) => matched_node,
                        ::core::option::Option::None => continue,
                    }
                };

                let height = match node.label_height {
                    Some(matched_height) => matched_height,
                    ::core::option::Option::None => continue,
                };

                let prepared = {
                    let optional_prepared = ctx.prepared_nodes.node(id);

                    match optional_prepared {
                        Some(matched_prepared) => matched_prepared,
                        ::core::option::Option::None => continue,
                    }
                };

                let style = &prepared.style;
                let effect = style.label_effect();
                let cleared = ctx.node_html_labels && style.label_effect_is_cleared();

                if effect.is_none() && !cleared {
                    continue;
                }

                let source = &prepared.source;

                if !source.label_shadow_source_is_bounded() {
                    continue;
                }

                let text_style = weights.apply_cow(
                    ThemeTarget::NodeLabel,
                    super::render::node::helpers::node_source_text_style(
                        ctx,
                        Some(id),
                        info.node_classes,
                        info.node_styles,
                    ),
                );
                let raw = if info.label_text_is_node_id {
                    id
                } else {
                    info.label_text
                };
                let (bounds, translation) = if ctx.node_html_labels {
                    let checked_value_2 = plain_html_node_classes_are_bounded(ctx, info.node_classes)?;

                    if !checked_value_2 {
                        continue;
                    }

                    let width = match node.label_width {
                        Some(matched_width) => matched_width,
                        ::core::option::Option::None => continue,
                    };

                    let Some(bounds) = plain_html_shadow_bounds(
                        ctx,
                        raw,
                        self::PlainHtmlShadowBoundsArguments { width,
                        height },
                        text_style.as_ref(),
                        false,
                        sidecar
                            .node_owner(id, false)
                            .map_or(Default::default(), |owner| {
                                sidecar.prepared_label_for_terminal(owner, raw)
                            }),
                    )?
                    else {
                        continue;
                    };

                    (bounds, (-width / 2.0, -height / 2.0))
                } else {
                    let owner = {
                        let optional_owner = sidecar.node_owner(id, false);

                        match optional_owner {
                            Some(matched_owner) => matched_owner,
                            ::core::option::Option::None => continue,
                        }
                    };

                    ctx.work_meter.charge(raw.len())?;

                    let Some(bounds) = sidecar
                        .centered_shadow_bounds(owner, raw, text_style.as_ref())
                        .or_else(|| {
                            node.label_width.and_then(|width| {
                                plain_svg_allocation_bounds(raw, self::PlainSvgAllocationBoundsArguments { width, height }, text_style.as_ref())
                            })
                        })
                    else {
                        continue;
                    };

                    (bounds, (0.0, -height / 2.0))
                };

                if cleared {
                    ctx.work_meter.charge(1)?;
                    plan.cleared_html_nodes.insert(id.to_owned());
                    continue;
                }

                let effect_2 = effect.expect("selected label effect");
                let root_offset = hierarchy
                    .effective_parent(id)
                    .and_then(|root| hierarchy.root_offsets(root));
                let y_shift =
                    root_offset.map_or(0.0, |offset| offset.abs_top_transform - offset.origin_y);

                if let Some(prepared_2) = { let checked_value_3 = prepare_effect(
                    effect_2,
                    resources,
                    bounds,
                    translation,
                    (
                        node.x + ctx.tx + translation.0,
                        node.y + ctx.ty + y_shift + translation.1,
                    ),
                )?; checked_value_3 } {
                    ctx.work_meter.charge(1)?;
                    plan.nodes.insert(id.to_owned(), prepared_2);
                }
            }
        }

        let edge_effect = ctx.edge_theme.label_effect();
        let edge_cleared = ctx.edge_html_labels && ctx.edge_theme.label_effect_is_cleared();

        if (edge_effect.is_some() || edge_cleared)
            && super::style::label_shadow_structural_styles_are_bounded(
                ctx.class_defs,
                &[
                    "root",
                    "edgeLabels",
                    "edgeLabel",
                    "label",
                    "text-outer-tspan",
                    "row",
                ],
            )
        {
            for render_edge in render_edges {
                let edge = render_edge.as_ref();

                if edge.edge.label_type.as_deref() == Some("markdown") {
                    continue;
                }

                let layout_edge = {
                    let optional_layout_edge = ctx.layout_edges_by_key.get(&edge.key);

                    match optional_layout_edge {
                        Some(matched_layout_edge) => matched_layout_edge,
                        ::core::option::Option::None => continue,
                    }
                };

                let label = {
                    let optional_label = layout_edge.label.as_ref();

                    match optional_label {
                        Some(matched_label) => matched_label,
                        ::core::option::Option::None => continue,
                    }
                };

                let source = ctx.edge_style_plan.edge_for(edge.key)?;

                if !source.label_shadow_source_is_bounded()
                    || (ctx.edge_html_labels && !plain_html_edge_styles_are_bounded(ctx, source)?)
                {
                    continue;
                }

                let raw = match ctx
                    .model
                    .edge_label_for_occurrence(edge.key, edge.edge) {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => "",
                };

                if crate::flowchart::flowchart_label_is_empty_for_render(raw) {
                    continue;
                }

                let text_style = weights.apply(
                    ThemeTarget::EdgeLabel,
                    { let checked_value_4 = ctx.edge_style_plan.terminal_label_text_style(edge.key)?; checked_value_4 },
                );
                let (bounds, translation) = if ctx.edge_html_labels {
                    let content = ctx
                        .edge_label_padding
                        .content_box(label.width, label.height);

                    let Some(bounds) = plain_html_shadow_bounds(
                        ctx,
                        raw,
                        self::PlainHtmlShadowBoundsArguments { width: content.width,
                        height: content.height },
                        text_style.as_ref(),
                        true,
                        sidecar.prepared_label_for_terminal(
                            FlowchartSvgLabelOwner::Edge(edge.key.semantic_index()),
                            raw,
                        ),
                    )?
                    else {
                        continue;
                    };

                    (bounds, (content.x, content.y))
                } else {
                    ctx.work_meter.charge(raw.len())?;

                    let Some(bounds) = sidecar
                        .centered_shadow_bounds(
                            FlowchartSvgLabelOwner::Edge(edge.key.semantic_index()),
                            raw,
                            text_style.as_ref(),
                        )
                        .or_else(|| {
                            let content = ctx
                                .edge_label_padding
                                .content_box(label.width, label.height);
                            plain_svg_allocation_bounds(
                                raw,
                                self::PlainSvgAllocationBoundsArguments { width: content.width,
                                height: content.height },
                                text_style.as_ref(),
                            )
                        })
                    else {
                        continue;
                    };

                    let plain = flowchart_label_plain_text(raw, "text", false);
                    let label_box = super::render::edge_label::flowchart_svg_edge_label_box(
                        label.width,
                        label.height,
                        ctx.measurer
                            .measure_svg_create_text_bbox_y_offset_px(&plain, text_style.as_ref()),
                        ctx.edge_label_padding,
                    );
                    (bounds, (label_box.translate_x, label_box.translate_y))
                };

                if edge_cleared {
                    ctx.work_meter.charge(1)?;
                    plan.cleared_html_edges.insert(edge.key);
                    continue;
                }

                let edge_root = hierarchy.edge_root(edge.key)?;
                let root = edge_root.unwrap_or("");
                let offsets = match (hierarchy
                    .root_offsets(root), FlowchartRootOffsets {
                        origin_x: 0.0,
                        origin_y: 0.0,
                        abs_top_transform: 0.0,
                    }) {
                    (::core::option::Option::Some(present), _) => present,
                    (::core::option::Option::None, alternate) => alternate,
                };
                let position = super::render::edge_label::resolve_flowchart_edge_label_position(
                    ctx,
                    edge.key,
                    layout_edge,
                    label,
                    offsets.origin_x,
                    offsets.origin_y,
                    edge_cache,
                    false,
                );

                if let Some(prepared) = prepare_effect(
                    edge_effect.expect("selected edge label effect"),
                    resources,
                    bounds,
                    translation,
                    (
                        position.x + offsets.origin_x + translation.0,
                        position.y + offsets.abs_top_transform + translation.1,
                    ),
                )? {
                    ctx.work_meter.charge(1)?;
                    plan.edges.insert(edge.key, prepared);
                }
            }
        }

        Ok(plan)
    }

    #[must_use]
    pub(super) fn node(&self, id: &str) -> Option<&PreparedLabelEffect> {
        self.nodes.get(id)
    }

    #[must_use]
    pub(super) fn html_node_is_cleared(&self, id: &str) -> bool {
        self.cleared_html_nodes.contains(id)
    }

    #[must_use]
    pub(super) fn edge(
        &self,
        key: crate::flowchart::FlowchartEdgeKey,
    ) -> Option<&PreparedLabelEffect> {
        self.edges.get(&key)
    }

    #[must_use]
    pub(super) fn html_edge_is_cleared(&self, key: crate::flowchart::FlowchartEdgeKey) -> bool {
        self.cleared_html_edges.contains(&key)
    }

    #[must_use]
    pub(super) fn expected_applications(&self) -> usize {
        self.nodes.len().wrapping_add(self.edges.len())
    }

    pub(super) fn include_bounds(&self, include: &mut impl FnMut(f64, f64, f64, f64)) {
        for prepared in self.nodes.values().chain(self.edges.values()) {
            let [x, y, width, height] = prepared.shadow.region().as_array().map(f64::from);
            let (tx, ty) = prepared.absolute_translation;
            include(x + tx, y + ty, x + width + tx, y + height + ty);
        }
    }
}



fn plain_html_node_classes_are_bounded(
    ctx: &FlowchartRenderCtx<'_>,
    classes: &[String],
) -> crate::Result<bool> {


    for class in crate::flowchart::flowchart_effective_node_class_names(ctx.class_defs, classes) {
        ctx.work_meter.charge(1)?;

        if matches!(class, "edgeLabel" | "icon-shape" | "image-shape") {
            return Ok(false);
        }

        if let Some(groups) = ctx.class_defs.get(class) {
            for group in groups {
                ctx.work_meter.charge(group.len())?;

                if !crate::flowchart::flowchart_split_mermaid_style_decls(group).all(|raw| {
                    crate::diagram_theme::PreparedSourceStyleDeclaration::parse(raw).is_some_and(
                        |decl| {
                            matches!(
                                decl.property(),
                                "fill"
                                    | "color"
                                    | "opacity"
                                    | "fill-opacity"
                                    | "stroke"
                                    | "stroke-width"
                                    | "stroke-opacity"
                                    | "stroke-dasharray"
                                    | "rx"
                                    | "ry"
                                    | "font-family"
                                    | "font-size"
                                    | "font-weight"
                                    | "font-style"
                            )
                        },
                    )
                }) {
                    return Ok(false);
                }
            }
        }
    }

    Ok(true)
}



fn plain_html_edge_styles_are_bounded(
    ctx: &FlowchartRenderCtx<'_>,
    source: &FlowchartCompiledStyles,
) -> crate::Result<bool> {
    if source.label_div_decls.iter().any(|(property, _)| {
        !matches!(
            property.as_str(),
            "color" | "fill" | "font-family" | "font-size" | "font-weight" | "font-style"
        )
    }) {
        return Ok(false);
    }

    for class in ["root", "edgeLabels", "edgeLabel", "label", "labelBkg"] {
        ctx.work_meter.charge(1)?;

        if let Some(groups) = ctx.class_defs.get(class) {
            for group in groups {
                ctx.work_meter.charge(group.len())?;

                if !crate::flowchart::flowchart_split_mermaid_style_decls(group).all(|raw| {
                    crate::diagram_theme::PreparedSourceStyleDeclaration::parse(raw)
                        .is_some_and(|declaration| declaration.property() == "color")
                }) {
                    return Ok(false);
                }
            }
        }
    }

    Ok(true)
}



#[must_use]
fn plain_svg_allocation_bounds(
    raw: &str,
    PlainSvgAllocationBoundsArguments { width, height }: PlainSvgAllocationBoundsArguments,
    style: &crate::text::TextStyle,
) -> Option<[f64; 4]> {
    let em = style.font_size;

    if raw.trim().is_empty()
        || raw.contains(['<', '>', '\n', '\r'])
        || raw.contains("$$")
        || ![width, height, em]
            .iter()
            .all(|value| value.is_finite() && *value > 0.0)
    {
        return None;
    }




    let horizontal_reserve = width.max(em);
    Some([
        -width / 2.0 - horizontal_reserve,
        -em,
        width / 2.0 + horizontal_reserve,
        height.max(em) + em,
    ])
}

struct PlainSvgAllocationBoundsArguments {
    width: f64,
    height: f64,
}



fn plain_html_shadow_bounds(
    ctx: &FlowchartRenderCtx<'_>,
    raw: &str,
    PlainHtmlShadowBoundsArguments { width, height }: PlainHtmlShadowBoundsArguments,
    style: &crate::text::TextStyle,
    single_paragraph: bool,
    prepared: crate::flowchart::FlowchartPreparedLabelResolution<'_>,
) -> crate::Result<Option<[f64; 4]>> {
    let em = style.font_size;

    if ![width, height, em]
        .iter()
        .all(|value| value.is_finite() && *value > 0.0)
        || raw.contains("$$")
    {
        return Ok(None);
    }

    ctx.work_meter.charge(raw.len())?;
    let html = flowchart_label_html_with_prepared_label(raw, "text", ctx.config, None, prepared);
    ctx.work_meter.charge(html.len())?;
    let wrapped = format!("<span>{html}</span>");

    let Ok(document) = crate::xml_dom::Document::parse(&wrapped) else {
        return Ok(None);
    };

    if document
        .descendants()
        .reject(|node| !node.is_element())
        .any(|node| {
            !matches!(node.tag_name().name(), "span" | "p" | "br")
                || node.attributes().len() != 0
                || node.tag_name().namespace().is_some()
        })
        || !document
            .descendants()
            .any(|node| node.is_text() && node.text().is_some_and(|text| !text.trim().is_empty()))
    {
        return Ok(None);
    }

    if single_paragraph {
        let mut children = document
            .root_element()
            .children()
            .reject(|node| !node.is_element());

        if !children.next().is_some_and(|node| node.has_tag_name("p"))
            || children.next().is_some()
            || document
                .descendants()
                .reject(|node| !node.has_tag_name("p"))
                .count()
                != 1
            || document.root_element().children().any(|node| {
                node.is_text() && node.text().is_some_and(|text| !text.trim().is_empty())
            })
        {
            return Ok(None);
        }
    }



    Ok(Some([-em, -em, width + em, height + em]))
}

struct PlainHtmlShadowBoundsArguments {
    width: f64,
    height: f64,
}

fn prepare_effect(
    effect: &SvgShadowEffect,
    resources: &ThemeResourcePolicy,
    bounds: [f64; 4],
    translation: (f64, f64),
    absolute_translation: (f64, f64),
) -> crate::Result<Option<PreparedLabelEffect>> {
    let [min_x, min_y, max_x, max_y] = bounds;
    let checked_value = effect
        .materialize_user_space(
            resources,
            min_x,
            min_y,
            max_x,
            max_y,
            EffectOutsets::default(),
        )?;
    Ok(checked_value
        .map(|shadow| PreparedLabelEffect {
            effect: effect.clone(),
            shadow,
            translation,
            absolute_translation,
        }))
}
