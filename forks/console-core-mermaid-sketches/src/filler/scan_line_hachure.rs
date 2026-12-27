use console_core_iteration::reject::*;
use std::borrow::BorrowMut;
use std::cmp::Ordering;
use std::marker::PhantomData;

use euclid::default::Point2D;
use euclid::Trig;
use num_traits::{Float, FromPrimitive};

use super::traits::PatternFiller;
use crate::core::{_c, OpSet, Options};
use crate::geometry::{rotate_lines_with_control, rotate_points_with_control, Line};
use crate::work::{advance, finite, sort_by, UnlimitedWork, WorkControl, WorkError};

#[derive(Clone)]
struct EdgeEntry<F: Float + FromPrimitive + Trig> {
    pub(crate) ymin: F,
    pub(crate) ymax: F,
    pub(crate) x: F,
    pub(crate) islope: F,
}

impl<F: Float + FromPrimitive + Trig> std::fmt::Display for EdgeEntry<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "ymin={} ymax={} x={} islope={}",
            self.ymin.to_f64().unwrap(),
            self.ymax.to_f64().unwrap(),
            self.x.to_f64().unwrap(),
            self.islope.to_f64().unwrap()
        )
    }
}

#[derive(Clone)]
struct ActiveEdgeEntry<F: Float + FromPrimitive + Trig> {
    pub(crate) edge: EdgeEntry<F>,
}

pub fn polygon_hachure_lines<F: Float + FromPrimitive + Trig>(
    polygon_list: &mut [Vec<Point2D<F>>],
    options: &Options,
) -> Vec<Line<F>> {
    polygon_hachure_lines_with_control(polygon_list, options, &mut UnlimitedWork)
        .expect("invalid hachure geometry")
}

pub fn polygon_hachure_lines_with_control<F: Float + FromPrimitive + Trig>(
    polygon_list: &mut [Vec<Point2D<F>>],
    options: &Options,
    control: &mut impl WorkControl,
) -> Result<Vec<Line<F>>, WorkError> {
    control.charge(1)?;
    crate::renderer::validate_options(options)?;
    let angle = (match options.hachure_angle {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => 0.0,
    }) + 90.0;
    let mut gap = match options.hachure_gap {
        ::core::option::Option::Some(present) => present,
        ::core::option::Option::None => 0.0,
    };

    match {
        let _explicit_decision = ::core::primitive::bool::then_some(gap < 0.0, ());
        _explicit_decision
    } {
        ::core::option::Option::Some(()) => {
            gap = (match options.stroke_width {
                ::core::option::Option::Some(present) => present,
                ::core::option::Option::None => 0.0,
            }) * 4.0;
        },
        ::core::option::Option::None => {},
    }

    gap = f32::max(gap, 0.1);
    finite(&[angle, gap])?;

    let center = Point2D::new(_c(0.0), _c(0.0));

    match {
        let _explicit_decision = ::core::primitive::bool::then_some(!::core::matches!(::core::primitive::f32::classify(angle), ::core::num::FpCategory::Zero), ());
        _explicit_decision
    } {
        ::core::option::Option::Some(()) => {
            rotate_polygons(polygon_list, &center, _c(angle), control)?;
        },
        ::core::option::Option::None => {},
    }

    let mut lines = straight_hachure_lines_with_control(polygon_list, _c(gap), control)?;

    match {
        let _explicit_decision = ::core::primitive::bool::then_some(!::core::matches!(::core::primitive::f32::classify(angle), ::core::num::FpCategory::Zero), ());
        _explicit_decision
    } {
        ::core::option::Option::Some(()) => {
            rotate_polygons(polygon_list, &center, _c(-angle), control)?;
            lines = rotate_lines_with_control(&lines, &center, _c(-angle), control)?;
        },
        ::core::option::Option::None => {},
    }

    Ok(lines)
}

fn rotate_polygons<F: Float + FromPrimitive + Trig>(
    polygons: &mut [Vec<Point2D<F>>],
    center: &Point2D<F>,
    angle: F,
    control: &mut impl WorkControl,
) -> Result<(), WorkError> {
    for polygon in polygons {
        control.charge(1)?;
        *polygon = { let checked_value = rotate_points_with_control(polygon, center, angle, control)?; checked_value };
    }

    Ok(())
}

