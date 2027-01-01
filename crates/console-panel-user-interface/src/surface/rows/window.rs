//! Test-only experiment. The panel can supply a full list, a bounded slice
//! from an indexed source, or one shared row. Only the exact geometry of
//! the current window survives a jump. Unknown rows have a fixed pitch.
//! Reserve enough minimum-height rows to fill the card even when the estimate
//! is too high. Keep the preceding row exact for small reverse scrolls and
//! backfill at the end so clamping cannot expose an empty strip.
use super::*;
use crate::surface::{State, Viewport, clamped_scroll, scroll_room};

#[derive(Clone, Copy)]
pub(in crate::surface) struct Anchor {
  pub at: u64,
  #[doc = "Scroll position relative to the row top, negative inside the preceding gap."]
  pub offset: i32,
}

#[derive(Clone, Copy)]
pub(in crate::surface) struct Policy {
  pub pitch: i32,
  pub overscan: u64,
}

mod resident;
pub(in crate::surface) use resident::{Cached, Geometry};
mod source;
use source::Input;
pub(in crate::surface) use source::{Content, Indexed, Repeated};

pub(in crate::surface) struct Window {
  input: Input,
  pub(in crate::surface) range: Range<u64>,
  pitch: i32,
  origin: i32,
  bottom: i32,
  pub(super) height: i32,
  pub(super) measured: Vec<WrappedRow>,
}

impl Window {
  pub(super) fn row(&self, at: u64) -> Result<(Band, Option<StackedText>), Never> {
    let local = match at.checked_sub(self.range.start) {
      None => {
        let Ok(position) = fitted::<_, i32>(at);
        let top = position.within_limits_multiply(self.pitch);
        return Ok((
          Band {
            top,
            height: self.pitch,
          },
          None,
        ));
      }
      Some(local) => local,
    };
    let Ok(slot) = index(local);

    match self.measured.get(slot) {
      Some(row) => Ok((row.band, row.stacked)),
      None => {
        let Ok(after) = fitted::<_, i32>(at.within_limits_subtract(self.range.end));
        let top = self
          .bottom
          .within_limits_add(after.within_limits_multiply(self.pitch));
        Ok((
          Band {
            top,
            height: self.pitch,
          },
          None,
        ))
      }
    }
  }

  fn before(&self, at: u64) -> Result<i32, Never> {
    match at.within_limits_subtract(self.range.start) {
      0 => Ok(self.origin),
      1.. => {
        let Ok((band, _)) = self.row(at.within_limits_subtract(1));
        Ok(band.top.within_limits_add(band.height))
      }
    }
  }
}

struct Builder<'a> {
  rows: &'a [Row],
  input: Input,
  card: &'a Card,
  marks: MeasuredMarks,
  top: i32,
  placed: Vec<WrappedRow>,
}

impl Builder<'_> {
  fn append(&mut self, range: Range<u64>) -> Result<(), Never> {
    let Ok(bottom) = match self.input {
      Input::All | Input::Resident { .. } => {
        let Ok(base) = self.input.base();
        let Ok(first) = index(range.start.within_limits_subtract(base));
        let Ok(end) = index(range.end.within_limits_subtract(base));
        let slice = match self.rows.get(first..end) {
          Some([]) | None => return Ok(()),
          Some(slice) => slice,
        };
        RowLayout::append(
          slice.iter(),
          self.card,
          self.marks,
          self.top,
          &mut self.placed,
        )
      }
      Input::Indexed { build, .. } => {
        let generated = range.map(|at| {
          let Ok(row) = build(at);
          row
        });
        RowLayout::append(generated, self.card, self.marks, self.top, &mut self.placed)
      }
    };
    self.top = bottom;
    Ok(())
  }

  fn copy(&mut self, layout: &RowLayout, range: Range<u64>, origin: i32) -> Result<(), Never> {
    let shift = self.top.within_limits_subtract(origin);

    for at in range {
      let Ok((mut band, stacked)) = layout.row(at);
      band.top = band.top.within_limits_add(shift);
      self.top = band.top.within_limits_add(band.height);
      self.placed.push(WrappedRow { band, stacked });
    }

    Ok(())
  }

  fn fill(&mut self, wanted: Range<u64>, previous: &RowLayout) -> Result<(), Never> {
    let window = match previous {
      RowLayout::Window(window) => window,
      RowLayout::Repeated(_) | RowLayout::Wrapped(_) | RowLayout::Uniform => {
        return self.append(wanted);
      }
    };
    let start = wanted.start.max(window.range.start);
    let end = wanted.end.min(window.range.end);

    match end.within_limits_subtract(start) {
      0 => return self.append(wanted),
      1.. => {}
    }

    let Ok(()) = self.append(wanted.start..start);
    let Ok(origin) = window.before(start);
    let Ok(()) = self.copy(previous, start..end, origin);
    self.append(end..wanted.end)
  }
}

