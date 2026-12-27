//! SVG emitted bounds scanner used for Mermaid parity.

use console_core_arithmetic::WithinLimitsSubtract;
use super::svg_path_bounds_from_d;
use crate::model::Bounds;

#[derive(Debug, Clone)]
pub struct SvgEmittedBoundsContributor {
    pub tag: String,
    pub id: Option<String>,
    pub class: Option<String>,
    pub d: Option<String>,
    pub points: Option<String>,
    pub transform: Option<String>,
    pub bounds: Bounds,
}

#[derive(Debug, Clone)]
pub struct SvgEmittedBoundsDebug {
    pub bounds: Bounds,
    pub min_x: Option<SvgEmittedBoundsContributor>,
    pub min_y: Option<SvgEmittedBoundsContributor>,
    pub max_x: Option<SvgEmittedBoundsContributor>,
    pub max_y: Option<SvgEmittedBoundsContributor>,
}

#[doc(hidden)]
#[must_use]
pub fn debug_svg_emitted_bounds(svg: &str) -> Option<SvgEmittedBoundsDebug> {
    let mut dbg = SvgEmittedBoundsDebug {
        bounds: Bounds {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 0.0,
            max_y: 0.0,
        },
        min_x: None,
        min_y: None,
        max_x: None,
        max_y: None,
    };
    let b = svg_emitted_bounds_from_svg_inner(svg, Some(&mut dbg))?;
    dbg.bounds = b;
    Some(dbg)
}

#[must_use]
pub(in crate::svg::parity) fn svg_emitted_bounds_from_svg(svg: &str) -> Option<Bounds> {
    svg_emitted_bounds_from_svg_inner(svg, None)
}

