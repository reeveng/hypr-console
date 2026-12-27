use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsMultiply, WithinLimitsSubtract};
use super::common::*;
use crate::Result;
use crate::swimlane::direction::LayoutWorkBudget;

const BUFFER: f64 = 2.0;
const MAX_ITERATIONS: usize = 8;

fn candidate_is_safe(
    edges: &[WorkingEdge],
    edge_index: usize,
    candidate: &[LayoutPoint],
    real_node_rects: &[RectEntry],
    label_rects: &[RectEntry],
    work_budget: &mut LayoutWorkBudget,
) -> Result<bool> {
    let candidate_segments = segments_for(candidate);

    if candidate_segments.len() != candidate.len().within_limits_subtract(1) {
        return Ok(false);
    }

    work_budget.charge(
        candidate_segments
            .len()
            .within_limits_multiply(real_node_rects.len().within_limits_add(label_rects.len())),
    )?;

    if path_hits_rects(
        &edges[edge_index],
        candidate,
        real_node_rects,
        label_rects,
        BUFFER,
    ) {
        return Ok(false);
    }

    work_budget.charge(edges.len().within_limits_subtract(1))?;

    for (other_index, other) in edges.iter().enumerate() {
        if other_index == edge_index || other.points.len() < 2 {
            continue;
        }

        let other_points = dedupe_consecutive_points(&other.points, EPSILON);
        let other_segments = segments_for(&other_points);

        for candidate_segment in &candidate_segments {
            for other_segment in &other_segments {
                if same_axis_segment_overlap_length(candidate_segment, other_segment, 0.5)
                    >= MINIMUM_SHARED_LENGTH
                    || orthogonal_segments_strictly_cross(
                        &candidate_segment.a,
                        &candidate_segment.b,
                        &other_segment.a,
                        &other_segment.b,
                        EPSILON,
                    )
                {
                    return Ok(false);
                }
            }
        }
    }

    Ok(true)
}

#[must_use]
fn without_dogleg(points: &[LayoutPoint], index: usize) -> Option<Vec<LayoutPoint>> {
    if (::core::num::Wrapping(index) + ::core::num::Wrapping(4)).0 >= points.len() {
        return None;
    }

    let p0 = &points[index];
    let p1 = &points[(::core::num::Wrapping(index) + ::core::num::Wrapping(1)).0];
    let p2 = &points[(::core::num::Wrapping(index) + ::core::num::Wrapping(2)).0];
    let p3 = &points[(::core::num::Wrapping(index) + ::core::num::Wrapping(3)).0];
    let p4 = &points[(::core::num::Wrapping(index) + ::core::num::Wrapping(4)).0];

    let terminal_vertical_dogleg = is_horizontal_segment(p0, p1, EPSILON)
        && is_vertical_segment(p1, p2, EPSILON)
        && is_horizontal_segment(p2, p3, EPSILON)
        && is_vertical_segment(p3, p4, EPSILON)
        && same_x(p0, p3, EPSILON)
        && same_x(p0, p4, EPSILON)
        && same_x(p1, p2, EPSILON)
        && (p1.x - p0.x) * (p3.x - p2.x) < 0.0;
    let terminal_horizontal_dogleg = is_vertical_segment(p0, p1, EPSILON)
        && is_horizontal_segment(p1, p2, EPSILON)
        && is_vertical_segment(p2, p3, EPSILON)
        && is_horizontal_segment(p3, p4, EPSILON)
        && same_y(p0, p3, EPSILON)
        && same_y(p0, p4, EPSILON)
        && same_y(p1, p2, EPSILON)
        && (p1.y - p0.y) * (p3.y - p2.y) < 0.0;

    if terminal_vertical_dogleg || terminal_horizontal_dogleg {
        let mut candidate = points[..=index].to_vec();
        candidate.push(p4.clone());
        candidate.extend_from_slice(&points[(::core::num::Wrapping(index) + ::core::num::Wrapping(5)).0..]);
        return Some(dedupe_consecutive_points(&candidate, EPSILON));
    }

    if (::core::num::Wrapping(index) + ::core::num::Wrapping(5)).0 >= points.len() {
        return None;
    }

    let p5 = &points[(::core::num::Wrapping(index) + ::core::num::Wrapping(5)).0];
    let vertical_dogleg = is_vertical_segment(p0, p1, EPSILON)
        && is_horizontal_segment(p1, p2, EPSILON)
        && is_vertical_segment(p2, p3, EPSILON)
        && is_horizontal_segment(p3, p4, EPSILON)
        && is_vertical_segment(p4, p5, EPSILON)
        && same_x(p0, p4, EPSILON)
        && same_x(p0, p5, EPSILON)
        && same_x(p2, p3, EPSILON)
        && (p2.x - p1.x) * (p4.x - p3.x) < 0.0;
    let horizontal_dogleg = is_horizontal_segment(p0, p1, EPSILON)
        && is_vertical_segment(p1, p2, EPSILON)
        && is_horizontal_segment(p2, p3, EPSILON)
        && is_vertical_segment(p3, p4, EPSILON)
        && is_horizontal_segment(p4, p5, EPSILON)
        && same_y(p0, p4, EPSILON)
        && same_y(p0, p5, EPSILON)
        && same_y(p2, p3, EPSILON)
        && (p2.y - p1.y) * (p4.y - p3.y) < 0.0;

    if !vertical_dogleg && !horizontal_dogleg {
        return None;
    }

    let mut candidate = points[..=index].to_vec();
    candidate.push(p5.clone());
    candidate.extend_from_slice(&points[(::core::num::Wrapping(index) + ::core::num::Wrapping(6)).0..]);
    Some(dedupe_consecutive_points(&candidate, EPSILON))
}

pub(in crate::swimlane::direction) fn collapse_redundant_rectangular_doglegs(
    layout: &mut WorkingLayout,
    work_budget: &mut LayoutWorkBudget,
) -> Result<()> {
    work_budget.charge(layout.nodes.len())?;
    let (real_node_rects, label_rects) = collect_node_rect_entries(layout);

    for _ in 0..MAX_ITERATIONS {
        let mut replacement = None;
        work_budget.charge(layout.original_edges.len())?;

        'inner_for_2: for (edge_index, edge) in layout.original_edges.iter().enumerate() {
            let points = dedupe_consecutive_points(&edge.points, EPSILON);

            if points.len() < 5 {
                continue 'inner_for_2;
            }

            'over_index_3: for index in 0..=points.len().wrapping_sub(5) {
                let candidate = {
                    let optional_candidate = without_dogleg(&points, index);

                    match optional_candidate {
                        Some(matched_candidate) => matched_candidate,
                        ::core::option::Option::None => continue 'over_index_3,
                    }
                };

                work_budget.charge(1)?;

                if candidate_is_safe(
                    &layout.original_edges,
                    edge_index,
                    &candidate,
                    &real_node_rects,
                    &label_rects,
                    work_budget,
                )? {
                    replacement = Some((edge_index, candidate));
                    break 'over_index_3;
                }
            }

            match replacement {
                ::core::option::Option::Some(_) => {
                    break 'inner_for_2;
                },
                ::core::option::Option::None => {},
            }
        }

        let (edge_index, points) = match replacement {
            Some((matched_edge_index, matched_points)) => (matched_edge_index, matched_points),
            ::core::option::Option::None => return Ok(()),
        };

        layout.original_edges[edge_index].points = points;
    }

    Ok(())
}
