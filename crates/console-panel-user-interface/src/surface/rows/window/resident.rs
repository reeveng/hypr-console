//! Keep a bounded slice of one immutable source. The slice moves with the
//! viewport. Only rows crossing its edges are built or dropped.
use super::*;
use std::num::NonZeroU8;

#[derive(Clone, Copy)]
pub(in crate::surface) enum Geometry {
  Independent,
  #[doc = "At each slot in the period, spacing, band height and stacked text metrics repeat."]
  Period(NonZeroU8),
}

pub(in crate::surface) struct Cached<F> {
  state: State,
  count: u64,
  build: F,
  geometry: Geometry,
  range: Range<u64>,
  arrow_width: Option<u32>,
}

impl<F: Fn(u64) -> Result<Row, Never>> Cached<F> {
  pub(in crate::surface) fn new(
    mut state: State,
    count: u64,
    build: F,
    geometry: Geometry,
  ) -> Result<Self, Never> {
    let Ok(()) = state.install_rows(Vec::new());
    Ok(Self {
      state,
      count,
      build,
      geometry,
      range: 0..0,
      arrow_width: None,
    })
  }

  pub(in crate::surface) fn prepare(
    &mut self,
    card: &Card,
    marks: MeasuredMarks,
    anchor: Anchor,
  ) -> Result<&State, Never> {
    let at = anchor.at.min(self.count.within_limits_subtract(1));
    let pinned = Anchor { at, ..anchor };
    let policy = Policy {
      pitch: fitting::ROW,
      overscan: 0,
    };

    match self
      .arrow_width
      .map(|width| width.abs_diff(marks.into.width))
    {
      Some(0) => {}
      Some(1..) | None => {
        self.state.row_layout = LayoutCache::Unmeasured;
        self.arrow_width = Some(marks.into.width);
      }
    }

    match self.geometry {
      Geometry::Independent => {
        let Ok(()) = self.prepare_independent(card, marks, pinned, policy);
      }
      Geometry::Period(period) => {
        let Ok(()) = self.prepare_period((card, marks), pinned, policy, period);
      }
    }

    Ok(&self.state)
  }

  fn prepare_independent(
    &mut self,
    card: &Card,
    marks: MeasuredMarks,
    pinned: Anchor,
    policy: Policy,
  ) -> Result<(), Never> {
    let Ok(previous) = reusable(&self.state.row_layout, card);
    let Ok(target) = policy.target(self.count, pinned, card, previous);

    match target {
      Target::Measure(range) => {
        let Ok(()) = self.retain_range(range);
      }
      Target::Keep => {}
    }

    let input = Input::Resident {
      count: self.count,
      first: self.range.start,
    };
    policy.prepare_from(&mut self.state, (card, marks), pinned, input)
  }

  fn prepare_period(
    &mut self,
    (card, marks): (&Card, MeasuredMarks),
    anchor: Anchor,
    policy: Policy,
    period: NonZeroU8,
  ) -> Result<(), Never> {
    let Ok(previous) = reusable(&self.state.row_layout, card);

    match previous {
      RowLayout::Repeated(_) => {}
      RowLayout::Window(_) | RowLayout::Uniform | RowLayout::Wrapped(_) => {
        let samples = u64::from(period.get()).min(self.count);
        let Ok(()) = self.retain_range(0..samples);
        let Ok(layout) = Repeated::measure(
          &self.state.rows,
          (card, marks),
          self.count,
          Content::Resident(0),
        );
        self.state.row_layout = LayoutCache::Measured {
          width: card.width,
          layout,
        };
      }
    }

    let Ok(room) = scroll_room(&self.state, card);
    let Ok(layout) = self.state.layout();
    let Ok(scroll) = policy.place(layout, anchor, self.count, room);
    let Ok(range) = layout.visible(RowViewport {
      count: self.count,
      scroll,
      height: room,
      stage: 0,
      row: fitting::ROW,
    });
    let Ok(()) = self.retain_range(range);
    self.state.scroll = scroll;

    match &mut self.state.row_layout {
      LayoutCache::Measured {
        layout: RowLayout::Repeated(repeated),
        ..
      } => {
        let Ok(()) = repeated.move_to(self.range.start);
      }
      LayoutCache::Unmeasured
      | LayoutCache::Measured {
        layout: RowLayout::Window(_) | RowLayout::Uniform | RowLayout::Wrapped(_),
        ..
      } => {}
    }

    Ok(())
  }

  fn retain_range(&mut self, wanted: Range<u64>) -> Result<(), Never> {
    match (
      wanted.start.abs_diff(self.range.start),
      wanted.end.abs_diff(self.range.end),
    ) {
      (0, 0) => return Ok(()),
      (1.., _) | (_, 1..) => {}
    }

    let rows = &mut self.state.rows;
    let start = wanted.start.max(self.range.start);
    let end = wanted.end.min(self.range.end);
    let Ok(length) = index(wanted.end.within_limits_subtract(wanted.start));
    let (front, back) = match end.within_limits_subtract(start) {
      0 => {
        rows.clear();
        (wanted.start..wanted.start, wanted.clone())
      }
      1.. => {
        let Ok(stop) = index(end.within_limits_subtract(self.range.start));
        let Ok(skip) = index(start.within_limits_subtract(self.range.start));
        rows.truncate(stop);
        rows.drain(..skip);
        (wanted.start..start, end..wanted.end)
      }
    };
    rows.reserve_exact(length.within_limits_subtract(rows.len()).min(32));
    let Ok(added) = index(front.end.within_limits_subtract(front.start));

    let generate = |at| {
      let Ok(row) = (self.build)(at);
      row
    };
    rows.extend(front.map(generate));
    rows.rotate_right(added);
    rows.extend(back.map(generate));
    self.range = wanted;
    Ok(())
  }
}
