use console_core_never::Never;

pub(crate) fn skrifa_to_tsp_transform(
  t: console_core_font_metrics::color::Transform,
) -> Result<console_core_paths::Transform, Never> {
  console_core_paths::Transform::from_row(t.xx, t.yx, t.xy, t.yy, t.dx, t.dy)
}

pub(crate) fn tsp_to_skrifa_transform(
  t: console_core_paths::Transform,
) -> Result<console_core_font_metrics::color::Transform, Never> {
  Ok(console_core_font_metrics::color::Transform {
    xx: t.sx,
    yx: t.ky,
    xy: t.kx,
    yy: t.sy,
    dx: t.tx,
    dy: t.ty,
  })
}

pub(crate) struct PathCubics<'a> {
  segments: console_core_paths::PathSegmentsIter<'a>,
  previous: console_core_paths::Point,
  subpath_start: console_core_paths::Point,
}

impl<'a> PathCubics<'a> {
  pub(crate) fn new(
    path: &'a console_core_paths::Path,
  ) -> Result<Self, console_core_never::Never> {
    let Ok(segments) = path.segments();
    let Ok(points) = path.points();
    let first = match points.first() {
      Some(point) => *point,
      None => {
        let Ok(zero) = console_core_paths::Point::zero();

        zero
      }
    };

    Ok(Self {
      segments,
      previous: first,
      subpath_start: first,
    })
  }
}

impl Iterator for PathCubics<'_> {
  type Item = kurbo::CubicBez;

  fn next(&mut self) -> Option<Self::Item> {
    for segment in self.segments.by_ref() {
      let Ok(curve) = cubic_segment(&mut self.previous, &mut self.subpath_start, &segment);

      match curve {
        Some(cubic) => return Some(cubic),
        None => {}
      }
    }

    None
  }
}

fn cubic_segment(
  previous: &mut console_core_paths::Point,
  subpath_start: &mut console_core_paths::Point,
  segment: &console_core_paths::PathSegment,
) -> core::result::Result<Option<kurbo::CubicBez>, console_core_never::Never> {
  use console_core_paths::PathSegment;

  let Ok(start) = kurbo_point(*previous);

  match segment {
    PathSegment::MoveTo(point) => {
      *subpath_start = *point;
      *previous = *point;
      Ok(None)
    }
    PathSegment::LineTo(point) => {
      let Ok(end) = kurbo_point(*point);
      let Ok(line) = cubic_line(kurbo::Line::new(start, end));
      let Ok(()) = remember_curve_end(previous, line);

      Ok(Some(line))
    }
    PathSegment::QuadTo(control, point) => {
      let Ok(control_2) = kurbo_point(*control);
      let Ok(end) = kurbo_point(*point);
      let curve = kurbo::QuadBez::new(start, control_2, end).raise();
      let Ok(()) = remember_curve_end(previous, curve);

      Ok(Some(curve))
    }
    PathSegment::CubicTo(first, second, point) => {
      let Ok(first_control) = kurbo_point(*first);
      let Ok(second_control) = kurbo_point(*second);
      let Ok(end) = kurbo_point(*point);
      let curve = kurbo::CubicBez::new(start, first_control, second_control, end);
      let Ok(()) = remember_curve_end(previous, curve);

      Ok(Some(curve))
    }
    PathSegment::Close => {
      let Ok(end) = kurbo_point(*subpath_start);
      let Ok(line) = cubic_line(kurbo::Line::new(start, end));
      let Ok(()) = remember_curve_end(previous, line);

      Ok(Some(line))
    }
  }
}

fn remember_curve_end(
  previous: &mut console_core_paths::Point,
  curve: kurbo::CubicBez,
) -> core::result::Result<(), console_core_never::Never> {
  let Ok(x) = console_core_number_conversion::nearest_f32_from_f64(curve.p3.x);
  let Ok(y) = console_core_number_conversion::nearest_f32_from_f64(curve.p3.y);
  *previous = console_core_paths::Point { x, y };
  Ok(())
}

fn kurbo_point(
  point: console_core_paths::Point,
) -> Result<kurbo::Point, console_core_never::Never> {
  Ok(kurbo::Point::new(f64::from(point.x), f64::from(point.y)))
}

fn cubic_line(line: kurbo::Line) -> Result<kurbo::CubicBez, console_core_never::Never> {
  use kurbo::ParamCurve;

  Ok(kurbo::CubicBez::new(
    line.p0,
    line.eval(0.33),
    line.eval(0.66),
    line.p1,
  ))
}