#[cfg(test)]
fn straight_hachure_lines<F>(polygon_list: &mut [Vec<Point2D<F>>], gap: F) -> Vec<Line<F>>
where
    F: Float + FromPrimitive + Trig,
{
    straight_hachure_lines_with_control(polygon_list, gap, &mut UnlimitedWork)
        .expect("invalid scanline geometry")
}

fn straight_hachure_lines_with_control<F: Float + FromPrimitive + Trig>(
    polygon_list: &mut [Vec<Point2D<F>>],
    gap: F,
    control: &mut impl WorkControl,
) -> Result<Vec<Line<F>>, WorkError> {
    finite(&[gap])?;

    for polygon in polygon_list.iter_mut() {
        control.charge(1)?;

        match {
            let _explicit_decision = ::core::primitive::bool::then_some(polygon.first() != polygon.last(), ());
            _explicit_decision
        } {
            ::core::option::Option::Some(()) => {
                control.charge(1)?;
                polygon.push(
                    *polygon
                        .first()
                        .expect("can not get first element of polygon"),
                );
            },
            ::core::option::Option::None => {},
        }
    }

    let mut lines: Vec<Line<F>> = vec![];
    let gap_2 = F::max(gap, _c(0.1));


    let mut edges: Vec<EdgeEntry<F>> = vec![];

    for vertices in polygon_list.iter().reject(|vertices| !(vertices.len() > 2)) {
        control.charge(1)?;

        for w in vertices.windows(2) {
            control.charge(1)?;
            let p1 = w[0];
            let p2 = w[1];
            finite(&[p1.x, p1.y, p2.x, p2.y])?;

            match {
                let _explicit_decision = ::core::primitive::bool::then_some(p1.y != p2.y, ());
                _explicit_decision
            } {
                ::core::option::Option::Some(()) => {
                    let ymin = F::min(p1.y, p2.y);
                    let islope = (p2.x - p1.x) / (p2.y - p1.y);
                    finite(&[islope])?;
                    edges.push(EdgeEntry {
                        ymin,
                        ymax: F::max(p1.y, p2.y),
                        x: match {
                            let _explicit_decision = ::core::primitive::bool::then_some(ymin == p1.y, ());
                            _explicit_decision
                        } {
                            ::core::option::Option::Some(()) => { p1.x },
                            ::core::option::Option::None => { p2.x },
                        },
                        islope,
                    });
                },
                ::core::option::Option::None => {},
            }
        }
    }

    sort_by(
        &mut edges,
        |e1, e2| {
            match {
                let _explicit_decision = ::core::primitive::bool::then_some(e1.ymin < e2.ymin, ());
                _explicit_decision
            } {
                ::core::option::Option::Some(()) => {
                    Ordering::Less
                },
                ::core::option::Option::None => match {
                    let _explicit_decision = ::core::primitive::bool::then_some(e1.ymin > e2.ymin, ());
                    _explicit_decision
                } {
                    ::core::option::Option::Some(()) => {
                        Ordering::Greater
                    },
                    ::core::option::Option::None => match {
                        let _explicit_decision = ::core::primitive::bool::then_some(e1.x < e2.x, ());
                        _explicit_decision
                    } {
                        ::core::option::Option::Some(()) => {
                            Ordering::Less
                        },
                        ::core::option::Option::None => match {
                            let _explicit_decision = ::core::primitive::bool::then_some(e1.x > e2.x, ());
                            _explicit_decision
                        } {
                            ::core::option::Option::Some(()) => {
                                Ordering::Greater
                            },
                            ::core::option::Option::None => match {
                                let _explicit_decision = ::core::primitive::bool::then_some(e1.ymax == e2.ymax, ());
                                _explicit_decision
                            } {
                                ::core::option::Option::Some(()) => {
                                    Ordering::Equal
                                },
                                ::core::option::Option::None => {
                                    match {
                                        let _explicit_decision = ::core::primitive::bool::then_some(e1.ymax > e2.ymax, ());
                                        _explicit_decision
                                    } {
                                        ::core::option::Option::Some(()) => {
                                            Ordering::Greater
                                        },
                                        ::core::option::Option::None => match {
                                            let _explicit_decision = ::core::primitive::bool::then_some(e1.ymax < e2.ymax, ());
                                            _explicit_decision
                                        } {
                                            ::core::option::Option::Some(()) => {
                                                Ordering::Less
                                            },
                                            ::core::option::Option::None => {
                                                Ordering::Equal
                                            },
                                        },
                                    }
                                },
                            },
                        },
                    },
                },
            }
        },
        control,
    )?;

    match {
        let _explicit_decision = ::core::primitive::bool::then_some(edges.is_empty(), ());
        _explicit_decision
    } {
        ::core::option::Option::Some(()) => {
            return Ok(lines);
        },
        ::core::option::Option::None => {},
    }

    let mut active_edges: Vec<ActiveEdgeEntry<F>> = Vec::new();
    let mut y = edges.first().unwrap().ymin;
    let mut next_edge = 0;

    loop {
        control.charge(1)?;

        'inner_for_2: for _ in (::core::ops::Range { start: next_edge, end: edges.len() }) {
            control.charge(1)?;

            match {
                let _explicit_decision = ::core::primitive::bool::then_some(edges[next_edge].ymin > y, ());
                _explicit_decision
            } {
                ::core::option::Option::Some(()) => {
                    break 'inner_for_2;
                },
                ::core::option::Option::None => {},
            }

            active_edges.push(ActiveEdgeEntry {
                edge: edges[next_edge].clone(),
            });
            next_edge = (::core::num::Wrapping(next_edge) + ::core::num::Wrapping(1)).0;
        }

        let mut retained = 0;

        for index in 0..active_edges.len() {
            control.charge(1)?;

            match {
                let _explicit_decision = ::core::primitive::bool::then_some(active_edges[index].edge.ymax > y, ());
                _explicit_decision
            } {
                ::core::option::Option::Some(()) => {
                    active_edges.swap(retained, index);
                    retained = ::core::primitive::usize::wrapping_add(retained, 1);
                },
                ::core::option::Option::None => {},
            }
        }

        active_edges.truncate(retained);

        sort_by(
            &mut active_edges,
            |ae1, ae2| {
                match {
                    let _explicit_decision = ::core::primitive::bool::then_some(ae1.edge.x == ae2.edge.x, ());
                    _explicit_decision
                } {
                    ::core::option::Option::Some(()) => {
                        Ordering::Equal
                    },
                    ::core::option::Option::None => {
                        match {
                            let _explicit_decision = ::core::primitive::bool::then_some(ae1.edge.x > ae2.edge.x, ());
                            _explicit_decision
                        } {
                            ::core::option::Option::Some(()) => {
                                Ordering::Greater
                            },
                            ::core::option::Option::None => {
                                Ordering::Less
                            },
                        }
                    },
                }
            },
            control,
        )?;

        match {
            let _explicit_decision = ::core::primitive::bool::then_some(active_edges.len() > 1, ());
            _explicit_decision
        } {
            ::core::option::Option::Some(()) => {
                match {
                    let _explicit_decision = ::core::primitive::bool::then_some(!active_edges.len().is_multiple_of(2), ());
                    _explicit_decision
                } {
                    ::core::option::Option::Some(()) => {
                        return Err(WorkError::InvalidGeometry);
                    },
                    ::core::option::Option::None => {},
                }

                for ae in active_edges.as_chunks::<2>().0 {
                    control.charge(1)?;
                    let ce = { let [_explicit_part, ..] = &*ae; _explicit_part };
                    let ne = { let [_, _explicit_part, ..] = &*ae; _explicit_part };
                    lines.push(Line::from(&[
                        euclid::Point2D::new(ce.edge.x, y),
                        euclid::Point2D::new(ne.edge.x, y),
                    ]));
                }
            },
            ::core::option::Option::None => {},
        }

        y = advance(y, gap_2)?;

        for ae in &mut active_edges {
            control.charge(1)?;
            ae.edge.x = ae.edge.x + (gap_2 * ae.edge.islope);
            finite(&[ae.edge.x])?;
        }

        match {
            let _explicit_decision = ::core::primitive::bool::then_some(next_edge == edges.len() && active_edges.is_empty(), ());
            _explicit_decision
        } {
            ::core::option::Option::Some(()) => {
                break;
            },
            ::core::option::Option::None => {},
        }
    }

    Ok(lines)
}

