//! Flowchart v2 hexagon shape.

use crate::svg::parity::flowchart::{OptionalStyleAttr, escape_attr};
use crate::svg::parity::fmt_display;

use super::super::geom::path_from_points;
use super::super::roughjs::roughjs_hachure_paths_for_svg_path;

const FLOWCHART_HEXAGON_HAND_DRAWN_ROUGHNESS: f32 = 0.7;
const FLOWCHART_HEXAGON_HAND_DRAWN_FILL_WEIGHT: f32 = 1.5;
const FLOWCHART_HEXAGON_HAND_DRAWN_HACHURE_GAP: f32 = 1.5;

pub(in crate::svg::parity::flowchart::render::node) fn render_hexagon(
    out: &mut impl crate::svg::parity::SvgOutput,
    common: &super::super::FlowchartNodeRenderCommon<'_>,
    details: &mut crate::svg::parity::flowchart::types::FlowchartRenderDetails,
) {
    let (geometry, w, h, path_data) = prepare_hexagon_geometry(common);
    let rough_paths = if common.look_is_hand_drawn() {
        super::super::helpers::timed_node_roughjs(common.timing, details, || {
            roughjs_hachure_paths_for_svg_path(
                &path_data,
                common.stroke_width,
                common.stroke_dasharray,
                FLOWCHART_HEXAGON_HAND_DRAWN_FILL_WEIGHT,
                FLOWCHART_HEXAGON_HAND_DRAWN_HACHURE_GAP,
                FLOWCHART_HEXAGON_HAND_DRAWN_ROUGHNESS,
                common.work_meter,
                common.hand_drawn_seed,
            )
        })
    } else {
        None
    };

    match rough_paths {
        Some((fill_d, stroke_d)) => {
            let _ = write!(
                out,
                r#"<g transform="translate({},{})" style="{}">"#,
                fmt_display(-w / 2.0),
                fmt_display(h / 2.0),
                escape_attr(common.rough_group_style)
            );
            let _ = write!(
                out,
                r#"<path d="{}" stroke="{}" stroke-width="{}" fill="none" stroke-dasharray="0 0"/>"#,
                escape_attr(&fill_d),
                escape_attr(common.fill_color),
                fmt_display(<f64 as ::core::convert::From<::core::primitive::f32>>::from(FLOWCHART_HEXAGON_HAND_DRAWN_FILL_WEIGHT)),
            );
            let _ = write!(
                out,
                r#"<path d="{}" stroke="{}" stroke-width="{}" fill="none" stroke-dasharray="{}" style="{}"/>"#,
                escape_attr(&stroke_d),
                escape_attr(common.stroke_color),
                fmt_display(<f64 as ::core::convert::From<::core::primitive::f32>>::from(common.stroke_width)),
                escape_attr(common.stroke_dasharray),
                escape_attr(common.style)
            );
            out.push_str("</g>");
        },
        ::core::option::Option::None => {
            let _ = write!(
                out,
                r#"<polygon points="{},{} {},{} {},{} {},{} {},{} {},{}" class="label-container" transform="translate({},{})"{} />"#,
                fmt_display((*match &geometry.points { [element, ..] => element }).0),
                fmt_display((*match &geometry.points { [element, ..] => element }).1),
                fmt_display((*match &geometry.points { [_, element, ..] => element }).0),
                fmt_display((*match &geometry.points { [_, element, ..] => element }).1),
                fmt_display((*match &geometry.points { [_, _, element, ..] => element }).0),
                fmt_display((*match &geometry.points { [_, _, element, ..] => element }).1),
                fmt_display((*match &geometry.points { [_, _, _, element, ..] => element }).0),
                fmt_display((*match &geometry.points { [_, _, _, element, ..] => element }).1),
                fmt_display((*match &geometry.points { [_, _, _, _, element, ..] => element }).0),
                fmt_display((*match &geometry.points { [_, _, _, _, element, ..] => element }).1),
                fmt_display((*match &geometry.points { [_, _, _, _, _, element, ..] => element }).0),
                fmt_display((*match &geometry.points { [_, _, _, _, _, element, ..] => element }).1),
                fmt_display(-w / 2.0),
                fmt_display(h / 2.0),
                OptionalStyleAttr(common.style)
            );
        },
    }
}

#[must_use]
fn prepare_hexagon_geometry(
    common: &super::super::FlowchartNodeGeometry<'_>,
) -> (crate::flowchart::HexagonGeometry, f64, f64, String) {
    let geometry = crate::flowchart::HexagonGeometry::from_bounds(
        common.layout_node.width,
        common.layout_node.height,
        common.look_is_neo(),
    );
    let w = geometry.width;
    let h = geometry.height;
    let path_data = path_from_points(&geometry.points);

    (geometry, w, h, path_data)
}

pub(super) fn advance_hexagon_rough_geometry(
    _ctx: &crate::svg::parity::flowchart::types::FlowchartRenderCtx<'_>,
    common: &super::super::FlowchartNodeGeometry<'_>,
    _label: &mut super::super::FlowchartNodeLabelState<'_>,
) {
    if !common.look_is_hand_drawn() {
        return;
    }

    let (_, _, _, path_data) = prepare_hexagon_geometry(common);
    let target = super::super::roughjs::RoughGeometryTarget::Query;
    let _ = super::super::roughjs::roughjs_prepare_hachure_paths_for_svg_path(
        target,
        &path_data,
        common.stroke_width,
        common.stroke_dasharray,
        FLOWCHART_HEXAGON_HAND_DRAWN_FILL_WEIGHT,
        FLOWCHART_HEXAGON_HAND_DRAWN_HACHURE_GAP,
        FLOWCHART_HEXAGON_HAND_DRAWN_ROUGHNESS,
        common.work_meter,
        common.hand_drawn_seed,
    );
}
