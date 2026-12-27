use console_core_arithmetic::{WithinLimitsMultiply, WithinLimitsSubtract};
use kurbo::bezier;

use crate::model::LayoutPoint;

use super::path_bounds::{CubicBezier, SvgPathBounds, svg_path_bounds_include_cubic};
use super::*;

#[derive(Debug, Clone, Copy)]
struct PathPoint {
    x: f64,
    y: f64,
}

impl PathPoint {
    #[must_use]
    const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    #[must_use]
    const fn nan() -> Self {
        Self {
            x: f64::NAN,
            y: f64::NAN,
        }
    }

    #[must_use]
    fn from_layout(p: &LayoutPoint) -> Self {
        Self { x: p.x, y: p.y }
    }

    #[must_use]
    fn from_curve(point: kurbo::Point) -> Self {
        Self::new(point.x, point.y)
    }

    #[must_use]
    fn into_curve(self) -> kurbo::Point {
        kurbo::Point::new(self.x, self.y)
    }

    #[must_use]
    const fn swap_xy(self) -> Self {
        Self {
            x: self.y,
            y: self.x,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PathCubic {
    c1: PathPoint,
    c2: PathPoint,
    end: PathPoint,
}

impl PathCubic {
    #[must_use]
    const fn new(c1: PathPoint, c2: PathPoint, end: PathPoint) -> Self {
        Self { c1, c2, end }
    }

    #[must_use]
    const fn swap_xy(self) -> Self {
        Self {
            c1: self.c1.swap_xy(),
            c2: self.c2.swap_xy(),
            end: self.end.swap_xy(),
        }
    }
}

#[derive(Debug, Default)]
struct BoundsBuilder {
    bounds: Option<SvgPathBounds>,
    cur: Option<PathPoint>,
}

impl BoundsBuilder {
    fn include_point(&mut self, point: PathPoint) {
        if let Some(b) = &mut self.bounds {
            b.min_x = b.min_x.min(point.x);
            b.min_y = b.min_y.min(point.y);
            b.max_x = b.max_x.max(point.x);
            b.max_y = b.max_y.max(point.y);
        } else {
            self.bounds = Some(SvgPathBounds {
                min_x: point.x,
                min_y: point.y,
                max_x: point.x,
                max_y: point.y,
            });
        }
    }

    fn on_pair(&mut self, cmd: char, point: PathPoint) {
        match cmd {
            'M' | 'L' => {
                self.include_point(point);
                self.cur = Some(point);
            }
            _ => {}
        }
    }

    fn on_cubic(&mut self, cubic: PathCubic) {
        let Some(start) = self.cur else {

            self.include_point(cubic.end);
            self.cur = Some(cubic.end);
            return;
        };

        if self.bounds.is_none() {
            self.bounds = Some(SvgPathBounds {
                min_x: start.x,
                min_y: start.y,
                max_x: start.x,
                max_y: start.y,
            });
        }

        if let Some(b) = &mut self.bounds {
            svg_path_bounds_include_cubic(
                b,
                CubicBezier {
                    x0: start.x,
                    y0: start.y,
                    x1: cubic.c1.x,
                    y1: cubic.c1.y,
                    x2: cubic.c2.x,
                    y2: cubic.c2.y,
                    x3: cubic.end.x,
                    y3: cubic.end.y,
                },
            );
        }

        self.cur = Some(cubic.end);
    }
}

#[inline]
fn emit_cmd_pair_no_bounds(out: &mut String, cmd: char, point: PathPoint) -> ::core::result::Result<(), ::core::convert::Infallible> {
    out.push(cmd);
    fmt_path_into(out, point.x);
    out.push(',');
    fmt_path_into(out, point.y);
    ::core::result::Result::Ok(())
}

#[inline]
fn emit_cmd_pair_with_bounds(
    out: &mut String,
    bounds: &mut BoundsBuilder,
    cmd: char,
    point: PathPoint,
) -> ::core::result::Result<(), ::core::convert::Infallible> {
    out.push(cmd);
    fmt_path_into(out, point.x);
    out.push(',');
    fmt_path_into(out, point.y);
    bounds.on_pair(cmd, point);
    ::core::result::Result::Ok(())
}

fn emit_cmd_pair_impl(
    out: &mut String,
    bounds: Option<&mut BoundsBuilder>,
    cmd: char,
    point: PathPoint,
) -> ::core::result::Result<(), ::core::convert::Infallible> {
    ::core::result::Result::Ok(if let Some(b) = bounds {
        let ::core::result::Result::Ok(()) = emit_cmd_pair_with_bounds(out, b, cmd, point);
    } else {
        let ::core::result::Result::Ok(()) = emit_cmd_pair_no_bounds(out, cmd, point);
    })
}

#[inline]
fn emit_cmd_cubic_no_bounds(out: &mut String, cubic: PathCubic) -> ::core::result::Result<(), ::core::convert::Infallible> {
    out.push('C');
    fmt_path_into(out, cubic.c1.x);
    out.push(',');
    fmt_path_into(out, cubic.c1.y);
    out.push(',');
    fmt_path_into(out, cubic.c2.x);
    out.push(',');
    fmt_path_into(out, cubic.c2.y);
    out.push(',');
    fmt_path_into(out, cubic.end.x);
    out.push(',');
    fmt_path_into(out, cubic.end.y);
    ::core::result::Result::Ok(())
}

#[inline]
fn emit_cmd_cubic_with_bounds(out: &mut String, bounds: &mut BoundsBuilder, cubic: PathCubic) -> ::core::result::Result<(), ::core::convert::Infallible> {
    out.push('C');
    fmt_path_into(out, cubic.c1.x);
    out.push(',');
    fmt_path_into(out, cubic.c1.y);
    out.push(',');
    fmt_path_into(out, cubic.c2.x);
    out.push(',');
    fmt_path_into(out, cubic.c2.y);
    out.push(',');
    fmt_path_into(out, cubic.end.x);
    out.push(',');
    fmt_path_into(out, cubic.end.y);
    bounds.on_cubic(cubic);
    ::core::result::Result::Ok(())
}

fn emit_cmd_cubic_impl(out: &mut String, bounds: Option<&mut BoundsBuilder>, cubic: PathCubic) -> ::core::result::Result<(), ::core::convert::Infallible> {
    ::core::result::Result::Ok(if let Some(b) = bounds {
        let ::core::result::Result::Ok(()) = emit_cmd_cubic_with_bounds(out, b, cubic);
    } else {
        let ::core::result::Result::Ok(()) = emit_cmd_cubic_no_bounds(out, cubic);
    })
}

#[must_use]
pub(super) fn curve_monotone_path_d_and_bounds(
    points: &[LayoutPoint],
    swap_xy: bool,
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_monotone_path_d_impl(points, swap_xy, Some(&mut b));
    (d, b.bounds)
}

#[must_use]
fn curve_monotone_path_d_impl(
    points: &[LayoutPoint],
    swap_xy: bool,
    bounds: Option<&mut BoundsBuilder>,
) -> String {
    #[must_use]
    fn sign(v: f64) -> f64 {
        if v < 0.0 { -1.0 } else { 1.0 }
    }

    #[must_use]
    fn to_monotone_point(p: &LayoutPoint, swap_xy: bool) -> PathPoint {
        let point = PathPoint::from_layout(p);

        if swap_xy { point.swap_xy() } else { point }
    }

    fn emit_pair_to(
        out: &mut String,
        cmd: char,
        point: PathPoint,
        swap_xy: bool,
        bounds: Option<&mut BoundsBuilder>,
    ) {
        let point = if swap_xy { point.swap_xy() } else { point };
        let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(out, bounds, cmd, point);
    }

    fn emit_cubic_to(
        out: &mut String,
        cubic: PathCubic,
        swap_xy: bool,
        bounds: Option<&mut BoundsBuilder>,
    ) {
        let cubic = if swap_xy { cubic.swap_xy() } else { cubic };
        let ::core::result::Result::Ok(()) = emit_cmd_cubic_impl(out, bounds, cubic);
    }

    #[must_use]
    fn slope3(p0: PathPoint, p1: PathPoint, p2: PathPoint) -> f64 {
        let h0 = p1.x - p0.x;
        let h1 = p2.x - p1.x;
        let denom0 = if !::core::matches!(::core::primitive::f64::classify(h0), ::core::num::FpCategory::Zero) {
            h0
        } else if h1 < 0.0 {
            -0.0
        } else {
            0.0
        };
        let denom1 = if !::core::matches!(::core::primitive::f64::classify(h1), ::core::num::FpCategory::Zero) {
            h1
        } else if h0 < 0.0 {
            -0.0
        } else {
            0.0
        };
        let s0 = (p1.y - p0.y) / denom0;
        let s1 = (p2.y - p1.y) / denom1;
        let p = (s0 * h1 + s1 * h0) / (h0 + h1);
        let v = (sign(s0) + sign(s1)) * s0.abs().min(s1.abs()).min(0.5 * p.abs());

        if v.is_finite() { v } else { 0.0 }
    }

    #[must_use]
    fn slope2(p0: PathPoint, p1: PathPoint, t: f64) -> f64 {
        let h = p1.x - p0.x;

        if !::core::matches!(::core::primitive::f64::classify(h), ::core::num::FpCategory::Zero) {
            (3.0 * (p1.y - p0.y) / h - t) / 2.0
        } else {
            t
        }
    }

    #[derive(Debug, Clone, Copy)]
    struct HermiteSegment {
        start: PathPoint,
        end: PathPoint,
        t0: f64,
        t1: f64,
    }

    fn hermite_segment(
        out: &mut String,
        segment: HermiteSegment,
        swap_xy: bool,
        bounds: Option<&mut BoundsBuilder>,
    ) {
        let HermiteSegment { start, end, t0, t1 } = segment;
        let [first, second] = bezier::hermite_controls(start.into_curve(), end.into_curve(), [t0, t1]);
        emit_cubic_to(
            out,
            PathCubic::new(PathPoint::from_curve(first), PathPoint::from_curve(second), end),
            swap_xy,
            bounds,
        );
    }

    let mut bounds_2 = bounds;
    let mut out = String::with_capacity(points.len().within_limits_multiply(64));

    match points {
        [] => {
            return out;
        },
        [_, ..] => {},
    }

    let mut point_state: u8 = 0;
    let mut p0 = PathPoint::nan();
    let mut p1 = PathPoint::nan();
    let mut t0 = f64::NAN;

    for p in points {
        let point = to_monotone_point(p, swap_xy);

        if <::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&point.x, &p1.x) == ::core::option::Option::Some(::core::cmp::Ordering::Equal) && <::core::primitive::f64 as ::core::cmp::PartialOrd>::partial_cmp(&point.y, &p1.y) == ::core::option::Option::Some(::core::cmp::Ordering::Equal) {
            continue;
        }

        let mut t1 = f64::NAN;

        match point_state {
            0 => {
                point_state = 1;
                emit_pair_to(&mut out, 'M', point, swap_xy, bounds_2.as_deref_mut());
            }
            1 => {
                point_state = 2;
            }
            2 => {
                point_state = 3;
                t1 = slope3(p0, p1, point);
                let t0_local = slope2(p0, p1, t1);
                hermite_segment(
                    &mut out,
                    HermiteSegment {
                        start: p0,
                        end: p1,
                        t0: t0_local,
                        t1,
                    },
                    swap_xy,
                    bounds_2.as_deref_mut(),
                );
            }
            _ => {
                t1 = slope3(p0, p1, point);
                hermite_segment(
                    &mut out,
                    HermiteSegment {
                        start: p0,
                        end: p1,
                        t0,
                        t1,
                    },
                    swap_xy,
                    bounds_2.as_deref_mut(),
                );
            }
        }

        p0 = p1;
        p1 = point;
        t0 = t1;
    }

    match point_state {
        2 => emit_pair_to(&mut out, 'L', p1, swap_xy, bounds_2.as_deref_mut()),
        3 => {
            let t1 = slope2(p0, p1, t0);
            hermite_segment(
                &mut out,
                HermiteSegment {
                    start: p0,
                    end: p1,
                    t0,
                    t1,
                },
                swap_xy,
                bounds_2,
            );
        }
        _ => {}
    }

    out
}


#[must_use]
pub(super) fn curve_basis_path_d(points: &[LayoutPoint]) -> String {
    curve_basis_path_d_impl(points, None)
}

#[must_use]
pub(super) fn curve_basis_path_d_and_bounds(
    points: &[LayoutPoint],
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_basis_path_d_impl(points, Some(&mut b));
    (d, b.bounds)
}

#[must_use]
fn curve_basis_path_d_impl(points: &[LayoutPoint], bounds: Option<&mut BoundsBuilder>) -> String {
    let mut out = String::with_capacity(points.len().within_limits_multiply(64));

    match points {
        [] => {
            return out;
        },
        [_, ..] => {},
    }

    fn basis_point(
        out: &mut String,
        bounds: Option<&mut BoundsBuilder>,
        previous: PathPoint,
        current: PathPoint,
        next: PathPoint,
    ) {
        let [x1, x2, x3] = bezier::basis_span([previous.x, current.x, next.x]);
        let [y1, y2, y3] = bezier::basis_span([previous.y, current.y, next.y]);
        let ::core::result::Result::Ok(()) = emit_cmd_cubic_impl(
            out,
            bounds,
            PathCubic::new(PathPoint::new(x1, y1), PathPoint::new(x2, y2), PathPoint::new(x3, y3)),
        );
    }

    let mut bounds_2 = bounds;
    let mut point_state = 0u8;
    let mut previous = PathPoint::nan();
    let mut current = PathPoint::nan();

    for pt in points {
        let next = PathPoint::from_layout(pt);

        match point_state {
            0 => {
                point_state = 1;
                let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(&mut out, bounds_2.as_deref_mut(), 'M', next);
            }
            1 => {
                point_state = 2;
            }
            2 => {
                point_state = 3;
                let line_to = PathPoint::new(
                    bezier::basis_start([previous.x, current.x]),
                    bezier::basis_start([previous.y, current.y]),
                );
                let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(&mut out, bounds_2.as_deref_mut(), 'L', line_to);
                basis_point(&mut out, bounds_2.as_deref_mut(), previous, current, next);
            }
            _ => {
                basis_point(&mut out, bounds_2.as_deref_mut(), previous, current, next);
            }
        }

        previous = current;
        current = next;
    }

    match point_state {
        3 => {
            basis_point(&mut out, bounds_2.as_deref_mut(), previous, current, current);
            let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(&mut out, bounds_2, 'L', current);
        }
        2 => {
            let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(&mut out, bounds_2, 'L', current);
        }
        _ => {}
    }

    out
}

#[must_use]
pub(super) fn curve_linear_path_d(points: &[LayoutPoint]) -> String {
    curve_linear_path_d_impl(points, None)
}

#[must_use]
pub(super) fn curve_linear_path_d_and_bounds(
    points: &[LayoutPoint],
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_linear_path_d_impl(points, Some(&mut b));
    (d, b.bounds)
}

#[must_use]
fn curve_linear_path_d_impl(points: &[LayoutPoint], bounds: Option<&mut BoundsBuilder>) -> String {
    let mut bounds_2 = bounds;
    let mut out = String::with_capacity(points.len().within_limits_multiply(32));

    let first = {
        let optional_first = points.first();

        match optional_first {
            Some(matched_first) => matched_first,
            ::core::option::Option::None => return out,
        }
    };

    let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
        &mut out,
        bounds_2.as_deref_mut(),
        'M',
        PathPoint::from_layout(first),
    );

    for p in points.iter().skip(1) {
        let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            'L',
            PathPoint::from_layout(p),
        );
    }

