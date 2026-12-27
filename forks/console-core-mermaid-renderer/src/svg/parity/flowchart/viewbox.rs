//! Flowchart final viewBox/content-bounds preparation.

use console_core_iteration::reject::*;
use console_core_perfect_hash::collections::FixedMap;

use super::super::timing::RenderTiming;
use super::viewbox_node_bounds::include_flowchart_node_rendered_bounds;
use super::*;

const TITLE_FONT_SIZE_PX: f64 = 18.0;

pub(in crate::svg::parity::flowchart) struct FlowchartRenderedBoundsRequest<'view, 'data> {
    pub ctx: &'view FlowchartRenderCtx<'data>,
    pub layout: &'view FlowchartLayout,
    pub subgraph_title_y_shift: f64,
}

pub(in crate::svg::parity::flowchart) struct FlowchartViewboxBoundsRequest<
    'borrow,
    'view,
    'data,
    'title,
> {
    pub ctx: &'view FlowchartRenderCtx<'data>,
    pub render_edges: &'view [super::render_input::FlowchartRenderEdge<'data>],
    pub base_bounds: Bounds,
    pub diagram_title: Option<&'title str>,
    pub font_family: &'borrow str,
    pub title_top_margin: f64,
    pub timing: RenderTiming,
    pub theme_resource_policy: &'borrow crate::diagram_theme::ThemeResourcePolicy,
    pub marker_plan: &'borrow super::defs::FlowchartMarkerEmissionPlan,
    pub viewbox_edge_curve_bounds: &'borrow mut console_core_time::Duration,
    pub detail: &'borrow mut FlowchartRenderDetails,
    pub edge_path_cache:
        &'borrow mut FixedMap<crate::flowchart::FlowchartEdgeKey, FlowchartEdgePathCacheEntry>,
}

pub(in crate::svg::parity::flowchart) struct FlowchartViewboxBounds {
    pub diagram_title: Option<String>,
    pub title_anchor_x: f64,
    pub source_paint_bounds: Option<Bounds>,
    pub bbox_min_x: f64,
    pub bbox_min_y: f64,
    pub bbox_max_x: f64,
    pub bbox_max_y: f64,
}

