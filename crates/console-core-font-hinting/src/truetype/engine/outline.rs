//! Managing outlines.
//!
//! Implements 87 instructions.
//!
//! See <https://learn.microsoft.com/en-us/typography/opentype/spec/tt_instructions#managing-outlines>

use super::{
  super::{
    graphics::{CompatibilityPhase, CoordAxis, GraphicsState},
    zone::{PointAccess, PointDisplacement, PointTouch, ZonePointer},
  },
  Engine, F26Dot6, HintErrorKind, OpResult, math,
};
use crate::Execution;
use console_core_computer_concepts::Equality;
use console_core_never::Never;
use core::cmp::Ordering;

struct RelativeDistance {
  original: F26Dot6,
  target: F26Dot6,
}

impl GraphicsState<'_> {
  fn update_relative_references(&mut self, point: u64, set_reference: u8) -> Result<(), Never> {
    self.rp1 = self.rp0;
    self.rp2 = point;

    match set_reference {
      0 => {}
      _ => self.rp0 = point,
    }

    Ok(())
  }

  fn current_distance(&self, point: u64) -> Result<F26Dot6, HintErrorKind> {
    let Ok(points) = self.zp1();
    let current = points.point(point)?;
    let Ok(references) = self.zp0();
    let reference = references.point(self.rp0)?;
    let Ok(distance) = self.project(current, reference);

    Ok(distance)
  }

  fn original_distance(&self, point: u64) -> Result<F26Dot6, HintErrorKind> {
    let Ok(points) = self.zp1();
    let original = points.original(point)?;
    let Ok(references) = self.zp0();
    let reference = references.original(self.rp0)?;
    let Ok(distance) = self.dual_project(original, reference);

    Ok(distance)
  }

  fn direct_distance(&self, point: u64) -> Result<F26Dot6, HintErrorKind> {
    match (self.zp0, self.zp1) {
      (ZonePointer::Twilight, _) | (ZonePointer::Glyph, ZonePointer::Twilight) => {
        self.original_distance(point)
      }
      (ZonePointer::Glyph, ZonePointer::Glyph) => {
        let Ok(points) = self.zp1();
        let Ok(original) = points.unscaled(point);
        let Ok(references) = self.zp0();
        let Ok(reference) = references.unscaled(self.rp0);
        let Ok(unscaled) = self.dual_project_unscaled(original, reference);
        let Ok(scale) = self.unscaled_to_pixels();
        let Ok(bits) = math::mul(math::Product {
          left: unscaled,
          right: scale,
        });
        let Ok(distance) = F26Dot6::from_bits(bits);

        Ok(distance)
      }
    }
  }

  fn signed_width(&self, distance: F26Dot6) -> Result<F26Dot6, Never> {
    Ok(match distance.cmp(&F26Dot6::ZERO) {
      Ordering::Less => -self.single_width,
      Ordering::Greater | Ordering::Equal => self.single_width,
    })
  }

  fn snap_direct_distance(&self, distance: F26Dot6) -> Result<F26Dot6, Never> {
    let cutin = self.single_width_cutin;

    match cutin.cmp(&F26Dot6::ZERO) {
      Ordering::Less | Ordering::Equal => return Ok(distance),
      Ordering::Greater => {}
    }

    match distance.cmp(&(self.single_width + cutin)) {
      Ordering::Greater | Ordering::Equal => Ok(distance),
      Ordering::Less => self.snap_above_lower_limit(distance),
    }
  }

  fn snap_above_lower_limit(&self, distance: F26Dot6) -> Result<F26Dot6, Never> {
    match distance.cmp(&(self.single_width - self.single_width_cutin)) {
      Ordering::Greater => self.signed_width(distance),
      Ordering::Less | Ordering::Equal => Ok(distance),
    }
  }

  fn relative_distance(
    &self,
    opcode: u8,
    distances: RelativeDistance,
  ) -> Result<F26Dot6, HintErrorKind> {
    let rounded = match opcode & 4 {
      0 => distances.target,
      _ => self.round(distances.target)?,
    };

    Ok(match opcode & 8 {
      0 => rounded,
      _ => {
        let Ok(minimum) = self.enforce_minimum_distance(rounded, distances);

        minimum
      }
    })
  }

  fn enforce_minimum_distance(
    &self,
    rounded: F26Dot6,
    distances: RelativeDistance,
  ) -> Result<F26Dot6, Never> {
    Ok(match distances.original.cmp(&F26Dot6::ZERO) {
      Ordering::Less => rounded.min(-self.min_distance),
      Ordering::Equal | Ordering::Greater => rounded.max(self.min_distance),
    })
  }

  fn move_to_distance(&mut self, point: u64, distance: F26Dot6, set_reference: u8) -> OpResult {
    let current = self.current_distance(point)?;
    let Ok(displacement) = distance.wrapping_sub(current);

    self.move_relative(point, displacement, set_reference)
  }

  fn move_relative(&mut self, point: u64, displacement: F26Dot6, set_reference: u8) -> OpResult {
    self.move_point(self.zp1, point, displacement)?;
    let Ok(()) = self.update_relative_references(point, set_reference);

    Ok(())
  }

  fn move_by_stack_distance(
    &mut self,
    point: u64,
    distance: F26Dot6,
    set_reference: u8,
  ) -> OpResult {
    match self.zp1 {
      ZonePointer::Twilight => self.set_twilight_distance(point, distance)?,
      ZonePointer::Glyph => {}
    }

    self.move_to_distance(point, distance, set_reference)
  }

  fn set_twilight_distance(&mut self, point: u64, distance: F26Dot6) -> OpResult {
    let Ok(references) = self.zp0();
    let reference = references.original(self.rp0)?;
    let Ok(points) = self.zp1_mut();
    let current = points.point_mut(point)?;
    *current = reference;
    self.move_original(self.zp1, point, distance)?;
    let Ok(originals) = self.zp1();
    let moved = originals.original(point)?;
    let Ok(targets) = self.zp1_mut();
    let target = targets.point_mut(point)?;
    *target = moved;

    Ok(())
  }

  fn set_twilight_control_value(&mut self, point: u64, distance: F26Dot6) -> OpResult {
    let vector = self.freedom_vector;
    let Ok(bits) = distance.to_bits();
    let Ok(references) = self.zp0();
    let reference = references.original(self.rp0)?;
    let Ok(points) = self.zp1_mut();
    let original = points.original_mut(point)?;
    let Ok(x) = math::mul(math::Product {
      left: bits,
      right: vector.x,
    });
    let Ok(dx) = F26Dot6::from_bits(x);
    original.x = reference.x + dx;
    let Ok(y) = math::mul(math::Product {
      left: bits,
      right: vector.y,
    });
    let Ok(dy) = F26Dot6::from_bits(y);
    original.y = reference.y + dy;
    let moved = *original;
    let Ok(targets) = self.zp1_mut();
    let target = targets.point_mut(point)?;
    *target = moved;

    Ok(())
  }

  fn control_value_target(
    &self,
    opcode: u8,
    distances: &RelativeDistance,
  ) -> Result<F26Dot6, Never> {
    let Ok(original_bits) = distances.original.to_bits();
    let Ok(cvt_bits) = distances.target.to_bits();

    let target = match (self.auto_flip, (original_bits ^ cvt_bits) < 0) {
      (crate::AutomaticFlip::Enabled, true) => -distances.target,
      (crate::AutomaticFlip::Enabled, false) | (crate::AutomaticFlip::Disabled, _) => {
        distances.target
      }
    };

    match (opcode & 4, self.zp0 == self.zp1) {
      (0, _) | (_, false) => Ok(target),
      (_, true) => self.apply_control_value_cutin(RelativeDistance {
        original: distances.original,
        target,
      }),
    }
  }

  fn apply_control_value_cutin(&self, distances: RelativeDistance) -> Result<F26Dot6, Never> {
    let Ok(difference) = distances.target.wrapping_sub(distances.original);
    let Ok(delta) = difference.abs();

    Ok(match delta.cmp(&self.control_value_cutin) {
      Ordering::Greater => distances.original,
      Ordering::Less | Ordering::Equal => distances.target,
    })
  }

  fn move_by_control_value(&mut self, point: u64, target: F26Dot6, opcode: u8) -> OpResult {
    match self.zp1 {
      ZonePointer::Twilight => self.set_twilight_control_value(point, target)?,
      ZonePointer::Glyph => {}
    }

    let original = self.original_distance(point)?;
    let current = self.current_distance(point)?;

    let Ok(adjusted) = self.control_value_target(opcode, &RelativeDistance { original, target });

    self.move_controlled_point(
      point,
      current,
      opcode,
      RelativeDistance {
        original,
        target: adjusted,
      },
    )
  }

  fn move_controlled_point(
    &mut self,
    point: u64,
    current: F26Dot6,
    opcode: u8,
    distances: RelativeDistance,
  ) -> OpResult {
    let distance = self.relative_distance(opcode, distances)?;
    let Ok(displacement) = distance.wrapping_sub(current);

    self.move_relative(point, displacement, opcode & 16)
  }
}