    out
}

#[must_use]
pub(super) fn curve_rounded_path_d_and_bounds(
    points: &[LayoutPoint],
    radius: f64,
    compact_corners: bool,
    rounded_corner_mask: Option<&[bool]>,
) -> (String, Option<SvgPathBounds>) {
    (
        curve_rounded_path_d_impl(points, radius, compact_corners, rounded_corner_mask),
        None,
    )
}

#[must_use]
fn curve_rounded_path_d_impl(
    points: &[LayoutPoint],
    radius: f64,
    compact_corners: bool,
    rounded_corner_mask: Option<&[bool]>,
) -> String {
    if points.len() < 2 {
        return String::new();
    }

    let mut out = String::with_capacity(points.len().within_limits_multiply(48));
    let epsilon = 1e-5;

    for (idx, curr) in points.iter().enumerate() {
        match idx {
            0 => {
                let ::core::result::Result::Ok(()) = emit_cmd_pair_no_bounds(&mut out, 'M', PathPoint::from_layout(curr));
                continue;
            },
            _ => {},
        }

        if idx.wrapping_add(1) == points.len() {
            let ::core::result::Result::Ok(()) = emit_cmd_pair_no_bounds(&mut out, 'L', PathPoint::from_layout(curr));
            continue;
        }

        let prev = &points[idx.wrapping_sub(1)];
        let next = &points[idx.wrapping_add(1)];

        if rounded_corner_mask.is_some_and(|mask| mask.get(idx) == Some(&false)) {
            let ::core::result::Result::Ok(()) = emit_cmd_pair_no_bounds(&mut out, 'L', PathPoint::from_layout(curr));
            continue;
        }

        let dx1 = curr.x - prev.x;
        let dy1 = curr.y - prev.y;
        let dx2 = next.x - curr.x;
        let dy2 = next.y - curr.y;
        let len1 = dx1.hypot(dy1);
        let len2 = dx2.hypot(dy2);

        if len1 < epsilon || len2 < epsilon {
            let ::core::result::Result::Ok(()) = emit_cmd_pair_no_bounds(&mut out, 'L', PathPoint::from_layout(curr));
            continue;
        }

        let nx1 = dx1 / len1;
        let ny1 = dy1 / len1;
        let nx2 = dx2 / len2;
        let ny2 = dy2 / len2;
        let dot = (nx1 * nx2 + ny1 * ny2).clamp(-1.0, 1.0);
        let angle = dot.acos();

        if angle < epsilon || (std::f64::consts::PI - angle).abs() < epsilon {
            let ::core::result::Result::Ok(()) = emit_cmd_pair_no_bounds(&mut out, 'L', PathPoint::from_layout(curr));
            continue;
        }

        let mermaid_cut = radius / (angle / 2.0).sin();
        let radius_cut = if compact_corners {
            mermaid_cut.min(radius * (angle / 2.0).tan())
        } else {
            mermaid_cut
        };
        let cut_len = radius_cut.min(len1 / 2.0).min(len2 / 2.0);
        let start = PathPoint::new(curr.x - nx1 * cut_len, curr.y - ny1 * cut_len);
        let end = PathPoint::new(curr.x + nx2 * cut_len, curr.y + ny2 * cut_len);

        let ::core::result::Result::Ok(()) = emit_cmd_pair_no_bounds(&mut out, 'L', start);
        out.push('Q');
        fmt_path_into(&mut out, curr.x);
        out.push(',');
        fmt_path_into(&mut out, curr.y);
        out.push(' ');
        fmt_path_into(&mut out, end.x);
        out.push(',');
        fmt_path_into(&mut out, end.y);
    }

    out
}