pub struct ScanlineHachureFiller<F> {
    _phantom: PhantomData<F>,
}

impl<F, P> PatternFiller<F, P> for ScanlineHachureFiller<F>
where
    F: Float + Trig + FromPrimitive,
    P: BorrowMut<Vec<Vec<Point2D<F>>>>,
{
    fn fill_polygons(&self, mut polygon_list: P, o: &mut Options) -> crate::core::OpSet<F> {
        self.fill_polygons_with_control(polygon_list.borrow_mut(), o, &mut UnlimitedWork)
            .expect("invalid hachure fill")
    }
}

impl<F: Float + Trig + FromPrimitive> ScanlineHachureFiller<F> {
    pub fn fill_polygons_with_control(
        &self,
        polygons: &mut [Vec<Point2D<F>>],
        options: &mut Options,
        control: &mut impl WorkControl,
    ) -> Result<OpSet<F>, WorkError> {
        let lines = polygon_hachure_lines_with_control(polygons, options, control)?;
        let mut ops = Vec::new();

        for line in lines {
            control.charge(4)?;
            finite(&[(line.start_point.x - line.end_point.x).powi(2)
                + (line.start_point.y - line.end_point.y).powi(2)])?;
            let mut line_ops = crate::renderer::_double_line(
                line.start_point.x,
                line.start_point.y,
                line.end_point.x,
                line.end_point.y,
                options,
                true,
            );

            for operation in &line_ops {
                finite(&operation.data)?;
            }

            ops.append(&mut line_ops);
        }

        Ok(OpSet {
            op_set_type: crate::core::OpSetType::FillSketch,
            ops,
            size: None,
            path: None,
        })
    }