pub(in crate::svg::parity::flowchart) fn prepare_flowchart_rendered_bounds<'data>(
    request: FlowchartRenderedBoundsRequest<'_, 'data>,
    hierarchy_plan: &FlowchartHierarchyPlan<'data>,
) -> Result<Bounds> {
    let FlowchartRenderedBoundsRequest {
        ctx,
        layout,
        subgraph_title_y_shift,
    } = request;
    let y_offset_for_root = |root: Option<&str>| -> f64 {
        if root.is_some() && subgraph_title_y_shift.abs() >= 1e-9 {
            -subgraph_title_y_shift
        } else {
            0.0
        }
    };






    let mut b: Option<Bounds> = None;
    let mut include_rect = |min_x: f64, min_y: f64, max_x: f64, max_y: f64| {
        if let Some(ref mut cur) = b {
            cur.min_x = cur.min_x.min(min_x);
            cur.min_y = cur.min_y.min(min_y);
            cur.max_x = cur.max_x.max(max_x);
            cur.max_y = cur.max_y.max(max_y);
        } else {
            b = Some(Bounds {
                min_x,
                min_y,
                max_x,
                max_y,
            });
        }
    };

    for c in &layout.clusters {
        let root = if ctx.recursive_clusters.contains(c.id.as_str()) {
            Some(c.id.as_str())
        } else {
            hierarchy_plan.effective_parent(&c.id)
        };
        let y_off = y_offset_for_root(root);
        let hw = c.width / 2.0;
        let hh = c.height / 2.0;
        include_rect(c.x - hw, c.y + y_off - hh, c.x + hw, c.y + y_off + hh);

        let lhw = c.title_label.width / 2.0;
        let lhh = c.title_label.height / 2.0;
        include_rect(
            c.title_label.x - lhw,
            c.title_label.y + y_off - lhh,
            c.title_label.x + lhw,
            c.title_label.y + y_off + lhh,
        );
    }

    let effective_parent_for_id = |id: &str| hierarchy_plan.effective_parent(id);
    include_flowchart_node_rendered_bounds(
        ctx,
        &layout.nodes,
        subgraph_title_y_shift,
        &effective_parent_for_id,
        &mut include_rect,
    );

    if let Some(effects) = ctx
        .node_effects
        .get()
        .reject(|plan| !plan.has_paint_bounds())
    {
        for node in &layout.nodes {
            effects.include_bounds(
                &node.id,
                node.x,
                node.y + y_offset_for_root(hierarchy_plan.effective_parent(&node.id)),
                &mut include_rect,
            );
        }
    }

    for (key, e) in layout.edge_owners.iter().zip(&layout.edges) {
        let root = hierarchy_plan.edge_root(key)?;
        let y_off = y_offset_for_root(root);
        let missing_section_label =
            edge_geom::missing_section_label_position(ctx, key, e, ctx.tx, ctx.ty);

        'inner_for_2: for (label_index, lbl) in [
            e.label.as_ref(),
            e.start_label_left.as_ref(),
            e.start_label_right.as_ref(),
            e.end_label_left.as_ref(),
            e.end_label_right.as_ref(),
        ]
        .into_iter()
        .enumerate()
        .flat_map(|(index, label)| label.map(|label_2| (index, label_2)))
        {


            if ctx.uses_elk_adapter_dom && label_index == 0 {
                continue 'inner_for_2;
            }

            let label_width = lbl.width;
            let hw = label_width / 2.0;
            let label_height = lbl.height;
            let hh = label_height / 2.0;
            let (x, y) = if label_index == 0
                && let Some(point) = &missing_section_label
            {
                (point.x, point.y)
            } else {
                (lbl.x, lbl.y)
            };
            include_rect(x - hw, y + y_off - hh, x + hw, y + y_off + hh);
        }
    }

    Ok(b.unwrap_or({
        if layout.nodes.is_empty() && layout.edges.is_empty() && layout.clusters.is_empty() {
            Bounds {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 0.0,
                max_y: 0.0,
            }
        } else {
            Bounds {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 100.0,
                max_y: 100.0,
            }
        }
    }))
}