#[must_use]
pub(super) fn curve_natural_path_d_and_bounds(
    points: &[LayoutPoint],
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_natural_path_d_impl(points, Some(&mut b));
    (d, b.bounds)
}

#[must_use]
fn curve_natural_path_d_impl(points: &[LayoutPoint], bounds: Option<&mut BoundsBuilder>) -> String {
    let mut bounds_2 = bounds;
    let mut out = String::with_capacity(points.len().within_limits_multiply(64));

    let first = {
        let optional_first = points.first();

        match optional_first {
            Some(matched_first) => matched_first,
            ::core::option::Option::None => return out,
        }
    };

    let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
        &mut out,
        bounds_2.as_deref_mut(),
        'M',
        PathPoint::from_layout(first),
    );

    if points.len() == 1 {
        return out;
    }

    if points.len() == 2 {
        let p1 = &points[1];
        let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            'L',
            PathPoint::from_layout(p1),
        );
        return out;
    }

    let mut xs: Vec<f64> = Vec::with_capacity(points.len());
    let mut ys: Vec<f64> = Vec::with_capacity(points.len());

    for p in points {
        xs.push(p.x);
        ys.push(p.y);
    }

    let (x1, x2) = bezier::natural_controls(&xs);
    let (y1, y2) = bezier::natural_controls(&ys);

    for i in 0..points.len().within_limits_subtract(1) {
        let p = &points[i.wrapping_add(1)];
        let ::core::result::Result::Ok(()) = emit_cmd_cubic_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            PathCubic::new(
                PathPoint::new(x1[i], y1[i]),
                PathPoint::new(x2[i], y2[i]),
                PathPoint::from_layout(p),
            ),
        );
    }

    out
}


