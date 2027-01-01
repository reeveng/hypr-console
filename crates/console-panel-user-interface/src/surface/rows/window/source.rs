//! An immutable in-memory source belongs to one panel. Only rows in the
//! measured range are materialized. Global positions identify hit targets.
use super::*;

type Build = fn(u64) -> Result<Row, Never>;

pub(in crate::surface) struct Indexed {
  state: State,
  input: Input,
}

impl Indexed {
  pub(in crate::surface) fn new(
    mut state: State,
    count: u64,
    build: Build,
  ) -> Result<Self, Never> {
    let Ok(()) = state.install_rows(Vec::new());
    Ok(Self {
      state,
      input: Input::Indexed { count, build },
    })
  }

  pub(in crate::surface) fn state(&self) -> Result<&State, Never> {
    Ok(&self.state)
  }

  pub(in crate::surface) fn prepare(
    &mut self,
    card: &Card,
    marks: MeasuredMarks,
    anchor: Anchor,
  ) -> Result<(), Never> {
    let policy = Policy {
      pitch: fitting::ROW,
      overscan: 0,
    };
    policy.prepare_from(&mut self.state, (card, marks), anchor, self.input)
  }
}

#[derive(Clone, Copy)]
pub(super) enum Input {
  All,
  Resident { count: u64, first: u64 },
  Indexed { count: u64, build: Build },
}

impl Input {
  fn content(self) -> Result<Content, Never> {
    Ok(match self {
      Self::All => Content::Resident(0),
      Self::Resident { first, .. } => Content::Resident(first),
      Self::Indexed { build, .. } => Content::Generated(build),
    })
  }

  pub(super) fn base(self) -> Result<u64, Never> {
    Ok(match self {
      Self::Resident { first, .. } => first,
      Self::Indexed { .. } | Self::All => 0,
    })
  }

  pub(super) fn count(&self, rows: &[Row]) -> Result<u64, Never> {
    match self {
      Self::All => fitted(rows.len()),
      Self::Indexed { count, .. } | Self::Resident { count, .. } => Ok(*count),
    }
  }
}

impl RowLayout {
  pub(in crate::surface) fn contents<'a>(
    &self,
    rows: &'a [Row],
    range: Range<u64>,
  ) -> Result<impl Iterator<Item = (u64, std::borrow::Cow<'a, Row>)>, Never> {
    use std::borrow::Cow;
    let Ok(source) = self.source();
    Ok(range.flat_map(move |at| {
      let content = match source {
        Content::Resident(first) => {
          let local = at.checked_sub(first)?;
          let Ok(slot) = index(local);
          rows.get(slot).map(Cow::Borrowed)
        }
        Content::Identical => rows.first().map(Cow::Borrowed),
        Content::Generated(build) => {
          let Ok(row) = build(at);
          Some(Cow::Owned(row))
        }
      };
      content.map(|row| (at, row))
    }))
  }

  fn source(&self) -> Result<Content, Never> {
    Ok(match self {
      Self::Window(window) => return window.input.content(),
      Self::Repeated(one) => one.source,
      Self::Uniform | Self::Wrapped(_) => Content::Resident(0),
    })
  }
}

#[derive(Clone, Copy)]
pub(in crate::surface) enum Content {
  Identical,
  Resident(u64),
  Generated(fn(u64) -> Result<Row, Never>),
}

pub(in crate::surface) struct Repeated {
  source: Content,
  count: u64,
  period: Vec<WrappedRow>,
  pitch: i32,
  pub(in crate::surface::rows) height: i32,
}

impl Repeated {
  #[doc = "The source guarantees identical band and text metrics at this width.
A shared style alone does not establish this for arbitrary wrapped text."]
  pub(in crate::surface) fn install(
    state: &mut State,
    (card, marks): (&Card, MeasuredMarks),
    count: u64,
    row: Row,
    source: Content,
  ) -> Result<(), Never> {
    match count {
      0 => return state.install_rows(Vec::new()),
      1.. => {}
    }

    let Ok(layout) = Self::measure(std::slice::from_ref(&row), (card, marks), count, source);
    let resident = match source {
      Content::Identical => vec![row],
      Content::Generated(_) | Content::Resident(_) => Vec::new(),
    };
    let Ok(()) = state.install_rows(resident);
    state.row_layout = LayoutCache::Measured {
      width: card.width,
      layout,
    };
    Ok(())
  }