enum Target {
  Keep,
  Measure(Range<u64>),
}

impl Policy {
  fn estimated(&self, count: u64) -> Result<i32, Never> {
    let Ok(many) = fitted::<_, i32>(count);
    Ok(many.within_limits_multiply(self.pitch))
  }

  fn bounds(&self, count: u64, anchor: Anchor, card: &Card) -> Result<Range<u64>, Never> {
    let Ok(span) = fitted::<_, u64>(card.height.max(0).within_limits_divide(fitting::ROW));
    let needed = span.within_limits_add(2);
    let first = anchor.at.min(count.within_limits_subtract(needed));
    let end = first
      .within_limits_add(needed)
      .within_limits_add(self.overscan);
    let start = first
      .within_limits_subtract(1)
      .within_limits_subtract(self.overscan);
    Ok(start..end.min(count))
  }

  fn target(
    &self,
    count: u64,
    anchor: Anchor,
    card: &Card,
    previous: &RowLayout,
  ) -> Result<Target, Never> {
    let prior = match previous {
      RowLayout::Window(prior) => prior,
      RowLayout::Uniform | RowLayout::Wrapped(_) | RowLayout::Repeated(_) => {
        return self.bounds(count, anchor, card).map(Target::Measure);
      }
    };
    let tight = Policy {
      overscan: 0,
      ..*self
    };
    let Ok(required) = tight.bounds(count, anchor, card);
    let above = prior.range.start.within_limits_subtract(required.start);
    let below = required.end.within_limits_subtract(prior.range.end);

    match (above, below, prior.pitch.abs_diff(self.pitch)) {
      (0, 0, 0) => Ok(Target::Keep),
      (1.., _, _) | (_, 1.., _) | (_, _, 1..) => {
        self.bounds(count, anchor, card).map(Target::Measure)
      }
    }
  }

  fn place(
    &self,
    layout: &RowLayout,
    anchor: Anchor,
    count: u64,
    room: i32,
  ) -> Result<i32, Never> {
    let y = match count {
      0 => 0,
      1.. => {
        let Ok((band, _)) = layout.row(anchor.at);
        band.top.within_limits_add(anchor.offset)
      }
    };
    clamped_scroll(layout, Viewport { room, y }, count)
  }

  pub(in crate::surface) fn prepare(
    &self,
    state: &mut State,
    card: &Card,
    marks: MeasuredMarks,
    anchor: Anchor,
  ) -> Result<(), Never> {
    self.prepare_from(state, (card, marks), anchor, Input::All)
  }

  fn prepare_from(
    &self,
    state: &mut State,
    (card, marks): (&Card, MeasuredMarks),
    anchor: Anchor,
    input: Input,
  ) -> Result<(), Never> {
    let Ok(count) = input.count(&state.rows);
    let Ok(room) = scroll_room(state, card);
    let at = anchor.at.min(count.within_limits_subtract(1));
    let pinned = Anchor { at, ..anchor };
    let Ok(previous) = reusable(&state.row_layout, card);
    let Ok(target) = self.target(count, pinned, card, previous);
    let range = match target {
      Target::Keep => {
        let Ok(scroll) = self.place(previous, pinned, count, room);
        state.scroll = scroll;
        return Ok(());
      }
      Target::Measure(range) => range,
    };
    let Ok(origin) = self.estimated(range.start);
    let Ok(reserve) = index(range.end.within_limits_subtract(range.start));
    let mut builder = Builder {
      rows: &state.rows,
      input,
      card,
      marks,
      top: origin,
      placed: Vec::with_capacity(reserve.min(32)),
    };
    let Ok(()) = builder.fill(range.clone(), previous);
    let Ok(suffix) = self.estimated(count.within_limits_subtract(range.end));
    let window = Window {
      input,
      range,
      pitch: self.pitch,
      origin,
      height: builder.top.within_limits_add(suffix),
      bottom: builder.top,
      measured: builder.placed,
    };
    let layout = RowLayout::Window(Box::new(window));
    let Ok(scroll) = self.place(&layout, pinned, count, room);
    state.scroll = scroll;
    state.row_layout = LayoutCache::Measured {
      width: card.width,
      layout,
    };
    Ok(())
  }
}

fn reusable<'a>(cache: &'a LayoutCache, card: &Card) -> Result<&'a RowLayout, Never> {
  Ok(match cache {
    LayoutCache::Unmeasured => &RowLayout::Uniform,
    LayoutCache::Measured { width, layout } => match width.abs_diff(card.width) {
      0 => layout,
      1.. => &RowLayout::Uniform,
    },
  })
}
