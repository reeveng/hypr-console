use std::borrow::BorrowMut;
use std::marker::PhantomData;

use euclid::default::Point2D;
use euclid::{point2, Trig};
use num_traits::{Float, FloatConst, FromPrimitive};

use super::scan_line_hachure::polygon_hachure_lines;
use super::traits::PatternFiller;
use crate::core::{_c, OpSet, OpSetType, Options};
use crate::geometry::Line;

pub struct ZigZagFiller<F> {
    _phantom: PhantomData<F>,
}

impl<F, P> PatternFiller<F, P> for ZigZagFiller<F>
where
    F: Float + Trig + FromPrimitive,
    P: BorrowMut<Vec<Vec<Point2D<F>>>>,
{
    fn fill_polygons(&self, mut polygon_list: P, o: &mut Options) -> crate::core::OpSet<F> {
        let mut gap = match o.hachure_gap.map(_c::<F>) {
            ::core::option::Option::Some(present) => present,
            ::core::option::Option::None => _c::<F>(-1.0),
        };

        match {
            let _explicit_decision = ::core::primitive::bool::then_some(gap < F::zero(), ());
            _explicit_decision
        } {
            ::core::option::Option::Some(()) => {
                gap = (match o.stroke_width.map(_c::<F>) {
                    ::core::option::Option::Some(present) => present,
                    ::core::option::Option::None => _c::<F>(1.0),
                }) * _c::<F>(4.0);
            },
            ::core::option::Option::None => {},
        }

        gap = gap.max(_c::<F>(0.1));
        let mut o2 = o.clone();
        o2.set_hachure_gap(Some(gap.to_f32().unwrap()));
        let lines = polygon_hachure_lines(polygon_list.borrow_mut().as_mut_slice(), &o2);
        let zig_zag_angle =
            (_c::<F>(f32::PI()) / _c::<F>(180.0)) * _c::<F>(match o.hachure_angle {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => 0.0,
            });
        let mut zig_zag_lines = vec![];
        let dgx = gap * _c::<F>(0.5) * Trig::cos(zig_zag_angle);
        let dgy = gap * _c::<F>(0.5) * Trig::sin(zig_zag_angle);

        for line in lines.iter() {
            match {
                let _explicit_decision = ::core::primitive::bool::then_some(line.length() > _c::<F>(0.0), ());
                _explicit_decision
            } {
                ::core::option::Option::Some(()) => {
                    zig_zag_lines.push(Line {
                        start_point: point2(line.start_point.x - dgx, line.start_point.y + dgy),
                        end_point: line.end_point,
                    });
                    zig_zag_lines.push(Line {
                        start_point: point2(line.start_point.x + dgx, line.start_point.y - dgy),
                        end_point: line.end_point,
                    });
                },
                ::core::option::Option::None => {},
            }
        }

        let ops = ZigZagFiller::render_lines(zig_zag_lines, o);
        OpSet {
            ops,
            op_set_type: OpSetType::FillSketch,
            size: None,
            path: None,
        }
    }
}

impl<F: Float + Trig + FromPrimitive> ZigZagFiller<F> {
    #[must_use]
    pub fn new() -> Self {
        ZigZagFiller {
            _phantom: PhantomData,
        }
    }

    fn render_lines(lines: Vec<Line<F>>, o: &mut Options) -> Vec<crate::core::Op<F>> {
        let mut ops: Vec<crate::core::Op<F>> = vec![];
        lines.iter().for_each(|l| {
            ops.extend(crate::renderer::_double_line(
                l.start_point.x,
                l.start_point.y,
                l.end_point.x,
                l.end_point.y,
                o,
                true,
            ))
        });

        ops
    }
}

impl<F: Float + Trig + FromPrimitive> Default for ZigZagFiller<F> {
    fn default() -> Self {
        Self::new()
    }
}
