use crate::explicit_answers::{Flag, LowerBound, Minimum, Orientation};
use crate::hb::face::FontUnits;

#[derive(Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "PointSize is the unit boundary for fractional typographic points"
  )
)]
struct PointSize(f32);

#[derive(Clone, Copy)]
#[cfg_attr(
  dylint_lib = "explicit067_no_unit_less_quantity",
  expect(
    explicit067_no_unit_less_quantity,
    reason = "The tracking level is a dimensionless interpolation coordinate"
  )
)]
struct TrackingLevel(f32);

use console_core_font_reading::FontData;
use console_core_font_reading::tables::trak::TrackTableEntry;
use console_core_font_reading::types::{BigEndian, Fixed};

use crate::hb::{Shaper, buffer::hb_buffer_t, face::Scale, ot_shape_plan::ShapePlan};

pub fn apply(
  _plan: &ShapePlan,
  face: &Shaper,
  scale: Scale,
  point_size: Option<f32>,
  buffer: &mut hb_buffer_t,
) -> Result<Option<()>, console_core_never::Never> {
  let trak = match face.aat_tables.trak.as_ref() {
    Some(explicit_value) => explicit_value,
    None => return Ok(None),
  };
  let mut ptem = match point_size {
    Some(present) => present,
    None => 0.0,
  };

  match crate::explicit_answers::Maximum::from(ptem <= 0.0) {
    crate::explicit_answers::Maximum::Within => {
      ptem = 12.0;
    }
    crate::explicit_answers::Maximum::Outside => {}
  }

  match Flag::from(matches!(
    buffer.storage,
    crate::hb::buffer::BufferStorage::Positions
  )) {
    Flag::Clear => {
      let Ok(()) = buffer.clear_positions();
    }
    Flag::Set => {}
  }

  let Ok(is_horizontal) = buffer.direction.is_horizontal();
  let advance_to_add = match is_horizontal {
    Orientation::Horizontal => {
      let Ok(explicit_value) =
        scale.scale_x_f(trak.get_h_tracking(PointSize(ptem), TrackingLevel(0.0)));
      explicit_value
    }
    Orientation::Vertical => {
      let Ok(explicit_value) =
        scale.scale_y_f(trak.get_v_tracking(PointSize(ptem), TrackingLevel(0.0)));
      explicit_value
    }
  };

  let Ok(orientation) = buffer.direction.is_horizontal();
  let mut cursor = 0;

  for _group in 0..buffer.len {
    let start = match buffer.take_grapheme(&mut cursor) {
      Ok(Some(range)) => range.start,
      Ok(None) => break,
    };
    let Ok(index) = console_core_number_conversion::index(start);
    let glyph = match buffer.pos.get_mut(index) {
      Some(position) => position,
      None => {
        let Ok(()) = buffer.record_limit(crate::BufferLimit::GlyphIndex);
        return Ok(None);
      }
    };
    let advance = match orientation {
      Orientation::Horizontal => &mut glyph.x_advance,
      Orientation::Vertical => &mut glyph.y_advance,
    };
    *advance = advance.wrapping_add(advance_to_add);
  }

  Ok(Some(()))
}

trait TrakExt {
  fn get_h_tracking(&self, ptem: PointSize, track: TrackingLevel) -> FontUnits;

  fn get_v_tracking(&self, ptem: PointSize, track: TrackingLevel) -> FontUnits;
}

impl TrakExt for console_core_font_reading::tables::trak::Trak<'_> {
  fn get_h_tracking(&self, ptem: PointSize, track: TrackingLevel) -> FontUnits {
    match self.horiz() {
      Ok(value) => Some(value),
      Err(_missing_tracking_data) => None,
    }
    .flatten()
    .map_or(FontUnits(0.0), |t| {
      t.get_tracking(
        {
          let Ok(value) = self.offset_data();
          value
        },
        ptem,
        track,
      )
    })
  }

  fn get_v_tracking(&self, ptem: PointSize, track: TrackingLevel) -> FontUnits {
    match self.vert() {
      Ok(value) => Some(value),
      Err(_missing_tracking_data) => None,
    }
    .flatten()
    .map_or(FontUnits(0.0), |t| {
      t.get_tracking(
        {
          let Ok(value) = self.offset_data();
          value
        },
        ptem,
        track,
      )
    })
  }
}

trait TrackDataExt {
  fn get_tracking(
    &self,
    offset_data: FontData,
    ptem: PointSize,
    track: TrackingLevel,
  ) -> FontUnits;
}