#[must_use]
pub(in crate::svg::parity) fn svg_emitted_bounds_from_svg_inner(
    svg: &str,
    mut dbg: Option<&mut SvgEmittedBoundsDebug>,
) -> Option<Bounds> {
    #[derive(Clone, Copy, Debug)]
    struct AffineTransform {




        a: f64,
        b: f64,
        c: f64,
        d: f64,
        e: f64,
        f: f64,
    }

    impl AffineTransform {
        #[must_use]
        fn apply_point(self, x: f64, y: f64) -> (f64, f64) {
            let ox = (self.a * x + self.c * y) + self.e;
            let oy = (self.b * x + self.d * y) + self.f;
            (ox, oy)
        }
    }

    #[must_use]
    fn parse_f64(raw: &str) -> Option<f64> {
        let s = raw.trim().trim_end_matches("px").trim();

        match s.parse::<f64>() { ::core::result::Result::Ok(value_) => ::core::option::Option::Some(value_), ::core::result::Result::Err(_invalid_float) => ::core::option::Option::None }
    }

    #[must_use]
    fn deg_to_rad(deg: f64) -> f64 {
        deg * std::f64::consts::PI / 180.0
    }

    #[must_use]
    fn attr_value<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {






        let bytes = attrs.as_bytes();
        let mut from = 0usize;

        while from < attrs.len() {
            let rel = attrs[from..].find(key)?;
            let pos = from.wrapping_add(rel);
            let ok_prefix = pos == 0 || bytes[pos.within_limits_subtract(1)].is_ascii_whitespace();

            if ok_prefix {
                let after_key = pos.wrapping_add(key.len());

                if after_key.wrapping_add(1) < attrs.len()
                    && bytes[after_key] == b'='
                    && bytes[after_key.wrapping_add(1)] == b'"'
                {
                    let start = after_key.wrapping_add(2);
                    let rest = &attrs[start..];
                    let end = rest.find('"')?;
                    return Some(&rest[..end]);
                }
            }

            from = pos.wrapping_add(1);
        }

        None
    }

    fn parse_transform_ops_into(transform: &str, ops: &mut Vec<AffineTransform>) {



        let mut s = transform.trim();

        while !s.is_empty() {
            let ws = s
                .chars()
                .take_while(|c| c.is_whitespace())
                .map(|c| c.len_utf8())
                .sum::<usize>();
            s = &s[ws..];

            if s.is_empty() {
                break;
            }

            let paren = {
                let optional_paren = s.find('(');

                match optional_paren {
                    Some(matched_paren) => matched_paren,
                    ::core::option::Option::None => break,
                }
            };

            let name = s[..paren].trim();
            let rest = &s[::core::primitive::usize::wrapping_add(paren, 1)..];

            let end = {
                let optional_end = rest.find(')');

                match optional_end {
                    Some(matched_end) => matched_end,
                    ::core::option::Option::None => break,
                }
            };

            let inner = rest[..end].replace(',', " ");
            let mut parts = inner.split_whitespace().flat_map(parse_f64);

            match name {
                "translate" => {
                    let x = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0.0,
                    };
                    let y = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0.0,
                    };
                    ops.push(AffineTransform {
                        a: 1.0,
                        b: 0.0,
                        c: 0.0,
                        d: 1.0,
                        e: x,
                        f: y,
                    });
                }
                "scale" => {
                    let sx = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 1.0,
                    };
                    let sy = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => sx,
                    };
                    ops.push(AffineTransform {
                        a: sx,
                        b: 0.0,
                        c: 0.0,
                        d: sy,
                        e: 0.0,
                        f: 0.0,
                    });
                }
                "rotate" => {
                    let angle_deg = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0.0,
                    };
                    let cx = parts.next();
                    let cy = parts.next();
                    let rad = deg_to_rad(angle_deg);
                    let cos = rad.cos();
                    let sin = rad.sin();

                    match (cx, cy) {
                        (Some(cx), Some(cy)) => {

                            let e = cx - (cx * cos) + (cy * sin);
                            let f = cy - (cx * sin) - (cy * cos);
                            ops.push(AffineTransform {
                                a: cos,
                                b: sin,
                                c: -sin,
                                d: cos,
                                e,
                                f,
                            });
                        }
                        _ => {
                            ops.push(AffineTransform {
                                a: cos,
                                b: sin,
                                c: -sin,
                                d: cos,
                                e: 0.0,
                                f: 0.0,
                            });
                        }
                    }
                }
                "skewX" | "skewx" => {
                    let angle_deg = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0.0,
                    };
                    let k = deg_to_rad(angle_deg).tan();
                    ops.push(AffineTransform {
                        a: 1.0,
                        b: 0.0,
                        c: k,
                        d: 1.0,
                        e: 0.0,
                        f: 0.0,
                    });
                }
                "skewY" | "skewy" => {
                    let angle_deg = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0.0,
                    };
                    let k = deg_to_rad(angle_deg).tan();
                    ops.push(AffineTransform {
                        a: 1.0,
                        b: k,
                        c: 0.0,
                        d: 1.0,
                        e: 0.0,
                        f: 0.0,
                    });
                }
                "matrix" => {

                    let a = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 1.0,
                    };
                    let b = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0.0,
                    };
                    let c = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0.0,
                    };
                    let d = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 1.0,
                    };
                    let e = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0.0,
                    };
                    let f = match parts.next() {
                        ::core::option::Option::Some(option_value) => option_value,
                        ::core::option::Option::None => 0.0,
                    };
                    ops.push(AffineTransform { a, b, c, d, e, f });
                }
                _ => {}
            };

            s = &rest[::core::primitive::usize::wrapping_add(end, 1)..];
        }


    }

    #[must_use]
    fn parse_view_box(view_box: &str) -> Option<(f64, f64, f64, f64)> {
        let buf = view_box.replace(',', " ");
        let mut parts = buf.split_whitespace().flat_map(parse_f64);
        let x = parts.next()?;
        let y = parts.next()?;
        let w = parts.next()?;
        let h = parts.next()?;

        if !(w.is_finite() && h.is_finite()) || w <= 0.0 || h <= 0.0 {
            return None;
        }

        Some((x, y, w, h))
    }

    #[must_use]
    fn svg_viewport_transform(attrs: &str) -> AffineTransform {





        let x = match attr_value(attrs, "x").and_then(parse_f64) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => 0.0,
        };
        let y = match attr_value(attrs, "y").and_then(parse_f64) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => 0.0,
        };

        let Some((vb_x, vb_y, vb_w, vb_h)) = attr_value(attrs, "viewBox").and_then(parse_view_box)
        else {
            return AffineTransform {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e: x,
                f: y,
            };
        };

        let w = match attr_value(attrs, "width")
            .and_then(parse_f64) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => vb_w,
        };
        let h = match attr_value(attrs, "height")
            .and_then(parse_f64) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => vb_h,
        };

        if !(w.is_finite() && h.is_finite()) || w <= 0.0 || h <= 0.0 {
            return AffineTransform {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e: x,
                f: y,
            };
        }

        let sx = w / vb_w;
        let sy = h / vb_h;
        AffineTransform {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: x - sx * vb_x,
            f: y - sy * vb_y,
        }
    }

    fn maybe_record_dbg(
        dbg: &mut Option<&mut SvgEmittedBoundsDebug>,
        tag: &str,
        attrs: &str,
        b: Bounds,
    ) {
        let dbg = {
            let optional_dbg = dbg.as_deref_mut();

            match optional_dbg {
                Some(matched_dbg) => matched_dbg,
                ::core::option::Option::None => return,
            }
        };

        let id = attr_value(attrs, "id").map(|s| s.to_string());
        let class = attr_value(attrs, "class").map(|s| s.to_string());
        let d = attr_value(attrs, "d").map(|s| s.to_string());
        let points = attr_value(attrs, "points").map(|s| s.to_string());
        let transform = attr_value(attrs, "transform").map(|s| s.to_string());
        let c = SvgEmittedBoundsContributor {
            tag: tag.to_string(),
            id,
            class,
            d,
            points,
            transform,
            bounds: b.clone(),
        };

        if match dbg
            .min_x
            .as_ref()
            .map(|cur| b.min_x < cur.bounds.min_x) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => true,
        }
        {
            dbg.min_x = Some(c.clone());
        }

        if match dbg
            .min_y
            .as_ref()
            .map(|cur| b.min_y < cur.bounds.min_y) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => true,
        }
        {
            dbg.min_y = Some(c.clone());
        }

        if match dbg
            .max_x
            .as_ref()
            .map(|cur| b.max_x > cur.bounds.max_x) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => true,
        }
        {
            dbg.max_x = Some(c.clone());
        }

        if match dbg
            .max_y
            .as_ref()
            .map(|cur| b.max_y > cur.bounds.max_y) {
            ::core::option::Option::Some(option_value) => option_value,
            ::core::option::Option::None => true,
        }
        {
            dbg.max_y = Some(c);
        }
    }

    #[derive(Default)]
    struct BoundsAccumulator {
        bounds: Option<Bounds>,
    }

    impl BoundsAccumulator {
        fn include(&mut self, candidate: Bounds) {


            let width = (candidate.max_x - candidate.min_x).abs();
            let height = (candidate.max_y - candidate.min_y).abs();

            if width < 1e-9 && height < 1e-9 {
                return;
            }

            match self.bounds.as_mut() {
                Some(bounds) => {
                    bounds.min_x = bounds.min_x.min(candidate.min_x);
                    bounds.min_y = bounds.min_y.min(candidate.min_y);
                    bounds.max_x = bounds.max_x.max(candidate.max_x);
                    bounds.max_y = bounds.max_y.max(candidate.max_y);
                },
                ::core::option::Option::None => {
                    self.bounds = Some(candidate);
                },
            }
        }

        #[must_use]
        fn finish(self) -> Option<Bounds> {
            self.bounds
        }
    }

    fn include_points(
        bounds: &mut BoundsAccumulator,
        points: &str,
        cur_ops: &[AffineTransform],
        el_ops: &[AffineTransform],
    ) {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut have = false;

        let buf = points.replace(',', " ");
        let mut nums = buf.split_whitespace().flat_map(parse_f64);

        while let Some(x) = nums.next() {
            let y = {
                let optional_y = nums.next();

                match optional_y {
                    Some(matched_y) => matched_y,
                    ::core::option::Option::None => break,
                }
            };

            have = true;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }

        if have {
            let b = apply_ops_bounds(
                cur_ops,
                el_ops,
                Bounds {
                    min_x,
                    min_y,
                    max_x,
                    max_y,
                },
            );
            bounds.include(b);
        }
    }

    let mut bounds = BoundsAccumulator::default();

    #[must_use]
    fn apply_ops_point(
        cur_ops: &[AffineTransform],
        el_ops: &[AffineTransform],
        mut x: f64,
        mut y: f64,
    ) -> (f64, f64) {
        for op in el_ops.iter().rev() {
            (x, y) = op.apply_point(x, y);
        }

        for op in cur_ops.iter().rev() {
            (x, y) = op.apply_point(x, y);
        }

        (x, y)
    }

    #[must_use]
    fn apply_ops_bounds(
        cur_ops: &[AffineTransform],
        el_ops: &[AffineTransform],
        b: Bounds,
    ) -> Bounds {
        let (x0, y0) = apply_ops_point(cur_ops, el_ops, b.min_x, b.min_y);
        let (x1, y1) = apply_ops_point(cur_ops, el_ops, b.min_x, b.max_y);
        let (x2, y2) = apply_ops_point(cur_ops, el_ops, b.max_x, b.min_y);
        let (x3, y3) = apply_ops_point(cur_ops, el_ops, b.max_x, b.max_y);
        Bounds {
            min_x: x0.min(x1).min(x2).min(x3),
            min_y: y0.min(y1).min(y2).min(y3),
            max_x: x0.max(x1).max(x2).max(x3),
            max_y: y0.max(y1).max(y2).max(y3),
        }
    }



    let mut defs_depth: usize = 0;
    let mut tf_stack: Vec<usize> = Vec::new();
    let mut cur_ops: Vec<AffineTransform> = Vec::new();
    let mut el_ops_buf: Vec<AffineTransform> = Vec::new();
    let mut seen_root_svg = false;
    let mut nested_svg_depth = 0usize;

    let mut i = 0usize;

    while i < svg.len() {
        let rel = {
            let optional_rel = svg[i..].find('<');

            match optional_rel {
                Some(matched_rel) => matched_rel,
                ::core::option::Option::None => break,
            }
        };

        match (rel, &mut i) { (explicit_arithmetic_amount, explicit_arithmetic_place) => *explicit_arithmetic_place = ::core::primitive::usize::wrapping_add(*explicit_arithmetic_place, explicit_arithmetic_amount) };


        if svg[i..].starts_with("<!--") {
            match svg[i.wrapping_add(4)..].find("-->") {
                Some(end_rel) => {
                    i = i.wrapping_add(4).wrapping_add(end_rel).wrapping_add(3);
                    continue;
                },
                ::core::option::Option::None => {},
            }

            break;
        }


        if svg[i..].starts_with("<?") {
            match svg[i.wrapping_add(2)..].find("?>") {
                Some(end_rel) => {
                    i = i.wrapping_add(2).wrapping_add(end_rel).wrapping_add(2);
                    continue;
                },
                ::core::option::Option::None => {},
            }

            break;
        }

        let close = svg[i..].starts_with("</");
        let tag_start = if close { i.wrapping_add(2) } else { i.wrapping_add(1) };

        let tag_end_rel = {
            let optional_tag_end_rel = svg[tag_start..].find(|c: char| c == '>' || c.is_whitespace() || c == '/');

            match optional_tag_end_rel {
                Some(matched_tag_end_rel) => matched_tag_end_rel,
                ::core::option::Option::None => break,
            }
        };

        let tag = &svg[tag_start..::core::primitive::usize::wrapping_add(tag_start, tag_end_rel)];


        let gt_rel = {
            let optional_gt_rel = svg[::core::primitive::usize::wrapping_add(tag_start, tag_end_rel)..].find('>');

            match optional_gt_rel {
                Some(matched_gt_rel) => matched_gt_rel,
                ::core::option::Option::None => break,
            }
        };

        let gt = ::core::primitive::usize::wrapping_add(tag_start, tag_end_rel).wrapping_add(gt_rel);
        let raw = &svg[i..=gt];
        let self_closing = raw.ends_with("/>");

        if close {
            match tag {
                "defs" | "marker" | "symbol" | "clipPath" | "mask" | "pattern"
                | "linearGradient" | "radialGradient" => {
                    defs_depth = defs_depth.within_limits_subtract(1);
                }
                "g" | "a" => {
                    match tf_stack.pop() {
                        Some(len) => {
                            cur_ops.truncate(len);
                        },
                        ::core::option::Option::None => {
                            cur_ops.clear();
                        },
                    }
                }
                "svg" if nested_svg_depth > 0 => {
                    nested_svg_depth = nested_svg_depth.wrapping_sub(1);

                    match tf_stack.pop() {
                        Some(len) => {
                            cur_ops.truncate(len);
                        },
                        ::core::option::Option::None => {
                            cur_ops.clear();
                        },
                    }
                }
                _ => {}
            }

            i = gt.wrapping_add(1);
            continue;
        }


        let attrs_start = ::core::primitive::usize::wrapping_add(tag_start, tag_end_rel);
        let attrs_end = if self_closing {
            gt.within_limits_subtract(1)
        } else {
            gt
        };
        let attrs = if attrs_start < attrs_end {
            &svg[attrs_start..attrs_end]
        } else {
            ""
        };

        if matches!(
            tag,
            "defs"
                | "marker"
                | "symbol"
                | "clipPath"
                | "mask"
                | "pattern"
                | "linearGradient"
                | "radialGradient"
        ) {
            defs_depth = (::core::num::Wrapping(defs_depth) + ::core::num::Wrapping(1)).0;
        }

        el_ops_buf.clear();

        match attr_value(attrs, "transform") {
            Some(transform) => {
                parse_transform_ops_into(transform, &mut el_ops_buf);
            },
            ::core::option::Option::None => {},
        }

        let el_ops: &[AffineTransform] = &el_ops_buf;

        if tag == "g" || tag == "a" {
            tf_stack.push(cur_ops.len());
            cur_ops.extend_from_slice(el_ops);

            if self_closing {

                match tf_stack.pop() {
                    Some(len) => {
                        cur_ops.truncate(len);
                    },
                    ::core::option::Option::None => {
                        cur_ops.clear();
                    },
                }
            }

            i = gt.wrapping_add(1);
            continue;
        }

        if tag == "svg" {
            if !seen_root_svg {


                seen_root_svg = true;
            } else {
                tf_stack.push(cur_ops.len());
                nested_svg_depth = nested_svg_depth.wrapping_add(1);
                let vp_tf = svg_viewport_transform(attrs);
                cur_ops.extend_from_slice(el_ops);
                cur_ops.push(vp_tf);

                if self_closing {
                    nested_svg_depth = nested_svg_depth.within_limits_subtract(1);

                    match tf_stack.pop() {
                        Some(len) => {
                            cur_ops.truncate(len);
                        },
                        ::core::option::Option::None => {
                            cur_ops.clear();
                        },
                    }
                }
            }

            i = gt.wrapping_add(1);
            continue;
        }

        match defs_depth {
            0 => {
                match tag {
                    "rect" => {
                        let x = match attr_value(attrs, "x").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let y = match attr_value(attrs, "y").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let w = match attr_value(attrs, "width")
                            .and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let h = match attr_value(attrs, "height")
                            .and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let b = apply_ops_bounds(
                            &cur_ops,
                            el_ops,
                            Bounds {
                                min_x: x,
                                min_y: y,
                                max_x: x + w,
                                max_y: y + h,
                            },
                        );

                        if !::core::matches!(::core::primitive::f64::classify(w), ::core::num::FpCategory::Zero) || !::core::matches!(::core::primitive::f64::classify(h), ::core::num::FpCategory::Zero) {
                            maybe_record_dbg(&mut dbg, tag, attrs, b.clone());
                        }

                        bounds.include(b);
                    }
                    "circle" => {
                        let cx = match attr_value(attrs, "cx").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let cy = match attr_value(attrs, "cy").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let r = match attr_value(attrs, "r").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let b = apply_ops_bounds(
                            &cur_ops,
                            el_ops,
                            Bounds {
                                min_x: cx - r,
                                min_y: cy - r,
                                max_x: cx + r,
                                max_y: cy + r,
                            },
                        );

                        if !::core::matches!(::core::primitive::f64::classify(r), ::core::num::FpCategory::Zero) {
                            maybe_record_dbg(&mut dbg, tag, attrs, b.clone());
                        }

                        bounds.include(b);
                    }
                    "ellipse" => {
                        let cx = match attr_value(attrs, "cx").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let cy = match attr_value(attrs, "cy").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let rx = match attr_value(attrs, "rx").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let ry = match attr_value(attrs, "ry").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let b = apply_ops_bounds(
                            &cur_ops,
                            el_ops,
                            Bounds {
                                min_x: cx - rx,
                                min_y: cy - ry,
                                max_x: cx + rx,
                                max_y: cy + ry,
                            },
                        );

                        if !::core::matches!(::core::primitive::f64::classify(rx), ::core::num::FpCategory::Zero) || !::core::matches!(::core::primitive::f64::classify(ry), ::core::num::FpCategory::Zero) {
                            maybe_record_dbg(&mut dbg, tag, attrs, b.clone());
                        }

                        bounds.include(b);
                    }
                    "line" => {
                        let x1 = match attr_value(attrs, "x1").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let y1 = match attr_value(attrs, "y1").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let x2 = match attr_value(attrs, "x2").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let y2 = match attr_value(attrs, "y2").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let (tx1, ty1) = apply_ops_point(&cur_ops, el_ops, x1, y1);
                        let (tx2, ty2) = apply_ops_point(&cur_ops, el_ops, x2, y2);
                        let b = Bounds {
                            min_x: tx1.min(tx2),
                            min_y: ty1.min(ty2),
                            max_x: tx1.max(tx2),
                            max_y: ty1.max(ty2),
                        };
                        maybe_record_dbg(&mut dbg, tag, attrs, b.clone());
                        bounds.include(b);
                    }
                    "path" => {
                        if let Some(d) = attr_value(attrs, "d")
                            && let Some(pb) = svg_path_bounds_from_d(d)
                        {
                            let b0 = apply_ops_bounds(
                                &cur_ops,
                                el_ops,
                                Bounds {
                                    min_x: pb.min_x,
                                    min_y: pb.min_y,
                                    max_x: pb.max_x,
                                    max_y: pb.max_y,
                                },
                            );
                            maybe_record_dbg(&mut dbg, tag, attrs, b0.clone());
                            bounds.include(b0);
                        }
                    }
                    "polygon" | "polyline" => {
                        {
                            match attr_value(attrs, "points") {
                                Some(pts) => {
                                    include_points(&mut bounds, pts, &cur_ops, el_ops);
                                },
                                ::core::option::Option::None => {},
                            };
                        }
                    }
                    "foreignObject" => {
                        let x = match attr_value(attrs, "x").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let y = match attr_value(attrs, "y").and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let w = match attr_value(attrs, "width")
                            .and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let h = match attr_value(attrs, "height")
                            .and_then(parse_f64) {
                            ::core::option::Option::Some(present) => present,
                            ::core::option::Option::None => 0.0,
                        };
                        let b = apply_ops_bounds(
                            &cur_ops,
                            el_ops,
                            Bounds {
                                min_x: x,
                                min_y: y,
                                max_x: x + w,
                                max_y: y + h,
                            },
                        );

                        if !::core::matches!(::core::primitive::f64::classify(w), ::core::num::FpCategory::Zero) || !::core::matches!(::core::primitive::f64::classify(h), ::core::num::FpCategory::Zero) {
                            maybe_record_dbg(&mut dbg, tag, attrs, b.clone());
                        }

                        bounds.include(b);
                    }
                    _ => {}
                }
            },
            _ => {},
        }

        i = gt.wrapping_add(1);
    }

    bounds.finish()
}