#[must_use]
pub(super) fn curve_step_after_path_d_and_bounds(
    points: &[LayoutPoint],
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_step_after_path_d_impl(points, Some(&mut b));
    (d, b.bounds)
}

#[must_use]
fn curve_step_after_path_d_impl(
    points: &[LayoutPoint],
    bounds: Option<&mut BoundsBuilder>,
) -> String {
    let mut bounds_2 = bounds;
    let mut out = String::with_capacity(points.len().within_limits_multiply(32));

    let first = {
        let optional_first = points.first();

        match optional_first {
            Some(matched_first) => matched_first,
            ::core::option::Option::None => return out,
        }
    };

    let mut prev_y = first.y;
    let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
        &mut out,
        bounds_2.as_deref_mut(),
        'M',
        PathPoint::from_layout(first),
    );

    for p in points.iter().skip(1) {
        let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            'L',
            PathPoint::new(p.x, prev_y),
        );
        let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            'L',
            PathPoint::from_layout(p),
        );
        prev_y = p.y;
    }

    out
}


#[must_use]
pub(super) fn curve_step_before_path_d_and_bounds(
    points: &[LayoutPoint],
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_step_before_path_d_impl(points, Some(&mut b));
    (d, b.bounds)
}

#[must_use]
fn curve_step_before_path_d_impl(
    points: &[LayoutPoint],
    bounds: Option<&mut BoundsBuilder>,
) -> String {
    let mut bounds_2 = bounds;
    let mut out = String::with_capacity(points.len().within_limits_multiply(32));

    let first = {
        let optional_first = points.first();

        match optional_first {
            Some(matched_first) => matched_first,
            ::core::option::Option::None => return out,
        }
    };

    let mut prev_x = first.x;
    let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
        &mut out,
        bounds_2.as_deref_mut(),
        'M',
        PathPoint::from_layout(first),
    );

    for p in points.iter().skip(1) {
        let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            'L',
            PathPoint::new(prev_x, p.y),
        );
        let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            'L',
            PathPoint::from_layout(p),
        );
        prev_x = p.x;
    }

    out
}