impl Engine<'_> {
  pub(super) fn op_flippt(&mut self) -> OpResult {
    let count = {
      let Ok(value) =
        console_core_number_conversion::wrapped::<_, u64>(self.graphics.loop_counter);
      value
    };
    self.graphics.loop_counter = 1;

    let Ok(phase) = self.graphics.compatibility_phase();

    match phase {
      CompatibilityPhase::AfterInterpolation => {
        for _ in 0..count {
          self.value_stack.pop()?;
        }

        return Ok(());
      }
      CompatibilityPhase::Disabled | CompatibilityPhase::BeforeInterpolation => {}
    }

    self.op_flippt_zone_mut(count)
  }

  fn op_flippt_zone_mut(&mut self, count: u64) -> OpResult {
    let Ok(zone) = self.graphics.zone_mut(ZonePointer::Glyph);

    for _ in 0..count {
      let p = self.value_stack.pop_index()?;
      zone.flip_on_curve(p)?;
    }

    Ok(())
  }

  pub(super) fn op_fliprgon(&mut self) -> OpResult {
    self.set_on_curve_for_range(crate::CurveKind::On)
  }

  pub(super) fn op_fliprgoff(&mut self) -> OpResult {
    self.set_on_curve_for_range(crate::CurveKind::Off)
  }

  pub(super) fn op_shp(&mut self, opcode: u8) -> OpResult {
    let gs = &mut self.graphics;
    let PointDisplacement { dx, dy, .. } = gs.point_displacement(opcode)?;
    let count = gs.loop_counter;
    gs.loop_counter = 1;

    for _ in 0..count {
      let p = self.value_stack.pop_index()?;
      gs.move_zp2_point(p, dx, dy, crate::truetype::graphics::Touch::Mark)?;
    }

    Ok(())
  }

  pub(super) fn op_shc(&mut self, opcode: u8) -> OpResult {
    let gs = &mut self.graphics;
    let contour_ix = self.value_stack.pop_index()?;

    match gs.is_pedantic {
      crate::Pedantry::Strict => {}
      crate::Pedantry::Lenient => {
        let Ok(zone) = gs.zp2();
        let Ok(contour_count) = console_core_number_conversion::fixed_index(zone.contours.len());

        match contour_ix.cmp(&contour_count) {
          Ordering::Equal | Ordering::Greater => return Ok(()),
          Ordering::Less => {}
        }
      }
    }

    let (point_disp, start) = Self::op_shc_point_disp(opcode, gs, contour_ix)?;
    let Ok(end) = console_core_number_conversion::fitted::<_, u64>(match gs.zp2 {
      ZonePointer::Twilight => {
        let Ok(value) = gs.zp2();
        value
      }
      .points
      .len(),
      ZonePointer::Glyph => {
        let Ok(value) = console_core_number_conversion::index(u64::wrapping_add(
          {
            let Ok(value) = console_core_number_conversion::wrapped::<_, u64>({
              {
                let Ok(value) = gs.zp2();
                value
              }
              .contour(contour_ix)?
            });
            value
          },
          1,
        ));
        value
      }
    });

    for i in start..({
      let Ok(value) = console_core_number_conversion::fitted::<_, u64>(end);
      value
    }) {
      match (
        Equality::from(point_disp.zone == gs.zp2),
        i.cmp(&point_disp.point_ix),
      ) {
        (Equality::Equal, Ordering::Equal) => {}
        _ => {
          gs.move_zp2_point(
            i,
            point_disp.dx,
            point_disp.dy,
            crate::truetype::graphics::Touch::Mark,
          )?;
        }
      }
    }

    Ok(())
  }

  fn op_shc_point_disp(
    opcode: u8,
    gs: &mut GraphicsState<'_>,
    contour_ix: u64,
  ) -> Result<(PointDisplacement, u64), HintErrorKind> {
    let point_disp = gs.point_displacement(opcode)?;
    let start = match contour_ix {
      0 => 0,
      _ => u64::wrapping_add(
        {
          let Ok(value) = console_core_number_conversion::wrapped::<_, u64>({
            {
              let Ok(value) = gs.zp2();
              value
            }
            .contour(u64::wrapping_sub(contour_ix, 1))?
          });
          value
        },
        1,
      ),
    };
    Ok((point_disp, start))
  }

  pub(super) fn op_shz(&mut self, opcode: u8) -> OpResult {
    let zone_index = self.value_stack.pop()?;
    let _validated_zone = ZonePointer::try_from(zone_index)?;
    let gs = &mut self.graphics;
    let (point_disp, end) = Self::op_shz_point_disp(opcode, gs)?;

    Self::op_shz_with_point_disp(gs, &point_disp, end)
  }

  fn op_shz_point_disp(
    opcode: u8,
    gs: &mut GraphicsState<'_>,
  ) -> Result<(PointDisplacement, u64), HintErrorKind> {
    let point_disp = gs.point_displacement(opcode)?;
    let Ok(zp2) = gs.zp2();
    let end = match gs.zp2 {
      ZonePointer::Twilight => {
        let Ok(point_count) = console_core_number_conversion::fitted::<_, u64>(zp2.points.len());
        point_count
      }
      ZonePointer::Glyph => match zp2.contours.last() {
        Some(&last_point) => u64::from(last_point).wrapping_add(1),
        None => 0,
      },
    };
    Ok((point_disp, end))
  }

  fn op_shz_with_point_disp(
    gs: &mut GraphicsState<'_>,
    point_disp: &PointDisplacement,
    end: u64,
  ) -> OpResult {
    let Ok(native_reference) = console_core_number_conversion::index(point_disp.point_ix);
    let Ok(reference) = console_core_number_conversion::fixed_index(native_reference);
    let same_zone = Equality::from(point_disp.zone == gs.zp2);

    for i in 0..end {
      match (same_zone, i.cmp(&reference)) {
        (Equality::Equal, Ordering::Equal) => {}
        _ => {
          gs.move_zp2_point(
            i,
            point_disp.dx,
            point_disp.dy,
            crate::truetype::graphics::Touch::Retain,
          )?;
        }
      }
    }

    Ok(())
  }

  pub(super) fn op_shpix(&mut self) -> OpResult {
    let gs = &mut self.graphics;
    let in_twilight = [gs.zp0, gs.zp1, gs.zp2].contains(&ZonePointer::Twilight);
    let amount = self.value_stack.pop()?;
    let Ok(dx) = F26Dot6::from_bits({
      let Ok(math_result_1) = math::mul14(math::Product {
        left: amount,
        right: gs.freedom_vector.x,
      });
      math_result_1
    });
    let Ok(dy) = F26Dot6::from_bits({
      let Ok(math_result_2) = math::mul14(math::Product {
        left: amount,
        right: gs.freedom_vector.y,
      });
      math_result_2
    });
    let count = gs.loop_counter;
    gs.loop_counter = 1;
    let Ok(phase) = gs.compatibility_phase();

    let composite_vertical = matches!(
      (gs.glyph_kind, gs.freedom_vector.y),
      (crate::GlyphKind::Composite, ..=-1 | 1..)
    );

    for _ in 0..count {
      let point = self.value_stack.pop_index()?;
      let movement = match (phase, in_twilight, composite_vertical) {
        (CompatibilityPhase::Disabled, _, _)
        | (_, true, _)
        | (CompatibilityPhase::BeforeInterpolation, false, true) => Execution::Enabled,
        (CompatibilityPhase::AfterInterpolation, false, _) => Execution::Disabled,
        (CompatibilityPhase::BeforeInterpolation, false, false) => {
          let Ok(zone) = gs.zp2();
          let touch = zone.point_touch(point, CoordAxis::Y)?;

          match touch {
            PointTouch::Touched => Execution::Enabled,
            PointTouch::Untouched => Execution::Disabled,
          }
        }
      };

      match movement {
        Execution::Enabled => {
          gs.move_zp2_point(point, dx, dy, crate::truetype::graphics::Touch::Mark)?
        }
        Execution::Disabled => {}
      }
    }

    Ok(())
  }

  pub(super) fn op_msirp(&mut self, opcode: u8) -> OpResult {
    let distance = self.value_stack.pop_f26dot6()?;
    let point = self.value_stack.pop_index()?;
    let gs = &mut self.graphics;
    let Ok(access) = gs.point_access([(gs.zp1, point), (gs.zp0, gs.rp0)]);

    match access {
      PointAccess::SkipOutOfBounds => Ok(()),
      PointAccess::Check => gs.move_by_stack_distance(point, distance, opcode & 1),
    }
  }

  pub(super) fn op_mdap(&mut self, opcode: u8) -> OpResult {
    let gs = &mut self.graphics;
    let p = self.value_stack.pop_index()?;

    let Ok(access) = gs.point_access([(gs.zp0, p)]);

    match access {
      PointAccess::SkipOutOfBounds => {
        gs.rp0 = p;
        gs.rp1 = p;
        return Ok(());
      }
      PointAccess::Check => {}
    }

    let distance = Self::op_mdap_distance(opcode, gs, p)?;
    gs.move_point(gs.zp0, p, distance)?;
    gs.rp0 = p;
    gs.rp1 = p;
    Ok(())
  }

  fn op_mdap_distance(
    opcode: u8,
    gs: &mut GraphicsState<'_>,
    p: u64,
  ) -> Result<F26Dot6, HintErrorKind> {
    Ok(match opcode & 1 {
      0 => F26Dot6::ZERO,
      _ => {
        let Ok(cur_dist) = gs.project(
          {
            {
              let Ok(value) = gs.zp0();
              value
            }
            .point(p)?
          },
          Default::default(),
        );
        let rounded = gs.round(cur_dist)?;

        {
          let Ok(distance) = rounded.wrapping_sub(cur_dist);
          distance
        }
      }
    })
  }

  pub(super) fn op_miap(&mut self, opcode: u8) -> OpResult {
    let gs = &mut self.graphics;
    let cvt_entry = self.value_stack.pop_index()?;
    let point_ix = self.value_stack.pop_index()?;
    let mut distance = self.cvt.get(cvt_entry)?;

    match gs.zp0 {
      ZonePointer::Twilight => {
        let fv = gs.freedom_vector;
        let Ok(z) = gs.zp0_mut();
        let original_point = z.original_mut(point_ix)?;
        original_point.x = {
          let Ok(value) = F26Dot6::from_bits({
            let Ok(math_result_3) = math::mul14(math::Product {
              left: {
                let Ok(value) = distance.to_bits();
                value
              },
              right: fv.x,
            });
            math_result_3
          });
          value
        };
        original_point.y = {
          let Ok(value) = F26Dot6::from_bits({
            let Ok(math_result_4) = math::mul14(math::Product {
              left: {
                let Ok(value) = distance.to_bits();
                value
              },
              right: fv.y,
            });
            math_result_4
          });
          value
        };
        *{ z.point_mut(point_ix)? } = *original_point;
      }
      ZonePointer::Glyph => {}
    }

    let Ok(original_distance) = gs.project(
      {
        {
          let Ok(value) = gs.zp0();
          value
        }
        .point(point_ix)?
      },
      Default::default(),
    );

    match Equality::from((opcode & 1) == 0) {
      Equality::Unequal => {
        let rounded = Self::op_miap_rounded(gs, &mut distance, original_distance)?;
        distance = rounded;
      }
      Equality::Equal => {}
    }

    gs.move_point(gs.zp0, point_ix, {
      let Ok(value) = distance.wrapping_sub(original_distance);
      value
    })?;
    gs.rp0 = point_ix;
    gs.rp1 = point_ix;
    Ok(())
  }

  fn op_miap_rounded(
    gs: &mut GraphicsState<'_>,
    distance: &mut F26Dot6,
    original_distance: F26Dot6,
  ) -> Result<F26Dot6, HintErrorKind> {
    let delta = {
      let Ok(value) = distance.wrapping_sub(original_distance);
      value
    }
    .abs();

    match ::core::cmp::PartialOrd::partial_cmp(
      &({
        let Ok(value) = delta;
        value
      }),
      &(gs.control_value_cutin),
    ) {
      Some(::core::cmp::Ordering::Greater) => {
        *distance = original_distance;
      }
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {}
    }

    gs.round(*distance)
  }

  pub(super) fn op_mdrp(&mut self, opcode: u8) -> OpResult {
    let point = self.value_stack.pop_index()?;
    let gs = &mut self.graphics;
    let Ok(access) = gs.point_access([(gs.zp1, point), (gs.zp0, gs.rp0)]);

    match access {
      PointAccess::SkipOutOfBounds => {
        let Ok(()) = gs.update_relative_references(point, opcode & 16);

        Ok(())
      }
      PointAccess::Check => {
        let measured = gs.direct_distance(point)?;
        let Ok(original) = gs.snap_direct_distance(measured);
        let distance = gs.relative_distance(
          opcode,
          RelativeDistance {
            original,
            target: original,
          },
        )?;

        gs.move_to_distance(point, distance, opcode & 16)
      }
    }
  }

  pub(super) fn op_mirp(&mut self, opcode: u8) -> OpResult {
    let operand = self.value_stack.pop()?;
    let Ok(index) = console_core_number_conversion::wrapped::<_, u64>(operand.wrapping_add(1));
    let point = self.value_stack.pop_index()?;
    let Ok(length) = self.cvt.len();
    let gs = &mut self.graphics;
    let Ok(access) = gs.point_access([(gs.zp1, point), (gs.zp0, gs.rp0)]);

    match (access, gs.is_pedantic, index.cmp(&length)) {
      (PointAccess::SkipOutOfBounds, _, _)
      | (PointAccess::Check, crate::Pedantry::Lenient, Ordering::Greater) => {
        let Ok(()) = gs.update_relative_references(point, opcode & 16);

        return Ok(());
      }
      (PointAccess::Check, crate::Pedantry::Lenient, Ordering::Less | Ordering::Equal)
      | (PointAccess::Check, crate::Pedantry::Strict, _) => {}
    }

    let distance = self.control_value_distance(index)?;

    self.graphics.move_by_control_value(point, distance, opcode)
  }

  fn control_value_distance(&self, index: u64) -> Result<F26Dot6, HintErrorKind> {
    let distance = match index {
      0 => F26Dot6::ZERO,
      _ => self.cvt.get(index.wrapping_sub(1))?,
    };

    let gs = &self.graphics;
    let Ok(delta) = distance.wrapping_sub(gs.single_width);
    let Ok(difference) = delta.abs();

    match difference.cmp(&gs.single_width_cutin) {
      Ordering::Less => {
        let Ok(width) = gs.signed_width(distance);

        Ok(width)
      }
      Ordering::Equal | Ordering::Greater => Ok(distance),
    }
  }

  pub(super) fn op_alignrp(&mut self) -> OpResult {
    let gs = &mut self.graphics;
    let count = gs.loop_counter;
    gs.loop_counter = 1;

    for _ in 0..count {
      let p = self.value_stack.pop_index()?;
      let distance = gs.current_distance(p)?;
      gs.move_point(gs.zp1, p, -distance)?;
    }

    Ok(())
  }

  pub(super) fn op_isect(&mut self) -> OpResult {
    let gs = &mut self.graphics;
    let b1 = self.value_stack.pop_index()?;
    let b0 = self.value_stack.pop_index()?;
    let a1 = self.value_stack.pop_index()?;
    let a0 = self.value_stack.pop_index()?;
    let point_ix = self.value_stack.pop_index()?;
    let Ok(zone) = gs.zp1();
    let pa0 = zone.point_bits(a0)?;
    let pa1 = zone.point_bits(a1)?;
    let Ok(zone_2) = gs.zp0();
    let pb0 = zone_2.point_bits(b0)?;
    let pb1 = zone_2.point_bits(b1)?;
    let dbx = i32::wrapping_sub(pb1.x, pb0.x);
    let dby = i32::wrapping_sub(pb1.y, pb0.y);
    let dax = i32::wrapping_sub(pa1.x, pa0.x);
    let day = i32::wrapping_sub(pa1.y, pa0.y);
    let dx = i32::wrapping_sub(pb0.x, pa0.x);
    let dy = i32::wrapping_sub(pb0.y, pa0.y);
    let discriminant = i32::wrapping_add(
      {
        let Ok(intersection_product_1) = math::mul_div(math::ProductRatio {
          value: dax,
          multiplier: dby.wrapping_neg(),
          divisor: 0x40,
        });
        intersection_product_1
      },
      {
        let Ok(intersection_product_2) = math::mul_div(math::ProductRatio {
          value: day,
          multiplier: dbx,
          divisor: 0x40,
        });
        intersection_product_2
      },
    );
    let dotproduct = i32::wrapping_add(
      {
        let Ok(intersection_product_3) = math::mul_div(math::ProductRatio {
          value: dax,
          multiplier: dbx,
          divisor: 0x40,
        });
        intersection_product_3
      },
      {
        let Ok(intersection_product_4) = math::mul_div(math::ProductRatio {
          value: day,
          multiplier: dby,
          divisor: 0x40,
        });
        intersection_product_4
      },
    );

    match ::core::cmp::PartialOrd::partial_cmp(
      &(discriminant.wrapping_abs().wrapping_mul(19)),
      &(dotproduct.abs()),
    ) {
      Some(::core::cmp::Ordering::Greater) => {
        let v = i32::wrapping_add(
          {
            let Ok(intersection_product_5) = math::mul_div(math::ProductRatio {
              value: dx,
              multiplier: dby.wrapping_neg(),
              divisor: 0x40,
            });
            intersection_product_5
          },
          {
            let Ok(intersection_product_6) = math::mul_div(math::ProductRatio {
              value: dy,
              multiplier: dbx,
              divisor: 0x40,
            });
            intersection_product_6
          },
        );
        let Ok(x) = math::mul_div(math::ProductRatio {
          value: v,
          multiplier: dax,
          divisor: discriminant,
        });
        let Ok(y) = math::mul_div(math::ProductRatio {
          value: v,
          multiplier: day,
          divisor: discriminant,
        });
        let point = {
          let Ok(value) = gs.zp2_mut();
          value
        }
        .point_mut(point_ix)?;
        point.x = {
          let Ok(value) = F26Dot6::from_bits(i32::wrapping_add(pa0.x, x));
          value
        };
        point.y = {
          let Ok(value) = F26Dot6::from_bits(i32::wrapping_add(pa0.y, y));
          value
        };
      }
      Some(::core::cmp::Ordering::Less | ::core::cmp::Ordering::Equal) | None => {
        let point = {
          let Ok(value) = gs.zp2_mut();
          value
        }
        .point_mut(point_ix)?;
        point.x = {
          let Ok(value) = F26Dot6::from_bits(i32::wrapping_div(
            i32::wrapping_add(
              i32::wrapping_add(i32::wrapping_add(pa0.x, pa1.x), pb0.x),
              pb1.x,
            ),
            4,
          ));
          value
        };
        point.y = {
          let Ok(value) = F26Dot6::from_bits(i32::wrapping_div(
            i32::wrapping_add(
              i32::wrapping_add(i32::wrapping_add(pa0.y, pa1.y), pb0.y),
              pb1.y,
            ),
            4,
          ));
          value
        };
      }
    }

    {
      let Ok(value) = gs.zp2_mut();
      value
    }
    .touch(point_ix, CoordAxis::Both)?;
    Ok(())
  }

  pub(super) fn op_alignpts(&mut self) -> OpResult {
    let p2 = self.value_stack.pop_index()?;
    self.op_alignpts_pop_index(p2)
  }

  fn op_alignpts_pop_index(&mut self, p2: u64) -> OpResult {
    let p1 = self.value_stack.pop_index()?;
    let gs = &mut self.graphics;
    let Ok(distance) = F26Dot6::from_bits(i32::wrapping_div(
      {
        let Ok(value) = {
          let Ok(value) = gs.project(
            {
              {
                let Ok(value) = gs.zp0();
                value
              }
              .point(p2)?
            },
            {
              {
                let Ok(value) = gs.zp1();
                value
              }
              .point(p1)?
            },
          );
          value
        }
        .to_bits();
        value
      },
      2,
    ));
    gs.move_point(gs.zp1, p1, distance)?;
    gs.move_point(gs.zp0, p2, -(distance))?;
    Ok(())
  }

  pub(super) fn op_ip(&mut self) -> OpResult {
    let gs = &mut self.graphics;
    let count = gs.loop_counter;
    gs.loop_counter = 1;

    let Ok(access) = gs.point_access([(gs.zp0, gs.rp1), (gs.zp1, gs.rp2)]);

    match access {
      PointAccess::SkipOutOfBounds => {
        return Ok(());
      }
      PointAccess::Check => {}
    }

    let in_twilight = [gs.zp0, gs.zp1, gs.zp2].contains(&ZonePointer::Twilight);
    let orus_base = match TwilightZone::from(in_twilight) {
      TwilightZone::Selected => {
        let Ok(value) = gs.zp0();
        value
      }
      .original(gs.rp1)?,
      TwilightZone::Unselected => {
        let Ok(value) = {
          let Ok(value) = {
            let Ok(value) = gs.zp0();
            value
          }
          .unscaled(gs.rp1);
          value
        }
        .map(|bits| {
          let Ok(coordinate) = F26Dot6::from_bits(bits);
          coordinate
        });
        value
      }
    };
    let cur_base = {
      let Ok(value) = gs.zp0();
      value
    }
    .point(gs.rp1)?;
    let old_range = match TwilightZone::from(in_twilight) {
      TwilightZone::Selected => {
        let Ok(value) = gs.dual_project(
          {
            {
              let Ok(value) = gs.zp1();
              value
            }
            .original(gs.rp2)?
          },
          orus_base,
        );
        value
      }
      TwilightZone::Unselected => {
        let Ok(value) = gs.dual_project(
          {
            let Ok(value) = {
              let Ok(value) = {
                let Ok(value) = gs.zp1();
                value
              }
              .unscaled(gs.rp2);
              value
            }
            .map(|bits| {
              let Ok(coordinate) = F26Dot6::from_bits(bits);
              coordinate
            });
            value
          },
          orus_base,
        );
        value
      }
    };
    let Ok(cur_range) = gs.project(
      {
        {
          let Ok(value) = gs.zp1();
          value
        }
        .point(gs.rp2)?
      },
      cur_base,
    );

    for _ in 0..count {
      let point = self.value_stack.pop_index()?;

      let Ok(point_access) = gs.point_access([(gs.zp2, point)]);

      match point_access {
        PointAccess::SkipOutOfBounds => {
          continue;
        }
        PointAccess::Check => {}
      }

      let Ok(zone) = gs.zp2();
      let original_point = match TwilightZone::from(in_twilight) {
        TwilightZone::Selected => zone.original(point)?,
        TwilightZone::Unselected => {
          let Ok(unscaled) = zone.unscaled(point);
          let Ok(fixed) = unscaled.map(|bits| {
            let Ok(coordinate) = F26Dot6::from_bits(bits);
            coordinate
          });
          fixed
        }
      };
      let current_point = zone.point(point)?;
      let Ok(original_distance) = gs.dual_project(original_point, orus_base);
      let Ok(cur_distance) = gs.project(current_point, cur_base);

      let Ok(new_distance) = Self::op_ip_new_distance(old_range, cur_range, original_distance);
      gs.move_point(gs.zp2, point, {
        let Ok(value) = new_distance.wrapping_sub(cur_distance);
        value
      })?;
    }

    Ok(())
  }

  fn op_ip_new_distance(
    old_range: F26Dot6,
    cur_range: F26Dot6,
    original_distance: F26Dot6,
  ) -> Result<F26Dot6, Never> {
    Ok(
      match (
        original_distance == F26Dot6::ZERO,
        old_range == F26Dot6::ZERO,
      ) {
        (true, _) => F26Dot6::ZERO,
        (false, true) => original_distance,
        (false, false) => {
          let Ok(value) = original_distance.to_bits();
          let Ok(multiplier) = cur_range.to_bits();
          let Ok(divisor) = old_range.to_bits();
          let Ok(bits) = math::mul_div(math::ProductRatio {
            value,
            multiplier,
            divisor,
          });
          let Ok(distance) = F26Dot6::from_bits(bits);
          distance
        }
      },
    )
  }

  pub(super) fn op_iup(&mut self, opcode: u8) -> OpResult {
    let gs = &mut self.graphics;
    let axis = match opcode & 1 {
      0 => CoordAxis::Y,
      _ => CoordAxis::X,
    };
    let Ok(phase) = gs.compatibility_phase();

    match (phase, axis) {
      (CompatibilityPhase::Disabled, _) => {}
      (_, CoordAxis::X) => gs.did_iup_x = crate::InterpolationProgress::Applied,
      (_, CoordAxis::Y | CoordAxis::Both) => gs.did_iup_y = crate::InterpolationProgress::Applied,
    }

    Self::op_iup_with_phase(gs, axis, phase)
  }

  fn op_iup_with_phase(
    gs: &mut GraphicsState<'_>,
    axis: CoordAxis,
    phase: CompatibilityPhase,
  ) -> OpResult {
    match phase {
      CompatibilityPhase::AfterInterpolation => {}
      CompatibilityPhase::Disabled | CompatibilityPhase::BeforeInterpolation => {
        let Ok(glyph) = gs.zone_mut(ZonePointer::Glyph);
        glyph.iup(axis)?;
      }
    }

    Ok(())
  }

  pub(super) fn op_utp(&mut self) -> OpResult {
    let p = self.value_stack.pop_index()?;
    let coord_axis = match (
      self.graphics.freedom_vector.x != 0,
      self.graphics.freedom_vector.y != 0,
    ) {
      (true, true) => Some(CoordAxis::Both),
      (true, false) => Some(CoordAxis::X),
      (false, true) => Some(CoordAxis::Y),
      (false, false) => None,
    };

    self.op_utp_with_coord_axis(p, coord_axis)
  }

  fn op_utp_with_coord_axis(&mut self, p: u64, coord_axis: Option<CoordAxis>) -> OpResult {
    match coord_axis {
      Some(coord_axis_2) => {
        {
          let Ok(value) = self.graphics.zp0_mut();
          value
        }
        .untouch(p, coord_axis_2)?;
      }
      None => {}
    }

    Ok(())
  }

  fn set_on_curve_for_range(&mut self, curve: crate::CurveKind) -> OpResult {
    let high_point = self.value_stack.pop_index()?;
    let low_point = self.value_stack.pop_index()?;

    let high_point_2 = high_point
      .checked_add(1)
      .ok_or(HintErrorKind::InvalidPointIndex(high_point))?;

    let Ok(phase) = self.graphics.compatibility_phase();

    match phase {
      CompatibilityPhase::AfterInterpolation => {
        return Ok(());
      }
      CompatibilityPhase::Disabled | CompatibilityPhase::BeforeInterpolation => {}
    }

    {
      let Ok(value) = self.graphics.zone_mut(ZonePointer::Glyph);
      value
    }
    .set_on_curve(low_point..high_point_2, curve)
  }
}