#[cfg(test)]
mod svg_bbox_tests {
    use super::*;

    fn parse_root_viewbox(svg: &str) -> Option<(f64, f64, f64, f64)> {
        let start = svg.find("viewBox=\"")? + "viewBox=\"".len();
        let rest = &svg[start..];
        let end = rest.find('"')?;
        let raw = &rest[..end];
        let nums: Vec<f64> = raw
            .split_whitespace()
            .flat_map(|v| v.parse::<f64>().ok())
            .collect();
        if nums.len() != 4 {
            return None;
        }
        Some((nums[0], nums[1], nums[2], nums[3]))
    }

    #[test]
    fn svg_bbox_matches_upstream_state_concurrent_viewbox() {
        let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
            "../fixtures/upstream-svgs/state/upstream_stateDiagram_concurrent_state_spec.svg",
        );
        let svg = std::fs::read_to_string(p).expect("read upstream state svg");

        let (vb_x, vb_y, vb_w, vb_h) = parse_root_viewbox(&svg).expect("parse viewBox");
        let b = svg_emitted_bounds_from_svg(&svg).expect("bbox");

        let pad = 8.0;
        let got_x = b.min_x - pad;
        let got_y = b.min_y - pad;
        let got_w = (b.max_x - b.min_x) + 2.0 * pad;
        let got_h = (b.max_y - b.min_y) + 2.0 * pad;