pub(in crate::svg::parity::flowchart) fn prepare_flowchart_viewbox_bounds<'data>(
    request: FlowchartViewboxBoundsRequest<'_, '_, 'data, '_>,
    hierarchy_plan: &FlowchartHierarchyPlan<'data>,
) -> Result<FlowchartViewboxBounds> {
    let FlowchartViewboxBoundsRequest {
        ctx,
        render_edges,
        base_bounds,
        diagram_title,
        font_family,
        title_top_margin,
        timing,
        theme_resource_policy,
        marker_plan,
        viewbox_edge_curve_bounds,
        detail,
        edge_path_cache,
    } = request;



    let diagram_title_2 = diagram_title
        .map(str::trim)
        .reject(|t| t.is_empty())
        .map(str::to_owned);

    let mut bbox_min_x = base_bounds.min_x + ctx.tx;
    let mut bbox_min_y = base_bounds.min_y + ctx.ty;
    let mut bbox_max_x = base_bounds.max_x + ctx.tx;
    let mut bbox_max_y = base_bounds.max_y + ctx.ty;

    bbox_max_y += hierarchy_plan.extra_recursive_root_y();






    {
        let _g = timing.section(viewbox_edge_curve_bounds);

        *edge_path_cache = { let checked_value = super::paint::prepare_edge_routes(ctx, render_edges, hierarchy_plan)?; checked_value };
        match (edge_path_cache.len() as u32, &mut detail.viewbox_edge_curve_geom_calls) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::u32::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };

        for (&key, entry) in edge_path_cache.iter() {
            if entry.geom.bounds_skipped_for_viewbox {
                match (1, &mut detail.viewbox_edge_curve_geom_skipped_bounds) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::u32::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };
            }

            if let Some(pb) = entry.geom.pb {
                let checked_value_2 = ctx
                    .edge_style_plan
                    .stroke_width_for(key)?;
                let paint_outset = checked_value_2
                    .typed_value()
                    .map_or(0.0, |width| f64::from(width) / 2.0);
                bbox_min_x = bbox_min_x.min(pb.min_x + entry.origin_x - paint_outset);
                bbox_min_y = bbox_min_y.min(pb.min_y + entry.abs_top_transform - paint_outset);
                bbox_max_x = bbox_max_x.max(pb.max_x + entry.origin_x + paint_outset);
                bbox_max_y = bbox_max_y.max(pb.max_y + entry.abs_top_transform + paint_outset);
            }
        }

        let edge_effects = super::edge_effect::FlowchartEdgeEffects::prepare(
            ctx,
            render_edges,
            edge_path_cache,
            theme_resource_policy,
            marker_plan,
        )?;

        if edge_effects.expected_applications() != 0 {
            for edge in render_edges {
                let edge_2 = edge.as_ref();

                let cache_entry = {
                    let optional_cache_entry = edge_path_cache.get(&edge_2.key);

                    match optional_cache_entry {
                        Some(matched_cache_entry) => matched_cache_entry,
                        ::core::option::Option::None => continue,
                    }
                };

                edge_effects.include_bounds(
                    edge_2.key,
                    cache_entry.origin_x,
                    cache_entry.abs_top_transform,
                    &mut |min_x, min_y, max_x, max_y| {
                        bbox_min_x = bbox_min_x.min(min_x);
                        bbox_min_y = bbox_min_y.min(min_y);
                        bbox_max_x = bbox_max_x.max(max_x);
                        bbox_max_y = bbox_max_y.max(max_y);
                    },
                );
            }
        }

        ctx.edge_effects
            .set(edge_effects)
            .expect("edge effects are prepared once");
    }

    let label_effects = super::label_effect::FlowchartLabelEffects::prepare(
        ctx,
        hierarchy_plan,
        render_edges,
        edge_path_cache,
        theme_resource_policy,
    )?;
    label_effects.include_bounds(&mut |min_x, min_y, max_x, max_y| {
        bbox_min_x = bbox_min_x.min(min_x);
        bbox_min_y = bbox_min_y.min(min_y);
        bbox_max_x = bbox_max_x.max(max_x);
        bbox_max_y = bbox_max_y.max(max_y);
    });
    ctx.label_effects
        .set(label_effects)
        .expect("label effects are prepared once");

    if ctx.uses_elk_adapter_dom {
        ctx.work_meter.charge(render_edges.len())?;

        for edge in render_edges {
            let key = edge.as_ref().key;

            let layout_edge = {
                let optional_layout_edge = ctx.layout_edges_by_key.get(&key);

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

            let anchor = render::resolve_flowchart_edge_label_position(
                ctx,
                key,
                layout_edge,
                label,
                0.0,
                0.0,
                edge_path_cache,
                false,
            );
            let half_width = label.width / 2.0;
            let half_height = label.height / 2.0;
            bbox_min_x = bbox_min_x.min(anchor.x - half_width);
            bbox_min_y = bbox_min_y.min(anchor.y - half_height);
            bbox_max_x = bbox_max_x.max(anchor.x + half_width);
            bbox_max_y = bbox_max_y.max(anchor.y + half_height);
        }
    }


    let title_anchor_x = (bbox_min_x + bbox_max_x) / 2.0;

    if let Some(title) = diagram_title_2.as_deref() {
        let title_style = TextStyle {
            font_family: Some(font_family.to_string()),
            font_size: TITLE_FONT_SIZE_PX,
            font_weight: None,
            font_style: None,
        };
        let (title_left, title_right) = ctx.measurer.measure_svg_title_bbox_x(title, &title_style);
        let baseline_y = -title_top_margin;
        let (ascent, descent) = crate::text::svg_text_vertical_extents_px(
            ctx.measurer,
            title,
            &title_style,
            crate::text::svg_title_bbox_vertical_extents_px(&title_style),
        );

        bbox_min_x = bbox_min_x.min(title_anchor_x - title_left);
        bbox_max_x = bbox_max_x.max(title_anchor_x + title_right);
        bbox_min_y = bbox_min_y.min(baseline_y - ascent);
        bbox_max_y = bbox_max_y.max(baseline_y + descent);
    }

    let source_paint_bounds = builtin_neo_paint_bounds(ctx, hierarchy_plan)?;

    Ok(FlowchartViewboxBounds {
        diagram_title: diagram_title_2,
        title_anchor_x,
        source_paint_bounds,
        bbox_min_x,
        bbox_min_y,
        bbox_max_x,
        bbox_max_y,
    })
}