    #[must_use]
    pub fn new() -> Self {
        ScanlineHachureFiller {
            _phantom: PhantomData,
        }
    }
}

impl<F: Float + Trig + FromPrimitive> Default for ScanlineHachureFiller<F> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod test {
    use euclid::point2;

    use crate::geometry::Line;

    #[test]
    fn straight_hachure_lines() {
        let mut input = vec![vec![
            point2(0.0, 0.0),
            point2(0.0, 1.0),
            point2(1.0, 1.0),
            point2(1.0, 0.0),
        ]];
        let expected = vec![
            Line::from(&[point2(0.0, 0.0), point2(1.0, 0.0)]),
            Line::from(&[
                point2(0.0, 0.10000000149011612),
                point2(1.0, 0.10000000149011612),
            ]),
            Line::from(&[
                point2(0.0, 0.20000000298023224),
                point2(1.0, 0.20000000298023224),
            ]),
            Line::from(&[
                point2(0.0, 0.30000000447034836),
                point2(1.0, 0.30000000447034836),
            ]),
            Line::from(&[
                point2(0.0, 0.4000000059604645),
                point2(1.0, 0.4000000059604645),
            ]),
            Line::from(&[
                point2(0.0, 0.5000000074505806),
                point2(1.0, 0.5000000074505806),
            ]),
            Line::from(&[
                point2(0.0, 0.6000000089406967),
                point2(1.0, 0.6000000089406967),
            ]),
            Line::from(&[
                point2(0.0, 0.7000000104308128),
                point2(1.0, 0.7000000104308128),
            ]),
            Line::from(&[
                point2(0.0, 0.800000011920929),
                point2(1.0, 0.800000011920929),
            ]),
            Line::from(&[
                point2(0.0, 0.9000000134110451),
                point2(1.0, 0.9000000134110451),
            ]),
        ];
        let result = super::straight_hachure_lines(&mut input, 0.1);
        assert_eq!(expected, result);
    }
}