#[must_use]
pub(super) fn curve_step_path_d_and_bounds(
    points: &[LayoutPoint],
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_step_path_d_impl(points, Some(&mut b));
    (d, b.bounds)
}

#[must_use]
fn curve_step_path_d_impl(points: &[LayoutPoint], bounds: Option<&mut BoundsBuilder>) -> String {
    let mut bounds_2 = bounds;
    let mut out = String::with_capacity(points.len().within_limits_multiply(32));

    let first = {
        let optional_first = points.first();

        match optional_first {
            Some(matched_first) => matched_first,
            ::core::option::Option::None => return out,
        }
    };

    let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
        &mut out,
        bounds_2.as_deref_mut(),
        'M',
        PathPoint::from_layout(first),
    );
    let mut prev = first;

    for p in points.iter().skip(1) {
        let mid_x = (prev.x + p.x) / 2.0;
        let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            'L',
            PathPoint::new(mid_x, prev.y),
        );
        let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            'L',
            PathPoint::new(mid_x, p.y),
        );
        let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            'L',
            PathPoint::from_layout(p),
        );
        prev = p;
    }

    out
}


#[must_use]
pub(super) fn curve_cardinal_path_d_and_bounds(
    points: &[LayoutPoint],
    tension: f64,
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_cardinal_path_d_impl(points, tension, Some(&mut b));
    (d, b.bounds)
}