enum TwilightZone {
  Selected,
  Unselected,
}

impl ::core::convert::From<bool> for TwilightZone {
  fn from(selected: bool) -> Self {
    match selected {
      true => Self::Selected,
      false => Self::Unselected,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{super::MockEngine, CoordAxis, Engine, ZonePointer, math};
  use console_core_font_reading::{
    tables::glyf::{PointMarker, bytecode::Opcode},
    types::{F26Dot6, Point},
  };

  #[test]
  fn flip_point() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();

    let count = 5;

    engine.value_stack.push(count).required()?;
    engine.op_sloop().required()?;

    for i in (1..=9).step_by(2) {
      engine.value_stack.push(i).required()?;
    }

    assert_eq!(
      engine.value_stack.len(),
      Ok({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(count);
        migrated_value
      })
    );

    engine.op_flippt().required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    flip_point_with_glyph_zone(glyph_zone)
  }

  #[cfg(test)]
  fn flip_point_with_glyph_zone(
    glyph_zone: &crate::truetype::zone::Zone<'_>,
  ) -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let flags = &glyph_zone.flags;

    for (i, flag) in { flags.get(..10).required()? }.iter().enumerate() {
      assert_eq!(
        matches!(
          {
            let Ok(parsed) = flag.curve_membership();
            parsed
          },
          console_core_font_reading::tables::glyf::CurveMembership::OnCurve
        ),
        i & 1 != 0
      );
    }

    Ok(())
  }

