//! Basis curve route simplifications.
//!
//! Mermaid uses Dagre routes with D3 `curveBasis`; some edge/cluster cases need a simplified
//! route to keep the emitted command sequence aligned with upstream.

use console_core_arithmetic::WithinLimitsSubtract;

pub(in crate::svg::parity::flowchart) fn maybe_remove_redundant_cluster_run_point(
    points: &mut Vec<crate::model::LayoutPoint>,
) {
    if points.len() != 8 {
        return;
    }

    const EPS: f64 = 1e-9;
    let len = points.len();
    let mut best_run: Option<(usize, usize)> = None;


    for axis in 0..2 {
        let mut i = 0usize;

        'inner_while_2: while i.wrapping_add(1) < len {
            let base = match axis {
                0 => { points[i].x },
                _ => { points[i].y },
            };

            if ((if axis == 0 {
                points[i.wrapping_add(1)].x
            } else {
                points[i.wrapping_add(1)].y
            }) - base)
                .abs()
                > EPS
            {
                i = i.wrapping_add(1);
                continue 'inner_while_2;
            }

            let start = i;

            'inner_while_3: while i.wrapping_add(1) < len {
                let v = match axis {
                    0 => {
                        points[i.wrapping_add(1)].x
                    },
                    _ => {
                        points[i.wrapping_add(1)].y
                    },
                };

                if (v - base).abs() > EPS {
                    break 'inner_while_3;
                }

                i = i.wrapping_add(1);
            }

            let end = i;

            if end.wrapping_add(1).wrapping_sub(start) >= 6 {
                best_run = match best_run {
                    Some((bs, be)) if ::core::primitive::usize::wrapping_add(be, 1).wrapping_sub(bs) >= end.wrapping_add(1).wrapping_sub(start) => Some((bs, be)),
                    ::core::option::Option::None | ::core::option::Option::Some(_) => Some((start, end)),
                };
            }

            i = i.wrapping_add(1);
        }
    }

    match best_run {
        Some((start, end)) => {
            let idx = end.within_limits_subtract(1);

            if idx > start && idx > 0 && idx.wrapping_add(1) < len {
                points.remove(idx);
            }
        },
        ::core::option::Option::None => {},
    }
}