#[must_use]
fn curve_cardinal_path_d_impl(
    points: &[LayoutPoint],
    tension: f64,
    bounds: Option<&mut BoundsBuilder>,
) -> String {
    let mut bounds_2 = bounds;
    let mut out = String::with_capacity(points.len().within_limits_multiply(64));

    match points {
        [] => {
            return out;
        },
        [_, ..] => {},
    }

    let k = (1.0 - tension) / 6.0;

    #[derive(Debug, Clone, Copy)]
    struct CardinalSegment {
        k: f64,
        previous: PathPoint,
        current: PathPoint,
        next: PathPoint,
        target: PathPoint,
    }

    fn cardinal_point(
        out: &mut String,
        segment: CardinalSegment,
        bounds: Option<&mut BoundsBuilder>,
    ) {
        let CardinalSegment {
            k,
            previous,
            current,
            next,
            target,
        } = segment;
        let [x1, x2] = bezier::scaled_cardinal_controls([previous.x, current.x, next.x, target.x], k);
        let [y1, y2] = bezier::scaled_cardinal_controls([previous.y, current.y, next.y, target.y], k);
        let ::core::result::Result::Ok(()) = emit_cmd_cubic_impl(out, bounds, PathCubic::new(PathPoint::new(x1, y1), PathPoint::new(x2, y2), next));
    }

    let mut point_state = 0u8;
    let mut p0 = PathPoint::nan();
    let mut p1 = PathPoint::nan();
    let mut p2 = PathPoint::nan();

    for pt in points {
        let point = PathPoint::from_layout(pt);

        match point_state {
            0 => {
                point_state = 1;
                let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(&mut out, bounds_2.as_deref_mut(), 'M', point);
            }
            1 => {
                point_state = 2;
                p1 = point;
            }
            2 => {
                point_state = 3;
                cardinal_point(
                    &mut out,
                    CardinalSegment {
                        k,
                        previous: p0,
                        current: p1,
                        next: p2,
                        target: point,
                    },
                    bounds_2.as_deref_mut(),
                );
            }
            _ => {
                cardinal_point(
                    &mut out,
                    CardinalSegment {
                        k,
                        previous: p0,
                        current: p1,
                        next: p2,
                        target: point,
                    },
                    bounds_2.as_deref_mut(),
                );
            }
        }

        p0 = p1;
        p1 = p2;
        p2 = point;
    }

    match point_state {
        2 => {
            let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(&mut out, bounds_2.as_deref_mut(), 'L', p2);
        }
        3 => {
            cardinal_point(
                &mut out,
                CardinalSegment {
                    k,
                    previous: p0,
                    current: p1,
                    next: p2,
                    target: p1,
                },
                bounds_2,
            );
        }
        _ => {}
    }

    out
}




