//! Keep scrolling and focus within the measured list.

use super::navigation::selectable_row;
use super::rows::RowLayout;
use super::{Band, Dirty, Reveal, State};
use crate::fitting;
use crate::page::{Beside, Step, walked};
use console_core_arithmetic::{WithinLimitsAdd, WithinLimitsDivide, WithinLimitsSubtract};
use console_core_never::Never;
use console_core_number_conversion::fitted;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Viewport {
  pub(super) room: i32,
  pub(super) y: i32,
}

pub(super) fn scrolled(
  at: Option<u32>,
  viewport: Viewport,
  layout: &RowLayout,
) -> Result<i32, Never> {
  let selected = match at {
    Some(at_2) => at_2,
    None => return Ok(0),
  };

  let Ok((band, stacked)) = layout.row(u64::from(selected));

  match (stacked, band.height > viewport.room) {
    (Some(_), true) => viewport.show_tall(band),
    (Some(_), false) | (None, _) => viewport.show_row(band),
  }
}

impl Viewport {
  fn show_tall(self, Band { top, height }: Band) -> Result<i32, Never> {
    let under = top.within_limits_add(height);
    let end = self.y.within_limits_add(self.room);
    Ok(match (top < end, under > self.y) {
      (true, true) => self.y,
      _ => top,
    })
  }

  fn show_row(self, Band { top, height }: Band) -> Result<i32, Never> {
    let under = top.within_limits_add(height);
    let end = self.y.within_limits_add(self.room);
    Ok(match (top < self.y, under > end) {
      (true, _) => top,
      (false, true) => under.within_limits_subtract(self.room),
      (false, false) => self.y,
    })
  }
}

pub(super) fn scrolled_to(state: &mut State, viewport: Viewport) -> Result<Dirty, Never> {
  let Ok(count) = fitted::<_, u64>(state.rows.len());
  let Ok(layout) = state.layout();
  let Ok(y) = clamped_scroll(layout, viewport, count);

  match y.cmp(&state.scroll) {
    std::cmp::Ordering::Equal => return Ok(Dirty::No),
    std::cmp::Ordering::Less | std::cmp::Ordering::Greater => {}
  }

  let Ok((first, last)) = scroll_focus(layout, Viewport { y, ..viewport }, count);

  state.scroll = y;
  state.reveal = Reveal::Scrolled;

  let Ok(at) = scrolled_to_fitted(state);

  let wanted = match (at < first, at > last) {
    (true, _) => walked(&state.rows, first.within_limits_subtract(1), Step(1)),
    (false, true) => walked(&state.rows, last.within_limits_add(1), Step(-1)),
    (false, false) => return Ok(Dirty::Yes),
  };
  let Ok(wanted_2) = wanted;
  scrolled_to_with_wanted(state, wanted_2)
}

fn scrolled_to_fitted(state: &mut State) -> Result<i32, Never> {
  fitted::<u32, i32>(match state.at {
    Some(at) => at,
    None => 0,
  })
}

fn scrolled_to_with_wanted(state: &mut State, wanted_2: i32) -> Result<Dirty, Never> {
  let landed = match u32::try_from(wanted_2) {
    Ok(landed) => landed,
    Err(_before_first) => return Ok(Dirty::Yes),
  };
  let Ok(focus) = selectable_row(&state.rows, landed);

  match focus {
    Some(visible_row) => {
      state.at = Some(visible_row);
      state.beside = Beside::No;
    }
    None => {}
  }

  Ok(Dirty::Yes)
}

pub(super) fn clamped_scroll(
  layout: &RowLayout,
  viewport: Viewport,
  count: u64,
) -> Result<i32, Never> {
  let Ok(limit) = scroll_limit(layout, viewport.room, count);

  Ok(viewport.y.clamp(0, limit))
}

pub(super) fn scroll_limit(layout: &RowLayout, room: i32, count: u64) -> Result<i32, Never> {
  let Ok(height) = layout.height(count);

  Ok(height.within_limits_subtract(room).max(0))
}

fn scroll_focus(layout: &RowLayout, viewport: Viewport, count: u64) -> Result<(i32, i32), Never> {
  let Viewport { room, y } = viewport;

  Ok(match layout {
    RowLayout::Uniform => (
      y.within_limits_add(fitting::ROW)
        .within_limits_subtract(1)
        .within_limits_divide(fitting::ROW),
      y.within_limits_add(room)
        .within_limits_divide(fitting::ROW)
        .within_limits_subtract(1),
    ),
    RowLayout::Wrapped(_) => return visible_focus(layout, viewport, count),
    #[cfg(test)]
    RowLayout::Window(_) | RowLayout::Repeated(_) => {
      return visible_focus(layout, viewport, count);
    }
  })
}

fn visible_focus(
  layout: &RowLayout,
  viewport: Viewport,
  count: u64,
) -> Result<(i32, i32), Never> {
  let Ok(visible) = layout.visible(crate::row_window::RowViewport {
    count,
    height: viewport.room,
    scroll: viewport.y,
    stage: 0,
    row: fitting::ROW,
  });
  let Ok(first) = fitted::<u64, i32>(visible.start);
  let Ok(end) = fitted::<u64, i32>(visible.end);
  Ok((first, end.within_limits_subtract(1)))
}