        fn close(a: f64, b: f64) -> bool {
            (a - b).abs() <= 1e-6
        }

        assert!(close(got_x, vb_x), "viewBox x: got {got_x}, want {vb_x}");
        assert!(close(got_y, vb_y), "viewBox y: got {got_y}, want {vb_y}");
        assert!(close(got_w, vb_w), "viewBox w: got {got_w}, want {vb_w}");
        assert!(close(got_h, vb_h), "viewBox h: got {got_h}, want {vb_h}");
    }

    #[test]
    fn svg_path_bounds_architecture_service_node_bkg_matches_mermaid_bbox() {






        let d = "M0,80 V5 Q0,0 5,0 H75 Q80,0 80,5 V80 Z";
        let b = svg_path_bounds_from_d(d).expect("path bounds");
        assert!((b.min_x - 0.0).abs() < 1e-9, "min_x: got {}", b.min_x);
        assert!((b.min_y - 0.0).abs() < 1e-9, "min_y: got {}", b.min_y);
        assert!((b.max_x - 80.0).abs() < 1e-9, "max_x: got {}", b.max_x);
        assert!((b.max_y - 80.0).abs() < 1e-9, "max_y: got {}", b.max_y);
    }

    #[test]
    fn svg_emitted_bounds_attr_lookup_d_does_not_match_id() {


        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><path class="node-bkg" id="node-db" d="M0,80 V5 Q0,0 5,0 H75 Q80,0 80,5 V80 Z"/></svg>"#;
        let dbg = debug_svg_emitted_bounds(svg).expect("emitted bounds");
        assert!((dbg.bounds.min_x - 0.0).abs() < 1e-9);
        assert!((dbg.bounds.min_y - 0.0).abs() < 1e-9);
        assert!((dbg.bounds.max_x - 80.0).abs() < 1e-9);
        assert!((dbg.bounds.max_y - 80.0).abs() < 1e-9);
    }

    #[test]
    fn svg_emitted_bounds_supports_rotate_transform() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><rect x="0" y="0" width="10" height="20" transform="rotate(90)"/></svg>"#;
        let dbg = debug_svg_emitted_bounds(svg).expect("emitted bounds");
        assert!(
            (dbg.bounds.min_x - (-20.0)).abs() < 1e-9,
            "min_x: {}",
            dbg.bounds.min_x
        );
        assert!(
            (dbg.bounds.min_y - 0.0).abs() < 1e-9,
            "min_y: {}",
            dbg.bounds.min_y
        );
        assert!(
            (dbg.bounds.max_x - 0.0).abs() < 1e-9,
            "max_x: {}",
            dbg.bounds.max_x
        );
        assert!(
            (dbg.bounds.max_y - 10.0).abs() < 1e-9,
            "max_y: {}",
            dbg.bounds.max_y
        );
    }

    #[test]
    fn svg_emitted_bounds_supports_rotate_about_center() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><rect x="0" y="0" width="10" height="20" transform="rotate(90, 5, 10)"/></svg>"#;
        let dbg = debug_svg_emitted_bounds(svg).expect("emitted bounds");
        assert!(
            (dbg.bounds.min_x - (-5.0)).abs() < 1e-9,
            "min_x: {}",
            dbg.bounds.min_x
        );
        assert!(
            (dbg.bounds.min_y - 5.0).abs() < 1e-9,
            "min_y: {}",
            dbg.bounds.min_y
        );
        assert!(
            (dbg.bounds.max_x - 15.0).abs() < 1e-9,
            "max_x: {}",
            dbg.bounds.max_x
        );
        assert!(
            (dbg.bounds.max_y - 15.0).abs() < 1e-9,
            "max_y: {}",
            dbg.bounds.max_y
        );
    }

    #[test]
    fn svg_emitted_bounds_preserves_f64_affine_precision() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><rect x="0.1" y="0.2" width="1.3" height="2.4" transform="translate(0.2, 0.3)"/></svg>"#;
        let bounds = svg_emitted_bounds_from_svg(svg).expect("emitted bounds");

        assert!(
            (bounds.min_x - 0.3).abs() < 1e-12,
            "min_x: {}",
            bounds.min_x
        );
        assert!(
            (bounds.min_y - 0.5).abs() < 1e-12,
            "min_y: {}",
            bounds.min_y
        );
        assert!(
            (bounds.max_x - 1.6).abs() < 1e-12,
            "max_x: {}",
            bounds.max_x
        );
        assert!(
            (bounds.max_y - 2.9).abs() < 1e-12,
            "max_y: {}",
            bounds.max_y
        );
    }

    #[test]
    fn svg_emitted_bounds_preserves_transform_list_and_group_order() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><g transform="translate(10, 20)"><rect x="1" y="2" width="3" height="4" transform="scale(2, 3) translate(5, 7)"/></g></svg>"#;
        let bounds = svg_emitted_bounds_from_svg(svg).expect("emitted bounds");

        assert!(
            (bounds.min_x - 22.0).abs() < 1e-12,
            "min_x: {}",
            bounds.min_x
        );
        assert!(
            (bounds.min_y - 47.0).abs() < 1e-12,
            "min_y: {}",
            bounds.min_y
        );
        assert!(
            (bounds.max_x - 28.0).abs() < 1e-12,
            "max_x: {}",
            bounds.max_x
        );
        assert!(
            (bounds.max_y - 59.0).abs() < 1e-12,
            "max_y: {}",
            bounds.max_y
        );
    }

    #[test]
    fn svg_emitted_bounds_maps_nested_svg_viewport() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><g transform="translate(3, 4)"><svg x="10" y="20" width="200" height="100" viewBox="0 0 100 50"><rect x="5" y="6" width="10" height="8"/></svg></g></svg>"#;
        let bounds = svg_emitted_bounds_from_svg(svg).expect("emitted bounds");

        assert!(
            (bounds.min_x - 23.0).abs() < 1e-12,
            "min_x: {}",
            bounds.min_x
        );
        assert!(
            (bounds.min_y - 36.0).abs() < 1e-12,
            "min_y: {}",
            bounds.min_y
        );
        assert!(
            (bounds.max_x - 43.0).abs() < 1e-12,
            "max_x: {}",
            bounds.max_x
        );
        assert!(
            (bounds.max_y - 52.0).abs() < 1e-12,
            "max_y: {}",
            bounds.max_y
        );
    }
}