  pub(super) fn measure(
    samples: &[Row],
    (card, marks): (&Card, MeasuredMarks),
    count: u64,
    source: Content,
  ) -> Result<RowLayout, Never> {
    match (samples, count) {
      ([], _) | (_, 0) => return Ok(RowLayout::Uniform),
      ([_, ..], 1..) => {}
    }

    let mut period = Vec::with_capacity(samples.len());
    let Ok(pitch) = RowLayout::append(samples.iter(), card, marks, 0, &mut period);
    let mut layout = Self {
      source,
      count,
      period,
      pitch,
      height: 0,
    };
    let Ok((last, _)) = layout.row(count.within_limits_subtract(1));
    layout.height = last.top.within_limits_add(last.height);
    Ok(RowLayout::Repeated(layout))
  }

  pub(super) fn move_to(&mut self, first: u64) -> Result<(), Never> {
    self.source = Content::Resident(first);
    Ok(())
  }

  pub(in crate::surface::rows) fn row(
    &self,
    at: u64,
  ) -> Result<(Band, Option<StackedText>), Never> {
    let Ok(length) = fitted::<_, u64>(self.period.len());
    let cycles = at.within_limits_divide(length);
    let Ok(position) = fitted::<_, i32>(cycles);
    let Ok((mut band, stacked)) = WrappedRow::at(
      &self.period,
      at.within_limits_subtract(cycles.within_limits_multiply(length)),
    );
    band.top = band
      .top
      .within_limits_add(position.within_limits_multiply(self.pitch));
    Ok((band, stacked))
  }

  #[doc = "The last band’s bottom is the pitch, including any leading gaps."]
  fn containing(&self, y: i32) -> Result<u64, Never> {
    let pixel = y.max(0);
    let cycles = pixel.within_limits_divide(self.pitch);
    let offset = pixel.within_limits_subtract(cycles.within_limits_multiply(self.pitch));
    let Ok(local) = WrappedRow::visible(
      &self.period,
      0,
      RowViewport {
        scroll: offset,
        stage: 0,
        height: 1,
        count: self.count,
        row: fitting::ROW,
      },
    );
    let Ok(block) = fitted::<_, u64>(cycles);
    let Ok(length) = fitted::<_, u64>(self.period.len());
    Ok(
      block
        .within_limits_multiply(length)
        .within_limits_add(local.start),
    )
  }

  pub(in crate::surface::rows) fn visible(
    &self,
    viewport: RowViewport,
  ) -> Result<Range<u64>, Never> {
    match (self.period.len(), viewport.height) {
      (_, ..=0) => return Ok(0..0),
      (1, _) => {
        return visible_rows(RowViewport {
          row: self.pitch,
          count: self.count,
          ..viewport
        });
      }
      (0 | 2.., _) => {}
    }

    let start = viewport.scroll.within_limits_subtract(viewport.stage);
    let last = start
      .within_limits_add(viewport.height)
      .within_limits_subtract(1);
    let Ok(first) = self.containing(start);
    let Ok(end) = self.containing(last);
    Ok(first.min(self.count)..end.within_limits_add(1).min(self.count))
  }
}

impl RowLayout {
  pub(in crate::surface) fn storage(&self) -> Result<u64, Never> {
    let Ok(extra) = fitted::<_, u64>(match self {
      Self::Window(window) => size_of::<Window>().within_limits_add(
        window
          .measured
          .capacity()
          .within_limits_multiply(size_of::<WrappedRow>()),
      ),
      Self::Repeated(layout) => layout
        .period
        .capacity()
        .within_limits_multiply(size_of::<WrappedRow>()),
      Self::Uniform => 0,
      Self::Wrapped(rows) => rows
        .capacity()
        .within_limits_multiply(size_of::<WrappedRow>()),
    });
    let Ok(header) = fitted::<_, u64>(size_of::<LayoutCache>());
    Ok(header.within_limits_add(extra))
  }
}