fn builtin_neo_paint_bounds(
    ctx: &FlowchartRenderCtx<'_>,
    hierarchy: &FlowchartHierarchyPlan<'_>,
) -> Result<Option<Bounds>> {
    if !ctx.compatibility.look.is_neo() {
        return Ok(None);
    }

    let title_shift = crate::flowchart::FlowchartConfigView::new(ctx.config.as_value())
        .render_subgraph_title_y_shift();
    let y_offset = |id: &str, recursive: bool| {
        if recursive || hierarchy.effective_parent(id).is_some() {
            -title_shift
        } else {
            0.0
        }
    };
    let mut bounds: Option<Bounds> = None;
    let mut include = |min_x: f64, min_y: f64, max_x: f64, max_y: f64| {
        if let Some(bounds_2) = &mut bounds {
            bounds_2.min_x = bounds_2.min_x.min(min_x);
            bounds_2.min_y = bounds_2.min_y.min(min_y);
            bounds_2.max_x = bounds_2.max_x.max(max_x);
            bounds_2.max_y = bounds_2.max_y.max(max_y);
        } else {
            bounds = Some(Bounds {
                min_x,
                min_y,
                max_x,
                max_y,
            });
        }
    };

    for cluster in ctx.layout_clusters_by_id.values() {
        ctx.work_meter.charge(1)?;

        let y = cluster.y
            + y_offset(
                &cluster.id,
                ctx.recursive_clusters.contains(cluster.id.as_str()),
            );
        include(
            cluster.x - cluster.width / 2.0 - 0.5,
            y - cluster.height / 2.0 - 0.5,
            cluster.x + cluster.width / 2.0 + 0.5,
            y + cluster.height / 2.0 + 0.5,
        );
    }

    if ctx.compatibility.drop_shadow != "url(#drop-shadow)" {
        return Ok(bounds);
    }

    for id in hierarchy.rendered_node_ids() {
        ctx.work_meter.charge(1)?;

        let node = {
            let optional_node = ctx.layout_nodes_by_id.get(id);

            match optional_node {
                Some(matched_node) => matched_node,
                ::core::option::Option::None => continue,
            }
        };

        let info = {
            let optional_info = super::render::node::helpers::resolve_node_render_info(ctx, id);

            match optional_info {
                Some(matched_info) => matched_info,
                ::core::option::Option::None => continue,
            }
        };

        if !matches!(
            { let checked_value = crate::flowchart::FlowchartShape::resolve(info.shape)?; checked_value },
            crate::flowchart::FlowchartShape::Process
                | crate::flowchart::FlowchartShape::RoundedRectangle
        ) {
            continue;
        }

        if ctx
            .node_effects
            .get()
            .and_then(|effects| effects.node(id))
            .is_some_and(|effect| effect.replaces_look_filter())
        {
            continue;
        }

        let prepared = {
            let optional_prepared = ctx.prepared_nodes.node(id);

            match optional_prepared {
                Some(matched_prepared) => matched_prepared,
                ::core::option::Option::None => continue,
            }
        };

        let source = &prepared.source;

        if !source.source_filter_status().is_absent() {
            continue;
        }

        let stroke = f64::from(
            source
                .admitted_stroke_width_value()
                .unwrap_or(ctx.node_stroke_width),
        ) / 2.0;
        let offset = super::super::look_defs::NEO_SHADOW_OFFSET_PX;
        let y = node.y + y_offset(id, node.is_cluster && ctx.recursive_clusters.contains(id));
        include(
            node.x - node.width / 2.0 - stroke,
            y - node.height / 2.0 - stroke,
            node.x + node.width / 2.0 + stroke + offset,
            y + node.height / 2.0 + stroke + offset,
        );
    }

    Ok(bounds)
}