  #[test]
  fn state_prevents_flip_point() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();

    let count = 5;

    engine.value_stack.push(count).required()?;
    engine.op_sloop().required()?;

    for i in (1..=9).step_by(2) {
      engine.value_stack.push(i).required()?;
    }

    assert_eq!(
      engine.value_stack.len(),
      Ok({
        let Ok(migrated_value) = console_core_number_conversion::wrapped::<_, u64>(count);
        migrated_value
      })
    );

    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Enabled;
    engine.graphics.did_iup_x = crate::InterpolationProgress::Applied;
    engine.graphics.did_iup_y = crate::InterpolationProgress::Applied;

    engine.op_flippt().required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    check_glyph_zone(glyph_zone)
  }

  #[cfg(test)]
  fn check_glyph_zone(
    glyph_zone: &crate::truetype::zone::Zone<'_>,
  ) -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let flags = &glyph_zone.flags;

    let visible_flags = flags.get(..10).required()?;

    for flag in visible_flags {
      assert!(!matches!(
        {
          let Ok(parsed) = flag.curve_membership();
          parsed
        },
        console_core_font_reading::tables::glyf::CurveMembership::OnCurve
      ));
    }

    Ok(())
  }

  #[test]
  fn flip_range_on_off() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();

    engine.value_stack.push(10).required()?;
    engine.value_stack.push(20).required()?;
    engine.op_fliprgon().required()?;

    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);

    for (i, flag) in glyph_zone.flags.iter().enumerate() {
      assert_eq!(
        matches!(
          {
            let Ok(parsed) = flag.curve_membership();
            parsed
          },
          console_core_font_reading::tables::glyf::CurveMembership::OnCurve
        ),
        (10..=20).contains(&i)
      );
    }

    flip_range_on_off_with_engine(&mut engine)
  }

  #[cfg(test)]
  fn flip_range_on_off_with_engine(
    engine: &mut crate::truetype::engine::Engine<'_>,
  ) -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    engine.value_stack.push(12).required()?;
    engine.value_stack.push(15).required()?;
    engine.op_fliprgoff().required()?;

    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);

    for (i, flag) in glyph_zone_2.flags.iter().enumerate() {
      assert_eq!(
        matches!(
          {
            let Ok(parsed) = flag.curve_membership();
            parsed
          },
          console_core_font_reading::tables::glyf::CurveMembership::OnCurve
        ),
        matches!(i, 10..=11 | 16..=20)
      );
    }

    Ok(())
  }

  #[test]
  fn state_prevents_flip_range_on_off() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();

    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Enabled;
    engine.graphics.did_iup_x = crate::InterpolationProgress::Applied;
    engine.graphics.did_iup_y = crate::InterpolationProgress::Applied;

    engine.value_stack.push(10).required()?;
    engine.value_stack.push(20).required()?;
    engine.op_fliprgon().required()?;

    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);

    for flag in glyph_zone.flags.iter() {
      assert!(!matches!(
        {
          let Ok(parsed) = flag.curve_membership();
          parsed
        },
        console_core_font_reading::tables::glyf::CurveMembership::OnCurve
      ));
    }

    let Ok(glyph_zone_2) = engine.graphics.zone_mut(ZonePointer::Glyph);

    for flag in glyph_zone_2.flags.iter_mut() {
      let Ok(()) = flag.set_on_curve();
    }

    check_engine(&mut engine)
  }

  #[cfg(test)]
  fn check_engine(
    engine: &mut crate::truetype::engine::Engine<'_>,
  ) -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    engine.value_stack.push(12).required()?;
    engine.value_stack.push(15).required()?;
    engine.op_fliprgoff().required()?;

    let Ok(glyph_zone_3) = engine.graphics.zone(ZonePointer::Glyph);

    for flag in glyph_zone_3.flags.iter() {
      assert!(matches!(
        {
          let Ok(parsed) = flag.curve_membership();
          parsed
        },
        console_core_font_reading::tables::glyf::CurveMembership::OnCurve
      ));
    }

    Ok(())
  }

  #[test]
  fn untouch_point() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();

    let Ok(glyph) = engine.graphics.zone_mut(ZonePointer::Glyph);
    let Ok(point_count) = console_core_number_conversion::fitted::<_, u64>(glyph.points.len());

    for index in 0..point_count {
      glyph.touch(index, CoordAxis::Both).required()?;
    }

    let untouch = |interpreter: &mut Engine,
                   point_ix: u64,
                   fx,
                   fy,
                   marker|
     -> Result<(), crate::TestFailure> {
      let Ok(point_index) = console_core_number_conversion::index(point_ix);
      let Ok(zone) = interpreter.graphics.zp0();
      let flag = zone.flags.get(point_index).required()?;
      assert_eq!(
        flag.marker_presence(marker),
        Ok(console_core_font_reading::Presence::Present)
      );

      interpreter.graphics.freedom_vector.x = fx;
      interpreter.graphics.freedom_vector.y = fy;
      let Ok(stack_index) = console_core_number_conversion::wrapped::<_, i32>(point_ix);
      interpreter.value_stack.push(stack_index).required()?;
      interpreter.op_utp().required()?;
      let Ok(updated_zone) = interpreter.graphics.zp0();
      let flag_after = updated_zone.flags.get(point_index).required()?;
      assert_eq!(
        flag_after.marker_presence(marker),
        Ok(console_core_font_reading::Presence::Absent)
      );
      Ok(())
    };

    untouch(&mut engine, 0, 1, 0, PointMarker::TOUCHED_X)?;

    untouch(&mut engine, 1, 0, 1, PointMarker::TOUCHED_Y)?;

    untouch(&mut engine, 2, 1, 1, PointMarker::TOUCHED)?;

    Ok(())
  }

  #[test]
  fn shp() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;
    engine.graphics.zp2 = ZonePointer::Glyph;
    engine.graphics.rp2 = 1;
    let Ok(glyph_zone) = engine.graphics.zone_mut(ZonePointer::Glyph);
    let point = glyph_zone.point_mut(1).required()?;
    point.x = {
      let Ok(value) = F26Dot6::from_bits(132);
      value
    };
    point.y = {
      let Ok(value) = F26Dot6::from_bits(-256);
      value
    };
    engine.value_stack.push(1).required()?;
    engine.op_shp(0).required()?;
    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);
    let point_2 = glyph_zone_2.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point_2.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(136, -254);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn shc() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;
    engine.graphics.zp2 = ZonePointer::Glyph;
    engine.graphics.rp2 = 1;
    let point = (*match &mut engine.graphics.zones {
      [_, element, ..] => element,
    })
    .point_mut(1)
    .required()?;
    point.x = {
      let Ok(value) = F26Dot6::from_bits(132);
      value
    };
    point.y = {
      let Ok(value) = F26Dot6::from_bits(-256);
      value
    };
    engine.value_stack.push(0).required()?;
    engine.op_shc(0).required()?;
    let points = match &engine.graphics.zones {
      [_, element, ..] => element,
    }
    .points
    .iter()
    .map(|p| {
      let Ok(mapped) = p.map(|coordinate| {
        let Ok(bits) = coordinate.to_bits();
        bits
      });
      mapped
    })
    .take(3)
    .collect::<Vec<_>>();
    assert_eq!(
      points,
      &[
        ({
          let Ok(value) = Point::new(4, 2);
          value
        }),
        ({
          let Ok(value) = Point::new(132, -256);
          value
        }),
        ({
          let Ok(value) = Point::new(4, 2);
          value
        }),
      ]
    );

    Ok(())
  }

  #[test]
  fn shz() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;
    engine.graphics.zp2 = ZonePointer::Glyph;
    engine.graphics.rp2 = 1;
    let point = (*match &mut engine.graphics.zones {
      [_, element, ..] => element,
    })
    .point_mut(1)
    .required()?;
    point.x = {
      let Ok(value) = F26Dot6::from_bits(132);
      value
    };
    point.y = {
      let Ok(value) = F26Dot6::from_bits(-256);
      value
    };
    engine.value_stack.push(0).required()?;
    engine.op_shz(0).required()?;
    let points = match &engine.graphics.zones {
      [_, element, ..] => element,
    }
    .points
    .iter()
    .map(|p| {
      let Ok(mapped) = p.map(|coordinate| {
        let Ok(bits) = coordinate.to_bits();
        bits
      });
      mapped
    })
    .take(3)
    .collect::<Vec<_>>();
    assert_eq!(
      points,
      &[
        ({
          let Ok(value) = Point::new(4, 2);
          value
        }),
        ({
          let Ok(value) = Point::new(132, -256);
          value
        }),
        ({
          let Ok(value) = Point::new(4, 2);
          value
        }),
      ]
    );

    Ok(())
  }

  #[test]
  fn shpix() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp2 = ZonePointer::Glyph;
    let Ok(glyph_zone) = engine.graphics.zone_mut(ZonePointer::Glyph);
    let point = glyph_zone.point_mut(1).required()?;
    point.x = {
      let Ok(value) = F26Dot6::from_bits(132);
      value
    };
    point.y = {
      let Ok(value) = F26Dot6::from_bits(-256);
      value
    };

    engine.value_stack.push(1).required()?;

    engine.value_stack.push(42).required()?;
    engine.op_shpix().required()?;
    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);
    let point_2 = glyph_zone_2.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point_2.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(170, -237);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn msirp() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;
    engine.graphics.zp1 = ZonePointer::Glyph;
    let Ok(glyph_zone) = engine.graphics.zone_mut(ZonePointer::Glyph);
    let point = glyph_zone.point_mut(1).required()?;
    point.x = {
      let Ok(value) = F26Dot6::from_bits(132);
      value
    };
    point.y = {
      let Ok(value) = F26Dot6::from_bits(-256);
      value
    };

    let point_2 = msirp_point(&mut engine)?;
    assert_eq!(
      ({
        let Ok(mapped) = point_2.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(91, -277);
        value
      })
    );
    assert_eq!(engine.graphics.rp0, 0);

    engine.value_stack.push(4).required()?;
    engine.value_stack.push(0).required()?;
    engine.op_msirp(1).required()?;
    assert_eq!(engine.graphics.rp0, 4);

    Ok(())
  }

  #[cfg(test)]
  fn msirp_point(
    engine: &mut crate::truetype::engine::Engine<'_>,
  ) -> Result<Point<F26Dot6>, crate::TestFailure> {
    use crate::test_support::Required;

    engine.value_stack.push(1).required()?;

    engine.value_stack.push(-42).required()?;
    engine.op_msirp(0).required()?;
    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);
    glyph_zone_2.point(1).required()
  }

  #[test]
  fn mdap() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;

    engine.set_glyph_point(1, (132, -256))?;
    engine.value_stack.push(1).required()?;
    engine.op_mdap(1).required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    let point = glyph_zone.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(128, -258);
        value
      })
    );

    engine.set_glyph_point(2, (132, -256))?;
    engine.value_stack.push(2).required()?;
    engine.op_mdap(0).required()?;
    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);
    let point_2 = glyph_zone_2.point(2).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point_2.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(132, -256);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn miap() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;

    engine
      .cvt
      .set(1, {
        let Ok(value) = F26Dot6::from_f64(0.75);
        value
      })
      .required()?;

    engine.set_glyph_point(1, (132, -256))?;
    engine.value_stack.push(1).required()?;
    engine.value_stack.push(1).required()?;
    engine.op_miap(1).required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    let point = glyph_zone.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(186, -229);
        value
      })
    );

    engine.set_glyph_point(2, (132, -256))?;
    engine.value_stack.push(2).required()?;
    engine.value_stack.push(1).required()?;
    engine.op_miap(0).required()?;
    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);
    let point_2 = glyph_zone_2.point(2).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point_2.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(171, -236);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn mdrp_rp0() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    engine.graphics.rp0 = 0;

    engine.value_stack.push(1).required()?;
    let Ok(opcode_mdrp00000) = Opcode::MDRP00000.to_byte();
    engine.op_mdrp(opcode_mdrp00000).required()?;
    assert_eq!(engine.graphics.rp0, 0);

    engine.value_stack.push(1).required()?;
    let Ok(opcode_mdrp10000) = Opcode::MDRP10000.to_byte();
    engine.op_mdrp(opcode_mdrp10000).required()?;
    assert_eq!(engine.graphics.rp0, 1);

    Ok(())
  }

  #[test]
  fn mdrp_mindist() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;

    engine.set_glyph_point(1, (132, -256))?;
    engine.value_stack.push(1).required()?;
    let Ok(opcode_mdrp00000) = Opcode::MDRP00000.to_byte();
    engine.op_mdrp(opcode_mdrp00000).required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    let point = glyph_zone.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(128, -258);
        value
      })
    );

    engine.set_glyph_point(2, (132, -256))?;
    engine.value_stack.push(2).required()?;
    let Ok(opcode_mdrp01000) = Opcode::MDRP01000.to_byte();
    engine.op_mdrp(opcode_mdrp01000).required()?;
    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);
    let point_2 = glyph_zone_2.point(2).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point_2.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(186, -229);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn mdrp_round() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;
    engine.op_rthg().required()?;

    engine.set_glyph_point(1, (132, -231))?;
    engine.value_stack.push(1).required()?;
    let Ok(opcode_mdrp00000) = Opcode::MDRP00000.to_byte();
    engine.op_mdrp(opcode_mdrp00000).required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    let point = glyph_zone.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(119, -238);
        value
      })
    );

    engine.set_glyph_point(2, (132, -231))?;
    engine.value_stack.push(2).required()?;
    let Ok(opcode_mdrp00100) = Opcode::MDRP00100.to_byte();
    engine.op_mdrp(opcode_mdrp00100).required()?;
    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);
    let point_2 = glyph_zone_2.point(2).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point_2.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(147, -223);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn mirp_rp0() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    engine.graphics.rp0 = 0;

    engine.value_stack.push(1).required()?;
    engine.value_stack.push(1).required()?;
    let Ok(opcode_mirp00000) = Opcode::MIRP00000.to_byte();
    engine.op_mirp(opcode_mirp00000).required()?;
    assert_eq!(engine.graphics.rp0, 0);

    engine.value_stack.push(1).required()?;
    engine.value_stack.push(1).required()?;
    let Ok(opcode_mirp10000) = Opcode::MIRP10000.to_byte();
    engine.op_mirp(opcode_mirp10000).required()?;
    assert_eq!(engine.graphics.rp0, 1);

    Ok(())
  }

  #[test]
  fn mirp_mindist() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;

    engine
      .cvt
      .set(1, {
        let Ok(value) = F26Dot6::from_f64(0.75);
        value
      })
      .required()?;

    engine.set_glyph_point(1, (132, -256))?;
    engine.value_stack.push(1).required()?;
    engine.value_stack.push(1).required()?;
    let Ok(opcode_mirp00000) = Opcode::MIRP00000.to_byte();
    engine.op_mirp(opcode_mirp00000).required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    let point = glyph_zone.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(171, -236);
        value
      })
    );

    engine.set_glyph_point(2, (132, -256))?;
    engine.value_stack.push(2).required()?;
    engine.value_stack.push(1).required()?;
    let Ok(opcode_mirp01000) = Opcode::MIRP01000.to_byte();
    engine.op_mirp(opcode_mirp01000).required()?;
    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);
    let point_2 = glyph_zone_2.point(2).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point_2.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(186, -229);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn mirp_round() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;

    engine
      .cvt
      .set(1, {
        let Ok(value) = F26Dot6::from_f64(0.75);
        value
      })
      .required()?;
    engine.op_rthg().required()?;

    engine.set_glyph_point(1, (132, -231))?;
    engine.value_stack.push(1).required()?;
    engine.value_stack.push(1).required()?;
    let Ok(opcode_mirp00000) = Opcode::MIRP00000.to_byte();
    engine.op_mirp(opcode_mirp00000).required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    let point = glyph_zone.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(162, -216);
        value
      })
    );

    engine.set_glyph_point(2, (132, -231))?;
    engine.value_stack.push(2).required()?;
    engine.value_stack.push(1).required()?;
    let Ok(opcode_mirp00100) = Opcode::MIRP00100.to_byte();
    engine.op_mirp(opcode_mirp00100).required()?;
    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);
    let point_2 = glyph_zone_2.point(2).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point_2.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(147, -223);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn alignrp() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;
    engine.graphics.zp1 = ZonePointer::Glyph;
    engine.graphics.rp0 = 0;
    engine.set_glyph_point(0, (132, -231))?;
    engine.set_glyph_point(1, (-72, 109))?;
    engine.value_stack.push(1).required()?;
    engine.op_alignrp().required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    let point = glyph_zone.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(-45, 122);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn isect() -> Result<(), crate::TestFailure> {
    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    engine.graphics.zp0 = ZonePointer::Glyph;
    engine.graphics.zp1 = ZonePointer::Glyph;
    engine.graphics.rp0 = 0;

    engine.set_glyph_point(0, (0, 0))?;
    engine.set_glyph_point(1, (100, 100))?;

    engine.set_glyph_point(2, (0, 100))?;
    engine.set_glyph_point(3, (100, 0))?;

    let point = isect_point(&mut engine)?;
    assert_eq!(
      ({
        let Ok(mapped) = point.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(50, 50);
        value
      })
    );

    Ok(())
  }

  #[cfg(test)]
  fn isect_point(
    engine: &mut crate::truetype::engine::Engine<'_>,
  ) -> Result<Point<F26Dot6>, crate::TestFailure> {
    use crate::test_support::Required;

    for ix in [4, 0, 1, 2, 3] {
      engine.value_stack.push(ix).required()?;
    }

    engine.op_isect().required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    glyph_zone.point(4).required()
  }

  #[test]
  fn alignpts() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;
    engine.graphics.zp1 = ZonePointer::Glyph;
    engine.set_glyph_point(0, (132, -231))?;
    engine.set_glyph_point(1, (-72, 109))?;
    engine.value_stack.push(0).required()?;
    engine.value_stack.push(1).required()?;
    engine.op_alignpts().required()?;
    alignpts_with_engine(engine)
  }

  #[cfg(test)]
  fn alignpts_with_engine(
    engine: crate::truetype::engine::Engine<'_>,
  ) -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    let p1 = glyph_zone.point(0).required()?;
    let Ok(glyph_zone_2) = engine.graphics.zone(ZonePointer::Glyph);
    let p2 = glyph_zone_2.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = p1.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(119, -238);
        value
      })
    );
    assert_eq!(
      ({
        let Ok(mapped) = p2.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(-59, 116);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn ip() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    ({
      let Ok(migrated_value) = set_test_vectors(&mut engine);
      migrated_value
    });
    engine.graphics.backward_compatibility = crate::BackwardCompatibility::Disabled;
    engine.graphics.zp0 = ZonePointer::Glyph;
    engine.graphics.zp1 = ZonePointer::Glyph;
    engine.graphics.zp2 = ZonePointer::Glyph;
    engine.graphics.rp1 = 2;
    engine.graphics.rp2 = 3;
    engine.set_glyph_point(2, (72, -109))?;
    engine.set_glyph_point(1, (132, -231))?;
    engine.value_stack.push(1).required()?;
    engine.op_ip().required()?;
    let Ok(glyph_zone) = engine.graphics.zone(ZonePointer::Glyph);
    let point = glyph_zone.point(1).required()?;
    assert_eq!(
      ({
        let Ok(mapped) = point.map(|coordinate| {
          let Ok(bits) = coordinate.to_bits();
          bits
        });
        mapped
      }),
      ({
        let Ok(value) = Point::new(147, -223);
        value
      })
    );

    Ok(())
  }

  #[test]
  fn iup_flags() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    assert!(!matches!(
      engine.graphics.did_iup_x,
      crate::InterpolationProgress::Applied
    ));
    assert!(!matches!(
      engine.graphics.did_iup_y,
      crate::InterpolationProgress::Applied
    ));

    engine.op_iup(0).required()?;
    assert!(!matches!(
      engine.graphics.did_iup_x,
      crate::InterpolationProgress::Applied
    ));
    assert!(matches!(
      engine.graphics.did_iup_y,
      crate::InterpolationProgress::Applied
    ));

    engine.op_iup(1).required()?;
    assert!(matches!(
      engine.graphics.did_iup_x,
      crate::InterpolationProgress::Applied
    ));
    assert!(matches!(
      engine.graphics.did_iup_y,
      crate::InterpolationProgress::Applied
    ));

    Ok(())
  }

  #[test]
  fn flip_region_avoid_overflow() -> Result<(), crate::TestFailure> {
    use crate::test_support::Required;

    let mut mock = MockEngine::default();
    let Ok(mut engine) = mock.engine();
    engine.value_stack.push(1).required()?;
    engine.value_stack.push(-1).required()?;

    assert_eq!(
      engine.set_on_curve_for_range(crate::CurveKind::On),
      Err(super::HintErrorKind::InvalidStackValue(-1))
    );

    Ok(())
  }

  fn set_test_vectors(
    engine: &mut Engine,
  ) -> core::result::Result<(), console_core_never::Never> {
    let Ok(v) = math::normalize14(console_core_font_reading::types::Point { x: 100, y: 50 });
    engine.graphics.proj_vector = v;
    engine.graphics.dual_proj_vector = v;
    engine.graphics.freedom_vector = v;
    let ::core::result::Result::Ok(()) = engine.graphics.update_projection_state();

    Ok(())
  }

  impl Engine<'_> {
    fn set_glyph_point(
      &mut self,
      point_ix: u64,
      xy: (i32, i32),
    ) -> Result<(), crate::TestFailure> {
      use crate::test_support::Required;
      let Ok(zone) = self.graphics.zone_mut(ZonePointer::Glyph);
      let point = zone.point_mut(point_ix).required()?;
      point.x = {
        let Ok(value) = F26Dot6::from_bits(xy.0);
        value
      };
      point.y = {
        let Ok(value) = F26Dot6::from_bits(xy.1);
        value
      };
      Ok(())
    }
  }
}