#[must_use]
pub(super) fn curve_bump_y_path_d_and_bounds(
    points: &[LayoutPoint],
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_bump_path_d_impl(points, Some(&mut b), true);
    (d, b.bounds)
}

#[must_use]
pub(super) fn curve_bump_x_path_d_and_bounds(
    points: &[LayoutPoint],
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_bump_path_d_impl(points, Some(&mut b), false);
    (d, b.bounds)
}

#[must_use]
fn curve_bump_path_d_impl(
    points: &[LayoutPoint],
    bounds: Option<&mut BoundsBuilder>,
    vertical: bool,
) -> String {
    let mut bounds_2 = bounds;
    let mut out = String::new();

    let first = {
        let optional_first = points.first();

        match optional_first {
            Some(matched_first) => matched_first,
            ::core::option::Option::None => return out,
        }
    };

    let mut previous = PathPoint::from_layout(first);
    let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(&mut out, bounds_2.as_deref_mut(), 'M', previous);

    for p in points.iter().skip(1) {
        let point = PathPoint::from_layout(p);
        let [first_2, second] = if vertical {
            bezier::vertical_controls(previous.into_curve(), point.into_curve())
        } else {
            bezier::horizontal_controls(previous.into_curve(), point.into_curve())
        };
        let ::core::result::Result::Ok(()) = emit_cmd_cubic_impl(
            &mut out,
            bounds_2.as_deref_mut(),
            PathCubic::new(PathPoint::from_curve(first_2), PathPoint::from_curve(second), point),
        );
        previous = point;
    }

    out
}




