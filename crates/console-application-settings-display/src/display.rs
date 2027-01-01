//! Choices and geometry shared by the Display tab and its settings command.

use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsSubtract};
use console_core_iteration::reject::*;
use std::cmp::Ordering;

use console_compositor::setup::{ConnectorKind, Mode, ModeMatch, Output, OutputScale};
use console_core_never::Never;
use console_core_number_conversion::{Float, whole_i64};
use console_core_display_modes::Monitor;

pub mod hardware;
pub(crate) mod rows;

#[must_use]
pub fn selected<'a>(
  outputs: &'a [Output],
  connector: Option<&str>,
) -> Result<Option<&'a Output>, Never> {
  Ok(match connector {
    Some(connector_2) => outputs
      .iter()
      .find(|output| output.connector == connector_2),
    None => outputs
      .iter()
      .find(|output| {
        ConnectorKind::of(&output.connector) == Ok(ConnectorKind::EmbeddedDisplayPort)
      })
      .or_else(|| outputs.first()),
  })
}

#[must_use]
pub fn screen(output: &Output) -> Result<Option<console_device_screen::Screen>, Never> {
  let Ok(screen) = console_device_screen::from_monitor(&Monitor {
    named: output.connector.clone(),
    size: Some(output.mode),
    refresh: Some(output.refresh.0),
    scale: Some(output.scale.0),
    transform: Some(output.transform),
  });
  Ok(screen)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, console_core_words::Words)]
pub enum Side {
  #[words(word = "Left")]
  Left,
  #[words(word = "Right")]
  Right,
  #[words(word = "Above")]
  Above,
  #[words(word = "Below")]
  Below,
}

impl Side {
  pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Above, Self::Below];
}

#[must_use = "iterators are lazy and must be consumed"]
pub fn outputs_for_layout<'a>(
  display: &Output,
  outputs: &'a [Output],
) -> Result<impl Iterator<Item = &'a Output>, Never> {
  let id = display.id;
  Ok(
    outputs
      .iter()
      .reject(move |other| !matches!((other.id == id, &other.mirror), (false, None))),
  )
}

#[must_use = "iterators are lazy and must be consumed"]
pub fn mirror_sources<'a>(
  display: &Output,
  outputs: &'a [Output],
) -> Result<impl Iterator<Item = &'a Output>, Never> {
  let can_mirror = !outputs.iter().any(|other| other.mirror == Some(display.id));
  let Ok(candidates) = outputs_for_layout(display, outputs);
  Ok(candidates.reject(move |_| !can_mirror))
}

#[must_use]
fn extent(display: &Output) -> core::result::Result<(i64, i64), console_core_never::Never> {
  let (width, height) = display.mode;
  let (wide, tall) = match display.transform.wrapping_rem(2) {
    0 => (width, height),
    _quarter_turn => (height, width),
  };

  let Ok(wide_2) = wide.float();
  let Ok(tall_2) = tall.float();
  let Ok(wide_3) = whole_i64(wide_2 / display.scale.0);
  let Ok(tall_3) = whole_i64(tall_2 / display.scale.0);

  Ok((wide_3, tall_3))
}

#[must_use]
pub fn placed(display: &Output, anchor: &Output, side: Side) -> Result<(i64, i64), Never> {
  let (x, y) = anchor.position;
  let Ok((its_width, its_height)) = extent(anchor);
  let Ok((our_width, our_height)) = extent(display);

  Ok(match side {
    Side::Left => (x.within_limits_subtract(our_width), y),
    Side::Right => (x.within_limits_add(its_width), y),
    Side::Above => (x, y.within_limits_subtract(our_height)),
    Side::Below => (x, y.within_limits_add(its_height)),
  })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Placement {
  Available,
  Overlapping,
}

#[must_use]
pub fn placement(
  display: &Output,
  at: (i64, i64),
  outputs: &[Output],
) -> Result<Placement, Never> {
  let Ok((wide, tall)) = extent(display);
  let Ok(mut candidates) = outputs_for_layout(display, outputs);
  let overlap = candidates.find(|other| {
    let (x, y) = other.position;
    let Ok((its_width, its_height)) = extent(other);
    [(at.0, wide, x, its_width), (at.1, tall, y, its_height)]
      .into_iter()
      .all(|(start, size, other_start, other_size)| {
        let before_end = start < other_start.within_limits_add(other_size);
        let after_start = other_start < start.within_limits_add(size);
        (before_end, after_start) == (true, true)
      })
  });
  Ok(overlap.map_or(Placement::Available, |_| Placement::Overlapping))
}

#[must_use]
pub fn extend(display: &Output, outputs: &[Output]) -> Result<Option<(i64, i64)>, Never> {
  let Ok(candidates) = outputs_for_layout(display, outputs);
  let anchor = candidates.max_by_key(|other| {
    other.position.0.within_limits_add(
      ({
        let Ok(explicit_value) = extent(other);
        explicit_value
      })
      .0,
    )
  });

  Ok(anchor.map(|other| {
    let Ok(position) = placed(display, other, Side::Right);
    position
  }))
}

#[must_use]
pub fn modes(display: &Output) -> Result<Vec<Mode>, Never> {
  let Ok(current) = display.current_mode();
  let mut modes = display.available_modes.clone();

  let listed = modes.iter().any(|mode| {
    let Ok(agreement) = current.matches(*mode);
    agreement == ModeMatch::Same
  });

  modes.extend((!listed).then_some(current));

  modes.sort_by(|a, b| {
    b.size
      .cmp(&a.size)
      .then_with(|| b.refresh.0.total_cmp(&a.refresh.0))
  });
  modes.dedup();
  Ok(modes)
}

#[must_use]
fn mode_at_resolution(
  display: &Output,
  resolution: (i64, i64),
  modes: &[Mode],
) -> core::result::Result<Option<Mode>, console_core_never::Never> {
  Ok(
    modes
      .iter()
      .copied()
      .reject(|mode| mode.size != resolution)
      .min_by(|a, b| {
        (a.refresh.0 - display.refresh.0)
          .abs()
          .total_cmp(&(b.refresh.0 - display.refresh.0).abs())
      }),
  )
}

#[must_use]
pub fn pixel_aligned_scale(mode: (i64, i64), wanted: OutputScale) -> Result<OutputScale, Never> {
  let (wide, tall) = mode;
  let Ok(wide_2) = wide.float();
  let Ok(tall_2) = tall.float();

  let width_fraction = (wide_2 / wanted.0).fract().abs();
  let height_fraction = (tall_2 / wanted.0).fract().abs();

  match (
    width_fraction.partial_cmp(&f64::EPSILON),
    height_fraction.partial_cmp(&f64::EPSILON),
  ) {
    (Some(Ordering::Less), Some(Ordering::Less)) => return Ok(wanted),
    (Some(Ordering::Equal | Ordering::Greater) | None, _)
    | (_, Some(Ordering::Equal | Ordering::Greater) | None) => {}
  }

  let at = (wanted.0 * 120.0).round();

  Ok(
    match (0..90)
      .flat_map(|step| [at + f64::from(step), at - f64::from(step)])
      .reject(|step| !(*step >= 120.0))
      .map(|step| step / 120.0)
      .find(|scale| {
        [wide_2, tall_2].into_iter().all(|length| {
          matches!(
            (length / scale).fract().classify(),
            ::core::num::FpCategory::Zero
          )
        })
      }) {
      ::core::option::Option::Some(present) => OutputScale(present),
      ::core::option::Option::None => OutputScale(1.0),
    },
  )
}