impl TrackDataExt for console_core_font_reading::tables::trak::TrackData<'_> {
  fn get_tracking(
    &self,
    offset_data: FontData,
    ptem: PointSize,
    track: TrackingLevel,
  ) -> FontUnits {
    let sizes = match self.size_table(offset_data) {
      Ok(values) => values,
      Err(_invalid_size_table) => return FontUnits(0.0),
    };
    let Ok(tracks) = self.track_table();
    let (first, last) = match (tracks.first(), tracks.last()) {
      (Some(first), Some(last)) => (first, last),
      _ => return FontUnits(0.0),
    };
    let position = |entry: &TrackTableEntry| {
      let Ok(fixed) = entry.track();
      let Ok(level) = fixed.to_f32();
      level
    };
    let get_value = |entry: &TrackTableEntry| {
      let Ok(count) = console_core_number_conversion::wrapped::<_, u16>(sizes.len());

      match entry.per_size_values(offset_data, count) {
        Ok(values) => entry.get_value(ptem, sizes, values),
        Err(_invalid_values) => FontUnits(0.0),
      }
    };
    let mut left = first;
    let mut right = last;

    for entry in tracks.iter().skip(1) {
      match Flag::from(position(entry) <= track.0) {
        Flag::Set => left = entry,
        Flag::Clear => break,
      }
    }

    for entry in tracks.iter().rev().skip(1) {
      match Flag::from(position(entry) >= track.0) {
        Flag::Set => right = entry,
        Flag::Clear => break,
      }
    }

    let from = position(left);
    let span = position(right) - from;
    let first_value = get_value(left);

    match LowerBound::from(span.abs() < f32::EPSILON) {
      LowerBound::Below => first_value,
      LowerBound::NotBelow => {
        let t = (track.0 - from) / span;
        FontUnits(first_value.0 + t * (get_value(right).0 - first_value.0))
      }
    }
  }
}

trait TrackEntryExt {
  fn get_value(
    &self,
    ptem: PointSize,
    sizes: &[BigEndian<Fixed>],
    values: &[BigEndian<i16>],
  ) -> FontUnits;
}

impl TrackEntryExt for TrackTableEntry {
  fn get_value(
    &self,
    ptem: PointSize,
    sizes: &[BigEndian<Fixed>],
    values: &[BigEndian<i16>],
  ) -> FontUnits {
    let mut samples = sizes.iter().zip(values).map(|(size, value)| {
      let Ok(fixed) = size.get();
      let Ok(points) = fixed.to_f32();
      let Ok(offset) = value.get();
      (points, f32::from(offset))
    });
    let (mut previous, mut offset) = match samples.next() {
      Some(sample) => sample,
      None => return FontUnits(0.0),
    };

    match Minimum::from(previous >= ptem.0) {
      Minimum::Reached => return FontUnits(offset),
      Minimum::NotReached => {}
    }

    for (size, value) in samples {
      match Minimum::from(size >= ptem.0) {
        Minimum::Reached => {
          let span = size - previous;
          return match LowerBound::from(span.abs() < f32::EPSILON) {
            LowerBound::Below => FontUnits((offset + value) * 0.5),
            LowerBound::NotBelow => {
              FontUnits(offset + (ptem.0 - previous) / span * (value - offset))
            }
          };
        }
        Minimum::NotReached => {
          previous = size;
          offset = value;
        }
      }
    }

    FontUnits(offset)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn tracking_interpolates_in_points_and_clamps_to_the_available_sizes() {
    let Ok(small) = Fixed::from_i32(10);
    let Ok(large) = Fixed::from_i32(20);
    let Ok(name_index) = BigEndian::new([0, 0]);
    let entry = TrackTableEntry {
      track: BigEndian::from(Fixed::ZERO),
      name_index,
      offset: BigEndian::from(0u16),
    };
    let sizes = [BigEndian::from(small), BigEndian::from(large)];
    let values = [BigEndian::from(-8i16), BigEndian::from(4i16)];

    for (points, expected) in [(5.0, -8.0_f32), (15.0, -2.0), (25.0, 4.0)] {
      let FontUnits(offset) = entry.get_value(PointSize(points), &sizes, &values);
      assert_eq!(offset.to_bits(), expected.to_bits());
    }

    let FontUnits(empty) = entry.get_value(PointSize(10.0), &sizes, &[]);
    assert_eq!(empty.to_bits(), 0.0_f32.to_bits());
  }
}