#[must_use]
pub(super) fn curve_catmull_rom_path_d_and_bounds(
    points: &[LayoutPoint],
) -> (String, Option<SvgPathBounds>) {
    let mut b = BoundsBuilder::default();
    let d = curve_catmull_rom_path_d_with_alpha_impl(points, 0.5, Some(&mut b));
    (d, b.bounds)
}

#[must_use]
fn curve_catmull_rom_path_d_with_alpha_impl(
    points: &[LayoutPoint],
    alpha: f64,
    bounds: Option<&mut BoundsBuilder>,
) -> String {

    #[derive(Debug, Clone, Copy)]
    struct CatmullRomState {
        alpha: f64,
        point_state: u8,
        p0: PathPoint,
        p1: PathPoint,
        p2: PathPoint,
        l01_a: f64,
        l12_a: f64,
        l23_a: f64,
        l01_2a: f64,
        l12_2a: f64,
        l23_2a: f64,
    }

    impl CatmullRomState {
        #[must_use]
        fn new(alpha: f64) -> Self {
            Self {
                alpha,
                point_state: 0,
                p0: PathPoint::nan(),
                p1: PathPoint::nan(),
                p2: PathPoint::nan(),
                l01_a: 0.0,
                l12_a: 0.0,
                l23_a: 0.0,
                l01_2a: 0.0,
                l12_2a: 0.0,
                l23_2a: 0.0,
            }
        }

        fn emit_segment(
            &self,
            out: &mut String,
            target: PathPoint,
            bounds: Option<&mut BoundsBuilder>,
        ) {
            let [first, second] = bezier::nonuniform_catmull_rom_controls(
                [self.p0, self.p1, self.p2, target].map(PathPoint::into_curve),
                [
                    [self.l01_a, self.l01_2a],
                    [self.l12_a, self.l12_2a],
                    [self.l23_a, self.l23_2a],
                ],
            );
            let ::core::result::Result::Ok(()) = emit_cmd_cubic_impl(out, bounds, PathCubic::new(PathPoint::from_curve(first), PathPoint::from_curve(second), self.p2));
        }

        fn point(
            &mut self,
            out: &mut String,
            point: PathPoint,
            bounds: Option<&mut BoundsBuilder>,
        ) {
            if self.point_state != 0 {
                let dx = self.p2.x - point.x;
                let dy = self.p2.y - point.y;
                self.l23_2a = (dx * dx + dy * dy).powf(self.alpha);
                self.l23_a = self.l23_2a.sqrt();
            }

            match self.point_state {
                0 => {
                    self.point_state = 1;
                    let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(out, bounds, 'M', point);
                }
                1 => {
                    self.point_state = 2;
                }
                2 => {
                    self.point_state = 3;
                    self.emit_segment(out, point, bounds);
                }
                _ => {
                    self.emit_segment(out, point, bounds);
                }
            }

            self.l01_a = self.l12_a;
            self.l12_a = self.l23_a;
            self.l01_2a = self.l12_2a;
            self.l12_2a = self.l23_2a;

            self.p0 = self.p1;
            self.p1 = self.p2;
            self.p2 = point;
        }

        fn line_end(&mut self, out: &mut String, bounds: Option<&mut BoundsBuilder>) {
            match self.point_state {
                2 => {
                    let ::core::result::Result::Ok(()) = emit_cmd_pair_impl(out, bounds, 'L', self.p2);
                }
                3 => {

                    self.l23_a = 0.0;
                    self.l23_2a = 0.0;
                    self.emit_segment(out, self.p2, bounds);
                }
                _ => {}
            }
        }
    }

    let mut bounds_2 = bounds;
    let mut out = String::new();

    match points {
        [] => {
            return out;
        },
        [_, ..] => {},
    }

    let mut state = CatmullRomState::new(alpha);

    for p in points {
        state.point(&mut out, PathPoint::from_layout(p), bounds_2.as_deref_mut());
    }

    state.line_end(&mut out, bounds_2);

    out
}
